//! The filesystem: mount, read, and copy-on-write changes.
//!
//! This is the Rust counterpart of `servers/tfs/tfscore.c`, and it makes
//! the same decisions in the same order, so both produce identical
//! images for the same sequence of operations. `crosscheck.sh` holds
//! them to that.
//!
//! The copy-on-write rules, as in C:
//!   - a block reachable from the committed superblock is never written
//!   - a change writes new blocks, then a new directory, then commits by
//!     writing ONE superblock into the slot that is not live
//!   - there is no free map on disk; it is rebuilt from the tree -
//!     until version 7 (J73), which keeps one, written copy-on-write by
//!     each commit, and read at mount instead of walking the tree
//!
//! Group commits (J71): a volume told to `hold` commits nothing until
//! `commit_held`. Each change in between still makes a new tree - from
//! the one before it, not from the committed one - and the volume reads
//! as that newest tree; `commit_held` then publishes the last of them
//! with one superblock, two flushes, however many changes it carries.
//! Nothing committed is written over in between either, so a power cut
//! before the superblock lands leaves the volume as it was before the
//! first of them. TheTaaJ's file service holds while it answers the
//! requests that are already waiting, and sends their answers only
//! after the commit (journal entry 226). Not holding - every call that
//! changes something commits before it returns - is what the C tool
//! does, and what `crosscheck.sh` compares.
//!
//! Checksums (version 8, J74): every pointer of version 8's layouts
//! carries the CRC32 of the block it points to, and every read through
//! one checks it (`Ptr`, `read_checked`) - a disk that returns wrong
//! bytes gives `Error::Checksum`, never wrong data. Copy-on-write is what
//! makes this cheap: a parent is always written after its children, so
//! it knows their checks as it is written (`written`), and a block never
//! changes while anything points to it, so a check once written stays
//! true. A pointer of an older layout carries none (0), and its block is
//! read unchecked until a change writes it again.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use crate::bitmap::{same, Bitmap};
use crate::device::{BlockDevice, DeviceError};
use crate::sync::Lock;
use crate::format::{
    CommitRecord, FEATURE_RECORD, RECORD_MAX, VERSION_RECORD, empty_block, get_u32, get_u64, put_u32, put_u64, Block, DirBlock, DirEntry, Inode, Superblock, BLOCK_SIZE, DIR_ENTRIES,
    FIRST_DATA, INDEX_BLOCKS, INODE_BLOCKS, MAGIC, MAX_BLOCKS, MAX_FILE_SIZE, LONG_NAME_MAX, NAME_MAX, SUPER_A, SUPER_B,
    TYPE_DIR, TYPE_FILE, TYPE_SYMLINK, TYPE_SOCKET, VERSION_SOCKETS, VERSION_BIG_FILES, VERSION_DIRECTORIES, VERSION_LONG_NAMES, VERSION_NEWEST, VERSION_STAMPS,
    VERSION_TIMES, STAMPED_BLOCKS, TIMED_BLOCKS, VERSION_FREE_MAP, MAP_MAGIC, MAP_HEADER, map_chunks, map_range, bucket_of, valid_buckets,
    HASH_BUCKETS_MAX, HASH_BUCKETS_MIN, HASH_FROM_BLOCKS, HASH_HEADER, HASH_MAGIC,
    block_check, dir_meta, get_pointer, put_dir_meta, DirMeta, put_pointer, map8_chunks, map8_range, Meta, DIR8_ENTRIES, HASH8_BUCKETS_MAX,
    HASH8_HEADER, HASH_MAGIC8, INDEX8_POINTERS, INODE8_POINTERS, MAGIC_DIR8, MAP8_HEADER, MAP_MAGIC8, MODE_DIR, MODE_FILE,
    POINTER, VERSION_CHECKSUMS, MAX_FILE_SIZE8, MAX_BLOCKS8, MAX_BLOCKS17, MODE_SYMLINK, SYMLINK_MAX, table_name, TABLE_NAME, TYPE_LINKED,
    VERSION_LINKS, VERSION_DIR_ATTRIBUTES, VERSION_BIG_ATTRIBUTES, attributes_block, attributes_fit, big_attributes_blocks, big_attributes_more,
    parse_big_attributes, put_big_attributes_more, parse_attributes, valid_attribute_name, valid_attribute_value, Attribute, VERSION_ATTRIBUTES,
    index_file_name, index_key, indexable, Index, Names, INDEX_DIR, NAMES_FILE, VERSION_INDEX_TREES, VERSION_NAME_TREES, VERSION_OWN_INDEXES,
    hidden_in_root, SNAPSHOTS_DIR, VERSION_SNAPSHOTS, copy_of, VERSION_COPIES, VERSION_LIMITS, FEATURE_COPIES,
    OLD_LONG_NAME_MAX, MAP_MAGIC9, MAP9_GROUP, map9_groups, max_blocks, VERSION_QUOTAS, FEATURE_QUOTAS, QUOTAS_FILE, WIPE_OWED_FILE, RESEAL_OWED_FILE, Quota,
    FEATURE_COMPRESSION, FEATURE_INLINE, VERSION_INLINE, FEATURE_VOLUME_ID, VERSION_VOLUME_ID, VOLUME_ID_SIZE, FEATURE_ENCRYPTED, FEATURE_USER_KEYS, VERSION_ENCRYPTED, INLINE_MAX, INLINE_DEPTH, COMPRESS_ATTRIBUTE, CLUSTER_BLOCKS, marker, marker_of, cluster_packed, cluster_stream,
    quotas_from_bytes, quotas_to_bytes,
};
use crate::btree::{self, Record, Tree};
use crate::names::NameTree;
use crate::query::{built_in_kind, Field, Indexed, Plan, Query};

/// A pointer to a block as the volume passes it around: the block's
/// number, and the CRC32 its parent says it has (version 8) - or 0, not
/// known: a parent of an older layout carries none, and then the block
/// is read unchecked.
type Ptr = (u32, u32);

/// Blocks freed that wait before a commit tells them to the device in
/// one go (J117, j117-batch-1): 256, 1 MiB. A file of that much removed
/// is told at the next commit, as before; small removes are told in
/// batches, in fewer requests, the runs merged.
pub const DISCARD_BATCH: usize = 256;

/// With discards told when the volume is idle (`set_discard_later`,
/// j115-commit-2): the most blocks that wait. Past it, a commit tells the
/// lowest runs itself, until no more wait - so a volume that is never
/// idle keeps no more than this (64 MiB of blocks; the set, a few hundred
/// KiB at most).
pub const DISCARD_WAITING_MOST: usize = 16384;

/// The most blocks `read_at` asks the device for at once: 256 KiB.
const READ_RUN_MAX: usize = 64;

/// The most blocks a directory may span. The same limit as the guard in
/// `TfsRewriteDirectory`: 64 blocks of 102 entries.
const MAX_DIR_BLOCKS: usize = 64;

// ---- errors ---------------------------------------------------------

/// Everything that can go wrong.
///
/// In C this is a set of negative numbers, and nothing stops a caller
/// from ignoring one or from returning -4 where -5 was meant. A Rust
/// enum is a closed set of cases: a `match` on it must handle every
/// one, and a `Device` error carries what the device said instead of
/// flattening it to -1.
#[derive(Debug)]
pub enum Error {
    Device(DeviceError),
    Magic,
    NoSuper,
    Full,
    NotFound,
    Exists,
    Name,
    TooBig,
    BadSize,
    /// A name on the way to a file is not a directory.
    NotDirectory,
    /// A directory, where only a file will do.
    IsDirectory,
    /// A directory with something in it cannot be removed.
    NotEmpty,
    /// A directory cannot be moved to somewhere inside itself.
    IntoItself,
    /// The tree is damaged in a way that would make blind trust
    /// dangerous: a loop, or a block number outside the volume.
    Corrupt(String),
    /// A block read through a version-8 pointer is not what was written
    /// there: its CRC32 is not the one the pointer carries (J74). The
    /// disk returned wrong bytes, and they are not handed on as data.
    Checksum(u32),
    /// A symbolic link, where only a file will do: the volume does not
    /// follow links (version 8) - whoever resolves paths does.
    IsLink,
    /// A socket's node (version 25), where only a file will do: it has
    /// no bytes to read or write.
    IsSocket,
    /// Sealed with a user's key that is not loaded (K184): the file opens
    /// only while its user is logged in.
    Locked,
    /// Not a symbolic link, where only one will do (`read_link`).
    NotLink,
    /// Not a query (J112): why.
    Query(String),
    /// A query no index can answer: none of its terms an index holds
    /// every match of (J112).
    NotIndexed,
    /// A volume made smaller than what it holds (`resize`, J118): how
    /// many blocks in use are at or past the new end, which could not all
    /// be moved below it.
    InUse(u32),
    /// The change would take the owner past its quota (J117).
    Quota(u32),
    /// A scrub (J116) on a volume whose metadata has no copies.
    NoCopies,
    /// What is not done on an encrypted volume (K184): why.
    Encrypted(&'static str),
    /// What is not done inside a writable clone (snap-2, `in_clone`): why.
    InClone(&'static str),
    /// An encrypted volume made smaller by too little for its seal tree
    /// to move inside the old end (shrink-2): the most blocks it may be
    /// made smaller to.
    SealRoom(u32),
    /// An encrypted volume grown too little (grow-crypt-1): its new seal
    /// tree is written past the old one before the switch, so it is made
    /// at least this many blocks.
    SealGrowth(u32),
    /// A volume made smaller while a file is held for a program paged
    /// from it (J29 part 2, `hold_file`): its blocks are in no tree a
    /// move would follow.
    Held,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Device(e) => write!(f, "device error: {e}"),
            Error::Magic => f.write_str("not a TaajFS volume"),
            Error::NoSuper => f.write_str("no valid superblock in either slot"),
            Error::Full => f.write_str("no free blocks"),
            Error::NotFound => f.write_str("not found"),
            Error::Exists => f.write_str("already exists"),
            Error::Name => write!(f, "each name in a path must be 1 to {LONG_NAME_MAX} bytes, and not . or ..; at most {MAX_DEPTH} deep"),
            Error::TooBig => f.write_str("file would exceed the maximum size"),
            Error::BadSize => write!(f, "a volume must be 8 to {MAX_BLOCKS} blocks ({MAX_BLOCKS8} at version 8, {MAX_BLOCKS17} at 17)"),
            Error::NotDirectory => f.write_str("not a directory"),
            Error::IsDirectory => f.write_str("is a directory"),
            Error::NotEmpty => f.write_str("directory is not empty"),
            Error::IntoItself => f.write_str("a directory cannot be moved into itself"),
            Error::Corrupt(what) => write!(f, "volume is damaged: {what}"),
            Error::IsLink => f.write_str("is a symbolic link"),
            Error::IsSocket => f.write_str("is a socket"),
            Error::Locked => f.write_str("is sealed with a user's key that is not loaded: its user is not logged in"),
            Error::NotLink => f.write_str("not a symbolic link"),
            Error::Query(why) => write!(f, "not a query: {why}"),
            Error::NotIndexed => f.write_str("no index answers the query"),
            Error::Quota(owner) => write!(f, "owner {owner} would be past its quota"),
            Error::NoCopies => f.write_str("the volume's metadata has no copies (tfstool copies)"),
            Error::InUse(count) => write!(f, "{count} blocks at or past the new end are in use, and what the volume holds does not fit below it"),
            Error::Checksum(block) => write!(f, "volume is damaged: block {block} is not what was written there (its checksum does not match)"),
            Error::Encrypted(why) => write!(f, "not done on an encrypted volume: {why}"),
            Error::InClone(why) => write!(f, "not done inside a clone: {why}"),
            Error::SealRoom(most) => write!(f, "an encrypted volume's seal tree moves inside its old end: it is made {most} blocks or fewer"),
            Error::SealGrowth(least) => write!(f, "an encrypted volume's new seal tree is written past its old one: it is grown to {least} blocks or more"),
            Error::Held => f.write_str("a file is held for a program running from it: the volume is not made smaller until it ends"),
        }
    }
}

impl core::error::Error for Error {}

/// Lets `?` turn a `DeviceError` into our `Error` automatically.
impl From<DeviceError> for Error {
    fn from(e: DeviceError) -> Error {
        Error::Device(e)
    }
}

/// Shorthand used everywhere below.
pub type Result<T> = core::result::Result<T, Error>;

/// The indexes of a tree (J112): each index with the name of its file
/// in INDEX_DIR, and the names map, read only if a change or a query
/// needs it; and which of them a change has changed, to be written
/// again.
#[derive(Default)]
struct Indexes {
    list: Vec<IndexFile>,
    names: Option<NameMap>,
    names_entry: Option<DirEntry>,
    /// The names map's inode on the disk, if it is a tree read from it.
    names_inode: Option<Inode>,
    names_changed: bool,
}

/// The names map: a list read whole (versions 11 and 12), or a tree
/// (13) whose nodes are read as they are needed.
enum NameMap {
    List(Names),
    Tree(NameTree),
}

/// One index: a list read whole (version 11), or a tree (version 12)
/// whose nodes are read as they are needed, through its file's inode.
struct IndexFile {
    file: String,
    name: String,
    kind: u32,
    body: IndexBody,
    /// Its inode on the disk: None for one not written yet.
    inode: Option<Inode>,
    changed: bool,
}

enum IndexBody {
    List(Index),
    Tree(Tree),
}

/// A file as it was before its last name went: what it is taken out of
/// the indexes by.
struct LastFile {
    attributes: Vec<Attribute>,
    size: u64,
    time: u64,
    /// A regular file (one with a name, size and time an index keeps).
    file: bool,
}

impl IndexFile {
    /// A new, empty index of `name` and `kind`, named `file`: a tree on
    /// a volume that has them.
    fn new(file: String, name: &str, kind: u32, trees: bool) -> IndexFile {
        let body = if trees { IndexBody::Tree(Tree::new(name, kind)) } else { IndexBody::List(Index::new(name, kind)) };
        IndexFile { file, name: String::from(name), kind, body, inode: None, changed: true }
    }
}

/// The nodes of an index tree: the blocks of its file, read through its
/// inode (none: a tree not written yet, every node of which is in
/// memory).
struct FileNodes<'a, D: BlockDevice> {
    volume: &'a mut Volume<D>,
    inode: Option<&'a Inode>,
    cache: [Option<(u32, Block)>; 2],
}

impl<D: BlockDevice> btree::Nodes for FileNodes<'_, D> {
    type Error = Error;

    fn node(&mut self, number: u32) -> Result<Block> {
        let Some(inode) = self.inode else {
            return Err(Error::Corrupt(format!("an index tree's node {number}, which is not written yet")));
        };
        match self.volume.data_pointer(inode, number as usize, &mut self.cache)? {
            Some(pointer) if pointer.0 != 0 => self.volume.read_checked(pointer),
            _ => Err(Error::Corrupt(format!("an index tree's node {number} is past the end of its file"))),
        }
    }

    fn corrupt(&self, why: String) -> Error {
        Error::Corrupt(format!("an index tree: {why}"))
    }
}

// ---- what callers see -----------------------------------------------

/// A file held for a program paged from it (J29 part 2, `hold_file`).
#[derive(Debug, Clone)]
struct Held {
    id: u64,
    file: FileInfo,
    /// Its bytes' identity, for the file service started again
    /// (k88-restart-1).
    version: HeldVersion,
    /// Every block it reached when held: its inode, index blocks (with
    /// their copies) and data. Sorted.
    blocks: Vec<u32>,
}

/// What tells one version of a held file's bytes from every other
/// (k88-restart-1, `Volume::held_version`): its size, and a hash of where
/// its bytes are - every data block's number and check, in the file's
/// order (a hole as 0); for a file with no data blocks (inline in its
/// inode, or empty) its inode block's number and check instead. Nothing
/// on the disk is ever written in place: a change to any byte puts it in
/// a block of its own, so another version of the bytes has another
/// layout. A change to the file's metadata alone - its access time kept
/// when it is read, its mode - writes only its inode anew and leaves the
/// layout, and the bytes, as they were: still the same version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldVersion {
    pub size: u64,
    pub layout: u64,
}

impl HeldVersion {
    /// The version of a file of `size` bytes whose data blocks are
    /// `data` (in order), or with none, whose inode is `inode`: FNV-1a
    /// over the pointers' words.
    fn of(size: u64, inode: Ptr, data: &[Ptr]) -> HeldVersion {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut add = |word: u32| {
            for byte in word.to_le_bytes() {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        };
        let pointers: &[Ptr] = if data.is_empty() { core::slice::from_ref(&inode) } else { data };
        for &(block, check) in pointers {
            add(block);
            add(check);
        }
        HeldVersion { size, layout: hash }
    }

    /// Its 16 bytes, little-endian: for the file service to keep it.
    pub fn to_bytes(self) -> [u8; 16] {
        let mut out = [0u8; 16];
        out[..8].copy_from_slice(&self.size.to_le_bytes());
        out[8..].copy_from_slice(&self.layout.to_le_bytes());
        out
    }

    /// From `to_bytes`'s 16 bytes; None for any other length.
    pub fn from_bytes(bytes: &[u8]) -> Option<HeldVersion> {
        let bytes: &[u8; 16] = bytes.try_into().ok()?;
        Some(HeldVersion { size: u64::from_le_bytes(bytes[..8].try_into().ok()?), layout: u64::from_le_bytes(bytes[8..].try_into().ok()?) })
    }
}

/// A file as listed in the directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    pub name: String,
    pub inode: u32,
    /// The CRC32 of the block `inode` names, as the directory says
    /// (version 8): reading the file checks its inode against it. 0 from
    /// a directory of an older layout: not checked.
    pub check: u32,
    /// Bytes: past 4 GiB on a volume of version 8 (J75).
    pub size: u64,
    pub kind: u32,
    /// The whole path it was found by, from the root, its names joined
    /// by '/' ("" for the root): what `read_at` names when it keeps the
    /// time a file was read (`keep_access_times`).
    pub path: String,
    /// Its number in the inode table (J109), if a name of it was found
    /// there - as `link_number` says, the same for each of its names -
    /// else 0. Said by `list_in`, for LIST's ids (k264-3); 0 elsewhere.
    pub number: u32,
}

impl From<&DirEntry> for FileInfo {
    fn from(entry: &DirEntry) -> FileInfo {
        FileInfo {
            name: entry.name_lossy(),
            inode: entry.inode,
            check: entry.check,
            size: entry.size,
            kind: entry.kind,
            path: entry.name_lossy(),
            number: 0,
        }
    }
}

impl FileInfo {
    /// The same, found in the directory the names `dirs` lead to.
    fn in_directory(mut self, dirs: &[&str]) -> FileInfo {
        if !dirs.is_empty() {
            self.path = format!("{}/{}", dirs.join("/"), self.path);
        }
        self
    }
}

/// What a file, a directory or a symbolic link is, as `Volume::metadata`
/// tells it (J76): what `stat` asks. Times are nanoseconds since 1970.
/// From a block of a layout before version 8, which keeps none of it:
/// owner and group 0, a file's or a directory's mode (MODE_FILE,
/// MODE_DIR), and every time the one the inode has (0 for a directory).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Metadata {
    pub kind: u32,
    pub size: u64,
    pub owner: u32,
    pub group: u32,
    /// The permission bits, 0o7777 at most.
    pub mode: u16,
    /// When its contents last changed (`mtime`): a file's data, the
    /// names in a directory.
    pub modified: u64,
    /// When it last changed in any way, metadata too (`ctime`).
    pub changed: u64,
    /// When it was last read (`atime`): kept only when asked for
    /// (`keep_access_times`); never kept, it is `modified`.
    pub accessed: u64,
    /// The generation of the commit that last changed its contents (a
    /// file's; 0 for a directory): see `Volume::stamp`.
    pub stamp: u64,
    /// How many names it has: 1 for a file (no hard links yet), 2 for a
    /// directory (its name, and "." in it).
    pub links: u16,
    /// Whose key seals its data (K184): a user's number, 0 for none. A
    /// directory's is what is made in it takes.
    pub key: u16,
    /// Its number in the inode table (J109) if the name it was found by
    /// is there - `link_number`'s - else 0: which file it is, whatever
    /// name reached it (STAT's `file`, st_ino - k264-3). Found with the
    /// name, by the same walk.
    pub number: u32,
}

impl Metadata {
    fn new(kind: u32, size: u64, meta: Meta, modified: u64, stamp: u64, links: u16) -> Metadata {
        // A time never kept (0) is the newest one known: a file never
        // read since it was written was last read then, at the latest.
        let or_modified = |time: u64| if time == 0 { modified } else { time };
        Metadata {
            kind,
            size,
            owner: meta.owner,
            group: meta.group,
            mode: meta.mode,
            modified,
            changed: or_modified(meta.changed),
            accessed: or_modified(meta.accessed),
            stamp,
            links,
            key: meta.key,
            number: 0,
        }
    }
}

/// How many directories deep a path may go. A limit, so that walking
/// the tree - which a damaged or hostile disk could make endless - has
/// an end that does not depend on the disk.
pub const MAX_DEPTH: usize = 16;

/// The names in a path, from the root down: "docs/notes" is docs, then
/// notes. Slashes at either end, and doubled ones, mean nothing - "/a",
/// "a/" and "a" are the same - and no names at all is the root itself.
///
/// Each name must be at most LONG_NAME_MAX (255) bytes. One that does
/// not fit a slot's 28-byte field with a NUL after it - the rule
/// `TfsCreate` enforces - makes the volume version 5 when it is written,
/// and one longer than 64 bytes version 17 (`allow_name`). "." and ".." are refused: nothing on the
/// disk has those names, and a path that climbs is the caller's to
/// resolve before it gets here.
///
/// The result borrows from `path`: no copies, only views into it.
fn components(path: &str) -> Result<Vec<&str>> {
    let names: Vec<&str> = path.split('/').filter(|name| !name.is_empty()).collect();
    // (Nor the DEL byte: the inode table's name begins with it, J109,
    // and no path may reach the table.)
    let bad = |name: &&str| name.len() > LONG_NAME_MAX || name.contains('\0') || name.contains('\x7f') || *name == "." || *name == "..";
    if names.len() > MAX_DEPTH + 1 || names.iter().any(bad) {
        return Err(Error::Name);
    }
    Ok(names)
}

/// A file of the snapshot `snapshot`, its path made one no change can
/// name: `read_at`, given it, reads it and keeps no access time - not
/// the live file's of the same path.
fn in_snapshot(snapshot: &str, file: FileInfo) -> FileInfo {
    FileInfo { path: format!("{SNAPSHOTS_DIR}/{snapshot}/{}", file.path), ..file }
}

/// What a clone's entry in the snapshots' directory starts with (snap-2):
/// the DEL byte, which no snapshot's name may hold.
pub const CLONE_MARK: &str = "\x7f";

/// A snapshot's name: as one name of a path.
fn snapshot_name(name: &str) -> Result<()> {
    match components(name)?.as_slice() {
        [one] if *one == name => Ok(()),
        _ => Err(Error::Name),
    }
}

/// A path that must name something in a directory: the directories on
/// the way, and the last name.
fn split_leaf(path: &str) -> Result<(Vec<&str>, &str)> {
    let mut names = components(path)?;
    let leaf = names.pop().ok_or(Error::Name)?;
    Ok((names, leaf))
}

/// A path from its directories and last name: "a/b/c", no '/' first -
/// as the names map of the indexes keeps paths (J112).
fn join(dirs: &[&str], leaf: &str) -> String {
    if dirs.is_empty() { String::from(leaf) } else { format!("{}/{leaf}", dirs.join("/")) }
}

/// The live entries of a directory block (`entries`, as parsed), after
/// those of the blocks before it in `into`: the first block's own vector
/// kept, its unused slots taken out in place (j115-8: an entry is 280
/// bytes, and every one of a block's was copied once more into a new
/// vector, on each read of a directory).
fn gather_live(into: &mut Vec<DirEntry>, mut entries: Vec<DirEntry>) {
    if into.is_empty() {
        entries.retain(|entry| entry.inode != 0);
        *into = entries;
    } else {
        into.extend(entries.into_iter().filter(|entry| entry.inode != 0));
    }
}

/// A directory's attribute block (version 23), from its chain as
/// `directory_chain` reads it: its first block's; (0, 0) for none, and
/// for a directory of a layout before version 8, which has no metadata.
fn chain_attributes(chain: &[(u32, DirBlock)]) -> Ptr {
    chain.first().and_then(|(_, dir)| dir.meta).map_or((0, 0), |dir| dir.attributes)
}

/// A directory's entries cut into blocks, in order: as many as fit each
/// block's DIR_ENTRIES slots, a long name counting two, and never split
/// between blocks. Always at least one block, if an empty one: an empty
/// directory still needs a block for its parent to point at. With only
/// short names this is `chunks(DIR_ENTRIES)`, the blocks C writes.
/// One entry of a directory's list replaced, added (`replacement` named
/// something new) or removed (`replacement` None).
/// Whether the names in the directory changed: something added or
/// removed, or a name given to another (not an entry replaced by one of
/// the same name) - what makes a directory's own time move (POSIX).
fn change_entries(entries: &mut Vec<DirEntry>, name: &[u8], replacement: Option<DirEntry>) -> Result<bool> {
    let position = entries.iter().position(|e| e.name_bytes() == name);
    // Matching on a pair covers all four cases, and the compiler checks
    // none was forgotten.
    match (position, replacement) {
        (Some(i), Some(entry)) => {
            entries[i] = entry;
            Ok(entry.name_bytes() != name)
        }
        (Some(i), None) => {
            entries.remove(i);
            Ok(true)
        }
        (None, Some(entry)) => {
            entries.push(entry);
            Ok(true)
        }
        (None, None) => Err(Error::NotFound),
    }
}

#[cfg(test)]
fn pack(entries: &[DirEntry]) -> Vec<&[DirEntry]> {
    pack_as(entries, false)
}

/// The same, into version-8 blocks (`eight`: DIR8_ENTRIES slots of 64
/// bytes, a name of 40 bytes or more taking two) or the older ones.
fn pack_as(entries: &[DirEntry], eight: bool) -> Vec<&[DirEntry]> {
    let (capacity, slots): (usize, fn(&DirEntry) -> usize) =
        if eight { (DIR8_ENTRIES, DirEntry::slots8) } else { (DIR_ENTRIES, DirEntry::slots) };
    let mut blocks = Vec::new();
    let (mut start, mut used) = (0, 0);
    for (i, entry) in entries.iter().enumerate() {
        if used + slots(entry) > capacity {
            blocks.push(&entries[start..i]);
            (start, used) = (i, 0);
        }
        used += slots(entry);
    }
    blocks.push(&entries[start..]);
    blocks
}

// ---- formatting -----------------------------------------------------

/// Writes an empty volume: an empty root directory in block 2, a
/// superblock in slot A, and slot B deliberately invalid.
///
/// `D: BlockDevice` is a *generic*: this works for any device type, and
/// the compiler generates a version for each one used. No function
/// pointers, no `void *Context`.
pub fn format<D: BlockDevice>(device: &mut D, total_blocks: u32) -> Result<()> {
    if !(8..=MAX_BLOCKS).contains(&total_blocks) {
        return Err(Error::BadSize);
    }
    device.write_block(FIRST_DATA, &DirBlock::new(Vec::new(), 0).to_block())?;
    // The empty directory before the superblock naming it (see commit).
    device.flush()?;
    device.write_block(
        SUPER_A,
        &Superblock::new(total_blocks, 1, FIRST_DATA).to_block(),
    )?;
    device.write_block(SUPER_B, &empty_block())?;
    device.flush()?;
    Ok(())
}

/// Writes an empty encrypted volume (version 21, K184) on `device` - a
/// `seal::Sealed`, made by `Sealed::create` - of `total_blocks`
/// (`Sealed::blocks`), with its volume id: version 17's limits, no
/// copies (`allow_copies` asks for them).
pub fn format_encrypted<D: BlockDevice>(device: &mut D, total_blocks: u32, volume_id: [u8; VOLUME_ID_SIZE]) -> Result<()> {
    format_encrypted_with(device, total_blocks, volume_id, 0)
}

/// `format_encrypted`, with `features` besides: FEATURE_USER_KEYS (K184)
/// for per-user keys - the device told first (`Sealed::start_user_keys`),
/// before this writes the root's block.
pub fn format_encrypted_with<D: BlockDevice>(device: &mut D, total_blocks: u32, volume_id: [u8; VOLUME_ID_SIZE], features: u32) -> Result<()> {
    if features & !FEATURE_USER_KEYS != 0 {
        return Err(Error::Corrupt(String::from("an encrypted volume is made with no other features")));
    }
    if !(8..=max_blocks(VERSION_ENCRYPTED)).contains(&total_blocks) {
        return Err(Error::BadSize);
    }
    if volume_id == [0; VOLUME_ID_SIZE] {
        return Err(Error::Encrypted("an encrypted volume needs a volume id"));
    }
    let root = DirBlock::new8(Vec::new(), 0, 0, Some(DirMeta::new(Meta::new(MODE_DIR), 0))).to_block();
    device.write_block(FIRST_DATA, &root)?;
    device.flush()?;
    let mut sb = Superblock { version: VERSION_ENCRYPTED, root_check: block_check(&root), volume_id, ..Superblock::new(total_blocks, 1, FIRST_DATA) };
    sb.reserved[1] = FEATURE_ENCRYPTED | FEATURE_VOLUME_ID | features;
    device.write_block(SUPER_A, &sb.sealed().to_block())?;
    device.write_block(SUPER_B, &empty_block())?;
    device.flush()?;
    Ok(())
}

/// A device error as the volume tells it: a block whose seal does not
/// hold (an encrypted volume's, `seal::SEAL_FAILED`) is a checksum error,
/// as a CRC32 that does not is.
fn sealed_error(number: u32, error: DeviceError) -> Error {
    if error.what == crate::seal::SEAL_FAILED {
        Error::Checksum(number)
    } else if error.what == crate::seal::KEY_ABSENT {
        Error::Locked
    } else {
        Error::Device(error)
    }
}

/// Writes an empty volume of version 8 (J74-J76): what `format` and then
/// `Volume::allow_checksums` make, in one go - and it may be bigger,
/// up to MAX_BLOCKS8 (about 32 GiB), which a volume that was ever of an
/// older version cannot be. Its root is an empty JAF8 block, with a
/// directory's mode and no time (there is no clock here); the superblock
/// names no free map, so the first mount walks the tree (a block) and
/// the first commit writes a map.
pub fn format8<D: BlockDevice>(device: &mut D, total_blocks: u32) -> Result<()> {
    format_as(device, total_blocks, VERSION_CHECKSUMS)
}

/// The same, of version 17 (J118): up to MAX_BLOCKS17 (about 10.6 TiB),
/// and names up to 255 bytes. No copies: `Volume::allow_copies` asks
/// for them.
pub fn format17<D: BlockDevice>(device: &mut D, total_blocks: u32) -> Result<()> {
    format_as(device, total_blocks, VERSION_LIMITS)
}

fn format_as<D: BlockDevice>(device: &mut D, total_blocks: u32, version: u32) -> Result<()> {
    if !(8..=max_blocks(version)).contains(&total_blocks) {
        return Err(Error::BadSize);
    }
    let root = DirBlock::new8(Vec::new(), 0, 0, Some(DirMeta::new(Meta::new(MODE_DIR), 0))).to_block();
    device.write_block(FIRST_DATA, &root)?;
    device.flush()?;
    let sb = Superblock { version, root_check: block_check(&root), ..Superblock::new(total_blocks, 1, FIRST_DATA) };
    device.write_block(SUPER_A, &sb.sealed().to_block())?;
    device.write_block(SUPER_B, &empty_block())?;
    device.flush()?;
    Ok(())
}

// ---- the mounted volume ---------------------------------------------

/// The free map as the last commit left it on the disk (version 7):
/// the index, and the chunks after it (chunk 1 first) - each its block
/// and its bits.
///
/// Version 8 keeps it in its own layout (`format::MAP_MAGIC8`: more
/// chunks, each named by a pointer with its CRC32), `eight`; each chunk
/// here is its block, its CRC32 (version 8's; 0 in the older layout),
/// and its bits - the same memory as the volume's own map's
/// (`bitmap`), for as long as nothing in them changed.
struct FreeMap {
    index: u32,
    eight: bool,
    chunks: Vec<(u32, u32, Arc<Block>)>,
    /// A map of two levels (version 17, `MAP_MAGIC9`): its group blocks,
    /// each with its CRC32, in order. Empty for one level.
    groups: Vec<Ptr>,
    /// Whether its blocks have copies (version 16).
    copies: bool,
}

/// What a scrub found and did (J116), so far or in all.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ScrubCounts {
    /// Metadata blocks read with their copies: pairs.
    pub pairs: u64,
    /// Pairs of which one was not what was written, and is now - written
    /// again from the other.
    pub mended: u64,
    /// Pairs of which neither is what was written: lost, as on a volume
    /// without copies (`check` says what they held).
    pub lost: u64,
    /// Pairs whose check is not known - a block an older version wrote,
    /// under a parent that carries none - that differ: neither can be
    /// believed over the other, so neither is written.
    pub unknown: u64,
}

/// A scrub under way (`Volume::scrub_start`, `scrub_step`; scrub-steps-1):
/// a walk of the committed tree, its snapshots and the free map that
/// goes a few blocks at a time and keeps no list of them.
///
/// - `stack`: what is still to visit, each with the check its pointer
///   carries. A block's children are pushed only when it is visited, so
///   it holds at most a block's worth for each level of the tree.
/// - `done`: the blocks read with their copies (and mended); `finished`:
///   those whose whole subtree is. Two bits a block, as the free map.
/// - A commit since the last step: the stack is dropped and the walk
///   starts again at the new root, passing over finished subtrees and
///   reading no done block's copy again. The blocks a commit frees are
///   cleared from both first (`ScrubLog`), so a set bit always means the
///   same block, unchanged: copy-on-write never writes a block in use.
pub struct Scrub {
    generation: u32,
    total: u32,
    stack: Vec<Visit>,
    done: Bitmap,
    finished: Bitmap,
    /// Where the walk of the free map's own blocks is, once the trees'
    /// is over: None before.
    map_next: Option<usize>,
    counts: ScrubCounts,
    /// The most frames the stack held (scrub-steps-1's memory bound).
    deepest: usize,
    /// The blocks the last step read, pairs counted twice.
    last_reads: usize,
}

/// One thing a scrub still has to visit.
#[derive(Debug, Clone, Copy)]
enum Visit {
    /// A directory, from its first block - the root of a tree when
    /// `depth` is 0; `snapshots` for the snapshots' directory, whose
    /// entries are trees.
    Dir { first: Ptr, depth: usize, snapshots: bool },
    /// A block of a directory's chain.
    Chain { block: Ptr, depth: usize, snapshots: bool },
    /// A file's or a symbolic link's inode.
    Inode { inode: Ptr },
    /// A file's index block, `level` above its data (1: its pointers are
    /// data blocks, not visited).
    Index { block: Ptr, level: u16 },
    /// A file's or a directory's attribute block: its list's first
    /// (`first`), which may name more (version 24), or one of those -
    /// bytes of the list, never read as a header.
    Attributes { block: Ptr, first: bool },
    /// Every block under `number` visited: it is finished.
    Finish { number: u32 },
}

/// What the volume tells a scrub under way of each commit: the blocks it
/// freed, those it wrote (with their copies: no need to read them with
/// them), or (`rewalk`) that it rebuilt the free map and could not say.
#[derive(Default)]
struct ScrubLog {
    freed: Vec<u32>,
    came: Vec<u32>,
    rewalk: bool,
}

/// A step's reads, all told, are at most this many times its budget of
/// pairs: after a commit, the walk reads again the blocks on its way to
/// what is not done yet.
const SCRUB_READS_PER_PAIR: usize = 8;

impl Scrub {
    pub fn counts(&self) -> ScrubCounts {
        self.counts
    }

    /// The most things the walk had still to visit at once.
    pub fn deepest(&self) -> usize {
        self.deepest
    }

    /// How many blocks the last step read.
    pub fn last_reads(&self) -> usize {
        self.last_reads
    }
}

/// The blocks chunk `chunk` of a map covers: the first, and how many -
/// in version 8's layout (`eight`) or the older one.
fn chunk_range(eight: bool, chunk: usize) -> (usize, usize) {
    if eight { map8_range(chunk) } else { map_range(chunk) }
}

/// How many chunks after the index a map of `total` blocks has.
/// What is asking `allocate` for blocks, which says how many it must
/// leave free (`Volume::reserve`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spending {
    /// A change that makes nothing smaller: it leaves the commit's room
    /// and the removals' spare.
    Change,
    /// A removal, or a file made shorter: it may take the spare, and
    /// leaves the commit's room.
    Removal,
    /// The commit's free map: it may take the last block.
    Commit,
}

/// The most blocks kept for removals on a full volume - and on a small
/// one, 1 in 64 of its blocks. Enough to rewrite the directories down to
/// a file a few deep, with room over: a removal on a full volume that
/// still cannot find room fails as full, as it did without the spare,
/// and changes nothing.
const REMOVAL_SPARE: u32 = 32;

fn chunk_count(eight: bool, total: u32) -> usize {
    if eight { map8_chunks(total) } else { map_chunks(total) }
}

/// The magic of a map's index: the older layout's, version 8's, or -
/// more chunks than its index names - version 17's of two levels.
fn map_magic(eight: bool, chunks: usize) -> u32 {
    match (eight, map9_groups(chunks)) {
        (false, _) => MAP_MAGIC,
        (true, 0) => MAP_MAGIC8,
        (true, _) => MAP_MAGIC9,
    }
}

/// The slots of cluster `c` of a file of `count` data slots.
fn cluster_range(c: usize, count: usize) -> core::ops::Range<usize> {
    (c * CLUSTER_BLOCKS).min(count)..((c + 1) * CLUSTER_BLOCKS).min(count)
}

/// How many blocks the stream of a cluster whose slots are `slots`
/// takes, if it is compressed (its last slot a marker).
fn compressed_in(slots: &[Ptr]) -> Option<usize> {
    slots.last().and_then(|&p| marker_of(p)).filter(|&m| m < slots.len())
}

/// How many data slots a file of `inode` has.
fn slot_count(inode: &Inode) -> usize {
    if inode.is_big() { inode.block_count as usize } else { inode.blocks.len() }
}

/// A whole-volume trim under way (`Volume::trim_start`).
pub struct Trim {
    next: u32,
    generation: u32,
    older: Option<Bitmap>,
    told: u32,
    /// A wipe (`Volume::wipe_start`): zeroes written over the free
    /// blocks, not discards.
    zeroes: bool,
}

impl Trim {
    /// How many blocks have been told so far - or, a wipe's, written with
    /// zeroes.
    pub fn told(&self) -> u32 {
        self.told
    }

    /// Whether this is a wipe (`Volume::wipe_start`), not a trim.
    pub fn wipes(&self) -> bool {
        self.zeroes
    }
}

/// What `Volume::delete_wiped` did (k184-rest-4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wiped {
    /// Removed, and the free space written with zeroes: this many blocks.
    /// No copy of the file's bytes is left on the device.
    Blocks(u32),
    /// Removed and the free space wiped, but a snapshot or another name
    /// of the file still reaches its bytes: they stay until those go.
    StillReached(u32),
    /// Removed only, by design: an encrypted volume's free blocks hold
    /// nothing but what its key sealed.
    Sealed,
}

/// What `Volume::delete_wiped_begin` did (k184-wipe-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WipeBegun {
    /// Removed, and the wipe of the free space owed: its record is on the
    /// disk. `still_reached`: another name of the file or a snapshot
    /// still reaches its bytes, which no wipe of the free space reaches.
    Owed { still_reached: bool },
    /// Removed only, by design: an encrypted volume's free blocks hold
    /// nothing but what its key sealed.
    Sealed,
}

/// A home's files being sealed with their user's key (K184, k184-wipe-1):
/// begun by `Volume::reseal_begin`, a file or directory a step
/// (`reseal_step`), between other work.
#[derive(Debug)]
pub struct Reseal {
    user: u16,
    home: String,
    /// What is still to be looked at, deepest last.
    pending: Vec<String>,
    /// Files written again, sealed with the user's key.
    pub files: u64,
    /// Files and directories left as they were, sealed with another
    /// user's key: not this user's to take.
    pub others: u64,
}

impl Reseal {
    /// Whose key the files are being sealed with.
    pub fn user(&self) -> u16 {
        self.user
    }

    /// The directory whose files are being sealed.
    pub fn home(&self) -> &str {
        &self.home
    }
}

/// The bytes a read and a write of a file's re-seal take at a time.
const RESEAL_CHUNK: usize = 64 * BLOCK_SIZE;

/// Whether an error says the disk holds something damaged - not a
/// failure to reach it.
fn damage(error: &Error) -> bool {
    matches!(error, Error::Checksum(_) | Error::Magic | Error::Corrupt(_))
}

#[cfg(test)]
std::thread_local! {
    /// Whether a test let damaged blocks be passed over (`lost_blocks`):
    /// each test runs on a thread of its own.
    static LEAKS: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

/// Whether `block`, read from `number`, is what its pointer says was
/// written there: a check of 0 is none, nothing to hold it to.
fn verify(number: u32, check: u32, block: &[u8]) -> Result<()> {
    if check != 0 && block_check(block) != check {
        return Err(Error::Checksum(number));
    }
    Ok(())
}

/// The version-8 index block holding `pointers` (at most
/// INDEX8_POINTERS), the rest zero.
fn index8_block(pointers: &[Ptr]) -> Block {
    let mut block = empty_block();
    for (i, &(number, check)) in pointers.iter().enumerate() {
        put_pointer(&mut block, i * POINTER, number, check);
    }
    block
}

/// The first `count` pointers of a version-8 index block. One past
/// what a volume reaches is damage.
fn index8_pointers(number: u32, block: &Block, count: usize) -> Result<Vec<Ptr>> {
    (0..count)
        .map(|i| {
            get_pointer(block, i * POINTER).ok_or_else(|| Error::Corrupt(format!("index block {number} names a block past the volume")))
        })
        .collect()
}

/// Blocks moved by a shrink (J118, shrink-1): those at or past `limit`
/// moved below it, and every block written again for what is under it -
/// each old number's new pointer, so a block two trees share is moved
/// once.
struct Moves {
    limit: u32,
    moved: BTreeMap<u32, Ptr>,
}

/// What a directory's entries are, to a shrink's walk (as `mark_tree`
/// walks them).
#[derive(Clone, Copy)]
enum How {
    /// A tree's directory, `depth` below its root; `whole` the whole
    /// volume's root tree, whose snapshots' directory holds trees.
    Tree { depth: usize, whole: bool },
    /// The whole volume's snapshots' directory: each entry a tree.
    Trees,
    /// A snapshot's own snapshots' directory: its blocks, not what they
    /// name.
    Blocks,
}

/// A free map `write_free_map` wrote, for the volume to take once the
/// superblock naming it has landed.
struct WrittenMap {
    index: u32,
    check: u32,
    eight: bool,
    chunks: Vec<(u32, u32, Arc<Block>)>,
    groups: Vec<Ptr>,
    used: Bitmap,
    count: u32,
}

// ---- the mounted volume ---------------------------------------------

/// Where a file's data blocks go while it is written (alloc-runs-1).
///
/// `allocate` gives out the lowest free block, which is right for
/// metadata - it packs the tree low - but scattered files: on a volume
/// whose deletes left holes, a program written whole filled every hole
/// below the first free stretch long enough for it, and was read back in
/// as many pieces (MaK-WSL's 328: 1-5 ms a start for a 160 KB program
/// under KVM, against 0.2-0.3 ms for the same file in one piece). So a
/// file's data is given a stretch of free blocks as long as what is
/// written, found before it is written, and taken from in order.
#[derive(Clone, Copy, Debug)]
struct DataRun {
    /// The next block to give out, and the end of the stretch found.
    next: u32,
    end: u32,
    /// Blocks still to be written past the stretch: another is found
    /// for them when it runs out.
    left: u32,
}

/// The stretch a commit's own blocks are looked for in, when the file
/// service asks (`set_meta_runs`, J115): 16 blocks, more than a small
/// file's commit writes (6-9), so that one commit is one run on the disk.
const META_RUN: usize = 16;

/// The longest stretch one search asks for: 256 blocks, 1 MiB. A bigger
/// file is written a stretch at a time, so that a search never looks at
/// more than this many blocks' bits per stretch it passes.
const RUN_MOST: u32 = 256;

/// How many stretches of free blocks one search looks at before it
/// settles for the longest it saw.
const RUN_TRIES: usize = 1024;

/// A reader's look at a volume (J78, step 1 of docs/design/fs-threads.md):
/// one tree, by its root, read through `&self` - so that several threads
/// can read one volume at once, as the file service's readers are to.
///
/// A tree is never written over (copy-on-write): a change writes new
/// blocks and a new root. So a view reads its tree whole and as it was,
/// with nothing locked on the volume, for as long as its blocks are not
/// given out again - which `&Volume` makes sure of here, since every
/// change takes `&mut`. (Readers beside a writer, on a tree the writer
/// has published, are the design's later steps: its epochs keep a freed
/// block from reuse while a reader may still read it.)
///
/// What a read changes is the cache's (its own locks: cache.rs) and the
/// volume's name cache (a lock of its own, held for a look or a put,
/// never across a read of the device). A read that finds a metadata
/// block bad mends it from its copy as the volume's reads do (`mend`),
/// held in the cache as a write; and keeps no access time (`read_at`'s
/// `keep_access_times` is a change, the writer's).
///
/// What outside code cannot do (j78-cache-2), each beside what it can.
/// Read a volume through `&self` on a device without reads of its own
/// through `&self` - the read takes it as `&mut`, which a `&D` from
/// `Volume::device` beside it would alias:
///
/// ```compile_fail,E0596
/// fn read(v: &taajfs::Volume<taajfs::MemDevice>) {
///     let _ = v.read_held(1, 0, &mut [0u8; 1]);
/// }
/// ```
/// ```
/// fn read(v: &mut taajfs::Volume<taajfs::MemDevice>) {
///     let _ = v.read_held(1, 0, &mut [0u8; 1]);
/// }
/// ```
///
/// Name an older tree's root (`Volume::view_at`): its blocks may be the
/// live tree's now, and a view's mend would write over them.
///
/// ```compile_fail,E0624
/// fn old(v: &taajfs::Volume<taajfs::Cache<taajfs::MemDevice>>, root: (u32, u32)) {
///     let _ = v.view_at(root);
/// }
/// ```
/// ```
/// fn now(v: &taajfs::Volume<taajfs::Cache<taajfs::MemDevice>>) {
///     let _ = v.view().root();
/// }
/// ```
pub struct View<'a, D: BlockDevice> {
    volume: &'a Volume<D>,
    root: Ptr,
}

impl<D: BlockDevice> View<'_, D> {
    /// The root directory's block and check: `Volume::view_at` (crate
    /// only) gives a view of the same tree again.
    pub fn root(&self) -> (u32, u32) {
        self.root
    }

    /// As `Volume::lookup`, in this view's tree.
    pub fn lookup(&self, path: &str) -> Result<FileInfo> {
        self.volume.lookup_in_tree(self.root, path)
    }

    /// As `Volume::list_in`, in this view's tree.
    pub fn list_in(&self, path: &str) -> Result<Vec<FileInfo>> {
        self.volume.list_in_tree(self.root, path)
    }

    /// As `Volume::metadata`, in this view's tree.
    pub fn metadata(&self, path: &str) -> Result<Metadata> {
        self.volume.metadata_in_tree(self.root, path)
    }

    /// As `Volume::read_at`, with no access time kept. `file` is one this
    /// view's `lookup` or `list_in` gave (its inode is in this tree).
    pub fn read_at(&self, file: &FileInfo, offset: u64, buffer: &mut [u8]) -> Result<usize> {
        self.volume.read_file(file, offset, buffer)
    }

    /// The whole file `path` names.
    pub fn read_all(&self, path: &str) -> Result<Vec<u8>> {
        let file = self.lookup(path)?;
        let mut data = vec![0u8; file.size as usize];
        let got = self.read_at(&file, 0, &mut data)?;
        data.truncate(got);
        Ok(data)
    }

    /// As `Volume::read_held`: a held file, as it was when it was held.
    pub fn read_held(&self, id: u64, offset: u64, buffer: &mut [u8]) -> Result<usize> {
        self.volume.held_read(id, offset, buffer)
    }
}

/// The volume's device (J78): reads through `&self`.
///
/// A volume's reads take `&self`, so that several threads can read one
/// volume at once (`View`), while a change takes `&mut`. A device with
/// reads of its own through `&self` (`BlockDevice::SHARED`: the block
/// cache, and `Look` over one) is read through them. Any other is read
/// through `&mut`, taken here for the one read: only ever from a call
/// that began with `&mut Volume`, since a volume on such a device gives
/// no `View` (`Volume::view` refuses it when built). A second taking at
/// once - a read inside a read - is a bug, and panics.
///
/// The rules this rests on, for the code of this file: no `&D` (`Deref`)
/// is kept across a read - each is a temporary for one call to the
/// device's own `&self` methods (`user_key`, `cache_counts`...); and no
/// `pub` method of `Volume` that reads takes `&self` (j78-cache-2): a
/// caller's `&D` from `Volume::device` would alias the `&mut D` a read
/// takes. Reads through `&self` from outside are `View`'s alone.
struct DevCell<D> {
    device: core::cell::UnsafeCell<D>,
    taken: core::sync::atomic::AtomicBool,
}

// SAFETY: a device with shared reads is reached through `&D` only, and
// `&mut D` only through `&mut DevCell`; one without is reached through
// `&mut D` one taking at a time (`taken`), and is never read through a
// `View` (see above).
unsafe impl<D: Send + Sync> Sync for DevCell<D> {}

impl<D: BlockDevice> DevCell<D> {
    fn new(device: D) -> DevCell<D> {
        DevCell { device: core::cell::UnsafeCell::new(device), taken: core::sync::atomic::AtomicBool::new(false) }
    }

    fn into_inner(self) -> D {
        self.device.into_inner()
    }

    /// The device taken for one read, where it has no shared reads.
    fn with_mut<T>(&self, read: impl FnOnce(&mut D) -> T) -> T {
        use core::sync::atomic::Ordering::{Acquire, Release};
        assert!(!self.taken.swap(true, Acquire), "a device without shared reads read twice at once");
        // Given back however the read ends - a panic too (j78-cache-2):
        // else a test that catches it finds the device taken for good.
        struct GiveBack<'a>(&'a core::sync::atomic::AtomicBool);
        impl Drop for GiveBack<'_> {
            fn drop(&mut self) {
                self.0.store(false, Release);
            }
        }
        let _give_back = GiveBack(&self.taken);
        // SAFETY: see the type: only one taking at a time, and no `&D`
        // kept across it.
        read(unsafe { &mut *self.device.get() })
    }

    fn read_block(&self, number: u32, block: &mut Block) -> core::result::Result<(), DeviceError> {
        if D::SHARED {
            return self.read_block_shared(number, block);
        }
        self.with_mut(|device| device.read_block(number, block))
    }

    fn read_checked_block(&self, number: u32, block: &mut Block, check: u32) -> core::result::Result<bool, DeviceError> {
        if D::SHARED {
            return self.read_checked_block_shared(number, block, check);
        }
        self.with_mut(|device| device.read_checked_block(number, block, check))
    }

    fn read_blocks_once(&self, first: u32, buffer: &mut [u8]) -> core::result::Result<(), DeviceError> {
        if D::SHARED {
            return self.read_blocks_once_shared(first, buffer);
        }
        self.with_mut(|device| device.read_blocks_once(first, buffer))
    }

    fn read_checked_blocks(&self, first: u32, buffer: &mut [u8], checks: &[u32]) -> core::result::Result<Option<usize>, DeviceError> {
        if D::SHARED {
            return self.read_checked_blocks_shared(first, buffer, checks);
        }
        self.with_mut(|device| device.read_checked_blocks(first, buffer, checks))
    }

    fn read_medium(&self, number: u32, block: &mut Block) -> core::result::Result<(), DeviceError> {
        if D::SHARED {
            return self.read_medium_shared(number, block);
        }
        self.with_mut(|device| device.read_medium(number, block))
    }

    /// `mend`'s write: metadata, sealed with the volume's key.
    fn mend(&self, number: u32, block: &Block) -> core::result::Result<(), DeviceError> {
        if D::SHARED {
            return self.mend_shared(number, block);
        }
        self.with_mut(|device| {
            device.key_block(number, 0);
            device.write_block(number, block)
        })
    }
}

impl<D> core::ops::Deref for DevCell<D> {
    type Target = D;
    fn deref(&self) -> &D {
        // SAFETY: see the type.
        unsafe { &*self.device.get() }
    }
}

impl<D> core::ops::DerefMut for DevCell<D> {
    fn deref_mut(&mut self) -> &mut D {
        self.device.get_mut()
    }
}

pub struct Volume<D: BlockDevice> {
    device: DevCell<D>,
    /// The live superblock, and which slot it came from.
    sb: Superblock,
    slot: u32,
    /// The lowest version either valid superblock slot says: what an
    /// older implementation could still mount the volume as (see
    /// `raise_version`).
    lowest: u32,
    /// Which blocks the committed tree uses. Derived, never stored.
    used: Bitmap,
    used_count: u32,
    /// Metadata blocks mended when read (`mend`), and whether reads mend
    /// now: not during the test build's walks, which check, not change.
    mended: core::sync::atomic::AtomicU64,
    mending: bool,
    /// Blocks handed out since the last commit: the ones the new tree
    /// does not use are free again once it is committed.
    fresh: Vec<u32>,
    /// Changes are held for one commit (`hold`, `commit_held`).
    holding: bool,
    /// Which change is asking for blocks, and so how many it must leave
    /// (`allocate`, `reserve`).
    spending: Spending,
    /// Where the data of the file being written goes next
    /// (alloc-runs-1): see `DataRun`. None: lowest free, as metadata.
    data_run: Option<DataRun>,
    /// Whether a commit's blocks are given out side by side (J115,
    /// `set_meta_runs`): the file service, yes; the host's tools no, so
    /// their images stay byte for byte the C tool's.
    meta_runs: bool,
    /// While `meta_runs`: the stretch this commit's blocks come from;
    /// forgotten as the commit ends.
    meta_run: Option<DataRun>,
    /// While holding: the root of the newest tree, changed and not yet
    /// committed - what the volume reads as. None: nothing changed yet.
    pending: Option<Ptr>,
    /// While holding: why changes held earlier could not be committed,
    /// when a version had to be raised in the middle (`raise_version`).
    /// `commit_held` says so: they were answered as done, and are not.
    lost: Option<Error>,
    /// The free map on the disk (version 7), as the last commit wrote
    /// it: where its index is, and each chunk's block and contents - so
    /// the next commit writes only the chunks that change. None: the
    /// volume keeps no map (below version 7), or has none yet.
    map: Option<FreeMap>,
    /// The blocks a map on the disk that was not believed names - its
    /// index, and the chunks it lists - kept from use until the next
    /// commit writes a new map: the committed superblock still points to
    /// them, and a block of file data there could one day read as a map.
    stale_map: Vec<u32>,
    /// Where times for timed inodes come from (version 6): nanoseconds
    /// since 1970. TheTaaJ's file service gives the machine's clock,
    /// the host's tool the host's. None: no clock, and a file written
    /// gets only the time order allows (see `time_now`).
    clock: Option<fn() -> u64>,
    /// The newest time any inode on the volume holds: found at mount,
    /// raised by every timed inode written since.
    newest: u64,
    /// The CRC32 of every block written since the last commit (version
    /// 8): a parent written now names its new children with their checks
    /// from here, not by reading them back. A child it shares with the
    /// tree before has its check in the parent it was read from; one of
    /// an older layout has none anywhere, and stays unchecked
    /// (`check_of`). Only ever a shortcut: each entry is what the block
    /// holds, since a block is summed as it is written.
    written: BTreeMap<u32, u32>,
    /// Whether reading a file keeps when it was read (`keep_access_times`).
    access_times: bool,
    /// Repairing (`check::repair`): the tree committed may not be read
    /// whole, so a commit's free map is the new tree's, walked - not the
    /// old one's changed (`changed_blocks` would read the damage).
    repairing: bool,
    /// Whether the indexes' directory last seen - its pointer - holds an
    /// index of a file's own name, size or time: then every regular file
    /// is numbered, and every write keeps those indexes true
    /// (`own_indexed`).
    own_indexes: Option<(Ptr, bool)>,
    /// The blocks the snapshots (J114) reach, and the pointer of the
    /// snapshots' directory they were walked from: a block the live tree
    /// stops reaching is free only if none of them reaches it. Walked
    /// again only when that directory changes - a snapshot taken or
    /// deleted - since a snapshot itself never does.
    pinned: Option<(Ptr, Bitmap)>,
    /// Files held for programs paged from them (J29 part 2, `hold_file`):
    /// each its id, the file as it was found, and every block it reached
    /// then, sorted. A block only they reach stays used (`retained`).
    holds: Vec<Held>,
    next_hold: u64,
    /// The blocks kept used only because a held file reaches them: no
    /// tree does any more. Free again when the last hold that reaches
    /// one goes (`release_hold`).
    retained: BTreeSet<u32>,
    /// The writable clone (snap-2) changes go to, inside `in_clone`: its
    /// entry's name in the snapshots' directory, and its root as it is
    /// now - what `root` reads, and what `commit` puts back in that entry -
    /// and when it was made (j114-rest-1), which that entry keeps.
    clone: Option<(String, Ptr, u64)>,
    /// A scrub under way: what each commit freed, for it (scrub-steps-1).
    scrub_log: Option<ScrubLog>,
    /// What the commit under way frees and writes, worked out with its
    /// free map: the scrub's once the superblock is on the disk.
    scrub_pending: Option<ScrubLog>,
    /// Whether the blocks commits free are told to the device (J117,
    /// `set_discard`), and those the last commit freed: they may be told
    /// from the next commit on, if still free then.
    discarding: bool,
    freed: Vec<u32>,
    /// Blocks freed by commits before the last, waiting to be told
    /// together once there are `discard_batch` (see `commit_as`).
    waiting: BTreeSet<u32>,
    discard_batch: usize,
    /// Whether what waits is told only when the owner asks
    /// (`discard_waiting`, j115-commit-2) - the file service, when no
    /// request has come for a while - not by commits.
    discard_later: bool,
    /// DISCARD_WAITING_MOST (smaller in a test).
    discard_most: usize,
    /// The quotas (version 18, J117) as the tree read as has them: each
    /// owner's limits and use. None: the volume keeps none.
    quotas: Option<BTreeMap<u32, Quota>>,
    /// Whether the volume may hold compressed clusters (version 18, J117).
    compression: bool,
    /// Whether small files are kept in their inodes (version 19).
    inline: bool,
    /// The key a file's inode made new takes (K184, `write_file_inode`):
    /// set only around that write.
    new_file_key: u16,
    /// Whether the first write that would keep a file in its inode may
    /// raise the volume to 19 for it (`set_inline_raise`): the file
    /// service's, not the host's tool's.
    inline_raise: bool,
    /// Whether the first change may raise the volume to 22, so that its
    /// commits carry records (`set_record_raise`, j115-3).
    record_raise: bool,
    /// Where a volume id comes from for a volume that has none, at its
    /// first change (`set_volume_id_source`: the file service's random
    /// source); None, the host's tool's, which writes one only when told.
    id_source: Option<fn() -> [u8; VOLUME_ID_SIZE]>,
    /// While the id is being written: its own commits are no first change.
    giving_id: bool,
    /// While true, changes are counted against the quotas but no limit
    /// refuses them: a roll back.
    over_quota_allowed: bool,
    /// Whether every metadata block of the tree has a copy (version 16,
    /// J116): written with each, read when it is bad, and reached - so
    /// used - with it. Set by the mount, and by `allow_copies` for the
    /// tree it writes before the version is raised.
    copies: bool,
    /// No block at or past it is handed out (J118, shrink-1): while a
    /// shrink moves what is past the new end, below it. u32::MAX else.
    ceiling: u32,
    /// The most data blocks a version-8 inode names itself, and through
    /// one level of index blocks; more take two (`depth8`). The format's
    /// numbers, but tests lower them, to reach two levels without
    /// writing half a gigabyte.
    #[cfg(test)]
    depths: (usize, usize),
    /// Test builds: where allocation looks for a free block first (then
    /// from the start), so a test can put blocks high up.
    #[cfg(test)]
    low_mark: usize,
    /// What a name in a directory chain was found to be (J115): see
    /// `NameCache`.
    names: Lock<NameCache>,
    /// The block the commit under way writes its record to (version 22,
    /// j115-3), while its free map is worked out: marked in that map.
    next_record: Option<u32>,
    /// Why this mount took the older slot (taajfs-fallback-1): the newer
    /// one's root or free map does not read. `check::fallback_words`.
    fallen_back: Option<String>,
    /// Blocks kept out of use (taajfs-fallback-1): a block of a passed
    /// over slot's record that did not read - a bad sector. Marked used
    /// in the map from the mount on, and in the map each commit writes,
    /// so the commit over that slot does not take it again.
    pub(crate) kept_out: BTreeSet<u32>,
    /// The bits of the free map on the disk - read at mount, or written
    /// by the last commit - if there is one (taajfs-fallback-1): where a
    /// map made again from the tree looks for bad sectors it kept out.
    on_disk: Option<Bitmap>,
}

/// The most answers `NameCache` keeps before it starts again: each is
/// its name and 24 bytes (`Found`), about 1.5 MB in all with the map's
/// own nodes - names for a directory of ten thousand files and more.
const NAME_CACHE_MAX: usize = 16384;

/// The longest chain whose every name a miss keeps (`NameCache`).
const BULK_MAX: usize = 1024;

/// An entry as `NameCache` keeps it: everything but its name, which
/// is the key it is kept under.
#[derive(Clone, Copy)]
struct Found {
    inode: u32,
    check: u32,
    size: u64,
    kind: u32,
}

impl Found {
    fn of(entry: &DirEntry) -> Found {
        Found { inode: entry.inode, check: entry.check, size: entry.size, kind: entry.kind }
    }

    /// The entry again, named `name` (at most LONG_NAME_MAX bytes: it was
    /// read from one).
    fn entry(self, name: &[u8]) -> DirEntry {
        let mut bytes = [0u8; LONG_NAME_MAX];
        bytes[..name.len()].copy_from_slice(name);
        DirEntry { name: bytes, inode: self.inode, check: self.check, size: self.size, kind: self.kind }
    }
}

/// What `find_in` found - an entry, or that there is none - for a name
/// in the chain of directory blocks starting at a pointer (J115).
///
/// Why it is never stale: a pointer is a block's number and its CRC32,
/// and the tree is copy-on-write - a directory changed is written to new
/// blocks, so its first block's pointer changes with any change under
/// it (a bucket's chain, its index). An answer is kept under the exact
/// bytes it was read from. The one way a pointer could name other bytes
/// is a block freed and given out again with a colliding check, so an
/// answer is dropped as soon as the block it is kept under is free: at
/// `mark_free`, and each time the free map is replaced (a commit's, a
/// resize's), every answer whose block the new map does not use. The
/// other blocks an answer was read from (a bucket's chain, the index)
/// cannot change without the first one changing, and a first block
/// replaced is freed - so its answers go with it. A rebuild, and a
/// group of held changes lost, forget everything. Pointers without a
/// check (before version 8) are not kept.
///
/// A miss reads and parses a whole chain of directory blocks: once the
/// same version of a directory is read a second time for a name it has,
/// every name in the chain is kept, not only the one asked for
/// (`BULK_MAX` at most, and only if they fit), so a directory's names
/// cost one parse, not one each - and a create's or a removal's look,
/// just before the directory changes, costs no more than before.
#[derive(Default)]
struct NameCache {
    dirs: BTreeMap<Ptr, BTreeMap<Vec<u8>, Option<Found>>>,
    /// What `metadata` read from an inode, or from a directory's first
    /// block, kept under that block's pointer the same way.
    meta: BTreeMap<Ptr, Metadata>,
    count: usize,
    hits: u64,
    misses: u64,
}

impl NameCache {
    fn get(&mut self, first: Ptr, name: &str) -> Option<Option<DirEntry>> {
        let found = self.dirs.get(&first).and_then(|names| names.get(name.as_bytes())).copied();
        match found {
            Some(_) => self.hits += 1,
            None => self.misses += 1,
        }
        found.map(|kept| kept.map(|f| f.entry(name.as_bytes())))
    }

    /// Whether `more` answers fit without starting again.
    fn has_room(&self, more: usize) -> bool {
        self.count + more <= NAME_CACHE_MAX
    }

    fn put(&mut self, first: Ptr, name: &str, found: Option<DirEntry>) {
        self.put_bytes(first, name.as_bytes(), found);
    }

    /// Kept if nothing is kept for that name yet: the first entry of a
    /// name in a chain is the one `find_in` gives.
    fn put_bytes(&mut self, first: Ptr, name: &[u8], found: Option<DirEntry>) {
        if first.1 == 0 || name.len() > LONG_NAME_MAX {
            return;
        }
        let found = found.map(|entry| Found::of(&entry));
        if self.count >= NAME_CACHE_MAX {
            self.forget();
        }
        let names = self.dirs.entry(first).or_default();
        if !names.contains_key(name) {
            names.insert(name.to_vec(), found);
            self.count += 1;
        }
    }

    /// Every answer kept under block `number` dropped: it is free.
    fn forget_block(&mut self, number: u32) {
        let gone: Vec<Ptr> = self.dirs.range((number, 0)..=(number, u32::MAX)).map(|(&first, _)| first).collect();
        for first in gone {
            if let Some(names) = self.dirs.remove(&first) {
                self.count -= names.len();
            }
        }
        let gone: Vec<Ptr> = self.meta.range((number, 0)..=(number, u32::MAX)).map(|(&pointer, _)| pointer).collect();
        for pointer in gone {
            self.meta.remove(&pointer);
            self.count -= 1;
        }
    }

    /// Only the answers kept under a block `used` says is in use.
    fn keep_used(&mut self, used: &Bitmap) {
        let live = |block: u32| used.get(block as usize) == Some(true);
        let mut count = 0;
        self.dirs.retain(|&(block, _), names| {
            let keep = live(block);
            if keep {
                count += names.len();
            }
            keep
        });
        self.meta.retain(|&(block, _), _| live(block));
        self.count = count + self.meta.len();
    }

    fn metadata(&mut self, pointer: Ptr, kind: u32) -> Option<Metadata> {
        let found = self.meta.get(&pointer).copied().filter(|meta| meta.kind == kind);
        match found {
            Some(_) => self.hits += 1,
            None => self.misses += 1,
        }
        found
    }

    fn put_metadata(&mut self, pointer: Ptr, meta: Metadata) {
        if pointer.1 == 0 {
            return;
        }
        if self.count >= NAME_CACHE_MAX {
            self.forget();
        }
        if self.meta.insert(pointer, meta).is_none() {
            self.count += 1;
        }
    }

    fn forget(&mut self) {
        self.dirs.clear();
        self.meta.clear();
        self.count = 0;
    }
}

impl<D: BlockDevice> Volume<D> {
    /// Picks the newest valid superblock and rebuilds the free map.
    ///
    /// Takes the device by value: the volume owns it from now on, so
    /// nothing else can write to the disk behind the volume's back.
    ///
    /// A slot whose root or free map does not read (`mount_slot`: a
    /// checksum, or damage that makes no sense) is passed over for the
    /// other valid slot, if that one reads (taajfs-fallback-1): a disk
    /// whose cache acked flushes it then lost (K214's `lies`) leaves a
    /// newer superblock over a tree that never landed. `fallen_back`
    /// says so. Nothing is written: the next commit goes over the slot
    /// passed over, as every commit goes over the slot not mounted. Not
    /// for a device error (a disk gone for a moment must not roll the
    /// volume back), and both slots failing is the first one's error.
    pub fn mount(device: D) -> Result<Volume<D>> {
        let mut volume = match Self::mount_slot(device, None) {
            Ok(volume) => volume,
            Err((device, error, tried)) => {
                let Some((tried, tried_sb)) = tried.filter(|_| damage(&error)) else {
                    return Err(error);
                };
                // (The other slot not valid: `open` finds no superblock
                // there, and the first error is the answer.)
                let other = if tried == SUPER_A { SUPER_B } else { SUPER_A };
                match Self::mount_slot(device, Some(other)) {
                    Ok(mut volume) => {
                        let letter = |slot| if slot == SUPER_A { 'A' } else { 'B' };
                        let tree = match tried_sb.free_map() {
                            0 => "the tree its free map is made from does not read",
                            _ => "its free map does not read, and the tree to make it again from does not either",
                        };
                        let why = match &error {
                            Error::Checksum(number) if *number == tried_sb.root_dir => format!("its root's first block: block {number} is not what was written (its checksum does not match)"),
                            Error::Checksum(number) => format!("{tree}: block {number} is not what was written (its checksum does not match)"),
                            Error::Corrupt(what) => format!("{tree}: {what}"),
                            Error::Magic => format!("{tree}: a block of it is not what it should be"),
                            other => format!("{tree}: {other}"),
                        };
                        volume.fallen_back = Some(crate::check::fallback_words(letter(other), volume.sb.generation, letter(tried), tried_sb.generation, &why));
                        volume
                    }
                    Err(_) => return Err(error),
                }
            }
        };
        volume.load_quotas()?;
        Ok(volume)
    }

    /// `mount` with no falling back (taajfs-fallback-1): the newest
    /// valid slot, or nothing. For a volume opened with a key kept from
    /// an earlier open (k109key-1, `seal::Sealed::try_open_user_with_key`),
    /// which promises never to open an older state than the newest: a
    /// newest slot that does not mount - or a pick older than the newest
    /// valid superblock - is refused, the device handed back, and only a
    /// password's open (`mount`, which may fall back) decides. Nothing is
    /// written either way.
    pub fn mount_newest(device: D) -> core::result::Result<Volume<D>, (D, Error)> {
        let mut volume = match Self::mount_slot(device, None) {
            Ok(volume) => volume,
            Err((device, error, _)) => return Err((device, error)),
        };
        let other = if volume.slot == SUPER_A { SUPER_B } else { SUPER_A };
        let mut block = empty_block();
        let newer = volume.device.read_block(other, &mut block).is_ok()
            && Superblock::block_is_valid(&block)
            && Superblock::parse(&block).generation > volume.sb.generation;
        if newer {
            return Err((volume.into_device(), Error::Corrupt(String::from("the newest superblock's commit did not land whole: an older state, not taken without a password"))));
        }
        match volume.load_quotas() {
            Ok(()) => Ok(volume),
            Err(error) => Err((volume.into_device(), error)),
        }
    }

    /// Why this mount took the older slot (taajfs-fallback-1), in
    /// words for a console: the slot taken, the one passed over and
    /// what of it does not read. None: the slot a mount takes first.
    pub fn fallen_back(&self) -> Option<&str> {
        self.fallen_back.as_deref()
    }

    /// `mount`'s steps on one slot (`slot`, or `open`'s pick): the
    /// superblock, its root's first block through its check, and the
    /// free map - the one on the disk if it reads as a sound one, else
    /// (or below version 7) the walk of the whole tree. What
    /// `check::mount_needs` checks, on the volume's own reads. Err: the
    /// device back, why, and the slot tried (None: no valid one).
    #[allow(clippy::type_complexity)]
    fn mount_slot(device: D, slot: Option<u32>) -> core::result::Result<Volume<D>, (D, Error, Option<(u32, Superblock)>)> {
        let mut volume = Self::open(device, slot).map_err(|(device, error)| (device, error, None))?;
        let tried = Some((volume.slot, volume.sb));
        match volume.mount_map() {
            Ok(()) => Ok(volume),
            Err(error) => Err((volume.into_device(), error, tried)),
        }
    }

    /// The root's first block read through its check, then the free map
    /// (`mount_slot`).
    fn mount_map(&mut self) -> Result<()> {
        // One block: a mount whose map reads never read the root before,
        // and a superblock over a root that never landed was taken
        // (taajfs-fallback-1).
        self.read_checked((self.sb.root_dir, self.sb.root_check))?;
        // Version 7: the map on the disk, if it reads as a sound one;
        // else - or below version 7 - the walk of the whole tree.
        if self.sb.free_map() == 0 || self.read_free_map().is_err() {
            self.map = None;
            self.stale_map = self.named_by_map();
            self.rebuild_free_map()?;
        }
        self.keep_out();
        #[cfg(test)]
        if self.map.is_some() {
            // The map read is what the walk finds - and the newest time
            // it keeps is at least the newest any inode holds.
            let newest = self.newest;
            let kept = (self.used.clone(), self.used_count, self.fresh.clone());
            self.newest = 0;
            match self.check_against_walk("the free map on the disk is not the tree's") {
                // A tree damaged under a map that reads: a mount never
                // walks it (the test build's walk is no mount's), so it is
                // no reason to fall back, nor something to compare.
                Err(error) if damage(&error) => (self.used, self.used_count, self.fresh) = kept,
                result => {
                    result?;
                    assert!(newest >= self.newest, "the map's newest time is older than an inode's");
                }
            }
            self.newest = newest;
        }
        Ok(())
    }

    /// The volume, its superblocks read but no free map yet: the newest
    /// valid slot's - or, given, the slot `slot` (which must be valid:
    /// `check::repair` takes the older tree when the newer one's root
    /// cannot be read).
    fn open(mut device: D, slot: Option<u32>) -> core::result::Result<Volume<D>, (D, Error)> {
        let mut best: Option<(u32, Superblock)> = None;
        let mut lowest = VERSION_NEWEST;
        let mut block = empty_block();

        let wanted = slot;
        let mut chosen = None;
        let mut slots_read = [None, None];
        let mut unread = None;
        let mut kept_out = BTreeSet::new();
        for slot in [SUPER_A, SUPER_B] {
            // A slot that cannot be read is treated like an invalid one.
            if device.read_block(slot, &mut block).is_err() {
                continue;
            }
            // Version 8's 36 more bytes are checked too.
            if !Superblock::block_is_valid(&block) {
                continue;
            }
            let sb = Superblock::parse(&block);
            slots_read[(slot == SUPER_B) as usize] = Some(sb);
            lowest = lowest.min(sb.version);
            // Strictly greater: on a tie, slot A wins, as in C.
            let newer = match best {
                None => true,
                Some((_, current)) => sb.generation > current.generation,
            };
            if newer {
                best = Some((slot, sb));
            }
            if wanted == Some(slot) {
                chosen = Some((slot, sb));
            }
        }
        // Version 22: the newest slot only if its commit landed whole -
        // else the one before it, which nothing since has written over.
        if wanted.is_none() {
            if let [Some(a), Some(b)] = slots_read {
                // Passed over for a block of its record the device does
                // not give (a medium error that stays, `RECORD_TRIES`
                // reads): the slot before, as for wrong bytes there - and
                // said as loudly as a fallback (taajfs-fallback-1).
                let (live, why) = crate::check::live_slot(&mut device, &a, &b);
                kept_out.extend(why.as_ref().map(|(number, _)| *number));
                unread = why.map(|(_, why)| {
                    let (taken, passed) = if live == 0 { (a, b) } else { (b, a) };
                    let letter = |n: usize| if n == 0 { 'A' } else { 'B' };
                    crate::check::fallback_words(letter(live), taken.generation, letter(1 - live), passed.generation, &why)
                });
                best = Some(if live == 0 { (SUPER_A, a) } else { (SUPER_B, b) });
            }
        }
        let picked = if wanted.is_some() { chosen } else { best };
        let Some((slot, sb)) = picked else {
            return Err((device, Error::NoSuper));
        };
        let mut volume = Volume {
            device: DevCell::new(device),
            sb,
            slot,
            lowest,
            used: Bitmap::new(0),
            mended: core::sync::atomic::AtomicU64::new(0),
            mending: true,
            used_count: 0,
            fresh: Vec::new(),
            holding: false,
            spending: Spending::Change,
            data_run: None,
            meta_runs: false,
            meta_run: None,
            pending: None,
            lost: None,
            map: None,
            stale_map: Vec::new(),
            clock: None,
            newest: 0,
            written: BTreeMap::new(),
            access_times: false,
            repairing: false,
            own_indexes: None,
            pinned: None,
            holds: Vec::new(),
            next_hold: 1,
            retained: BTreeSet::new(),
            clone: None,
            scrub_log: None,
            scrub_pending: None,
            discarding: false,
            freed: Vec::new(),
            waiting: BTreeSet::new(),
            discard_batch: DISCARD_BATCH,
            discard_later: false,
            discard_most: DISCARD_WAITING_MOST,
            quotas: None,
            over_quota_allowed: false,
            compression: false,
            inline: false,
            new_file_key: 0,
            inline_raise: false,
            record_raise: false,
            id_source: None,
            giving_id: false,
            copies: false,
            ceiling: u32::MAX,
            names: Lock::default(),
            next_record: None,
            fallen_back: unread,
            kept_out,
            on_disk: None,
            #[cfg(test)]
            depths: (INODE8_POINTERS, INODE8_POINTERS * INDEX8_POINTERS),
            #[cfg(test)]
            low_mark: 0,
        };
        volume.copies = volume.sb.copies();
        volume.compression = volume.sb.features() & FEATURE_COMPRESSION != 0;
        volume.inline = volume.sb.features() & FEATURE_INLINE != 0;
        Ok(volume)
    }

    pub fn superblock(&self) -> &Superblock {
        &self.sb
    }

    pub fn free_blocks(&self) -> u32 {
        self.sb.total_blocks - self.used_count
    }

    /// Unmounts and hands the device back.
    pub fn into_device(self) -> D {
        self.device.into_inner()
    }

    /// The device, to look at (its cache's counts, say).
    pub fn device(&self) -> &D {
        &self.device
    }

    /// The device, to change what it keeps of its own (K184: an
    /// encrypted volume's key slots, `seal::Sealed::add_key`), which the
    /// next commit writes (`commit_superblock`). Not its blocks: the
    /// volume's own reads and writes are the only ones it expects.
    pub fn device_mut(&mut self) -> &mut D {
        &mut self.device
    }

    /// A commit of nothing but the superblock (K184: key slots changed
    /// on the device): the next generation, written to the other slot,
    /// over the tree as it is.
    pub fn commit_superblock(&mut self) -> Result<()> {
        self.commit_held_first()?;
        self.commit_as(self.committed_root(), self.sb.version)
    }

    /// The device's user slot block written again at both its places
    /// (K109: `tfstool fsck --repair`), by commits of nothing but the
    /// superblock - two at most (`seal::Sealed::rewrite_user_slots`).
    /// False, and nothing written, on a device that keeps none. A cut
    /// between the commits leaves what the slot change rule leaves: the
    /// older state or the newer, each opened by the same passwords.
    pub fn rewrite_user_slots(&mut self) -> Result<bool> {
        if !self.device.rewrite_own_slots() {
            return Ok(false);
        }
        for _ in 0..2 {
            self.commit_superblock()?;
            if !self.device.own_slots_pending() {
                return Ok(true);
            }
        }
        Err(Error::Corrupt(String::from("the user slot block is still not written after two commits")))
    }

    // ---- block helpers ----------------------------------------------

    fn read(&self, number: u32) -> Result<Block> {
        let mut block = empty_block();
        self.device.read_block(number, &mut block).map_err(|e| sealed_error(number, e))?;
        Ok(block)
    }

    /// Whether the volume is encrypted (version 21, K184): its device
    /// seals every block (`seal::Sealed`).
    pub fn encrypted(&self) -> bool {
        self.sb.features() & FEATURE_ENCRYPTED != 0
    }

    /// Whether this volume has per-user keys (K184, FEATURE_USER_KEYS).
    pub fn has_user_keys(&self) -> bool {
        self.sb.features() & FEATURE_USER_KEYS != 0
    }

    /// The key a file's data is written with (K184): `inode`'s, or for a
    /// file made new `parent`'s - 0 on a volume without per-user keys.
    /// Locked if it is a user's whose key is not loaded: nothing of theirs
    /// is written sealed with the volume's key instead.
    fn file_key(&self, inode: Option<&Inode>, parent: u16) -> Result<u16> {
        if !self.has_user_keys() {
            return Ok(0);
        }
        let key = match inode {
            Some(inode) if inode.is_v8() => inode.meta.key,
            Some(_) => 0,
            None => parent,
        };
        if key != 0 && self.device.user_key(key) != Some(true) {
            return Err(Error::Locked);
        }
        Ok(key)
    }

    /// The key of the directory `dirs` names (K184): what is made in it
    /// takes. 0 on a volume without per-user keys.
    fn dir_key(&mut self, dirs: &[&str]) -> Result<u16> {
        if !self.has_user_keys() {
            return Ok(0);
        }
        Ok(self.metadata(&dirs.join("/"))?.key)
    }

    /// A file's inode, written (`write_inode`): one made new (`old` None)
    /// takes `key` (K184).
    fn write_file_inode(&mut self, size: u64, blocks: Vec<Ptr>, old: Option<&Inode>, key: u16) -> Result<Ptr> {
        self.new_file_key = key;
        let written = self.write_inode(size, TYPE_FILE, blocks, old);
        self.new_file_key = 0;
        written
    }

    /// Gives the empty directory `path` `user`'s key (K184): every file
    /// and directory made in it from now on takes it, and their data is
    /// sealed with it - readable only while the user's key is loaded. 0
    /// takes the key away. Only on a volume with per-user keys, and only
    /// while the directory is empty: what is in it already would keep the
    /// key it has.
    pub fn set_key(&mut self, path: &str, user: u16) -> Result<()> {
        if !self.has_user_keys() {
            return Err(Error::Corrupt(String::from("this volume has no per-user keys (made without them)")));
        }
        if self.metadata(path)?.kind != TYPE_DIR {
            return Err(Error::NotDirectory);
        }
        if !self.list_in(path)?.is_empty() {
            return Err(Error::NotEmpty);
        }
        self.set_meta(path, true, |meta, _, _| meta.key = user)
    }

    /// The directory `path` and what is under it sealed with `user`'s key
    /// (K184, k184-wipe-1): a home made before per-user keys reached it
    /// (k184-2 for users, k184-rest-3 for administrators), which `set_key`
    /// does not take - it is not empty. The directory takes the key at
    /// once, so what is made in it from now on is sealed with it; what is
    /// already there is written again a file a step (`reseal_step`), its
    /// key and its new data in one commit, so a crash leaves each file
    /// either as it was or sealed whole.
    ///
    /// Crash-safe by a record (`RESEAL_OWED_FILE`), written in the same
    /// commit as the directory's key and taken out when the walk ends: a
    /// directory whose key is `user`'s and which the record does not name
    /// is done (None, nothing written). One the record names is walked
    /// again from its top; files already sealed with the key are passed
    /// over. A directory or file under it sealed with another user's key
    /// is left as it is (`Reseal::others`).
    ///
    /// Needs `user`'s key loaded (Locked if not). Refused for the root,
    /// for a directory with another user's key (Exists), in a clone, and
    /// on a volume made without per-user keys. A caller holding changes
    /// (J71) has those committed first, and still holds after.
    pub fn reseal_begin(&mut self, path: &str, user: u16) -> Result<Option<Reseal>> {
        if !self.has_user_keys() {
            return Err(Error::Corrupt(String::from("this volume has no per-user keys (made without them)")));
        }
        self.not_in_clone()?;
        let home = components(path)?.join("/");
        if user == 0 || home.is_empty() {
            return Err(Error::BadSize);
        }
        let meta = self.metadata(&home)?;
        if meta.kind != TYPE_DIR {
            return Err(Error::NotDirectory);
        }
        if meta.key != 0 && meta.key != user {
            return Err(Error::Exists);
        }
        if self.device.user_key(user) != Some(true) {
            return Err(Error::Locked);
        }
        let mut owed = self.reseals_owed()?;
        let listed = owed.iter().any(|(u, p)| *u == user && *p == home);
        if meta.key == user && !listed {
            return Ok(None);
        }
        if !listed {
            owed.push((user, home.clone()));
        }
        self.held_alone(|v| {
            if meta.key != user {
                v.set_meta(&home, false, |meta, _, _| meta.key = user)?;
            }
            if !listed {
                v.change(|v| v.write_reseal_record(&owed))?;
            }
            Ok(())
        })?;
        Ok(Some(Reseal { user, home: home.clone(), pending: alloc::vec![home], files: 0, others: 0 }))
    }

    /// The re-seal's next file or directory: whether it is done. A
    /// directory takes the key (if it has none) and its entries are
    /// looked at next; a file with none is written again sealed with it.
    /// Once nothing is left, the directory goes out of the record. Locked
    /// if the user's key was let go meanwhile (their last session ended):
    /// the record keeps it for their next log-in.
    pub fn reseal_step(&mut self, reseal: &mut Reseal) -> Result<bool> {
        if self.device.user_key(reseal.user) != Some(true) {
            return Err(Error::Locked);
        }
        let Some(path) = reseal.pending.pop() else {
            let mut owed = self.reseals_owed()?;
            let before = owed.len();
            owed.retain(|(user, path)| !(*user == reseal.user && *path == reseal.home));
            if owed.len() != before {
                self.held_alone(|v| v.change(|v| v.write_reseal_record(&owed)))?;
            }
            return Ok(true);
        };
        let meta = match self.metadata(&path) {
            Ok(meta) => meta,
            // Removed since it was listed.
            Err(Error::NotFound) => return Ok(false),
            Err(error) => return Err(error),
        };
        match meta.kind {
            TYPE_DIR => {
                if meta.key != reseal.user {
                    if meta.key != 0 {
                        reseal.others += 1;
                        return Ok(false);
                    }
                    self.held_alone(|v| v.set_meta(&path, false, |meta, _, _| meta.key = reseal.user))?;
                }
                for entry in self.list_in(&path)? {
                    reseal.pending.push(entry.path);
                }
            }
            TYPE_FILE if meta.key == reseal.user => {}
            TYPE_FILE if meta.key != 0 => reseal.others += 1,
            TYPE_FILE => {
                let user = reseal.user;
                self.held_alone(|v| v.reseal_file(&path, user, &meta))?;
                reseal.files += 1;
            }
            // A symbolic link: its target is in its inode, under the
            // volume's key as every name is.
            _ => {}
        }
        Ok(false)
    }

    /// The file at `path`, its key made `user`'s and its data written
    /// again a chunk at a time - sealed with that key, as `write_at`
    /// seals a file's blocks with its key - its modified time kept.
    fn reseal_file(&mut self, path: &str, user: u16, meta: &Metadata) -> Result<()> {
        self.set_meta(path, false, |meta, _, _| meta.key = user)?;
        if meta.size == 0 {
            return Ok(());
        }
        let file = self.lookup(path)?;
        let mut buffer = vec![0u8; RESEAL_CHUNK.min(usize::try_from(meta.size).unwrap_or(RESEAL_CHUNK))];
        let mut offset = 0u64;
        while offset < meta.size {
            let got = self.read_file(&file, offset, &mut buffer)?;
            if got == 0 {
                break;
            }
            self.write_at(path, offset, &buffer[..got])?;
            offset += got as u64;
        }
        self.set_times(path, None, Some(meta.modified))
    }

    /// `work`'s changes committed together, apart from any the caller
    /// holds (J71: those are committed first, and holding goes on after),
    /// or none of them: a failure drops what it held.
    fn held_alone(&mut self, work: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        self.commit_held_first()?;
        let was_holding = core::mem::replace(&mut self.holding, false);
        self.hold();
        let result = match work(self) {
            Ok(()) => self.commit_held(),
            Err(error) => {
                if self.pending.is_some() && self.lost.is_none() {
                    self.lost = Some(Error::Corrupt("a re-seal's change that failed".into()));
                }
                let _ = self.commit_held();
                Err(error)
            }
        };
        self.holding = was_holding;
        result
    }

    /// The homes whose re-seal is owed (`RESEAL_OWED_FILE`): user and
    /// path, as begun. An entry that does not read ends the list.
    fn reseals_owed(&mut self) -> Result<Vec<(u16, String)>> {
        let Some(entry) = self.find_in(self.whole_root(), RESEAL_OWED_FILE)? else {
            return Ok(Vec::new());
        };
        let bytes = self.read_whole(&entry)?;
        let mut owed = Vec::new();
        let mut at = 0;
        while let Some(head) = bytes.get(at..at + 4) {
            let user = u16::from_le_bytes([head[0], head[1]]);
            let length = usize::from(u16::from_le_bytes([head[2], head[3]]));
            let Some(Ok(path)) = bytes.get(at + 4..at + 4 + length).map(core::str::from_utf8) else { break };
            owed.push((user, String::from(path)));
            at += 4 + length;
        }
        Ok(owed)
    }

    /// The record of re-seals owed made `owed`, in the tree being
    /// changed: removed when it is empty.
    fn write_reseal_record(&mut self, owed: &[(u16, String)]) -> Result<()> {
        let root = if owed.is_empty() {
            if self.find_in(self.root(), RESEAL_OWED_FILE)?.is_none() {
                return Ok(());
            }
            self.rewrite_path_from(self.root(), &[], RESEAL_OWED_FILE, None)?
        } else {
            let mut bytes = Vec::new();
            for (user, path) in owed {
                let length = u16::try_from(path.len()).map_err(|_| Error::Name)?;
                bytes.extend_from_slice(&user.to_le_bytes());
                bytes.extend_from_slice(&length.to_le_bytes());
                bytes.extend_from_slice(path.as_bytes());
            }
            let entry = self.write_whole(RESEAL_OWED_FILE, &bytes)?;
            self.rewrite_path_from(self.root(), &[], RESEAL_OWED_FILE, Some(entry))?
        };
        self.commit(root)
    }

    /// A block read through a pointer: checked against the CRC32 the
    /// pointer carries, if it carries one (J74).
    ///
    /// On a volume of version 16 a block that cannot be read, or is not
    /// what was written, is read from its copy (`copy_of`) - which is
    /// believed only if it is what the pointer's check says. (A data
    /// block has no copy: the block there is another, and its check is
    /// not this one's.)
    ///
    /// Before the copy, a block whose check failed is read once more
    /// from the medium itself (read-retry-1): the cache keeps a block
    /// that failed, so without this every later read would fail from
    /// memory, and a read the device got wrong once (a cable, a bus) is
    /// not a bad block. `read_medium` forgets the cached bytes first.
    fn read_checked(&self, pointer: Ptr) -> Result<Block> {
        let mut block = empty_block();
        self.read_checked_into(pointer, &mut block)?;
        Ok(block)
    }

    /// `read_checked`, into `block`: what a directory's or an inode's
    /// read parses at once (j115-8: a block returned through the checks
    /// below was moved, 4 KiB at a time, three times more). What `block`
    /// holds after an error is no block to use.
    fn read_checked_into(&self, (number, check): Ptr, block: &mut Block) -> Result<()> {
        let primary = if check == 0 {
            self.device.read_block(number, block).map_err(|e| sealed_error(number, e))
        } else {
            // The device sums it, or knows it summed these bytes before
            // (the cache: J115).
            match self.device.read_checked_block(number, block, check) {
                Ok(true) => Ok(()),
                Ok(false) => Err(Error::Checksum(number)),
                Err(error) => Err(sealed_error(number, error)),
            }
        };
        let primary = match primary {
            Err(Error::Checksum(_)) if check != 0 => match self.device.read_medium(number, block) {
                Ok(()) if block_check(block) == check => Ok(()),
                Ok(()) => Err(Error::Checksum(number)),
                // The medium not read again: the device's error, not a
                // checksum - a mount passes a slot over for damage only
                // (taajfs-fallback-1).
                Err(error) => Err(sealed_error(number, error)),
            },
            result => result,
        };
        match primary {
            Err(error) if self.sb.copies() && check != 0 && number < self.sb.total_blocks => {
                let copy = copy_of(self.sb.total_blocks, number);
                match self.read(copy) {
                    Ok(other) if block_check(&other) == check => {
                        self.mend(number, copy, &other);
                        *block = other;
                        Ok(())
                    }
                    _ => Err(error),
                }
            }
            result => result,
        }
    }

    /// Metadata block `number`, found bad and read whole from its copy
    /// at `copy`, written again from it (j116-mend-1, J116: "a bad block
    /// read from the other and written again"): mended when it is read,
    /// not left bad until a scrub. The bytes are the ones the committed
    /// tree's pointer says, so the write changes no tree, and a crash in
    /// it leaves the block bad or mended - read from its copy either way.
    ///
    /// Only a block the committed tree uses, whose copy's place it uses
    /// too, and that nothing since the last commit was handed or written:
    /// a pointer from before a commit could name a block since given to a
    /// file's data, whose copy's place still holds the old metadata - and
    /// that must not be written over it. A device that will not write (a
    /// read-only one) is left as it is: the next read finds the copy again.
    fn mend(&self, number: u32, copy: u32, block: &Block) {
        let ours = |n: u32| self.used.get(n as usize) == Some(true);
        if !self.mending || !ours(number) || !ours(copy) || self.written.contains_key(&number) || self.fresh.contains(&number) {
            return;
        }
        // Metadata is sealed with the volume's key, at its own place (a
        // read with `&self` only: held in the cache as any write, J78).
        if self.device.mend(number, block).is_ok() {
            self.mended.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        }
    }

    /// How many metadata blocks were found bad when read and written
    /// again from their copies since the volume was mounted (J116).
    pub fn mended_on_reads(&self) -> u64 {
        self.mended.load(core::sync::atomic::Ordering::Relaxed)
    }

    /// Blocks of metadata read through `pointers`, in order, as
    /// `read_checked` reads each - but those that lie one after another
    /// on the disk in one request, up to READ_RUN_MAX at a time. One that is
    /// not what its pointer says is read again by itself, and from its
    /// copy. The runs are read once (`read_blocks_once`, fs-cache-2): the
    /// one caller is the free map's read at mount, whose chunks the
    /// volume keeps itself (`Bitmap`), so a cache under it keeps none.
    fn read_all_checked(&self, pointers: &[Ptr]) -> Result<Vec<Block>> {
        let mut blocks = Vec::with_capacity(pointers.len());
        let mut buffer = Vec::new();
        while let Some(&(first, _)) = pointers.get(blocks.len()) {
            let rest = &pointers[blocks.len()..];
            let run = rest.iter().take(READ_RUN_MAX).zip(first..).take_while(|(pointer, number)| pointer.0 == *number).count();
            buffer.resize(run * BLOCK_SIZE, 0);
            let read = self.device.read_blocks_once(first, &mut buffer).is_ok();
            for (&(number, check), bytes) in rest[..run].iter().zip(buffer.chunks_exact(BLOCK_SIZE)) {
                let block: Block = bytes.try_into().expect("a block's bytes");
                let good = read && verify(number, check, &block).is_ok();
                blocks.push(if good { block } else { self.read_checked((number, check))? });
            }
        }
        Ok(blocks)
    }

    /// Writes a block. On a volume of version 8 it is summed, for the
    /// parent that will point to it (`written`); returns the sum, or 0
    /// below version 8, where no parent carries one.
    fn write(&mut self, number: u32, block: &Block) -> Result<u32> {
        self.write_keyed(number, block, 0)
    }

    /// `write`, the block sealed with `key`'s user key (K184; 0: the
    /// volume's). Every write says its key, so that a block number used
    /// for a keyed file's data and then for anything else is never sealed
    /// with a user's key by a hint left from before.
    fn write_keyed(&mut self, number: u32, block: &Block, key: u16) -> Result<u32> {
        self.device.key_block(number, key);
        if self.sb.version < VERSION_CHECKSUMS {
            self.device.write_block(number, block)?;
            return Ok(0);
        }
        // Summed before it is written, so that the cache keeps the check
        // with the block and a read of it sums nothing (J115).
        let check = block_check(block);
        self.device.write_checked_block(number, block, check)?;
        self.written.insert(number, check);
        Ok(check)
    }

    /// A new block holding `block`: its number and its check.
    fn write_new(&mut self, block: &Block) -> Result<Ptr> {
        let number = self.allocate()?;
        let check = self.write(number, block)?;
        Ok((number, check))
    }

    /// A new block of a file's data, sealed with `key`'s user key (K184; 0:
    /// the volume's): its number and its check.
    fn write_data(&mut self, block: &Block, key: u16) -> Result<Ptr> {
        let number = self.allocate_data()?;
        let check = self.write_keyed(number, block, key)?;
        Ok((number, check))
    }

    /// The same for a block of metadata (`copies`): with its copy.
    fn write_meta(&mut self, block: &Block) -> Result<Ptr> {
        if !self.copies {
            return self.write_new(block);
        }
        let number = self.allocate_meta()?;
        self.write_meta_at(number, block)
    }

    /// Writes metadata block `number` (allocated by `allocate_meta`),
    /// and its copy if it has one.
    fn write_meta_at(&mut self, number: u32, block: &Block) -> Result<Ptr> {
        let check = self.write(number, block)?;
        if self.copies {
            let copy = copy_of(self.sb.total_blocks, number);
            self.device.key_block(copy, 0);
            self.device.write_block(copy, block)?;
        }
        Ok((number, check))
    }

    /// The CRC32 of block `number`, for a pointer to it written now:
    /// from `written` if it was written since the last commit, else the
    /// check its parent carried (`known`) - which for a block of an older
    /// layout, under a parent with no checks, is 0: not known, and the
    /// new pointer leaves it unchecked too, until the block itself is
    /// written again.
    ///
    /// Such a block is deliberately not read to be summed. It was, at
    /// first: and the first change at version 8 to a file of an older
    /// layout then read every one of its data blocks - 77,000 of them,
    /// one request each, for 18 bytes written into a 300 MiB file - which
    /// on TheTaaJ took longer than init waits for the file service to
    /// answer, so it was stopped and the write failed (times.c, J74). A
    /// change must cost what it changes, not what the file holds.
    fn check_of(&self, number: u32, known: u32) -> u32 {
        self.written.get(&number).copied().unwrap_or(known)
    }

    /// Whether what is written now is written in version 8's layouts:
    /// no slot says less (see `raise_version`).
    fn checksumming(&self) -> bool {
        self.lowest >= VERSION_CHECKSUMS
    }

    /// The check of `block`, just written by `write` (or `write_meta_at`),
    /// which gave `summed`: that, where `write` sums what it writes (the
    /// volume keeps checks), else summed here - a commit's first at
    /// version 8 may write before the superblock says 8 (J115: the free
    /// map's blocks were summed twice in every commit).
    fn written_check(&self, summed: u32, block: &Block) -> u32 {
        if self.sb.version >= VERSION_CHECKSUMS {
            summed
        } else {
            block_check(block)
        }
    }

    /// The committed tree's root, with the check the superblock carries.
    fn committed_root(&self) -> Ptr {
        (self.sb.root_dir, self.sb.root_check)
    }

    /// What the device holds written goes to the medium: a cache's
    /// held blocks, then the device's own flush (the block protocol's
    /// FLUSH). A commit does this already, before and after its
    /// superblock; public for a service that must be sure before the
    /// machine sleeps (fs-suspend-1).
    pub fn flush(&mut self) -> Result<()> {
        Ok(self.device.flush()?)
    }

    fn read_dir_block(&self, pointer: Ptr) -> Result<DirBlock> {
        let mut block = empty_block();
        self.read_checked_into(pointer, &mut block)?;
        let dir = DirBlock::parse(&block);
        // Version 8's directory blocks only on a volume that may hold
        // them.
        if dir.magic != MAGIC && !(dir.magic == MAGIC_DIR8 && self.sb.version >= VERSION_CHECKSUMS) {
            return Err(Error::Magic);
        }
        Ok(dir)
    }

    fn read_inode(&self, pointer: Ptr) -> Result<Inode> {
        let mut block = empty_block();
        self.read_checked_into(pointer, &mut block)?;
        let inode = Inode::parse(&block);
        if !inode.is_valid() || (inode.is_v8() && self.sb.version < VERSION_CHECKSUMS) {
            return Err(Error::Magic);
        }
        Ok(inode)
    }

    /// Every block of the directory that starts at block `first`, in
    /// chain order.
    ///
    /// C guards against a looping chain with a counter. A set of the
    /// blocks already visited catches a loop on its first repeat, and
    /// says exactly where.
    fn directory_chain(&self, first: Ptr) -> Result<Vec<(u32, DirBlock)>> {
        let mut chain = Vec::new();
        let mut seen = BTreeSet::new();
        // A hashed directory (version 7): its index - a block with no
        // entries, as far as the callers go, but with the directory's
        // metadata and attribute block (`chain_attributes`) - then each
        // bucket's chain.
        let block = self.first_block(first)?;
        if let Some(buckets) = self.index_of(first.0, &block)? {
            seen.insert(first.0);
            chain.push((first.0, DirBlock { magic: HASH_MAGIC, count: 0, next: 0, next_check: 0, meta: dir_meta(&block), entries: Vec::new() }));
            for bucket in buckets.into_iter().filter(|b| b.0 != 0) {
                self.follow_chain(bucket, &mut seen, &mut chain)?;
            }
            return Ok(chain);
        }
        self.follow_chain(first, &mut seen, &mut chain)?;
        Ok(chain)
    }

    /// The blocks of an attribute list whose first block is `pointer`
    /// (a file's, J111; a directory's, version 23): none for (0, 0); the
    /// first and those it names, for a big list (version 24). Every walk
    /// that marks, frees, moves, copies or charges blocks asks this, so
    /// the attributes of files and of directories are reached alike.
    ///
    /// Before version 24 a list is one block, and nothing is read. From
    /// 24 on the first is read, to see whether it names more: one that
    /// is damaged, or whose header is wrong, is the first alone - its
    /// blocks after it passed over (`lost_blocks`), as a damaged inode's
    /// are - so a walk, a repair's among them, never stops at it.
    fn attribute_blocks(&mut self, pointer: Ptr) -> Result<Vec<u32>> {
        if pointer.0 == 0 {
            return Ok(Vec::new());
        }
        if self.sb.version < VERSION_BIG_ATTRIBUTES {
            return Ok(vec![pointer.0]);
        }
        let first = match self.read_checked(pointer) {
            Err(error) if damage(&error) => {
                self.lost_blocks();
                return Ok(vec![pointer.0]);
            }
            first => first?,
        };
        let mut blocks = vec![pointer.0];
        match big_attributes_more(&first) {
            None => {}
            Some(Ok(more)) => blocks.extend(more.iter().map(|p| p.0)),
            Some(Err(_)) => self.lost_blocks(),
        }
        Ok(blocks)
    }

    /// Writes `list` (not empty) as metadata - with copies, where blocks
    /// have them: one JAA8 block when it fits one, as before version 24;
    /// else its blocks after the first, then the first naming them, so
    /// each pointer is written with its block's check. Its first block.
    fn write_attribute_list(&mut self, list: &[Attribute]) -> Result<Ptr> {
        if let Some(block) = attributes_block(list) {
            return self.write_meta(&block);
        }
        let (mut first, more) = big_attributes_blocks(list).ok_or(Error::TooBig)?;
        let mut pointers = Vec::with_capacity(more.len());
        for block in &more {
            pointers.push(self.write_meta(block)?);
        }
        put_big_attributes_more(&mut first, &pointers);
        self.write_meta(&first)
    }

    /// Whether `list` can be kept, and whether it needs version 24's
    /// big list: TooBig if not even that holds it.
    fn attributes_need(list: &[Attribute]) -> Result<bool> {
        if attributes_block(list).is_some() {
            return Ok(false);
        }
        if !attributes_fit(list) {
            return Err(Error::TooBig);
        }
        Ok(true)
    }

    /// The directory blocks of the chain that starts at `next`, onto
    /// `chain`; `seen` holds those already visited. Each block is read
    /// through the pointer before it: the version-8 block before names
    /// its next with its check.
    fn follow_chain(&self, mut next: Ptr, seen: &mut BTreeSet<u32>, chain: &mut Vec<(u32, DirBlock)>) -> Result<()> {
        while next.0 != 0 {
            let number = next.0;
            if number >= self.sb.total_blocks {
                return Err(Error::Corrupt(format!(
                    "directory block {number} is outside the volume"
                )));
            }
            // `insert` returns false if the value was already there.
            if !seen.insert(number) {
                return Err(Error::Corrupt(format!(
                    "directory chain loops at block {number}"
                )));
            }
            let dir = self.read_dir_block(next)?;
            let following = (dir.next, dir.next_check);
            chain.push((number, dir));
            next = following;
        }
        Ok(())
    }

    /// The first block of the directory `first` points to: checked to be
    /// inside the volume, and against its check.
    fn first_block(&self, first: Ptr) -> Result<Block> {
        if first.0 >= self.sb.total_blocks {
            return Err(Error::Corrupt(format!("directory block {} is outside the volume", first.0)));
        }
        self.read_checked(first)
    }

    /// If the directory that starts at `first` is hashed (version 7), the
    /// first block of each of its buckets (0 for an empty one).
    fn hashed_index(&self, first: Ptr) -> Result<Option<Vec<Ptr>>> {
        let block = self.first_block(first)?;
        self.index_of(first.0, &block)
    }

    /// The same, of a directory's first block already read: the bucket
    /// pointers of a hashed index - version 7's numbers alone, version
    /// 8's with their checks - or None for a plain directory block.
    fn index_of(&self, first: u32, block: &Block) -> Result<Option<Vec<Ptr>>> {
        let magic = get_u32(block, 0);
        let buckets = get_u32(block, 4) as usize;
        let refuse = || Err(Error::Corrupt(format!("block {first} is a hashed directory this volume cannot hold")));
        match magic {
            HASH_MAGIC => {
                if self.sb.version < VERSION_FREE_MAP || !valid_buckets(buckets) {
                    return refuse();
                }
                Ok(Some((0..buckets).map(|b| (get_u32(block, HASH_HEADER + 4 * b), 0)).collect()))
            }
            HASH_MAGIC8 => {
                if self.sb.version < VERSION_CHECKSUMS || !valid_buckets(buckets) || buckets > HASH8_BUCKETS_MAX {
                    return refuse();
                }
                // A pointer past what a volume reaches is outside it:
                // following it says so.
                let at = |b: usize| get_pointer(block, HASH8_HEADER + POINTER * b).unwrap_or((u32::MAX, 0));
                Ok(Some((0..buckets).map(at).collect()))
            }
            _ => Ok(None),
        }
    }

    /// The entry called `name` in the directory that starts at `first`,
    /// if there is one: in a hashed directory, from its one bucket.
    fn find_in(&self, first: Ptr, name: &str) -> Result<Option<DirEntry>> {
        if let Some(found) = self.names.lock().get(first, name) {
            return Ok(found);
        }
        let (found, chain) = self.find_in_chain(first, name)?;
        // Every name the chain read has, kept: one parse for them all -
        // once this version of the directory is read a second time (a
        // create's or a removal's one look, before it changes the
        // directory, would drop them all at once), for a name it has,
        // and if they fit, so a big directory never pushes out the rest.
        // Names kept answer only names that are there, and a miss is
        // most often a create's look - the second of its version when
        // nothing changed the directory since the last file was opened
        // (a 0 B file's open(O_CREAT) paid this parse each time: j115-6).
        // (The directory was read with the cache let go: `NameCache` is a
        // leaf lock, J78.)
        let mut names = self.names.lock();
        let again = names.dirs.contains_key(&first);
        if again && found.is_some() && chain.len() <= BULK_MAX && names.has_room(chain.len() + 1) {
            for entry in &chain {
                names.put_bytes(first, entry.name_bytes(), Some(*entry));
            }
        }
        names.put(first, name, found);
        Ok(found)
    }

    /// The entry called `name`, and every live entry of the chain read
    /// to find it (none when its bucket is empty).
    fn find_in_chain(&self, first: Ptr, name: &str) -> Result<(Option<DirEntry>, Vec<DirEntry>)> {
        let entries = match self.hashed_index(first)? {
            Some(buckets) => match buckets[bucket_of(name.as_bytes(), buckets.len())] {
                (0, _) => return Ok((None, Vec::new())),
                bucket => self.chain_entries(bucket)?,
            },
            None => self.chain_entries(first)?,
        };
        let found = entries.iter().find(|e| e.is_named(name)).copied();
        Ok((found, entries))
    }

    /// How often `find_in` was answered from what it kept, and how often
    /// it read the directory (J115).
    pub fn name_cache_counts(&self) -> (u64, u64) {
        let names = self.names.lock();
        (names.hits, names.misses)
    }

    /// Every live entry of the one chain of directory blocks that starts
    /// at `first` (a plain directory, or one bucket of a hashed one).
    fn chain_entries(&self, first: Ptr) -> Result<Vec<DirEntry>> {
        let mut chain = Vec::new();
        self.follow_chain(first, &mut BTreeSet::new(), &mut chain)?;
        let mut entries = Vec::new();
        for (_, dir) in chain {
            gather_live(&mut entries, dir.entries);
        }
        Ok(entries)
    }

    /// Every live entry of the directory that starts at block `first`
    /// (unused slots skipped).
    fn entries(&self, first: Ptr) -> Result<Vec<DirEntry>> {
        let mut entries = Vec::new();
        for (_, dir) in self.directory_chain(first)? {
            gather_live(&mut entries, dir.entries);
        }
        Ok(entries)
    }

    // ---- the free map -----------------------------------------------

    fn mark_used(&mut self, number: u32) -> Result<()> {
        // `get` returns None for a block past the end, instead of
        // writing past the array as an unchecked C index would.
        match self.used.get(number as usize) {
            Some(_) => {
                if self.used.set(number as usize, true) {
                    self.used_count += 1;
                }
                Ok(())
            }
            None => Err(Error::Corrupt(format!(
                "block {number} is outside the volume"
            ))),
        }
    }

    /// The blocks kept out of use (`kept_out`) marked used: nothing
    /// reaches them, so the test build is told the map marks more than
    /// the tree (`lost_blocks`).
    fn keep_out(&mut self) {
        if self.kept_out.is_empty() {
            return;
        }
        for number in self.kept_out.clone() {
            if number < self.sb.total_blocks && self.used.set(number as usize, true) {
                self.used_count += 1;
            }
        }
        self.lost_blocks();
    }

    /// Walks the committed tree and marks everything reachable. This is
    /// the whole allocator: whatever the tree does not reach is free.
    ///
    /// While changes are held, the tree they made is walked too: its
    /// blocks are not committed, but a request that failed after them
    /// must not give them out again (J71). And the blocks only it
    /// reaches are fresh again - handed out since the last commit - so
    /// that those a later held change replaces are freed by the commit,
    /// as they would have been without the rebuild.
    fn rebuild_free_map(&mut self) -> Result<()> {
        if let Some(log) = self.scrub_log.as_mut() {
            log.rewalk = true;
        }
        self.names.get_mut().forget(); // the free map replaced: blocks may be free again (`NameCache`)
        self.used = Bitmap::new(self.sb.total_blocks as usize);
        self.used_count = 0;
        self.fresh.clear();
        self.mark_used(SUPER_A)?;
        self.mark_used(SUPER_B)?;
        // The map on the disk is in use too: the committed superblock
        // points to it.
        for number in self.map_blocks() {
            self.mark_used(number)?;
        }
        self.mark_tree(self.committed_root())?;
        if let Some(pending) = self.pending {
            // What only the held tree reaches is what it marks that the
            // committed one did not. (Not `changed_blocks`: a snapshot
            // taken while holding shares committed blocks it would count
            // as new.)
            let before = self.used.clone();
            self.mark_tree(pending)?;
            self.fresh = (0..self.sb.total_blocks).filter(|&n| self.used.get(n as usize) == Some(true) && before.get(n as usize) != Some(true)).collect();
        }
        // Held files' blocks (J29 part 2): used too, and those no tree
        // reached are the ones kept for them alone.
        self.retained.clear();
        let held: Vec<u32> = self.holds.iter().flat_map(|held| held.blocks.iter().copied()).collect();
        self.keep_held(held)?;
        // Bad sectors the map on the disk keeps out of use, which a later
        // mount knows from the map alone (taajfs-fallback-1).
        if let Some(on_disk) = self.on_disk.clone() {
            let now = self.used.clone();
            self.sweep_bad(&on_disk, &now, None);
        }
        self.keep_out();
        Ok(())
    }

    /// How many device errors in a row end a sweep (`sweep_bad`): the
    /// disk gone, not a few bad sectors.
    const SWEEP_ERRORS: u32 = 3;

    /// Of the blocks the map on the disk (`on_disk`) marks used, those
    /// free in `now` and not reached by `besides` - on a map from the
    /// disk, nothing but what it kept out and its own leaks, a few - read:
    /// those the device does not give are bad sectors, kept out of use
    /// (`kept_out`). A seal that does not hold, or a key not loaded, is
    /// not a bad sector. `SWEEP_ERRORS` errors in a row and the live
    /// superblock not read from the medium either: the disk is gone, and
    /// this sweep keeps nothing new. Never a block written since
    /// the map was (fresh, a held tree's): those are not in it.
    fn sweep_bad(&mut self, on_disk: &Bitmap, now: &Bitmap, besides: Option<&Bitmap>) {
        let candidates: Vec<u32> = now
            .freed_since(on_disk)
            .into_iter()
            .filter(|&n| n < self.sb.total_blocks && !self.kept_out.contains(&n) && besides.is_none_or(|b| b.get(n as usize) != Some(true)))
            .collect();
        let mut block = empty_block();
        let mut found = Vec::new();
        let mut in_a_row = 0;
        for number in candidates {
            match self.device.read_block(number, &mut block) {
                Err(error) if error.what != crate::seal::SEAL_FAILED && error.what != crate::seal::KEY_ABSENT => {
                    in_a_row += 1;
                    if in_a_row >= Self::SWEEP_ERRORS {
                        // Gone, or bad sectors side by side: the live
                        // superblock, from the medium, says which.
                        if self.device.read_medium(self.slot, &mut block).is_err() {
                            return;
                        }
                        in_a_row = 0;
                    }
                    found.push(number);
                }
                _ => in_a_row = 0,
            }
        }
        self.kept_out.extend(found);
    }

    /// Of `blocks`, those free now that a held file reaches marked used
    /// again, and noted as kept for the holds alone (`retained`).
    fn keep_held(&mut self, blocks: impl IntoIterator<Item = u32>) -> Result<()> {
        if self.holds.is_empty() {
            return Ok(());
        }
        for number in blocks {
            if self.used.get(number as usize) == Some(false) && self.is_held(number) {
                self.mark_used(number)?;
                self.retained.insert(number);
            }
        }
        Ok(())
    }

    /// Whether a held file reaches block `number`.
    fn is_held(&self, number: u32) -> bool {
        self.holds.iter().any(|held| held.blocks.binary_search(&number).is_ok())
    }

    /// The blocks of the free map on the disk - its index and chunks -
    /// and of a map that was not believed: in use until a commit writes
    /// the next map.
    fn map_blocks(&self) -> Vec<u32> {
        let total = self.sb.total_blocks;
        let mut blocks = Vec::new();
        if let Some(map) = &self.map {
            let groups = map.groups.iter().map(|g| g.0);
            for number in core::iter::once(map.index).chain(map.chunks.iter().map(|c| c.0)).chain(groups) {
                blocks.push(number);
                if map.copies {
                    blocks.push(copy_of(total, number));
                }
            }
        }
        blocks.extend(self.stale_map.iter().copied());
        // The committed superblock's record (version 22): in use until
        // the next commit lands, so that a commit cut short can still be
        // told from a whole one at mount, and the slot before it used.
        if let Some((record, _)) = self.sb.record() {
            blocks.push(record);
        }
        blocks
    }

    /// Reads the free map the committed superblock points to (version 7)
    /// into the volume, instead of walking the tree: the map's index,
    /// then its chunks. A map that does not hold together - the wrong
    /// magic or number of chunks, a chunk outside the volume, a block
    /// past the end marked, the superblocks or the map's own blocks not
    /// marked - is an error, and mounting walks the tree instead. So is
    /// a block of it whose check is not its pointer's (version 8).
    fn read_free_map(&mut self) -> Result<()> {
        let total = self.sb.total_blocks;
        let bad = |what: &str| Error::Corrupt(format!("the free map: {what}"));
        let in_volume = |number: u32| (FIRST_DATA..total).contains(&number);
        let index_number = self.sb.free_map();
        if !in_volume(index_number) {
            return Err(bad("its index is outside the volume"));
        }
        let index = self.read_checked((index_number, self.sb.map_check))?;
        // Version 8's layout, or the one before: a volume raised to 8
        // keeps its map in the old layout until the next commit.
        let magic = get_u32(&index, 0);
        let eight = (magic == MAP_MAGIC8 || magic == MAP_MAGIC9) && self.sb.version >= VERSION_CHECKSUMS;
        let chunks = chunk_count(eight, total);
        if magic != map_magic(eight, chunks) || get_u32(&index, 4) as usize != chunks {
            return Err(bad("its index is not one"));
        }
        // Two levels (version 17): the group blocks first.
        let mut groups = Vec::new();
        for group in 0..if eight { map9_groups(chunks) } else { 0 } {
            let pointer = get_pointer(&index, 16 + POINTER * group).unwrap_or((u32::MAX, 0));
            if !in_volume(pointer.0) {
                return Err(bad("a group of chunks is outside the volume"));
            }
            groups.push((pointer, self.read_checked(pointer)?));
        }
        let newest = get_u64(&index, 8);
        let mut used = Bitmap::new(total as usize);
        let header = if eight { MAP8_HEADER } else { MAP_HEADER };
        used.read_bits(chunk_range(eight, 0), &index[header..]).map_err(|()| bad("a block past the end is marked"))?;
        // The chunks' pointers, then the chunks: 8 MiB of them for each
        // 256 GiB of the volume, read in runs (big-mount-1) - one block a
        // request, a disk of 500 GiB took 2.5 s to mount.
        let mut pointers = Vec::with_capacity(chunks);
        for chunk in 1..=chunks {
            let (number, check) = match eight {
                true if !groups.is_empty() => {
                    let (_, group) = &groups[(chunk - 1) / MAP9_GROUP];
                    get_pointer(group, POINTER * ((chunk - 1) % MAP9_GROUP)).unwrap_or((u32::MAX, 0))
                }
                true => get_pointer(&index, 16 + POINTER * (chunk - 1)).unwrap_or((u32::MAX, 0)),
                false => (get_u32(&index, 16 + 4 * (chunk - 1)), 0),
            };
            if !in_volume(number) {
                return Err(bad("a chunk is outside the volume"));
            }
            pointers.push((number, check));
        }
        let mut read_chunks = Vec::with_capacity(chunks);
        let blocks = self.read_all_checked(&pointers)?;
        for (chunk, ((number, check), block)) in (1..).zip(pointers.into_iter().zip(blocks)) {
            let mut block = Arc::new(block);
            if eight {
                used.set_page(chunk, block).map_err(|()| bad("a block past the end is marked"))?;
                block = used.page(chunk).clone();
            } else {
                used.read_bits(chunk_range(eight, chunk), &*block).map_err(|()| bad("a block past the end is marked"))?;
            }
            // A check kept for the next index that names the chunk
            // unchanged: the one read, or (none carried) the block's own.
            let check = if eight && check == 0 { block_check(&*block) } else { check };
            read_chunks.push((number, check, block));
        }
        let groups: Vec<Ptr> = groups.into_iter().map(|(pointer, _)| pointer).collect();
        let own = [SUPER_A, SUPER_B, index_number].into_iter().chain(read_chunks.iter().map(|c| c.0)).chain(groups.iter().map(|g| g.0));
        if own.into_iter().any(|n| used.get(n as usize) != Some(true)) {
            return Err(bad("it does not mark the superblocks and its own blocks"));
        }
        self.used_count = used.count();
        self.names.get_mut().forget(); // the free map replaced: blocks may be free again (`NameCache`)
        self.on_disk = Some(used.clone());
        self.used = used;
        self.fresh.clear();
        self.newest = newest;
        self.map = Some(FreeMap { index: index_number, eight, chunks: read_chunks, groups, copies: self.sb.copies() });
        Ok(())
    }

    /// The blocks the superblock's free map names, as far as they can be
    /// read: its index, and the chunk numbers in it - those inside the
    /// volume, and no more than a volume this size has.
    fn named_by_map(&mut self) -> Vec<u32> {
        let total = self.sb.total_blocks;
        let index = self.sb.free_map();
        if !(FIRST_DATA..total).contains(&index) {
            return Vec::new();
        }
        let mut named = vec![index];
        let inside = |number: u32| (FIRST_DATA..total).contains(&number) && number != index;
        if let Ok(block) = self.read(index) {
            let magic = get_u32(&block, 0);
            let eight = magic == MAP_MAGIC8 || magic == MAP_MAGIC9;
            let chunks = chunk_count(eight, total);
            if magic == MAP_MAGIC9 {
                // Two levels: the groups, and the chunks they name.
                for group in 0..map9_groups(chunks) {
                    let number = get_pointer(&block, 16 + POINTER * group).map_or(0, |p| p.0);
                    if !inside(number) {
                        continue;
                    }
                    named.push(number);
                    if let Ok(pointers) = self.read(number) {
                        let here = (chunks - group * MAP9_GROUP).min(MAP9_GROUP);
                        named.extend((0..here).filter_map(|i| get_pointer(&pointers, POINTER * i)).map(|p| p.0).filter(|&n| inside(n)));
                    }
                }
                return named;
            }
            for chunk in 1..=chunks {
                let number = match eight {
                    true => get_pointer(&block, 16 + POINTER * (chunk - 1)).map_or(0, |p| p.0),
                    false => get_u32(&block, 16 + 4 * (chunk - 1)),
                };
                if inside(number) {
                    named.push(number);
                }
            }
        }
        named
    }

    /// Marks every block the tree whose root directory starts at `root`
    /// reaches. Two trees share blocks - the pending one shares all it
    /// did not change with the committed one - so a block already
    /// marked is no fault; a directory block reached twice within one
    /// tree is.
    ///
    /// The snapshots (J114) are trees of their own, each walked as one:
    /// a block they share with the live tree, or with each other, is
    /// reached once in each.
    fn mark_tree(&mut self, root: Ptr) -> Result<()> {
        self.mark_one_tree(root)?;
        if let Some(snapshots) = self.snapshots_dir(root)? {
            self.mark_snapshots(snapshots)?;
        }
        Ok(())
    }

    /// Every block of each tree in the snapshots' directory `dir`.
    fn mark_snapshots(&mut self, dir: Ptr) -> Result<()> {
        for snapshot in self.entries(dir)? {
            if snapshot.kind != TYPE_DIR {
                return Err(Error::Corrupt(format!("the snapshots' directory holds {:?}, which is no tree", snapshot.name_lossy())));
            }
            self.mark_one_tree((snapshot.inode, snapshot.check))?;
        }
        Ok(())
    }

    /// The first block of the snapshots' directory of the tree at
    /// `root`, if it has one.
    fn snapshots_dir(&mut self, root: Ptr) -> Result<Option<Ptr>> {
        Ok(self.find_in(root, SNAPSHOTS_DIR)?.filter(|e| e.kind == TYPE_DIR).map(|e| (e.inode, e.check)))
    }

    /// The blocks the snapshots in the directory `dir` reach, kept until
    /// that directory changes (`pinned`).
    fn pin(&mut self, dir: Ptr) -> Result<&Bitmap> {
        if self.pinned.as_ref().is_none_or(|(seen, _)| *seen != dir) {
            self.pinned = None;
            let saved = core::mem::replace(&mut self.used, Bitmap::new(self.sb.total_blocks as usize));
            let saved_count = core::mem::replace(&mut self.used_count, 0);
            let result = self.mark_snapshots(dir);
            let marked = core::mem::replace(&mut self.used, saved);
            self.used_count = saved_count;
            result?;
            self.pinned = Some((dir, marked));
        }
        Ok(&self.pinned.as_ref().expect("pinned just now").1)
    }

    // ---- scrub (J116) ------------------------------------------------

    /// Starts a scrub: every metadata block of the committed tree, of
    /// its snapshots and of the free map, to be read from the medium with
    /// its copy, and the bad one of a pair written again from the good
    /// one (`scrub_step`). NoCopies on a volume whose blocks have none.
    /// Nothing is read yet: the walk is the steps' (scrub-steps-1).
    pub fn scrub_start(&mut self) -> Result<Scrub> {
        if !self.sb.copies() {
            return Err(Error::NoCopies);
        }
        self.scrub_log = Some(ScrubLog::default());
        let total = self.sb.total_blocks;
        let mut scrub = Scrub {
            generation: self.sb.generation,
            total,
            stack: Vec::new(),
            done: Bitmap::new(total as usize),
            finished: Bitmap::new(total as usize),
            map_next: None,
            counts: ScrubCounts::default(),
            deepest: 0,
            last_reads: 0,
        };
        scrub.stack.push(Visit::Dir { first: self.committed_root(), depth: 0, snapshots: false });
        Ok(scrub)
    }

    /// The scrub ended - done, failed or given up: commits stop telling
    /// it what they free.
    pub fn scrub_stop(&mut self) {
        self.scrub_log = None;
    }

    /// Up to `budget` more pairs of the scrub - each block read with its
    /// copy - and, to find what is under them, reads of blocks already
    /// done, up to SCRUB_READS_PER_PAIR times `budget` in all. True when
    /// it is done.
    ///
    /// A commit since the last step (another generation): the blocks it
    /// freed are cleared from the scrub's marks, and the walk starts again
    /// at the committed root - every pointer it follows read in the tree
    /// as it is now, so a mend writes the bytes the tree now names, to a
    /// block the tree now reaches. A block written since is new, and was
    /// written with its copy: it is read only to go on below it.
    ///
    /// A mend writes the bytes the pointer's check already names, in
    /// place: nothing that points to the block changes, and a power cut
    /// while writing leaves the other one of the pair whole.
    pub fn scrub_step(&mut self, scrub: &mut Scrub, budget: usize) -> Result<bool> {
        if !self.sb.copies() {
            self.scrub_log = None;
            return Err(Error::NoCopies);
        }
        if self.sb.generation != scrub.generation {
            self.scrub_since_commit(scrub);
        }
        let mut wrote = false;
        // The budget is of pairs read, the step's own work; reads to go
        // on below blocks already done have a bound of their own.
        let pairs_before = scrub.counts.pairs;
        let paired = |scrub: &Scrub| (scrub.counts.pairs - pairs_before) as usize;
        let reads_most = budget.saturating_mul(SCRUB_READS_PER_PAIR);
        let mut spent = 0;
        while paired(scrub) < budget && spent < reads_most {
            let Some(visit) = scrub.stack.pop() else { break };
            spent += self.scrub_visit(scrub, visit, &mut wrote)?;
            scrub.deepest = scrub.deepest.max(scrub.stack.len());
        }
        // The trees done: the free map's own blocks, a few a step, as
        // the commit that wrote them names them.
        let mut map_done = false;
        if scrub.stack.is_empty() && paired(scrub) < budget && spent < reads_most {
            let map: Vec<Ptr> = match self.map.as_ref().filter(|map| map.copies) {
                Some(map) => core::iter::once((map.index, self.sb.map_check))
                    .chain(map.chunks.iter().map(|&(number, check, _)| (number, check)))
                    .chain(map.groups.iter().copied())
                    .collect(),
                None => Vec::new(),
            };
            let mut next = scrub.map_next.unwrap_or(0);
            while next < map.len() && paired(scrub) < budget && spent < reads_most {
                spent += self.scrub_block(scrub, map[next], &mut wrote)?.1.max(1);
                next += 1;
            }
            scrub.map_next = Some(next);
            map_done = next >= map.len();
        }
        scrub.last_reads = spent;
        if wrote {
            self.flush()?;
        }
        let done = scrub.stack.is_empty() && map_done;
        if done {
            self.scrub_log = None;
            // What the device keeps of its own - an encrypted volume's
            // seal tree (K184) - scrubbed with the rest: its pieces counted
            // as pairs (each read in all its copies), mended and lost.
            if let Some((pieces, mended, lost)) = self.device.scrub_own()? {
                scrub.counts.pairs += pieces;
                scrub.counts.mended += mended;
                scrub.counts.lost += lost;
            }
        }
        Ok(done)
    }

    /// After a commit: the blocks freed cleared from the marks (all of
    /// them, if the commit could not say, or the volume's size moved its
    /// copies), and the walk started again at the committed root.
    fn scrub_since_commit(&mut self, scrub: &mut Scrub) {
        let log = self.scrub_log.get_or_insert_with(ScrubLog::default);
        let rewalk = log.rewalk || scrub.total != self.sb.total_blocks;
        let freed = core::mem::take(&mut log.freed);
        let came = core::mem::take(&mut log.came);
        log.rewalk = false;
        if rewalk {
            scrub.total = self.sb.total_blocks;
            scrub.done = Bitmap::new(scrub.total as usize);
            scrub.finished = Bitmap::new(scrub.total as usize);
        } else {
            for number in freed {
                scrub.done.set(number as usize, false);
                scrub.finished.set(number as usize, false);
            }
            // Written since with their copies: done - read once more only
            // to go on below them. (So a scrub with a commit between every
            // step still gets on: what a commit wrote is not its work.)
            for number in came {
                scrub.done.set(number as usize, true);
            }
        }
        scrub.stack.clear();
        scrub.map_next = None;
        scrub.stack.push(Visit::Dir { first: self.committed_root(), depth: 0, snapshots: false });
        scrub.generation = self.sb.generation;
    }

    /// A metadata block for the walk: read with its copy and mended, if it
    /// is not done; else read once, to go on below it. Its bytes, or None
    /// if neither of the pair can be believed (lost, or unknown and
    /// unreadable): nothing below it is visited. How many reads it took.
    fn scrub_block(&mut self, scrub: &mut Scrub, (number, check): Ptr, wrote: &mut bool) -> Result<(Option<Block>, usize)> {
        if number == 0 || number >= self.sb.total_blocks {
            return Ok((None, 0));
        }
        if scrub.done.get(number as usize) == Some(true) {
            return Ok((self.read_checked((number, check)).ok(), 1));
        }
        scrub.done.set(number as usize, true);
        Ok((self.scrub_pair(scrub, number, check, wrote)?, 2))
    }

    /// Block `number` read from the medium with its copy, counted, and the
    /// bad one of the pair written again from the good one: the good
    /// bytes (for a check of 0, the first's, if the pair agree or the
    /// first alone can be read).
    fn scrub_pair(&mut self, scrub: &mut Scrub, number: u32, check: u32, wrote: &mut bool) -> Result<Option<Block>> {
        let copy = copy_of(self.sb.total_blocks, number);
        let mut first = empty_block();
        let mut second = empty_block();
        let first_read = self.device.read_medium(number, &mut first).is_ok();
        let second_read = self.device.read_medium(copy, &mut second).is_ok();
        scrub.counts.pairs += 1;
        if check == 0 {
            if !(first_read && second_read && first == second) {
                scrub.counts.unknown += 1;
            }
            return Ok(first_read.then_some(first));
        }
        Ok(match (first_read && block_check(&first) == check, second_read && block_check(&second) == check) {
            (true, true) => Some(first),
            (true, false) => {
                self.device.key_block(copy, 0);
                self.device.write_block(copy, &first)?;
                scrub.counts.mended += 1;
                *wrote = true;
                Some(first)
            }
            (false, true) => {
                self.device.key_block(number, 0);
                self.device.write_block(number, &second)?;
                scrub.counts.mended += 1;
                *wrote = true;
                Some(second)
            }
            (false, false) => {
                scrub.counts.lost += 1;
                None
            }
        })
    }

    /// One thing of the walk visited, what is under it pushed: how many
    /// block reads it took.
    fn scrub_visit(&mut self, scrub: &mut Scrub, visit: Visit, wrote: &mut bool) -> Result<usize> {
        let finished = |scrub: &Scrub, number: u32| scrub.finished.get(number as usize) == Some(true);
        match visit {
            Visit::Finish { number } => {
                scrub.finished.set(number as usize, true);
                Ok(0)
            }
            Visit::Dir { first, depth, snapshots } => {
                if depth > MAX_DEPTH + 1 || finished(scrub, first.0) {
                    return Ok(0);
                }
                let (block, reads) = self.scrub_block(scrub, first, wrote)?;
                let Some(block) = block else { return Ok(reads) };
                scrub.stack.push(Visit::Finish { number: first.0 });
                // Its attribute block (version 23), as a file's.
                if let Some(attributes) = dir_meta(&block).map(|d| d.attributes).filter(|a| a.0 != 0) {
                    scrub.stack.push(Visit::Attributes { block: attributes, first: true });
                }
                // A hashed directory: its index, then each bucket's chain.
                match self.index_of(first.0, &block) {
                    Ok(Some(buckets)) => {
                        for bucket in buckets.into_iter().filter(|b| b.0 != 0) {
                            scrub.stack.push(Visit::Chain { block: bucket, depth, snapshots });
                        }
                    }
                    Ok(None) => self.scrub_entries(scrub, &DirBlock::parse(&block), depth, snapshots),
                    Err(_) => {}
                }
                Ok(reads)
            }
            Visit::Chain { block: pointer, depth, snapshots } => {
                if finished(scrub, pointer.0) {
                    return Ok(0);
                }
                let (block, reads) = self.scrub_block(scrub, pointer, wrote)?;
                if let Some(block) = block {
                    scrub.stack.push(Visit::Finish { number: pointer.0 });
                    self.scrub_entries(scrub, &DirBlock::parse(&block), depth, snapshots);
                }
                Ok(reads)
            }
            Visit::Inode { inode: pointer } => {
                if finished(scrub, pointer.0) {
                    return Ok(0);
                }
                let (block, reads) = self.scrub_block(scrub, pointer, wrote)?;
                let Some(block) = block else { return Ok(reads) };
                scrub.stack.push(Visit::Finish { number: pointer.0 });
                let inode = Inode::parse(&block);
                if inode.attributes.0 != 0 {
                    scrub.stack.push(Visit::Attributes { block: inode.attributes, first: true });
                }
                // A file's index blocks (version 8): those its pointers
                // name, a level above its data or two. A symbolic link and
                // an inline file have none; data blocks have no copy.
                if inode.is_v8() && inode.kind == TYPE_FILE && inode.inline.is_none() && (1..=2).contains(&inode.depth) {
                    for (&number, &check) in inode.blocks.iter().zip(&inode.checks).filter(|(&n, _)| n != 0) {
                        scrub.stack.push(Visit::Index { block: (number, check), level: inode.depth });
                    }
                } else if !inode.is_v8() && inode.is_big() {
                    for &number in inode.blocks.iter().filter(|&&n| n != 0) {
                        scrub.stack.push(Visit::Index { block: (number, 0), level: 1 });
                    }
                }
                Ok(reads)
            }
            Visit::Index { block: pointer, level } => {
                if finished(scrub, pointer.0) {
                    return Ok(0);
                }
                let (block, reads) = self.scrub_block(scrub, pointer, wrote)?;
                if let (Some(block), 2) = (block, level) {
                    scrub.stack.push(Visit::Finish { number: pointer.0 });
                    for at in 0..INDEX8_POINTERS {
                        if let Some(child) = get_pointer(&block, at * POINTER).filter(|p| p.0 != 0) {
                            scrub.stack.push(Visit::Index { block: child, level: 1 });
                        }
                    }
                } else {
                    scrub.finished.set(pointer.0 as usize, true);
                }
                Ok(reads)
            }
            Visit::Attributes { block, first } => {
                if finished(scrub, block.0) {
                    return Ok(0);
                }
                let (read, reads) = self.scrub_block(scrub, block, wrote)?;
                let more = read.filter(|_| first && self.sb.version >= VERSION_BIG_ATTRIBUTES).and_then(|read| big_attributes_more(&read));
                if let Some(Ok(more)) = more {
                    scrub.stack.push(Visit::Finish { number: block.0 });
                    for pointer in more {
                        scrub.stack.push(Visit::Attributes { block: pointer, first: false });
                    }
                } else {
                    scrub.finished.set(block.0 as usize, true);
                }
                Ok(reads)
            }
        }
    }

    /// The entries of a directory block, and its next block, onto the
    /// walk's stack: a directory's first block, a file's inode - a name
    /// of a file in the inode table reaches no block of its own. In the
    /// root, the snapshots' directory: its entries are trees.
    fn scrub_entries(&mut self, scrub: &mut Scrub, dir: &DirBlock, depth: usize, snapshots: bool) {
        if dir.next != 0 {
            scrub.stack.push(Visit::Chain { block: (dir.next, dir.next_check), depth, snapshots });
        }
        for entry in dir.entries.iter().filter(|e| e.inode != 0) {
            let pointer = (entry.inode, entry.check);
            match entry.kind {
                TYPE_DIR if snapshots => scrub.stack.push(Visit::Dir { first: pointer, depth: 0, snapshots: false }),
                TYPE_DIR if depth == 0 && entry.is_named(SNAPSHOTS_DIR) => {
                    scrub.stack.push(Visit::Dir { first: pointer, depth: 1, snapshots: true });
                }
                TYPE_DIR => scrub.stack.push(Visit::Dir { first: pointer, depth: depth + 1, snapshots: false }),
                TYPE_LINKED => {}
                _ => scrub.stack.push(Visit::Inode { inode: pointer }),
            }
        }
    }

    /// The blocks only the tree at `old_root` reaches, and those only the
    /// one at `new_root` does (`changed_blocks`), less those a snapshot
    /// still reaches. None when the free map must be walked instead:
    /// repairing, or the snapshots changed - a snapshot taken shares
    /// blocks the comparison would count as new, and one deleted, blocks
    /// it would count as gone.
    fn tree_changes(&mut self, old_root: Ptr, new_root: Ptr) -> Result<Option<(Vec<u32>, Vec<u32>)>> {
        // The tree written with copies, the one before without (the
        // commit that raises the volume to version 16): walked.
        if self.repairing || self.copies != self.sb.copies() {
            return Ok(None);
        }
        let snapshots = self.snapshots_dir(new_root)?;
        if self.snapshots_dir(old_root)? != snapshots {
            return Ok(None);
        }
        let (mut gone, came) = self.changed_blocks(old_root, new_root)?;
        if let Some(dir) = snapshots {
            let pinned = self.pin(dir)?;
            gone.retain(|&number| pinned.get(number as usize) != Some(true));
        }
        Ok(Some((gone, came)))
    }

    /// The tree at `root` alone - the snapshots' directory's own blocks,
    /// but not the trees in it.
    fn mark_one_tree(&mut self, root: Ptr) -> Result<()> {
        let mut seen = BTreeSet::new();

        // `directory_chain` returns an owned Vec, so the loop below owns
        // the blocks and is free to call `&mut self` methods while
        // iterating. Iterating something borrowed from `self` here would
        // not compile - the borrow checker forbids changing a thing
        // while you are reading through it.
        //
        // The tree is walked with a list of directories still to visit,
        // not by a function calling itself: how deep it goes is up to
        // what is on the disk, and a disk must not be able to exhaust
        // the stack. Two more things a damaged disk could do are
        // refused: a tree deeper than MAX_DEPTH, and a directory block
        // reached twice - which, since a directory's blocks belong to it
        // alone, means a loop or two names for one directory.
        let mut to_visit = vec![(root, 0usize)];
        while let Some((first, depth)) = to_visit.pop() {
            if depth > MAX_DEPTH {
                return Err(Error::Corrupt(format!("directories nest deeper than {MAX_DEPTH}")));
            }
            let chain = self.directory_chain(first)?;
            // Its attributes (version 23), named by its first block.
            for number in self.attribute_blocks(chain_attributes(&chain))? {
                self.mark_meta(number)?;
            }
            for (number, dir) in chain {
                if !seen.insert(number) {
                    return Err(Error::Corrupt(format!("directory block {number} is reached twice")));
                }
                self.mark_meta(number)?;
                for entry in dir.entries.iter().filter(|e| e.inode != 0) {
                    if entry.kind == TYPE_DIR {
                        // The snapshots' directory: its blocks, not the
                        // trees in it (`mark_snapshots`).
                        if depth == 0 && entry.is_named(SNAPSHOTS_DIR) {
                            let chain = self.directory_chain((entry.inode, entry.check))?;
                            for number in self.attribute_blocks(chain_attributes(&chain))? {
                                self.mark_meta(number)?;
                            }
                            for (number, _) in chain {
                                self.mark_meta(number)?;
                            }
                            continue;
                        }
                        to_visit.push(((entry.inode, entry.check), depth + 1));
                        continue;
                    }
                    // A name of a file in the inode table (J109): its
                    // blocks are the table's entry's, marked there.
                    if entry.kind == TYPE_LINKED {
                        continue;
                    }
                    self.mark_meta(entry.inode)?;
                    let inode = self.read_inode((entry.inode, entry.check))?;
                    self.newest = self.newest.max(inode.time);
                    let (index, data) = self.file_layout(&inode)?;
                    for block in index.into_iter().filter(|&b| b != 0) {
                        self.mark_meta(block)?;
                    }
                    for block in data.into_iter().map(|p| p.0).filter(|&b| b != 0) {
                        self.mark_used(block)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// How many free blocks an allocation must leave, for what is
    /// asking (see `Spending`).
    ///
    /// A commit writes a new free map (version 7) to fresh blocks: an
    /// index and each chunk that changed. A change that took the last of
    /// them left the commit none, and the commit failed - with nothing
    /// to make room: on TheTaaJ the file service ended on it, was
    /// started again with the program's file still open, and the
    /// program's next write took the room again, until init gave up on
    /// the file service (aarch64-basics-test, writing 4 MiB to a disk of
    /// 4 MiB). So a change leaves the map's worst case, every chunk
    /// moved; and a change that is not a removal leaves some more, so
    /// that a full volume can still be made emptier.
    fn reserve(&self, spending: Spending) -> u32 {
        self.reserve_at(self.sb.total_blocks, spending)
    }

    /// The same, for a volume of `total` blocks.
    fn reserve_at(&self, total: u32, spending: Spending) -> u32 {
        let chunks = map_chunks(total).max(map8_chunks(total));
        let mut map = (1 + chunks + map9_groups(chunks)) as u32;
        if self.copies {
            map *= 2;
        }
        match spending {
            Spending::Commit => 0,
            Spending::Removal => map,
            Spending::Change => map + (total / 64).min(REMOVAL_SPARE),
        }
    }

    /// Runs `operation` as a change of kind `spending`, which is what
    /// `allocate` leaves free while it runs.
    fn spending<T>(&mut self, spending: Spending, operation: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let before = core::mem::replace(&mut self.spending, spending);
        let result = operation(self);
        self.spending = before;
        result
    }

    /// Hands out the lowest free block. Nothing is written: a block
    /// allocated and then not committed is free again at the next
    /// rebuild, because the committed tree does not reach it. Fails, as
    /// full, rather than take what `reserve` keeps.
    fn allocate(&mut self) -> Result<u32> {
        if self.free_blocks() <= self.reserve(self.spending) {
            return Err(Error::Full);
        }
        if self.meta_runs {
            if let Some(index) = self.next_in_meta_run() {
                return Ok(self.take(index));
            }
        }
        let index = self.first_free().ok_or(Error::Full)?;
        if index >= self.ceiling as usize {
            return Err(Error::Full);
        }
        Ok(self.take(index))
    }

    /// The next block of this commit's stretch (J115, `meta_runs`): the
    /// blocks one commit writes - its inode, directory, free map, record -
    /// were the lowest free each, in the holes earlier commits left, and
    /// went to the disk as 5-7 requests for 6-9 blocks (commitblocks), at
    /// ~100 us each under QEMU whatever their size; side by side they go
    /// as one. A stretch of up to META_RUN is looked for from the start of
    /// the data when there is none, or its next block is taken. None if
    /// no stretch of two is free: then the lowest free block, as before.
    /// Which block, only: what is written, and the record that lists it,
    /// are the same - a crash keeps or loses the commit as before.
    fn next_in_meta_run(&mut self) -> Option<usize> {
        let below = (self.ceiling as usize).min(self.sb.total_blocks as usize);
        if let Some(run) = self.meta_run {
            let next = run.next as usize;
            if run.next < run.end && next < below && self.used.get(next) == Some(false) {
                self.meta_run = Some(DataRun { next: run.next + 1, ..run });
                return Some(next);
            }
        }
        self.meta_run = None;
        let (start, len) = self.used.free_run(self.first_place(), below, META_RUN, RUN_TRIES)?;
        if len < 2 {
            return None;
        }
        self.meta_run = Some(DataRun { next: start as u32 + 1, end: (start + len) as u32, left: 0 });
        Some(start)
    }

    /// Asks that a commit's blocks be given out side by side (J115): the
    /// file service does; the host's tools do not, so that their images
    /// stay the C tool's, byte for byte (tfscheck).
    pub fn set_meta_runs(&mut self, on: bool) {
        self.meta_runs = on;
        self.meta_run = None;
    }

    /// Block `index`, free, given out.
    fn take(&mut self, index: usize) -> u32 {
        self.used.set(index, true);
        self.used_count += 1;
        self.fresh.push(index as u32);
        index as u32
    }

    /// A block for a file's data: the next of its stretch (`DataRun`),
    /// if it has one and that block is still free; else as `allocate`.
    /// The same reserve is left, and nothing at or past `ceiling` is
    /// taken.
    fn allocate_data(&mut self) -> Result<u32> {
        if self.free_blocks() <= self.reserve(self.spending) {
            return Err(Error::Full);
        }
        if let Some(mut run) = self.data_run {
            if run.next >= run.end && run.left > 0 {
                // The stretch used up: one for what is left, from where
                // it ended.
                let end = run.end;
                run = self.goal_run(end, run.left).or_else(|| self.find_run(end, run.left, 0)).unwrap_or(DataRun { next: 0, end: 0, left: 0 });
            }
            let next = run.next as usize;
            if run.next < run.end && next < self.ceiling as usize && self.used.get(next) == Some(false) {
                self.data_run = Some(DataRun { next: run.next + 1, ..run });
                return Ok(self.take(next));
            }
            // Taken meanwhile (metadata written between data blocks may
            // take a block of the stretch), or none found: the rest as
            // metadata.
            self.data_run = None;
        }
        self.allocate()
    }

    /// The free blocks from `goal` on, as a stretch for `want` blocks:
    /// None if `goal` itself is taken (or 0: no goal). However short, a
    /// stretch that goes on from where the file ends keeps it in one
    /// piece.
    fn goal_run(&self, goal: u32, want: u32) -> Option<DataRun> {
        let below = (self.ceiling as usize).min(self.sb.total_blocks as usize);
        if goal == 0 || want == 0 || (goal as usize) < self.first_place() || goal as usize >= below || self.used.get(goal as usize) != Some(false) {
            return None;
        }
        let (start, len) = self.used.free_run(goal as usize, below, want.min(RUN_MOST) as usize, 1)?;
        Some(DataRun { next: start as u32, end: (start + len) as u32, left: want - len as u32 })
    }

    /// A stretch for `want` blocks of a file's data, looked for from
    /// block `from` on and then from the start of the data: the first
    /// long enough, or the longest of the first `RUN_TRIES` (as much of
    /// the file in one piece as can be found cheaply). It is asked to be
    /// `ahead` long if that is more - room for a file that grows to
    /// grow into, though only `want` is taken now. At most `RUN_MOST` at
    /// once; `left` says what is still to come.
    fn find_run(&self, from: u32, want: u32, ahead: u32) -> Option<DataRun> {
        if want == 0 {
            return None;
        }
        let ask = want.max(ahead).min(RUN_MOST) as usize;
        let below = (self.ceiling as usize).min(self.sb.total_blocks as usize);
        let first = self.first_place();
        let from = (from as usize).max(first);
        let found = self.used.free_run(from, below, ask, RUN_TRIES);
        let found = match found {
            Some((_, len)) if len >= ask => found,
            // Not from `from`: from the start, the better of the two.
            _ => match self.used.free_run(first, below, ask, RUN_TRIES) {
                Some(other) if found.is_none_or(|(_, len)| other.1 > len) => Some(other),
                _ => found,
            },
        };
        let (start, len) = found?;
        Some(DataRun { next: start as u32, end: (start + len) as u32, left: want.saturating_sub(len as u32) })
    }

    /// Runs `operation`, which writes `want` blocks of a file's data,
    /// with a stretch found for them (`DataRun`): the free blocks from
    /// `goal` on, if `goal` is free (the block after the file's last,
    /// for a file that grows); else a stretch looked for from there,
    /// `ahead` long if that is more (`find_run`). The stretch is
    /// forgotten after, whatever happened.
    fn with_data_run<T>(&mut self, goal: u32, want: u32, ahead: u32, operation: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let before = self.data_run.take();
        self.data_run = self.goal_run(goal, want).or_else(|| self.find_run(goal, want, ahead));
        let result = operation(self);
        self.data_run = before;
        result
    }

    /// Where allocation looks first: the start of the data, or (a test
    /// build) where a test asked.
    fn first_place(&self) -> usize {
        #[cfg(test)]
        if self.low_mark > FIRST_DATA as usize && self.low_mark < self.sb.total_blocks as usize {
            return self.low_mark;
        }
        FIRST_DATA as usize
    }

    /// The lowest free block from `first_place`, or else from the start;
    /// below `ceiling`.
    fn first_free(&self) -> Option<usize> {
        let below = |index: &usize| *index < self.ceiling as usize;
        self.used.first_free(self.first_place()).filter(below).or_else(|| self.used.first_free(FIRST_DATA as usize))
    }

    /// A block for metadata: with its copy's free too, both taken
    /// (`copies`); else any block.
    fn allocate_meta(&mut self) -> Result<u32> {
        if !self.copies {
            return self.allocate();
        }
        if self.free_blocks() <= self.reserve(self.spending) + 1 {
            return Err(Error::Full);
        }
        let total = self.sb.total_blocks;
        let mut from = self.first_place();
        loop {
            let index = self.used.first_free(from).filter(|&i| i < self.ceiling as usize).ok_or(Error::Full)?;
            let copy = copy_of(total, index as u32);
            if copy as usize != index && self.used.get(copy as usize) == Some(false) {
                for number in [index as u32, copy] {
                    self.used.set(number as usize, true);
                    self.used_count += 1;
                    self.fresh.push(number);
                }
                return Ok(index as u32);
            }
            from = index + 1;
        }
    }

    /// Marks metadata block `number` used, and its copy (`copies`).
    fn mark_meta(&mut self, number: u32) -> Result<()> {
        self.mark_used(number)?;
        if self.copies {
            self.mark_used(copy_of(self.sb.total_blocks, number))?;
        }
        Ok(())
    }

    /// Metadata block `number` onto `out`, with its copy (`copies`).
    fn push_meta(&self, out: &mut Vec<u32>, number: u32) {
        out.push(number);
        if self.copies {
            out.push(copy_of(self.sb.total_blocks, number));
        }
    }

    fn mark_free(&mut self, number: u32) {
        // A block free again may be given out with other bytes: no
        // answer kept under it outlives it (`NameCache`).
        self.names.get_mut().forget_block(number);
        if self.used.set(number as usize, false) {
            self.used_count -= 1;
        }
    }

    /// Brings the free map from the tree at `old_root` to the one at
    /// `new_root`, just committed - what `rebuild_free_map` would make,
    /// without walking the whole tree.
    ///
    /// Rebuilding after every commit read every directory, inode and
    /// index block on the volume, for each write: on a disk with a few
    /// hundred files, a program writing a file in 1 KB pieces spent
    /// nearly all its time there (journal entry 080). But a block the
    /// committed tree reaches is never written, so a block number both
    /// trees reach has the same contents in both, and everything below
    /// it is the same too. Only what differs needs looking at: the
    /// directories whose first block changed, down to the entries that
    /// did. The tests check the result against a rebuild at every
    /// commit.
    fn update_free_map(&mut self, old_root: Ptr, new_root: Ptr) -> Result<()> {
        let Some((gone, came)) = self.tree_changes(old_root, new_root)? else { return self.rebuild_free_map() };
        // A scrub under way is told what is free now: its marks of those
        // blocks are of what they held, not of what they will.
        if let Some(log) = self.scrub_log.as_mut() {
            log.freed.extend_from_slice(&gone);
            log.came.extend_from_slice(&came);
        }
        let fresh = core::mem::take(&mut self.fresh);
        // What a held file reaches is kept (J29 part 2): looked at once
        // the map is the trees' again.
        let held: Vec<u32> = if self.holds.is_empty() { Vec::new() } else { gone.iter().chain(&fresh).copied().collect() };
        for number in gone.into_iter().chain(fresh) {
            self.mark_free(number);
        }
        for number in came {
            self.mark_used(number)?;
        }
        self.keep_held(held)?;
        #[cfg(test)]
        self.check_against_walk("the free map kept up to date is not the rebuilt one")?;
        Ok(())
    }

    /// The blocks only the old tree reaches, and those only the new one
    /// does, of two trees that share every block they both reach.
    fn changed_blocks(&mut self, old_root: Ptr, new_root: Ptr) -> Result<(Vec<u32>, Vec<u32>)> {
        let mut gone = Vec::new();
        let mut came = Vec::new();
        let mut pairs = vec![(old_root, new_root, 0usize)];
        while let Some((old, new, depth)) = pairs.pop() {
            if old.0 == new.0 {
                continue;
            }
            if depth > MAX_DEPTH {
                return Err(Error::Corrupt(format!("directories nest deeper than {MAX_DEPTH}")));
            }
            // The directories' attributes (version 23), named by their
            // first blocks: those of the old copy gone and the new one's
            // come, unless both name the same - the case of every copy of
            // a directory a change below it wrote (its first block is
            // written from the old one's `DirMeta`).
            let old_attributes = dir_meta(&self.first_block(old)?).map_or((0, 0), |d| d.attributes);
            let new_attributes = dir_meta(&self.first_block(new)?).map_or((0, 0), |d| d.attributes);
            if old_attributes.0 != new_attributes.0 {
                for number in self.attribute_blocks(old_attributes)? {
                    self.push_meta(&mut gone, number);
                }
                for number in self.attribute_blocks(new_attributes)? {
                    self.push_meta(&mut came, number);
                }
            }
            // The blocks of each directory to compare: all of them - or,
            // both being hashed (J72), the two indexes and the buckets
            // whose first blocks differ: a bucket both point to is the
            // same blocks, with the same names, in both trees.
            let (old_chains, new_chains) = match (self.hashed_index(old)?, self.hashed_index(new)?) {
                (Some(old_buckets), Some(new_buckets)) if old_buckets.len() == new_buckets.len() => {
                    self.push_meta(&mut gone, old.0);
                    self.push_meta(&mut came, new.0);
                    let differ = |(&a, &b): (&Ptr, &Ptr)| (a.0 != b.0).then_some((a, b));
                    let pairs: Vec<(Ptr, Ptr)> = old_buckets.iter().zip(new_buckets.iter()).filter_map(differ).collect();
                    (
                        pairs.iter().map(|p| p.0).filter(|b| b.0 != 0).collect::<Vec<Ptr>>(),
                        pairs.iter().map(|p| p.1).filter(|b| b.0 != 0).collect::<Vec<Ptr>>(),
                    )
                }
                (old_hash, new_hash) => {
                    let chains = |v: &Self, first: Ptr, buckets: Option<Vec<Ptr>>, list: &mut Vec<u32>| match buckets {
                        Some(buckets) => {
                            v.push_meta(list, first.0);
                            buckets.into_iter().filter(|b| b.0 != 0).collect::<Vec<Ptr>>()
                        }
                        None => vec![first],
                    };
                    (chains(self, old, old_hash, &mut gone), chains(self, new, new_hash, &mut came))
                }
            };
            let mut before = Vec::new();
            for chain in old_chains {
                let mut blocks = Vec::new();
                self.follow_chain(chain, &mut BTreeSet::new(), &mut blocks)?;
                for (number, dir) in blocks {
                    self.push_meta(&mut gone, number);
                    gather_live(&mut before, dir.entries);
                }
            }
            // The old entries by name: each name's place in `before`, not
            // a copy of the entry keyed by a copy of its name - a map of
            // whole entries moved 500 bytes for each it shifted, a fifth
            // of a small file's commit (j115-8). A name twice: the last.
            let mut by_name = alloc::collections::BTreeMap::new();
            for (at, entry) in before.iter().enumerate() {
                by_name.insert(&entry.name[..], at);
            }
            let mut after = Vec::new();
            for chain in new_chains {
                let mut blocks = Vec::new();
                self.follow_chain(chain, &mut BTreeSet::new(), &mut blocks)?;
                for (number, dir) in blocks {
                    self.push_meta(&mut came, number);
                    gather_live(&mut after, dir.entries);
                }
            }
            for entry in &after {
                match by_name.remove(&entry.name[..]).map(|at| &before[at]) {
                    Some(old) if old.inode == entry.inode && old.kind == entry.kind => {}
                    Some(old) if old.kind == TYPE_DIR && entry.kind == TYPE_DIR => {
                        pairs.push(((old.inode, old.check), (entry.inode, entry.check), depth + 1))
                    }
                    Some(old) => {
                        self.subtree_blocks(old, depth, &mut gone)?;
                        self.subtree_blocks(entry, depth, &mut came)?;
                    }
                    None => self.subtree_blocks(entry, depth, &mut came)?,
                }
            }
            for at in by_name.into_values() {
                self.subtree_blocks(&before[at], depth, &mut gone)?;
            }
        }
        Ok((gone, came))
    }

    /// Every block `entry` reaches - a file's inode, index and data
    /// blocks; a directory's own, and all below it - onto `out`.
    ///
    /// What cannot be read because it is damaged - a block that is not
    /// what was written (version 8), not a block of its kind, a count
    /// past what it could hold - is passed over, and the blocks it names
    /// are not in `out`: so a damaged file can still be removed or
    /// replaced, and its blocks, which nobody can say for sure, stay
    /// marked used - lost until a check of the whole volume (fsck, to
    /// come) finds no tree reaching them. Before, the change could not
    /// be committed at all, the damaged file there for good. A block
    /// the device could not read is an error still: that may pass.
    fn subtree_blocks(&mut self, entry: &DirEntry, depth: usize, out: &mut Vec<u32>) -> Result<()> {
        let mut to_visit = vec![(*entry, depth)];
        while let Some((entry, depth)) = to_visit.pop() {
            if entry.kind == TYPE_DIR {
                if depth > MAX_DEPTH {
                    return Err(Error::Corrupt(format!("directories nest deeper than {MAX_DEPTH}")));
                }
                let chain = match self.directory_chain((entry.inode, entry.check)) {
                    Err(error) if damage(&error) => {
                        self.lost_blocks();
                        continue;
                    }
                    chain => chain?,
                };
                // Its attributes (version 23): a damaged attribute block
                // is passed over as a damaged inode is, its blocks lost.
                match self.attribute_blocks(chain_attributes(&chain)) {
                    Err(error) if damage(&error) => self.lost_blocks(),
                    blocks => {
                        for number in blocks? {
                            self.push_meta(out, number);
                        }
                    }
                }
                for (number, dir) in chain {
                    self.push_meta(out, number);
                    to_visit.extend(dir.entries.into_iter().filter(|e| e.inode != 0).map(|e| (e, depth + 1)));
                }
                continue;
            }
            // A name of a file in the inode table (J109) reaches no block
            // of its own: the table's entry reaches them.
            if entry.kind == TYPE_LINKED {
                continue;
            }
            self.push_meta(out, entry.inode);
            let layout = self.read_inode((entry.inode, entry.check)).and_then(|inode| self.file_layout(&inode));
            let (index, data) = match layout {
                Err(error) if damage(&error) => {
                    self.lost_blocks();
                    continue;
                }
                layout => layout?,
            };
            for number in index {
                self.push_meta(out, number);
            }
            out.extend(data.into_iter().map(|p| p.0).filter(|&b| b != 0));
        }
        Ok(())
    }

    /// The blocks the tree at `root` reaches, and the superblocks: a free
    /// map walked from nothing (repairing: the map before is not
    /// believed), and how many it marks.
    fn walked(&mut self, root: Ptr) -> Result<(Bitmap, u32)> {
        let saved = core::mem::replace(&mut self.used, Bitmap::new(self.sb.total_blocks as usize));
        let saved_count = core::mem::replace(&mut self.used_count, 0);
        let result = self.mark_used(SUPER_A).and_then(|()| self.mark_used(SUPER_B)).and_then(|()| self.mark_tree(root));
        let walked = core::mem::replace(&mut self.used, saved);
        let count = core::mem::replace(&mut self.used_count, saved_count);
        result.map(|()| (walked, count))
    }

    /// Blocks were passed over as damaged (`subtree_blocks`): the test
    /// build then allows the map to mark more than the tree reaches.
    fn lost_blocks(&mut self) {
        #[cfg(test)]
        LEAKS.with(|leaks| leaks.set(true));
    }

    /// The test build's check that the free map in memory is what a walk
    /// of the tree finds - or, once damaged blocks were passed over
    /// (`lost_blocks`), at least that.
    #[cfg(test)]
    fn check_against_walk(&mut self, what: &str) -> Result<()> {
        // The walk is a check, not a change: what the cache kept is still
        // true after it (a production commit never walks), so it is put
        // back, and the tests see the cache as the service does.
        let names = core::mem::take(self.names.get_mut());
        // Nor does it mend what it reads (j116-mend-1): a damaged block
        // stays for the test to find.
        let mending = core::mem::replace(&mut self.mending, false);
        let result = self.check_against_walk_now(what);
        self.mending = mending;
        let kept = self.names.get_mut();
        let (hits, misses) = (kept.hits, kept.misses);
        *kept = names;
        kept.hits += hits;
        kept.misses += misses;
        result
    }

    #[cfg(test)]
    fn check_against_walk_now(&mut self, what: &str) -> Result<()> {
        // (Its rebuild's sweep may keep out blocks a production volume
        // would not have looked at now: put back after, as the map is.)
        let kept_out = self.kept_out.clone();
        let result = self.check_against_walk_inner(what);
        self.kept_out = kept_out;
        result
    }

    #[cfg(test)]
    fn check_against_walk_inner(&mut self, what: &str) -> Result<()> {
        let (used, count, fresh) = (self.used.clone(), self.used_count, self.fresh.clone());
        // (A check, not a commit's rebuild: a scrub under way is not told
        // to walk again for it.)
        let rewalk = self.scrub_log.as_ref().map(|log| log.rewalk);
        let walked = self.rebuild_free_map();
        if let (Some(log), Some(rewalk)) = (self.scrub_log.as_mut(), rewalk) {
            log.rewalk = rewalk;
        }
        if LEAKS.with(|leaks| leaks.get()) {
            // Damage still in the tree stops the walk: nothing to check.
            if walked.as_ref().is_err_and(damage) {
                (self.used, self.used_count, self.fresh) = (used, count, fresh);
                return Ok(());
            }
            walked?;
            assert!(self.used.within(&used), "{what}");
            (self.used, self.used_count) = (used, count);
        } else {
            walked?;
            assert!(used == self.used && count == self.used_count, "{what}");
        }
        Ok(())
    }

    // ---- committing -------------------------------------------------

    /// Publishes a new root with one block write, into the slot that is
    /// NOT live. Until it lands the volume reads as before; after it
    /// lands every change is visible at once.
    ///
    /// While holding, nothing is written: the new root is the pending
    /// one, which the next change builds on and `commit_held` publishes.
    ///
    /// With quotas (J117), what the change does to each owner's use is
    /// counted first - from the trees' difference, as the free map's - and
    /// a change that takes an owner past a limit is refused, nothing
    /// written; else the quotas' file goes into the tree with it.
    fn commit(&mut self, new_root: Ptr) -> Result<()> {
        // Inside a clone (snap-2): the clone's new root put in its entry,
        // and the whole volume's root committed. A clone is charged to no
        // one's quota: it is the snapshot's files, and their owners' use
        // was counted where they live.
        if let Some((entry_name, _, made)) = self.clone.clone() {
            // (When the clone was made stays in its entry.)
            let entry = DirEntry::new(&entry_name, new_root.0, made, TYPE_DIR).checked(new_root.1);
            let whole = self.rewrite_path_from(self.whole_root(), &[SNAPSHOTS_DIR], &entry_name, Some(entry))?;
            if self.holding {
                self.pending = Some(whole);
            } else {
                self.commit_as(whole, self.sb.version)?;
            }
            self.clone = Some((entry_name, new_root, made));
            return Ok(());
        }
        let (new_root, counted) = self.count_quotas(new_root)?;
        if self.holding {
            self.pending = Some(new_root);
            if counted.is_some() {
                self.quotas = counted;
            }
            return Ok(());
        }
        self.commit_as(new_root, self.sb.version)?;
        if counted.is_some() {
            self.quotas = counted;
        }
        #[cfg(test)]
        self.quotas_against_walk()?;
        Ok(())
    }

    /// (Tests: the quotas kept up to date are what a walk counts, and
    /// what the tree's file says.)
    #[cfg(test)]
    fn quotas_against_walk(&mut self) -> Result<()> {
        let Some(kept) = self.quotas.clone() else { return Ok(()) };
        let root = self.root();
        let counted = self.counted_quotas(kept.clone())?;
        if counted != kept {
            return Err(Error::Corrupt(format!("the quotas kept up to date, {kept:?}, are not the counted ones, {counted:?}")));
        }
        if self.stored_quotas(root)? != Some(kept) {
            return Err(Error::Corrupt("the quotas' file is not the quotas kept".into()));
        }
        Ok(())
    }

    /// The quotas after the change from the tree read as to `new_root`,
    /// and the tree with them: unchanged (None) if the change moves no
    /// owner's use. Error::Quota for an owner it takes past a limit.
    fn count_quotas(&mut self, new_root: Ptr) -> Result<(Ptr, Option<BTreeMap<u32, Quota>>)> {
        let Some(mut quotas) = self.quotas.clone().filter(|_| !self.repairing) else { return Ok((new_root, None)) };
        let mut delta = BTreeMap::new();
        self.usage_changes(Some(self.root()), Some(new_root), &mut delta)?;
        delta.retain(|_, &mut (blocks, files)| blocks != 0 || files != 0);
        if delta.is_empty() {
            return Ok((new_root, None));
        }
        for (&owner, &(blocks, files)) in &delta {
            let quota = quotas.entry(owner).or_default();
            quota.blocks = quota.blocks.saturating_add_signed(blocks);
            quota.files = quota.files.saturating_add_signed(files);
            // Only what grows is held to a limit: anything may shrink.
            if (blocks > 0 || files > 0) && quota.over() && !self.over_quota_allowed {
                return Err(Error::Quota(owner));
            }
        }
        quotas.retain(|_, q| *q != Quota::default());
        let root = self.store_quotas(new_root, &quotas)?;
        Ok((root, Some(quotas)))
    }

    /// Whether `owner` may use `blocks` and `files` more (unix-named-2):
    /// what `count_quotas` would say of a change that adds just that,
    /// asked before the change, where a raise of the version must not
    /// come first. Error::Quota if not.
    fn quota_allows(&self, owner: u32, blocks: u64, files: u64) -> Result<()> {
        if self.repairing || self.over_quota_allowed {
            return Ok(());
        }
        let Some(quota) = self.quotas.as_ref().and_then(|quotas| quotas.get(&owner)) else { return Ok(()) };
        let after = Quota { blocks: quota.blocks.saturating_add(blocks), files: quota.files.saturating_add(files), ..*quota };
        if after.over() {
            return Err(Error::Quota(owner));
        }
        Ok(())
    }

    /// The tree at `root` with the quotas' file saying `quotas`.
    fn store_quotas(&mut self, root: Ptr, quotas: &BTreeMap<u32, Quota>) -> Result<Ptr> {
        let entry = self.write_whole(QUOTAS_FILE, &quotas_to_bytes(quotas))?;
        self.rewrite_path_from(root, &[], QUOTAS_FILE, Some(entry))
    }

    /// The quotas the tree at `root` keeps, if its file reads as one.
    fn stored_quotas(&mut self, root: Ptr) -> Result<Option<BTreeMap<u32, Quota>>> {
        let Some(entry) = self.find_in(root, QUOTAS_FILE)? else { return Ok(None) };
        Ok(quotas_from_bytes(&self.read_whole(&entry)?))
    }

    /// What each owner uses changes from the tree `old` to `new` (either
    /// may be none: a whole tree counted, or uncounted), added to
    /// `delta`: blocks and files. Only the directories whose blocks
    /// differ are read, as `changed_blocks` does - and a directory that
    /// moved whole is not counted out and in again. The snapshots, the
    /// indexes and the quotas' own file are charged to no one.
    fn usage_changes(&mut self, old: Option<Ptr>, new: Option<Ptr>, delta: &mut BTreeMap<u32, (i64, i64)>) -> Result<()> {
        // Whole directories gone and come: counted at the end, those in
        // both (moved) left out.
        let mut gone_dirs: Vec<(Ptr, usize)> = Vec::new();
        let mut came_dirs: Vec<(Ptr, usize)> = Vec::new();
        let mut pairs = vec![(old, new, 0usize)];
        while let Some((old, new, depth)) = pairs.pop() {
            if old.map(|p| p.0) == new.map(|p| p.0) {
                continue;
            }
            if depth > MAX_DEPTH {
                return Err(Error::Corrupt(format!("directories nest deeper than {MAX_DEPTH}")));
            }
            let mut before = BTreeMap::new();
            if let Some(old) = old {
                for entry in self.entries(old)?.into_iter().filter(|e| e.inode != 0) {
                    before.insert(entry.name, entry);
                }
            }
            let after = match new {
                Some(new) => self.entries(new)?.into_iter().filter(|e| e.inode != 0).collect(),
                None => Vec::new(),
            };
            let skip = |entry: &DirEntry| depth == 0 && [INDEX_DIR, SNAPSHOTS_DIR, QUOTAS_FILE, WIPE_OWED_FILE, RESEAL_OWED_FILE].iter().any(|name| entry.is_named(name));
            for entry in after {
                let old = before.remove(&entry.name);
                if skip(&entry) {
                    continue;
                }
                match old {
                    Some(old) if old.inode == entry.inode && old.check == entry.check && old.kind == entry.kind => {}
                    Some(old) if old.kind == TYPE_DIR && entry.kind == TYPE_DIR => {
                        pairs.push((Some((old.inode, old.check)), Some((entry.inode, entry.check)), depth + 1));
                    }
                    old => {
                        if let Some(old) = old {
                            self.charge_entry(&old, -1, depth, delta, &mut gone_dirs)?;
                        }
                        self.charge_entry(&entry, 1, depth, delta, &mut came_dirs)?;
                    }
                }
            }
            for old in before.into_values() {
                if !skip(&old) {
                    self.charge_entry(&old, -1, depth, delta, &mut gone_dirs)?;
                }
            }
        }
        // A directory both gone and come is one moved: no change.
        let came: BTreeSet<u32> = came_dirs.iter().map(|d| d.0 .0).collect();
        let gone: BTreeSet<u32> = gone_dirs.iter().map(|d| d.0 .0).collect();
        for (dirs, sign, other) in [(gone_dirs, -1, &came), (came_dirs, 1, &gone)] {
            for (dir, depth) in dirs.into_iter().filter(|d| !other.contains(&d.0 .0)) {
                let (old, new) = if sign < 0 { (Some(dir), None) } else { (None, Some(dir)) };
                self.usage_changes_below(old, new, depth + 1, delta)?;
            }
        }
        Ok(())
    }

    /// `usage_changes` for a directory gone or come whole, at `depth`.
    fn usage_changes_below(&mut self, old: Option<Ptr>, new: Option<Ptr>, depth: usize, delta: &mut BTreeMap<u32, (i64, i64)>) -> Result<()> {
        let mut to_visit = vec![(old.or(new).expect("one of them"), depth)];
        let sign = if old.is_some() { -1 } else { 1 };
        while let Some((dir, depth)) = to_visit.pop() {
            if depth > MAX_DEPTH {
                return Err(Error::Corrupt(format!("directories nest deeper than {MAX_DEPTH}")));
            }
            for entry in self.entries(dir)?.into_iter().filter(|e| e.inode != 0) {
                if entry.kind == TYPE_DIR {
                    to_visit.push(((entry.inode, entry.check), depth + 1));
                } else {
                    self.charge_entry(&entry, sign, depth, delta, &mut Vec::new())?;
                }
            }
        }
        Ok(())
    }

    /// One entry's charge, `sign` times, into `delta`: a file's or a
    /// symbolic link's (its inode read); a directory put on `dirs`, to
    /// be counted whole; a linked name nothing (the inode table's entry
    /// is charged). An inode that cannot be read, being damaged, is
    /// charged nothing: what it used is not known, and a check counts
    /// again.
    fn charge_entry(&mut self, entry: &DirEntry, sign: i64, depth: usize, delta: &mut BTreeMap<u32, (i64, i64)>, dirs: &mut Vec<(Ptr, usize)>) -> Result<()> {
        match entry.kind {
            TYPE_DIR => dirs.push(((entry.inode, entry.check), depth)),
            TYPE_FILE | TYPE_SYMLINK | TYPE_SOCKET => match self.read_inode((entry.inode, entry.check)) {
                Ok(inode) => {
                    let attribute_blocks = self.attribute_blocks(inode.attributes)?.len() as u64;
                    let (owner, blocks) = inode.charge(attribute_blocks);
                    let use_ = delta.entry(owner).or_default();
                    use_.0 += sign * blocks as i64;
                    use_.1 += sign;
                }
                Err(error) if damage(&error) => {}
                Err(error) => return Err(error),
            },
            _ => {}
        }
        Ok(())
    }

    /// What each owner uses in the tree at `root`, counted whole.
    fn usage_of(&mut self, root: Ptr) -> Result<BTreeMap<u32, (u64, u64)>> {
        let mut delta = BTreeMap::new();
        self.usage_changes(None, Some(root), &mut delta)?;
        Ok(delta.into_iter().map(|(owner, (blocks, files))| (owner, (blocks.max(0) as u64, files.max(0) as u64))).collect())
    }

    /// Sets owner `owner`'s limits (J117): at most `blocks` blocks and
    /// `files` files (0: no limit). The first quota raises the volume to
    /// 18 and counts what every owner uses, walking the tree once; from
    /// then on every commit keeps the counts. A limit below what the
    /// owner uses already is set: it can only shrink until under it.
    pub fn set_quota(&mut self, owner: u32, blocks: u64, files: u64) -> Result<()> {
        self.allow_checksums()?;
        self.raise_version(VERSION_QUOTAS)?;
        self.commit_held_first()?;
        let first = self.quotas.is_none();
        let mut quotas = match self.quotas.clone() {
            Some(quotas) => quotas,
            None => self.counted_quotas(BTreeMap::new())?,
        };
        let quota = quotas.entry(owner).or_default();
        (quota.block_limit, quota.file_limit) = (blocks, files);
        // (An owner with no limits and nothing is kept by no one.)
        quotas.retain(|_, q| *q != Quota::default());
        let before = self.quotas.replace(quotas.clone());
        let result = self.change(|v| {
            let root = v.store_quotas(v.root(), &quotas)?;
            v.commit_as(root, v.sb.version)
        });
        if result.is_err() {
            self.quotas = before;
        } else if first {
            // The other slot too says quotas, as raising does.
            self.commit_as(self.committed_root(), self.sb.version)?;
        }
        result
    }

    /// The quotas: each owner with a limit or anything charged, its
    /// limits and use. None: the volume keeps none.
    pub fn quotas(&self) -> Option<&BTreeMap<u32, Quota>> {
        self.quotas.as_ref()
    }

    /// The limits of `limits`, with what each owner uses in the tree
    /// read as, counted whole.
    fn counted_quotas(&mut self, limits: BTreeMap<u32, Quota>) -> Result<BTreeMap<u32, Quota>> {
        let root = self.root();
        let usage = self.usage_of(root)?;
        let mut quotas: BTreeMap<u32, Quota> = limits.into_iter().map(|(owner, q)| (owner, Quota { blocks: 0, files: 0, ..q })).collect();
        for (owner, (blocks, files)) in usage {
            let quota = quotas.entry(owner).or_default();
            (quota.blocks, quota.files) = (blocks, files);
        }
        quotas.retain(|_, q| *q != Quota::default());
        Ok(quotas)
    }

    /// What every owner uses counted again from the tree, the limits
    /// kept, and written (check's repair, J117). Nothing on a volume
    /// without quotas.
    pub fn recount_quotas(&mut self) -> Result<()> {
        if !self.quotas_on() {
            return Ok(());
        }
        let root = self.root();
        let limits = self.stored_quotas(root).ok().flatten().or_else(|| self.quotas.clone()).unwrap_or_default();
        let quotas = self.counted_quotas(limits)?;
        let before = self.quotas.replace(quotas.clone());
        let result = self.change(|v| {
            let root = v.store_quotas(v.root(), &quotas)?;
            v.commit_as(root, v.sb.version)
        });
        if result.is_err() {
            self.quotas = before;
        }
        result
    }

    /// Compression allowed (J117): the volume raised to 18 and its
    /// feature bit in both slots - two commits, the tree unchanged -
    /// before any cluster is written compressed.
    fn allow_compression(&mut self) -> Result<()> {
        if self.compression {
            return Ok(());
        }
        self.allow_checksums()?;
        self.raise_version(VERSION_QUOTAS)?;
        self.commit_held_first()?;
        self.compression = true;
        let result = self.commit_as(self.committed_root(), self.sb.version).and_then(|()| self.commit_as(self.committed_root(), self.sb.version));
        if result.is_err() && self.sb.features() & FEATURE_COMPRESSION == 0 {
            self.compression = false;
        }
        result
    }

    /// The file at `path` compressed (J117): COMPRESS_ATTRIBUTE set, and
    /// its data written again, a cluster at a time - two commits. Its
    /// blocks saved: what it took before less what it takes now.
    pub fn compress_file(&mut self, path: &str) -> Result<i64> {
        self.set_attribute(path, Attribute::new(COMPRESS_ATTRIBUTE, crate::format::attribute_type::RAW, b""))?;
        let file = self.lookup(path)?;
        let before = self.used_count;
        let data = self.read_all(&file)?;
        if !data.is_empty() {
            self.write_at(path, 0, &data)?;
        }
        Ok(i64::from(before) - i64::from(self.used_count))
    }

    /// Small files kept in their inodes (inline-1): the volume raised to
    /// 19 and the feature bit in both slots - two commits, the tree
    /// unchanged - before any inline inode is written. Done once; asked
    /// for, or by the first small write where `set_inline_raise` allows.
    pub fn allow_inline(&mut self) -> Result<()> {
        if self.inline {
            return Ok(());
        }
        self.allow_checksums()?;
        self.raise_version(VERSION_INLINE)?;
        self.commit_held_first()?;
        self.inline = true;
        let result = self.commit_as(self.committed_root(), self.sb.version).and_then(|()| self.commit_as(self.committed_root(), self.sb.version));
        if result.is_err() && self.sb.features() & FEATURE_INLINE == 0 {
            self.inline = false;
        }
        result
    }

    /// The volume's id (version 20, volid-1), if it has one.
    pub fn volume_id(&self) -> Option<[u8; VOLUME_ID_SIZE]> {
        self.sb.volume_id()
    }

    /// The volume's id made `id` (volid-1): the volume raised to 20 and
    /// the id in both slots - two commits, the tree unchanged, as every
    /// raise. One it had is replaced (`tfstool clone-id`: a copy told
    /// apart on purpose). All zeros is no id: BadSize.
    pub fn set_volume_id(&mut self, id: [u8; VOLUME_ID_SIZE]) -> Result<()> {
        if id == [0; VOLUME_ID_SIZE] {
            return Err(Error::BadSize);
        }
        if self.encrypted() {
            return Err(Error::Encrypted("its volume id binds every block's seal: it is not changed"));
        }
        self.giving_id = true;
        let result = (|| {
            self.allow_checksums()?;
            self.raise_version(VERSION_VOLUME_ID)?;
            self.commit_held_first()?;
            let before = self.sb.volume_id;
            self.sb.volume_id = id;
            let result = self.commit_as(self.committed_root(), self.sb.version).and_then(|()| self.commit_as(self.committed_root(), self.sb.version));
            if result.is_err() && self.sb.volume_id() != Some(id) {
                self.sb.volume_id = before;
            }
            result
        })();
        self.giving_id = false;
        result
    }

    /// Where a volume without an id gets one, at its first change (the
    /// file service: TheTaaJ's random source). Nothing is written now: a
    /// volume only mounted, or only read, keeps its version byte for byte.
    pub fn set_volume_id_source(&mut self, source: fn() -> [u8; VOLUME_ID_SIZE]) {
        self.id_source = Some(source);
    }

    /// Before a change: a volume with no id given one, if it may be
    /// (`set_volume_id_source`), in commits of its own before the change's
    /// - raise_version's way: a power cut leaves no id, or the id and not
    /// the change.
    fn id_first_use(&mut self) -> Result<()> {
        if self.giving_id || self.repairing || self.sb.volume_id().is_some() {
            return Ok(());
        }
        let Some(source) = self.id_source else { return Ok(()) };
        // A source that gave nothing (all zeros: no random bytes to be
        // had) gives no id this time; the change is not refused for it.
        match source() {
            [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] => Ok(()),
            id => self.set_volume_id(id),
        }
    }

    /// Whether a file of `size` bytes is kept in its inode: on a volume
    /// that allows it, every file of at most INLINE_MAX.
    fn inlined(&self, size: u64) -> bool {
        self.inline && size <= INLINE_MAX as u64
    }

    /// Whether the first write that would keep a file in its inode may
    /// raise a volume below 19 for it (the file service: yes; the host's
    /// tool, which never raises a version on its own: no). Nothing is
    /// written now: a volume only mounted, or only read, keeps its
    /// version byte for byte.
    pub fn set_inline_raise(&mut self, on: bool) {
        self.inline_raise = on;
    }

    /// Whether the first change may raise the volume to 22 (j115-3), so
    /// that each commit's superblock goes to the disk with its tree, in
    /// one flush, with a record of what it wrote (`CommitRecord`). The
    /// file service: yes. Nothing is written now. An encrypted volume is
    /// not raised: its device flushes before each superblock anyway.
    pub fn set_record_raise(&mut self, on: bool) {
        self.record_raise = on;
    }

    /// Before a change: the volume raised to 22 if `set_record_raise`
    /// allows it - in commits of its own before the change's, as
    /// `raise_version` does. Only a volume already of version 8 in both
    /// slots: one that keeps its free map on the disk (the record lists
    /// the blocks that map keeps used), and whose blocks are written
    /// with checks (the record lists them) - not one raised past 8 by
    /// this, which would change how every block after is laid out.
    fn record_first_use(&mut self) -> Result<()> {
        if !self.record_raise || self.repairing || self.encrypted() || self.lowest >= VERSION_RECORD || self.lowest < VERSION_CHECKSUMS {
            return Ok(());
        }
        self.raise_version(VERSION_RECORD)
    }

    /// Makes the volume one of version 22 now (j115-3; see
    /// `set_record_raise`).
    pub fn allow_records(&mut self) -> Result<()> {
        if self.encrypted() {
            return Ok(());
        }
        self.raise_version(VERSION_RECORD)
    }

    /// Before a change that leaves a file of `size` bytes: the volume
    /// raised to 19, if that file would be kept in its inode and the
    /// volume may be raised for it (`set_inline_raise`). Its own commits,
    /// before the change's (`raise_version`'s way: a power cut leaves the
    /// volume as it was or raised, and the change not made).
    fn inline_first_use(&mut self, size: u64) -> Result<()> {
        if !self.inline && self.inline_raise && size <= INLINE_MAX as u64 {
            self.allow_inline()?;
        }
        Ok(())
    }

    /// A version-19 inode holding the file's bytes, `data` (at most
    /// INLINE_MAX), and no blocks: as `write_inode8`, the owner, group,
    /// mode, names and attributes of `old`; changed now.
    fn write_inline(&mut self, data: &[u8], old: Option<&Inode>) -> Result<Ptr> {
        let time = self.time_now();
        let stamp = self.next_stamp();
        let old = old.filter(|inode| inode.is_v8());
        let mut meta = old.map_or(Meta::new(MODE_FILE), |inode| inode.meta);
        meta.changed = time;
        let links = old.map_or(1, |inode| inode.links);
        let attributes = old.map_or((0, 0), |inode| inode.attributes);
        let inode = Inode { links, attributes, inline: Some(data.to_vec()), depth: INLINE_DEPTH, ..Inode::new8(data.len() as u64, TYPE_FILE, 0, 0, Vec::new(), meta, stamp, time) };
        self.write_meta(&inode.to_block())
    }

    /// The data blocks of the file of `inode`, for a change that leaves
    /// it bigger than an inode holds: an inline file's bytes written out
    /// to blocks first (a block of zeros a hole), others' as they are.
    fn file_blocks_out(&mut self, inode: &Inode, key: u16) -> Result<Vec<Ptr>> {
        let Some(data) = &inode.inline else { return self.file_blocks(inode) };
        let mut blocks = Vec::with_capacity(data.len().div_ceil(BLOCK_SIZE));
        for chunk in data.chunks(BLOCK_SIZE) {
            if chunk.iter().all(|&b| b == 0) {
                blocks.push((0, 0));
                continue;
            }
            let mut block = empty_block();
            block[..chunk.len()].copy_from_slice(chunk);
            blocks.push(self.write_data(&block, key)?);
        }
        Ok(blocks)
    }

    /// The first `length` bytes of the file `file`, zeros past its end
    /// (inline-1: what a file kept in its inode starts from).
    fn file_head(&mut self, file: &FileInfo, length: u64) -> Result<Vec<u8>> {
        let mut data = vec![0u8; length as usize];
        let wanted = length.min(file.size) as usize;
        if wanted > 0 {
            self.read_file(file, 0, &mut data[..wanted])?;
        }
        Ok(data)
    }

    /// Whether data written to the file of `inode` is compressed: it has
    /// COMPRESS_ATTRIBUTE, on a volume that allows it.
    fn wants_compression(&mut self, inode: &Inode) -> Result<bool> {
        Ok(self.compression && self.attributes_of(inode)?.iter().any(|a| a.name == COMPRESS_ATTRIBUTE))
    }

    /// The bytes of a cluster whose slots are `slots`: as many blocks'
    /// worth, decompressed or read block by block, holes zeros.
    fn cluster_bytes(&mut self, slots: &[Ptr]) -> Result<Vec<u8>> {
        let mut out = vec![0u8; slots.len() * BLOCK_SIZE];
        if let Some(m) = compressed_in(slots) {
            let data = self.read_stream(&slots[..m], slots.len())?;
            out[..data.len()].copy_from_slice(&data);
            return Ok(out);
        }
        for (i, &pointer) in slots.iter().enumerate() {
            if pointer.0 != 0 {
                let block = self.read_checked(pointer)?;
                out[i * BLOCK_SIZE..(i + 1) * BLOCK_SIZE].copy_from_slice(&block);
            }
        }
        Ok(out)
    }

    /// What the compressed stream in `blocks` makes, a cluster of at
    /// most `slots` blocks.
    fn read_stream(&self, blocks: &[Ptr], slots: usize) -> Result<Vec<u8>> {
        let mut raw = Vec::with_capacity(blocks.len() * BLOCK_SIZE);
        for &pointer in blocks {
            if pointer.0 == 0 {
                return Err(Error::Corrupt("a compressed cluster names no block".into()));
            }
            raw.extend_from_slice(&self.read_checked(pointer)?);
        }
        cluster_stream(&raw, slots).map_err(Error::Corrupt)
    }

    /// A cluster's `data`, whole blocks, written: compressed if `compress`
    /// and that saves a block at least; else block by block, a block of
    /// zeros a hole. Its slots.
    fn store_cluster(&mut self, data: &[u8], compress: bool, key: u16) -> Result<Vec<Ptr>> {
        let slots = data.len() / BLOCK_SIZE;
        if compress && data.iter().any(|&b| b != 0) {
            if let Some(raw) = cluster_packed(data, slots) {
                let mut out = Vec::with_capacity(slots);
                for chunk in raw.chunks(BLOCK_SIZE) {
                    let mut block = empty_block();
                    block.copy_from_slice(chunk);
                    out.push(self.write_data(&block, key)?);
                }
                let m = out.len();
                out.resize(slots, marker(m));
                return Ok(out);
            }
        }
        let mut out = Vec::with_capacity(slots);
        for chunk in data.chunks(BLOCK_SIZE) {
            if chunk.iter().all(|&b| b == 0) {
                out.push((0, 0));
            } else {
                let mut block = empty_block();
                block.copy_from_slice(chunk);
                out.push(self.write_data(&block, key)?);
            }
        }
        Ok(out)
    }

    /// `data` written at `offset` into a file whose data blocks are
    /// `blocks`, on a volume that allows compression: cluster by cluster.
    /// A cluster neither compressed nor to be is written block by block,
    /// as anywhere else; one that is, or is to be, is read whole,
    /// changed, and written again whole. So is a compressed cluster at
    /// the old end that the file now grows past: its markers stay last
    /// in it, which is how it is known.
    fn write_clusters(&mut self, blocks: &mut Vec<Ptr>, offset: u64, data: &[u8], compress: bool, key: u16) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        let block = BLOCK_SIZE as u64;
        let end = offset + data.len() as u64;
        let old_count = blocks.len();
        let new_count = old_count.max(end.div_ceil(block) as usize);
        let first = (offset / block) as usize / CLUSTER_BLOCKS;
        let last = ((end - 1) / block) as usize / CLUSTER_BLOCKS;
        let mut touched: BTreeSet<usize> = (first..=last).collect();
        if new_count > old_count && old_count > 0 {
            let c = (old_count - 1) / CLUSTER_BLOCKS;
            if compressed_in(&blocks[cluster_range(c, old_count)]).is_some() {
                touched.insert(c);
            }
        }
        blocks.resize(new_count, (0, 0));
        for c in touched {
            let old_range = cluster_range(c, old_count);
            let range = cluster_range(c, new_count);
            let was = compressed_in(&blocks[old_range.clone()]);
            let from = (range.start * BLOCK_SIZE) as u64;
            let (start, stop) = (offset.max(from), end.min((range.end * BLOCK_SIZE) as u64));
            if was.is_none() && !compress {
                for i in range {
                    let at = (i * BLOCK_SIZE) as u64;
                    let (s, e) = (start.max(at), stop.min(at + block));
                    if s >= e {
                        continue;
                    }
                    let mut new = if blocks[i].0 != 0 { self.read_checked(blocks[i])? } else { empty_block() };
                    new[(s - at) as usize..(e - at) as usize].copy_from_slice(&data[(s - offset) as usize..(e - offset) as usize]);
                    blocks[i] = self.write_data(&new, key)?;
                }
                continue;
            }
            let mut bytes = self.cluster_bytes(&blocks[old_range])?;
            bytes.resize(range.len() * BLOCK_SIZE, 0);
            if start < stop {
                bytes[(start - from) as usize..(stop - from) as usize].copy_from_slice(&data[(start - offset) as usize..(stop - offset) as usize]);
            }
            let new = self.store_cluster(&bytes, compress, key)?;
            blocks[range].copy_from_slice(&new);
        }
        Ok(())
    }

    /// Whether the superblock says quotas.
    fn quotas_on(&self) -> bool {
        self.sb.features() & FEATURE_QUOTAS != 0
    }

    /// The quotas as the tree read as keeps them, after a mount or a
    /// failed commit: its file, or - unreadable - counted again, with no
    /// limits known.
    fn load_quotas(&mut self) -> Result<()> {
        self.quotas = None;
        if self.quotas_on() {
            let root = self.root();
            let stored = match self.stored_quotas(root) {
                Ok(Some(quotas)) => quotas,
                _ => self.counted_quotas(BTreeMap::new())?,
            };
            self.quotas = Some(stored);
        }
        Ok(())
    }

    /// The root of the tree the volume reads as: the pending one while
    /// changes are held, else the committed one - or, inside `in_clone`,
    /// the clone's (snap-2).
    fn root(&self) -> Ptr {
        match &self.clone {
            Some((_, root, _)) => *root,
            None => self.whole_root(),
        }
    }

    /// The root of the whole volume, clones and all: the pending one
    /// while changes are held, else the committed one.
    fn whole_root(&self) -> Ptr {
        self.pending.unwrap_or(self.committed_root())
    }

    /// From now until `commit_held`, changes are not committed one by
    /// one: they wait, and go to the disk together (J71). Each still
    /// fails or succeeds alone, as without holding - a change that fails
    /// leaves the ones before it - but none is on the disk until
    /// `commit_held` says so.
    pub fn hold(&mut self) {
        self.holding = true;
    }

    /// Commits what was changed since `hold`, if anything: one
    /// superblock for all of it. Holding ends either way. If the commit
    /// fails, none of the held changes is on the disk, and the volume is
    /// as it was before the first: they are gone, and every request that
    /// made one must be told so.
    pub fn commit_held(&mut self) -> Result<()> {
        self.holding = false;
        let pending = self.pending.take();
        if let Some(error) = self.lost.take() {
            // What was held before the failure is gone, and what came
            // after it was built on that: none of it is committed.
            if pending.is_some() {
                self.names.get_mut().forget(); // the held tree's blocks are free again, even if the rebuild fails
                let _ = self.rebuild_free_map();
                let _ = self.load_quotas();
            }
            return Err(error);
        }
        let Some(root) = pending else {
            return Ok(());
        };
        if let Err(error) = self.commit_as(root, self.sb.version) {
            // The committed tree is the old one: what only the held
            // changes reached is free again, and its quotas are the ones.
            self.names.get_mut().forget(); // even if the rebuild below fails
            let _ = self.rebuild_free_map();
            let _ = self.load_quotas();
            return Err(error);
        }
        Ok(())
    }

    /// Whether changes made since `hold` are waiting for `commit_held`.
    pub fn has_held_changes(&self) -> bool {
        self.pending.is_some()
    }

    /// How many blocks the changes held since `hold` were given
    /// (write-batch-1): every block handed out since the last commit,
    /// those a later held change dropped again included - so a measure
    /// both of what a commit will write and of the space held back from
    /// the tree before it, whose blocks the held changes replace. 0 with
    /// nothing held.
    pub fn held_blocks(&self) -> usize {
        if self.pending.is_some() {
            self.fresh.len()
        } else {
            0
        }
    }

    /// The same, saying which version of the format the volume now is.
    ///
    /// Discarding (J117): the blocks this commit frees are remembered,
    /// and the ones commits before it freed are told to the device - once
    /// this commit is on the medium, and only those still free. Not this
    /// commit's own: until the next one, the other superblock slot still
    /// names the tree before, which `check::repair` falls back to.
    ///
    /// They are told together, once `discard_batch` blocks wait (j117-batch-1):
    /// a commit that frees a few blocks - a file removed - paid a request
    /// of its own to the disk for them, ~50 us of a remove's ~390 on
    /// TheTaaJ, and making files sent none at all (what a commit frees,
    /// the next takes again). Waiting longer is as safe. After this commit
    /// the slots name its tree and the one before; every block that tree
    /// reaches is marked used until a commit drops it (`update_free_map`,
    /// and a rebuild walks the committed tree), so those of its blocks
    /// free now are exactly the ones this commit freed - which wait
    /// another round. Any other block waiting and free now is in neither
    /// tree; one given out since is used, and left out.
    fn commit_as(&mut self, new_root: Ptr, version: u32) -> Result<()> {
        let before = self.discarding.then(|| self.used.clone());
        self.commit_now(new_root, version)?;
        if let Some(before) = before {
            let freed = self.used.freed_since(&before);
            let told = core::mem::replace(&mut self.freed, freed);
            self.waiting.extend(told);
            if self.discard_later {
                // Told when idle; only past the most, here (see
                // DISCARD_WAITING_MOST). Each call takes at least one
                // block out of `waiting`, so this ends.
                while self.waiting.len() > self.discard_most {
                    self.discard_waiting(1);
                }
            } else if self.waiting.len() >= self.discard_batch {
                let waiting = core::mem::take(&mut self.waiting);
                let fallback: BTreeSet<u32> = self.freed.iter().copied().collect();
                self.discard_free(waiting.into_iter().filter(|n| !fallback.contains(n)));
            }
        }
        Ok(())
    }

    /// How many blocks freed wait before they are told to the device
    /// together (J117; DISCARD_BATCH unless set): 1 tells them at the
    /// first commit they may be.
    pub fn set_discard_batch(&mut self, blocks: usize) {
        self.discard_batch = blocks.max(1);
    }

    /// Whether the blocks that wait are told only by `discard_waiting`
    /// (j115-commit-2), and by a commit only past DISCARD_WAITING_MOST -
    /// for an owner that calls it when idle. A small file made or
    /// removed on TheTaaJ paid about one DISCARD request in its commit,
    /// 90-120 us of ~500 (journal j115-files-1): the holes a commit
    /// leaves are single blocks, a request each. Told later, while
    /// nothing is asked, they cost no request its time, and the holes of
    /// many commits side by side go as one run.
    pub fn set_discard_later(&mut self, on: bool) {
        self.discard_later = on;
    }

    /// Whether blocks wait to be told (`discard_waiting`).
    pub fn discards_waiting(&self) -> bool {
        self.discarding && !self.waiting.is_empty()
    }

    /// Up to `runs` runs of the blocks that wait told to the device, the
    /// lowest first; how many blocks were told. Called while the volume
    /// is idle (j115-commit-2), or by a commit past DISCARD_WAITING_MOST.
    ///
    /// Why it is safe at any time between commits (the same rule as
    /// `commit_as`'s): a block waits only once a commit after the one
    /// that freed it is on the medium (`commit_as` moves the last
    /// commit's frees here only at the next commit, and every commit
    /// flushes its superblock before it returns). The two slots then name
    /// that later commit's tree and the one before it, and neither
    /// reaches the block - unless it was given out again since, and then
    /// it is used now, or freed again by the last commit (`freed`, the
    /// tree before still has it): both are left out here, as `commit_as`
    /// leaves them out. A committed tree's block is marked free only by
    /// the commit that drops it (`update_free_map`); one a change not yet
    /// committed gave out and dropped again is in no committed tree.
    /// Nothing is told while changes are held: what they wrote is not yet
    /// on the medium. A commit that fails forgets what waits
    /// (`commit_now`): its superblock may have landed, its tree using
    /// blocks that waited - they are not told then (a whole-volume trim,
    /// `trim`, tells what is free later).
    pub fn discard_waiting(&mut self, runs: usize) -> u32 {
        if !self.discarding || self.holding || self.pending.is_some() {
            return 0;
        }
        let fallback: BTreeSet<u32> = self.freed.iter().copied().collect();
        let mut told = 0;
        for _ in 0..runs {
            let mut run: Option<(u32, u32)> = None;
            while let Some(&n) = self.waiting.first() {
                let may = n >= FIRST_DATA && self.used.get(n as usize) == Some(false) && !fallback.contains(&n);
                match run {
                    // Not to be told: dropped (a block freed again is
                    // in `freed`, and waits again from the next commit).
                    None if !may => {}
                    None => run = Some((n, 1)),
                    Some((first, count)) if may && first + count == n => run = Some((first, count + 1)),
                    Some(_) => break,
                }
                self.waiting.pop_first();
            }
            let Some((first, count)) = run else { break };
            if self.device.discard(first, count).is_ok() {
                told += count;
            }
        }
        told
    }

    /// Writes zeroes over the blocks of `blocks` that are free (a wipe's
    /// step, k184-rest-1), and makes the device keep them: how many. A
    /// write that fails is an error - unlike a discard, the wipe is asked
    /// to have happened.
    fn zero_free(&mut self, blocks: impl Iterator<Item = u32>) -> Result<u32> {
        let zero = empty_block();
        let mut written = 0;
        for number in blocks {
            if number >= FIRST_DATA && self.used.get(number as usize) == Some(false) {
                self.device.write_block(number, &zero)?;
                written += 1;
            }
        }
        if written > 0 {
            self.device.flush()?;
        }
        Ok(written)
    }

    /// Tells the device the blocks of `blocks` (in order) that are free,
    /// in runs. A discard that fails is no error: it was a hint, and the
    /// commit before it is on the medium already.
    fn discard_free(&mut self, blocks: impl Iterator<Item = u32>) -> u32 {
        let mut told = 0;
        let mut run: Option<(u32, u32)> = None;
        for number in blocks.map(Some).chain(core::iter::once(None)) {
            let free = number.filter(|&n| n >= FIRST_DATA && self.used.get(n as usize) == Some(false));
            match (run, free) {
                (Some((first, count)), Some(n)) if first + count == n => run = Some((first, count + 1)),
                (current, next) => {
                    if let Some((first, count)) = current {
                        if self.device.discard(first, count).is_ok() {
                            told += count;
                        }
                    }
                    run = next.map(|n| (n, 1));
                }
            }
        }
        told
    }

    /// Whether the blocks each commit frees are told to the device
    /// (J117: an SSD's TRIM). Off at first: a device that cannot would
    /// only be asked for nothing.
    pub fn set_discard(&mut self, on: bool) {
        self.discarding = on;
        self.freed.clear();
        self.waiting.clear();
    }

    /// Every free block told to the device (J117, `fstrim`'s pass), but
    /// those the tree of the other superblock slot reaches - the tree
    /// before the last commit, which `check::repair` falls back to (see
    /// `commit_as`). How many were told.
    pub fn trim(&mut self) -> Result<u32> {
        let mut trim = self.trim_start()?;
        while !self.trim_step(&mut trim, u32::MAX)? {}
        Ok(trim.told)
    }

    /// A whole-volume trim begun (fstools-1: the file service's TRIM, in
    /// steps between other requests): the other slot's tree walked once.
    pub fn trim_start(&mut self) -> Result<Trim> {
        if self.encrypted() && !self.device.discards() {
            return Err(Error::Encrypted("TRIM is off: it would show which blocks are free (turned on when the volume is opened)"));
        }
        self.commit_held_first()?;
        Ok(Trim { next: FIRST_DATA, generation: self.sb.generation, older: self.older_tree(), told: 0, zeroes: false })
    }

    /// The free space wiped (k184-rest-1, K184): every free block written
    /// with zeroes, in steps as a trim's (`trim_step`). For what a file
    /// removed leaves - a key file, say, taken into the key ring and then
    /// removed (tfs-crypt-4's limit). Copy-on-write leaves more than the
    /// file's last blocks: each change to it, or to the directory block a
    /// small one is kept in, left an older copy in a block freed since.
    /// Every one of those is free space, so all of it is written over.
    ///
    /// The tree is committed once more first (`commit_superblock`), so
    /// that neither superblock slot names a tree from before the removal:
    /// a trim leaves the other slot's tree alone, as `check::repair` may
    /// go back to it, and that tree would still reach the file. What a
    /// snapshot reaches is not free, and stays.
    ///
    /// Not on an encrypted volume: its free blocks hold only what was
    /// sealed under its key, and are written through the seal tree.
    pub fn wipe_start(&mut self) -> Result<Trim> {
        if self.encrypted() {
            return Err(Error::Encrypted("its free blocks hold only what was sealed with its key: there is nothing readable to wipe"));
        }
        self.commit_superblock()?;
        Ok(Trim { next: FIRST_DATA, generation: self.sb.generation, older: self.older_tree(), told: 0, zeroes: true })
    }

    /// The free space wiped whole (`wipe_start`, then every step): how
    /// many blocks were written with zeroes.
    pub fn wipe(&mut self) -> Result<u32> {
        let mut wipe = self.wipe_start()?;
        while !self.trim_step(&mut wipe, u32::MAX)? {}
        Ok(wipe.told)
    }

    /// A key file removed and its bytes wiped (k184-rest-4, K184): for
    /// key material only - a key taken into the key ring, a retired
    /// user's key - since it writes over all the free space (`wipe`),
    /// the one way to reach the older copies copy-on-write left.
    ///
    /// Crash-safe by a record: the record (`WIPE_OWED_FILE`) and the
    /// removal go to the disk in one commit, or neither does (a failure
    /// of either drops both). After a crash there is either the key file
    /// still, whole, or the record, and `wipe_owed` (or its steps,
    /// `wipe_owed_start`) wipes again. The record goes once the wipe is
    /// done. Both it and the removal may take what a full volume keeps
    /// for removals.
    ///
    /// What it did (`Wiped`): on an encrypted volume the removal only;
    /// where a snapshot or another name of the file still reaches its
    /// bytes, the wipe cannot reach them, and it says so. Refused inside
    /// a clone: the record is the whole volume's. A caller holding
    /// changes (J71) has those committed first, and still holds after.
    pub fn delete_wiped(&mut self, path: &str) -> Result<Wiped> {
        self.not_in_clone()?;
        if self.encrypted() {
            self.delete(path)?;
            return Ok(Wiped::Sealed);
        }
        self.commit_held_first()?;
        let was_holding = core::mem::replace(&mut self.holding, false);
        let result = self.delete_wiped_now(path).and_then(|still_reached| {
            let wiped = self.wipe_owed()?.unwrap_or(0);
            Ok(if still_reached { Wiped::StillReached(wiped) } else { Wiped::Blocks(wiped) })
        });
        self.holding = was_holding;
        result
    }

    /// `delete_wiped`'s first half (k184-wipe-1): the removal and the
    /// record committed together, the wipe left owed - for a caller that
    /// steps it between other work (`wipe_owed_start`, then `trim_step`
    /// and `wipe_owed_end`): the file service, for `rm --wipe`. After it,
    /// a crash leaves the record, and the next mount wipes. The same
    /// refusals, and the same holding kept, as `delete_wiped`.
    pub fn delete_wiped_begin(&mut self, path: &str) -> Result<WipeBegun> {
        self.not_in_clone()?;
        if self.encrypted() {
            self.delete(path)?;
            return Ok(WipeBegun::Sealed);
        }
        self.commit_held_first()?;
        let was_holding = core::mem::replace(&mut self.holding, false);
        let result = self.delete_wiped_now(path);
        self.holding = was_holding;
        result.map(|still_reached| WipeBegun::Owed { still_reached })
    }

    /// The removal and the record in one commit: whether another name of
    /// the file, or a snapshot, still reaches its bytes after it.
    fn delete_wiped_now(&mut self, path: &str) -> Result<bool> {
        let other_names = self.metadata(path)?.links > 1;
        let snapshots = match self.snapshots_dir(self.root())? {
            Some(dir) => !self.entries(dir)?.is_empty(),
            None => false,
        };
        self.hold();
        let made = self
            .spending(Spending::Removal, |v| v.change(|v| v.write_wipe_record(0)))
            .and_then(|()| self.delete(path));
        if let Err(error) = made {
            // Neither the record alone nor the removal alone: the held
            // tree is dropped, nothing committed.
            if self.pending.is_some() && self.lost.is_none() {
                self.lost = Some(Error::Corrupt("a wiped removal that failed".into()));
            }
            let _ = self.commit_held();
            return Err(error);
        }
        self.commit_held()?;
        Ok(other_names || snapshots)
    }

    /// The record of a wipe owed, saying the block it has reached
    /// (0: none yet), in the tree being changed.
    fn write_wipe_record(&mut self, next: u32) -> Result<()> {
        let entry = self.write_whole(WIPE_OWED_FILE, &next.to_le_bytes())?;
        let root = self.rewrite_path_from(self.root(), &[], WIPE_OWED_FILE, Some(entry))?;
        self.commit(root)
    }

    /// The wipe a crash left owed (`delete_wiped`'s record), done whole,
    /// and the record removed: how many blocks were written with zeroes,
    /// or none if no wipe was owed.
    pub fn wipe_owed(&mut self) -> Result<Option<u32>> {
        let Some(mut wipe) = self.wipe_owed_start()? else {
            return Ok(None);
        };
        while !self.trim_step(&mut wipe, u32::MAX)? {}
        self.wipe_owed_end()?;
        Ok(Some(wipe.told))
    }

    /// The wipe owed begun, if one is (`delete_wiped`'s record), to be
    /// stepped as a trim (`trim_step`) between other work - so a big
    /// volume's mount need not wait for it - from where the record says
    /// an earlier one reached (`wipe_owed_save`): a machine reset again
    /// and again still gets to the end. `wipe_owed_end` once it is done.
    pub fn wipe_owed_start(&mut self) -> Result<Option<Trim>> {
        if self.encrypted() || self.clone.is_some() {
            return Ok(None);
        }
        let Some(entry) = self.find_in(self.whole_root(), WIPE_OWED_FILE)? else {
            return Ok(None);
        };
        let saved = self.read_whole(&entry)?;
        let from = match saved.get(..4) {
            Some(bytes) => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            None => 0,
        };
        let mut wipe = self.wipe_start()?;
        wipe.next = wipe.next.max(from).min(self.sb.total_blocks);
        Ok(Some(wipe))
    }

    /// How far the owed wipe `wipe` has come, kept in its record: the
    /// blocks before it were free and written with zeroes after the
    /// removal was committed, so a wipe begun again starts there. (A block
    /// given out and freed since holds what was written after the key
    /// was gone.)
    pub fn wipe_owed_save(&mut self, wipe: &Trim) -> Result<()> {
        let next = wipe.next;
        self.spending(Spending::Removal, |v| v.change(|v| v.write_wipe_record(next)))
    }

    /// The owed wipe done: its record removed (as a removal: a full
    /// volume does not keep wiping at every mount). Nothing to do if it is
    /// gone already - a roll back to a snapshot from before it, say.
    pub fn wipe_owed_end(&mut self) -> Result<()> {
        if self.find_in(self.whole_root(), WIPE_OWED_FILE)?.is_none() {
            return Ok(());
        }
        self.spending(Spending::Removal, |v| {
            v.change(|v| {
                let root = v.rewrite_path_from(v.root(), &[], WIPE_OWED_FILE, None)?;
                v.commit(root)
            })
        })
    }

    /// Up to `budget` more of the volume's blocks looked at, and the free
    /// ones told: whether the whole volume has been. A commit since the
    /// last step changed which tree the other slot holds - the one before
    /// it, now the fallback - so that tree is walked again first: the
    /// blocks it reaches were free, and told, a step ago only if no tree
    /// a crash could come back to needed them. (Changes held, not yet
    /// committed, change nothing here: their blocks are marked used.)
    pub fn trim_step(&mut self, trim: &mut Trim, budget: u32) -> Result<bool> {
        if self.sb.generation != trim.generation {
            trim.older = self.older_tree();
            trim.generation = self.sb.generation;
        }
        let total = self.sb.total_blocks;
        let end = trim.next.saturating_add(budget).min(total);
        let held: alloc::collections::BTreeSet<u32> = self.freed.iter().copied().collect();
        let older = trim.older.take();
        let keep = |n: &u32| !held.contains(n) && older.as_ref().is_none_or(|reached| reached.get(*n as usize) != Some(true));
        let blocks = (trim.next.min(end)..end).filter(keep);
        let told = if trim.zeroes { self.zero_free(blocks) } else { Ok(self.discard_free(blocks)) };
        trim.older = older;
        trim.told += told?;
        trim.next = end;
        Ok(end >= total)
    }

    /// Whether the device takes discards (fstools-1): a trim of one that
    /// does not would count blocks nothing was told of.
    pub fn takes_discards(&mut self) -> bool {
        self.device.discards()
    }

    /// How many blocks the device holds now, if it can say (fstools-1:
    /// what a volume may grow to). An encrypted volume's: the most it may
    /// grow to with its seal tree after it (grow-crypt-1).
    pub fn device_blocks(&mut self) -> Option<u32> {
        self.device.blocks()
    }

    /// The blocks the other slot's tree reaches, and its free map's, if
    /// that slot holds an older tree that can be walked whole. (One that cannot is no
    /// fallback any more: nothing of it is kept.)
    fn older_tree(&mut self) -> Option<Bitmap> {
        let other = if self.slot == SUPER_A { SUPER_B } else { SUPER_A };
        let mut block = empty_block();
        self.device.read_block(other, &mut block).ok()?;
        if !Superblock::block_is_valid(&block) {
            return None;
        }
        let sb = Superblock::parse(&block);
        if sb.generation >= self.sb.generation {
            return None;
        }
        let (mut reached, _) = self.walked((sb.root_dir, sb.root_check)).ok()?;
        // Its record (version 22): a mount checks it before taking it.
        if let Some((record, _)) = sb.record() {
            reached.set(record as usize, true);
        }
        // Its free map too, copies and all: a mount of that slot reads
        // it (fstools-1's test found the trim telling its blocks).
        if let Ok(map) = crate::check::read_map(&mut *self.device, &sb) {
            for number in map.blocks {
                reached.set(number as usize, true);
            }
        }
        Some(reached)
    }

    fn commit_now(&mut self, new_root: Ptr, version: u32) -> Result<()> {
        let result = self.commit_unforgetting(new_root, version);
        // The next commit's blocks in a stretch of their own (J115).
        self.meta_run = None;
        // A commit that failed may have put its superblock on the disk
        // all the same (a flush that failed after the write landed), and
        // its tree may use blocks that wait: none of them is told
        // (j115-commit-2: told while idle, `discard_waiting` would send
        // them before any commit has gone over that slot again).
        if result.is_err() {
            self.waiting.clear();
        }
        result
    }

    /// `commit_now`'s work.
    fn commit_unforgetting(&mut self, new_root: Ptr, version: u32) -> Result<()> {
        let target = if self.slot == SUPER_A {
            SUPER_B
        } else {
            SUPER_A
        };

        // A wrapped generation would make the new superblock look OLDER
        // than the one it replaces, and mount would pick the old one.
        let generation = self
            .sb
            .generation
            .checked_add(1)
            .ok_or_else(|| Error::Corrupt("generation counter exhausted".to_string()))?;

        // Version 8: the superblock carries the root's check - written
        // since the last commit, or carried by the superblock before, or
        // (a root from before version 8) summed now.
        // One block, read once: worth it, unlike the many below a file
        // (`check_of`).
        let root_check = match self.check_of(new_root.0, new_root.1) {
            _ if version < VERSION_CHECKSUMS => 0,
            0 => block_check(&self.read(new_root.0)?),
            check => check,
        };

        // Version 7: the free map as it will be once this commits, on the
        // disk before the superblock that points to it.
        // Version 22: a block for the commit's record, marked used in the
        // map written next (`write_free_map`). Not on an encrypted
        // volume: its device flushes before every superblock anyway, to
        // seal it (`seal.rs`). Nor on one that keeps copies (J116): there
        // one bad block of a pair is read from the other, and a record
        // could not tell that from a block that never landed - so it
        // would pass a whole commit over for what its copy mends, or take
        // a commit with one block of a pair missing for a whole one. Such
        // a volume chose safety over speed: its commits flush twice.
        let recording = version >= VERSION_RECORD && !self.encrypted() && !self.copies;
        self.next_record = None;
        if recording {
            self.next_record = Some(self.spending(Spending::Commit, |v| v.allocate())?);
        }
        let mut written_map = None;
        if version >= VERSION_FREE_MAP {
            let map = self.spending(Spending::Commit, |v| v.write_free_map((new_root.0, root_check)));
            if map.is_err() {
                self.next_record = None;
            }
            written_map = Some(map?);
        }
        let mut reserved = self.sb.reserved;
        // Version 17: the features word says whether the tree committed
        // keeps copies.
        if version >= VERSION_LIMITS {
            reserved[1] = if self.copies { FEATURE_COPIES } else { 0 };
            if version >= VERSION_QUOTAS && self.quotas.is_some() {
                reserved[1] |= FEATURE_QUOTAS;
            }
            if version >= VERSION_QUOTAS && self.compression {
                reserved[1] |= FEATURE_COMPRESSION;
            }
            if version >= VERSION_INLINE && self.inline {
                reserved[1] |= FEATURE_INLINE;
            }
            if version >= VERSION_VOLUME_ID && self.sb.volume_id != [0; VOLUME_ID_SIZE] {
                reserved[1] |= FEATURE_VOLUME_ID;
            }
            // Version 21: encrypted from mkfs on, for good.
            if version >= VERSION_ENCRYPTED && self.encrypted() {
                reserved[1] |= FEATURE_ENCRYPTED;
            }
            // So are per-user keys (K184): every seal since mkfs says its key.
            if version >= VERSION_ENCRYPTED && self.encrypted() && self.has_user_keys() {
                reserved[1] |= FEATURE_USER_KEYS;
            }
            reserved[1] &= !FEATURE_RECORD;
        }
        // The record: every block this commit wrote that its map keeps
        // used, with what was written there - if they fit in one block.
        // If not, an empty one, and the superblock after a flush as below
        // version 22 (an empty record holds).
        let mut record = (0, 0);
        let mut listed = false;
        if let (Some(number), Some(map)) = (self.next_record.take(), &written_map) {
            let mut blocks: Vec<(u32, u32)> = self
                .written
                .iter()
                .filter(|&(&n, _)| n != number && n != SUPER_A && n != SUPER_B && map.used.get(n as usize) == Some(true))
                .map(|(&n, &c)| (n, c))
                .collect();
            blocks.sort_unstable();
            listed = blocks.len() <= RECORD_MAX;
            // The test build: every block given out since the last commit
            // that the new map keeps is listed - nothing the tree or the
            // map came to use reaches the disk unchecked.
            #[cfg(test)]
            for &n in &self.fresh {
                assert!(
                    n == number || map.used.get(n as usize) != Some(true) || blocks.binary_search_by_key(&n, |&(b, _)| b).is_ok() || !listed,
                    "block {n}, given out since the last commit and used, is not in its record"
                );
            }
            if !listed {
                blocks.clear();
            }
            let check = self.write(number, &CommitRecord { generation, blocks }.to_block())?;
            record = (number, check);
            reserved[1] |= FEATURE_RECORD;
        }
        let mut map_check = 0;
        if let Some(map) = &written_map {
            reserved[0] = map.index;
            if version >= VERSION_CHECKSUMS {
                map_check = map.check;
            }
        }

        // `..self.sb` copies every field not named - struct update syntax.
        let sb = Superblock {
            root_dir: new_root.0,
            generation,
            version,
            reserved,
            root_check,
            map_check,
            record,
            ..self.sb
        }
        .sealed();
        // Every block of the new tree on the medium before the
        // superblock that points to it: a disk with a cache may write
        // what it holds in any order, and a superblock that landed
        // before its tree would point at blocks that never arrived.
        // Unless the commit's record lists them all (version 22): then
        // the superblock goes with them, and a mount that finds any not
        // landed takes the slot before it (`check::live_slot`).
        if !listed {
            self.flush()?;
        }
        self.write(target, &sb.to_block())?;
        // And the superblock itself: a change is committed when it
        // would survive the power going, not when the disk has it.
        self.flush()?;

        let old_root = self.committed_root();
        self.sb = sb;
        self.slot = target;
        // What was written is committed: from now on its checks are in
        // the parents that point to it.
        self.written.clear();

        // With a map written, the volume's is that map: worked out before
        // the superblock, it already frees what the old tree and the old
        // map alone used.
        if let Some(map) = written_map {
            // On the disk: the scrub is told what this commit freed and
            // wrote (`write_free_map` put it aside).
            if let (Some(log), Some(pending)) = (self.scrub_log.as_mut(), self.scrub_pending.take()) {
                log.freed.extend(pending.freed);
                log.came.extend(pending.came);
                log.rewalk |= pending.rewalk;
            }
            self.on_disk = Some(map.used.clone());
            self.used = map.used;
            // What this commit freed takes its answers with it; the rest
            // are still the bytes they were read from (`NameCache`).
            self.names.get_mut().keep_used(&self.used);
            self.used_count = map.count;
            self.fresh.clear();
            // Held files' blocks (J29 part 2), free on the disk's map but
            // not to be given out: used here again - those this commit
            // freed among them.
            self.retained.clear();
            let held: Vec<u32> = self.holds.iter().flat_map(|held| held.blocks.iter().copied()).collect();
            self.keep_held(held)?;
            self.map = Some(FreeMap { index: map.index, eight: map.eight, chunks: map.chunks, groups: map.groups, copies: self.copies });
            self.stale_map.clear();
            #[cfg(test)]
            self.check_against_walk("the free map written is not the rebuilt one")?;
            return Ok(());
        }

        // Repairing, below version 7: the new tree's blocks, walked.
        if self.repairing {
            (self.used, self.used_count) = self.walked((new_root.0, root_check))?;
            self.keep_out();
            self.names.get_mut().keep_used(&self.used); // what the walk left out is free (`NameCache`)
            self.fresh.clear();
            return Ok(());
        }
        // The old tree is unreachable now: what only it reached is free.
        // A tree that cannot be compared is rebuilt from, which also
        // says what is wrong with it.
        if self.update_free_map(old_root, (new_root.0, root_check)).is_err() {
            return self.rebuild_free_map();
        }
        Ok(())
    }

    /// Writes the free map as it will be once the tree at `new_root` is
    /// committed: the chunks that differ from the map on the disk, each
    /// to a new block, and a new index. Returns the index's block and
    /// check, the chunks (block, check and contents), and the map itself
    /// and how many it marks - for the volume to take once the
    /// superblock has landed.
    ///
    /// The map is the one `update_free_map` would make after the commit:
    /// what only the old tree reached, and what was handed out since the
    /// last commit and is not in the new tree, free; what only the new
    /// tree reaches, used. Then the map's own blocks: the new ones used,
    /// those they replace free. A new block for one chunk can change
    /// another chunk, which then needs a new block of its own: so round
    /// again until no chunk not yet moved differs from the disk's. Every
    /// new block is one the volume holds free now, and that stays used in
    /// the map: nothing committed is written over.
    ///
    /// On a volume of version 8 the map is written in its layout (each
    /// chunk named with its check). The first map written so, after a map
    /// of the older layout, has every chunk new: the old ones cover other
    /// blocks, and are all free once it is committed.
    fn write_free_map(&mut self, new_root: Ptr) -> Result<WrittenMap> {
        // Repairing: the new tree, walked - the old one may not be read.
        // The snapshots changed: walked too (`tree_changes`), with the map
        // on the disk, which stays in use until this one is committed.
        let changes = self.tree_changes(self.committed_root(), new_root)?;
        // A scrub under way is told, once this commit lands, what it frees
        // (the old tree's blocks, and the map's own, which the new map
        // replaces) and what it writes - or that it could not say.
        self.scrub_pending = self.scrub_log.as_ref().map(|_| match &changes {
            Some((gone, came)) => ScrubLog { freed: gone.iter().copied().chain(self.map_blocks()).collect(), came: came.clone(), rewalk: false },
            None => ScrubLog { rewalk: true, ..ScrubLog::default() },
        });
        let (gone, came, mut used, mut count, fresh) = match changes {
            Some((gone, came)) => (gone, came, self.used.clone(), self.used_count, self.fresh.clone()),
            None => {
                let (mut used, mut count) = self.walked(new_root)?;
                // Bad sectors the map on the disk keeps out (a later
                // mount knows them from it alone): carried, read again -
                // not the blocks the old tree reached, which this commit
                // frees (taajfs-fallback-1). (Repairing: the repair says
                // them, `check::Report::kept_out`; the old tree may not
                // read.)
                if let (false, Some(on_disk)) = (self.repairing, self.on_disk.clone()) {
                    if let Ok((old, _)) = self.walked(self.committed_root()) {
                        self.sweep_bad(&on_disk, &used, Some(&old));
                    }
                }
                if !self.repairing {
                    for number in self.map_blocks() {
                        if used.set(number as usize, true) {
                            count += 1;
                        }
                    }
                }
                (Vec::new(), Vec::new(), used, count, Vec::new())
            }
        };
        let mut set = |used: &mut Bitmap, number: u32, value: bool| {
            if used.set(number as usize, value) {
                if value {
                    count += 1;
                } else {
                    count -= 1;
                }
            }
        };
        for &number in gone.iter().chain(fresh.iter()) {
            set(&mut used, number, false);
        }
        for &number in &came {
            set(&mut used, number, true);
        }
        // Blocks kept out of use (taajfs-fallback-1): used in this map
        // too, walked or not.
        let kept_out: Vec<u32> = self.kept_out.iter().copied().filter(|&n| n < self.sb.total_blocks).collect();
        for &number in &kept_out {
            set(&mut used, number, true);
        }
        // Blocks kept for held files alone (J29 part 2) are free on the
        // disk: used only in memory, while the file service runs, so a
        // machine stopped meanwhile leaves none of them lost.
        for &number in &self.retained {
            set(&mut used, number, false);
        }
        // The records (version 22): the committed one's block is free once
        // this commit lands; this commit's is in use until the next does.
        if let Some((old, _)) = self.sb.record() {
            if Some(old) != self.next_record {
                set(&mut used, old, false);
            }
        }
        if let Some(record) = self.next_record {
            set(&mut used, record, true);
        }
        // The map on the disk, borrowed while this one is worked out (not
        // copied: on a big volume its chunks are many), and put back.
        let on_disk = self.map.take();
        let result = self.write_map_blocks(on_disk.as_ref(), used, count);
        self.map = on_disk;
        result
    }

    /// The rest of `write_free_map`: the map's own blocks, given the bits
    /// of the tree it is for (`used`, `count` of them) and the map on the
    /// disk, which it replaces.
    fn write_map_blocks(&mut self, on_disk: Option<&FreeMap>, mut used: Bitmap, mut count: u32) -> Result<WrittenMap> {
        let eight = self.checksumming();
        let total = self.sb.total_blocks;
        let chunks = chunk_count(eight, total);
        let groups = if eight { map9_groups(chunks) } else { 0 };
        let copies = self.copies;
        // Each block of the map with its copy, on a volume that keeps
        // them (`copies` for the new map; the old one's own flag).
        let mut set_map = |used: &mut Bitmap, number: u32, value: bool, with_copy: bool| {
            for number in core::iter::once(number).chain(with_copy.then(|| copy_of(total, number))) {
                if used.set(number as usize, value) {
                    if value {
                        count += 1;
                    } else {
                        count -= 1;
                    }
                }
            }
        };
        // A new index, always: the change is nearly always in its bits,
        // and it holds the chunk numbers.
        let index = self.allocate_meta()?;
        set_map(&mut used, index, true, copies);
        // The old map's chunks and groups are kept where they are the same
        // - only in the same layout, with the same copies, of as many
        // chunks (a volume grown or shrunk has a new map throughout).
        let old_copies = on_disk.is_some_and(|m| m.copies);
        let end = total.min(self.ceiling);
        let inside = |m: &&FreeMap| m.chunks.iter().map(|c| c.0).chain(m.groups.iter().map(|g| g.0)).all(|n| n < end);
        let old = on_disk.filter(|m| m.eight == eight && m.copies == copies && m.chunks.len() == chunks && m.groups.len() == groups && inside(m));
        if let Some(map) = on_disk {
            set_map(&mut used, map.index, false, map.copies);
            if old.is_none() {
                for number in map.chunks.iter().map(|c| c.0).chain(map.groups.iter().map(|g| g.0)) {
                    set_map(&mut used, number, false, map.copies);
                }
            }
        }
        // A map that was not believed: replaced by this one.
        for &number in &self.stale_map.clone() {
            set_map(&mut used, number, false, false);
        }
        // The chunks after it that differ from the disk's, each to a new
        // block (moved[c - 1] for chunk c); and the groups (two levels)
        // naming a chunk that moved.
        let mut moved: Vec<Option<u32>> = vec![None; chunks];
        let mut moved_groups: Vec<Option<u32>> = vec![None; groups];
        // Chunk `chunk` of `used`: version 8's are its pages, shared.
        let bits_now = |used: &Bitmap, chunk: usize| match eight {
            true => used.page(chunk).clone(),
            false => {
                let mut bits = empty_block();
                used.bits_of(chunk_range(eight, chunk), &mut bits);
                Arc::new(bits)
            }
        };
        loop {
            let mut again = false;
            for chunk in 1..=chunks {
                if moved[chunk - 1].is_some() {
                    continue;
                }
                if old.is_some_and(|on_disk| same(&on_disk.chunks[chunk - 1].2, &bits_now(&used, chunk))) {
                    continue;
                }
                let block = self.allocate_meta()?;
                set_map(&mut used, block, true, copies);
                if let Some(on_disk) = old {
                    set_map(&mut used, on_disk.chunks[chunk - 1].0, false, old_copies);
                }
                moved[chunk - 1] = Some(block);
                again = true;
            }
            for group in 0..groups {
                let named = group * MAP9_GROUP..((group + 1) * MAP9_GROUP).min(chunks);
                if moved_groups[group].is_some() || (old.is_some() && !moved[named].iter().any(Option::is_some)) {
                    continue;
                }
                let block = self.allocate_meta()?;
                set_map(&mut used, block, true, copies);
                if let Some(on_disk) = old {
                    set_map(&mut used, on_disk.groups[group].0, false, old_copies);
                }
                moved_groups[group] = Some(block);
                again = true;
            }
            if !again {
                break;
            }
        }
        let mut written = Vec::with_capacity(chunks);
        let mut index_block = empty_block();
        put_u32(&mut index_block, 0, map_magic(eight, chunks));
        put_u32(&mut index_block, 4, chunks as u32);
        put_u64(&mut index_block, 8, self.newest);
        let mut group_block = empty_block();
        let mut written_groups = Vec::with_capacity(groups);
        for chunk in 1..=chunks {
            let bits = bits_now(&used, chunk);
            let (number, check) = match moved[chunk - 1] {
                Some(number) => {
                    let (_, summed) = self.write_meta_at(number, &bits)?;
                    (number, if eight { self.written_check(summed, &bits) } else { 0 })
                }
                None => old.map(|on_disk| (on_disk.chunks[chunk - 1].0, on_disk.chunks[chunk - 1].1)).expect("an unmoved chunk is on the disk"),
            };
            if groups > 0 {
                put_pointer(&mut group_block, POINTER * ((chunk - 1) % MAP9_GROUP), number, check);
                // A group's last chunk: the group, written if it moved.
                if chunk % MAP9_GROUP == 0 || chunk == chunks {
                    let group = (chunk - 1) / MAP9_GROUP;
                    let pointer = match moved_groups[group] {
                        Some(number) => {
                            let (_, summed) = self.write_meta_at(number, &group_block)?;
                            (number, self.written_check(summed, &group_block))
                        }
                        None => old.map(|on_disk| on_disk.groups[group]).expect("an unmoved group is on the disk"),
                    };
                    put_pointer(&mut index_block, 16 + POINTER * group, pointer.0, pointer.1);
                    written_groups.push(pointer);
                    group_block = empty_block();
                }
            } else if eight {
                put_pointer(&mut index_block, 16 + POINTER * (chunk - 1), number, check);
            } else {
                put_u32(&mut index_block, 16 + 4 * (chunk - 1), number);
            }
            written.push((number, check, bits));
        }
        let header = if eight { MAP8_HEADER } else { MAP_HEADER };
        used.bits_of(chunk_range(eight, 0), &mut index_block[header..]);
        let (_, summed) = self.write_meta_at(index, &index_block)?;
        // The superblock's check of it: wanted from the first commit of
        // version 8, which may still write the older layout.
        let check = self.written_check(summed, &index_block);
        Ok(WrittenMap { index, check, eight, chunks: written, groups: written_groups, used, count })
    }

    /// Makes the volume one that keeps its free map on the disk (version
    /// 7, J73): both slots, each commit from then on writing the map.
    /// Asked for, like `allow_stamps`: TheTaaJ's file service asks when it
    /// mounts a disk, and the host's tool never does, so what it writes
    /// stays what the C tool writes.
    pub fn allow_free_map(&mut self) -> Result<()> {
        self.raise_version(VERSION_FREE_MAP)
    }

    /// Makes the volume one of version 8 (J74-J76): both slots, and from
    /// then on every block a change writes is written in version 8's
    /// layouts - each pointer carrying the CRC32 of the block it points
    /// to, checked whenever that block is read; sizes and block numbers
    /// of 64 bits; a file's and a directory's owner, group, mode and
    /// times. Blocks written before stay as they are, read as before,
    /// until a change writes them again. Version 8 holds everything the
    /// versions before it do. Asked for, like `allow_free_map`.
    pub fn allow_checksums(&mut self) -> Result<()> {
        self.raise_version(VERSION_CHECKSUMS)
    }

    /// Makes the volume one that may hold directories: version 2 in
    /// both superblock slots, before the first directory exists.
    fn allow_directories(&mut self) -> Result<()> {
        self.raise_version(VERSION_DIRECTORIES)
    }

    /// Makes the volume one that may hold files bigger than an inode's
    /// own 1020 blocks: version 3 in both slots, before the first one.
    fn allow_big_files(&mut self) -> Result<()> {
        self.raise_version(VERSION_BIG_FILES)
    }

    /// Makes the volume one whose files carry change stamps: version 4
    /// in both slots. From then on every inode written is stamped (see
    /// `Inode`). A volume below it is left as older code can read it -
    /// the C tool reads only version 1 - so this is asked for, not done
    /// by every write: TheTaaJ's file server asks when it mounts a disk.
    pub fn allow_stamps(&mut self) -> Result<()> {
        self.raise_version(VERSION_STAMPS)
    }

    /// Makes the volume one that may hold `name`: version 5 in both
    /// slots if it is too long for one directory slot, 17 if it is
    /// longer than 64 bytes (J118). Called before the change that writes
    /// it, never inside one: raising commits.
    fn allow_name(&mut self, name: &str) -> Result<()> {
        if name.len() > OLD_LONG_NAME_MAX {
            self.raise_version(VERSION_LIMITS)?;
        } else if name.len() >= NAME_MAX {
            self.raise_version(VERSION_LONG_NAMES)?;
        }
        Ok(())
    }

    /// Makes the volume one whose files carry the time they changed:
    /// version 6 in both slots. From then on every inode written is
    /// timed (see `Inode`), with the clock `set_clock` gave. Like
    /// `allow_stamps`, asked for, not done by every write.
    pub fn allow_times(&mut self) -> Result<()> {
        self.raise_version(VERSION_TIMES)
    }

    /// Where the times of timed inodes come from: nanoseconds since
    /// 1970, UTC.
    pub fn set_clock(&mut self, clock: fn() -> u64) {
        self.clock = Some(clock);
    }

    /// Whether inodes written now are timed: no slot says less than
    /// version 6.
    fn timing(&self) -> bool {
        self.lowest >= VERSION_TIMES
    }

    /// The time an inode written now gets: the clock's, but never
    /// older than the newest time already on the volume - one
    /// nanosecond after it, if the clock says less. Two machines' clocks
    /// write to the same disk (the host's tool and TheTaaJ), and they
    /// need not agree to the nanosecond, or at all: TheTaaJ's starts
    /// from the real-time clock's whole seconds. A file written later
    /// must still look newer to `make`, so the times on a volume only
    /// grow, as its stamps do.
    fn time_now(&mut self) -> u64 {
        let now = self.clock.map_or(0, |clock| clock());
        let time = if self.newest == 0 { now } else { now.max(self.newest + 1) };
        self.newest = time;
        time
    }

    /// The time now for a directory's own times: the clock's, but never
    /// older than the newest time on the volume - and, unlike
    /// `time_now`, not moved on past it: a directory's time orders
    /// nothing (stamps and files' times do), and a name added takes the
    /// same time as the file it names.
    /// The volume's clock now, nanoseconds since 1970: 0 with none. What
    /// a snapshot's time says (j114-rest-1) - never a file's time taken
    /// for it, as `time_seen` may.
    fn clock_now(&self) -> u64 {
        self.clock.map_or(0, |clock| clock())
    }

    fn time_seen(&mut self) -> u64 {
        let now = self.clock.map_or(0, |clock| clock()).max(self.newest);
        self.newest = now;
        now
    }

    /// Whether inodes written now are stamped: only when no slot says
    /// less than version 4, as with every other version (see
    /// `raise_version`).
    fn stamping(&self) -> bool {
        self.lowest >= VERSION_STAMPS
    }

    /// How many blocks an inode written now names itself.
    fn direct_slots(&self) -> usize {
        if self.checksumming() {
            INODE8_POINTERS
        } else if self.timing() {
            TIMED_BLOCKS
        } else if self.stamping() {
            STAMPED_BLOCKS
        } else {
            INODE_BLOCKS
        }
    }

    /// The stamp the next commit gives what it changes: its generation.
    fn next_stamp(&self) -> u64 {
        u64::from(self.sb.generation) + 1
    }

    /// Makes both superblock slots say at least `version`, before the
    /// first thing that version allows is written.
    ///
    /// Why both, and why first. An implementation that knows only
    /// version 1 - the C one - treats every entry as a file. Shown a
    /// directory it would read the directory's block as an inode, take
    /// whatever numbers are in it for the file's blocks, and build its
    /// free map from that: its next write could land on live data. One
    /// that knows only version 2 would do the same with a big file's
    /// index blocks. What stops either is the version number: each
    /// mounts only slots that say a version it knows. But a commit
    /// writes ONE slot. After a single new commit the other slot still
    /// says the old version, still verifies, and to the old code is the
    /// volume - an older tree, whose "free" blocks the new tree is using.
    ///
    /// So the tree as it is now - nothing new in it yet - is committed
    /// twice, unchanged, as the new version: once into each slot. A
    /// power cut between the two leaves one slot of each version, both
    /// pointing at the same tree, which either implementation may safely
    /// use. Only when no slot says less is the new kind of thing made.
    fn raise_version(&mut self, version: u32) -> Result<()> {
        if self.lowest >= version {
            return Ok(());
        }
        self.commit_held_first()?;
        let version = version.max(self.sb.version);
        self.commit_as(self.committed_root(), version)?;
        self.commit_as(self.committed_root(), version)?;
        self.lowest = version;
        Ok(())
    }

    /// Raising commits the tree as it is, twice. Changes held so far are
    /// committed first, with one commit of their own: raising the
    /// committed tree under them would give their blocks out again (the
    /// commit frees `fresh`), and they were made under the old version,
    /// which the new one still reads. Holding goes on after.
    fn commit_held_first(&mut self) -> Result<()> {
        if self.holding && self.pending.is_some() {
            let held = self.commit_held();
            self.holding = true;
            if let Err(error) = held {
                let said = format!("the changes held before it could not be committed: {error}");
                self.lost = Some(error);
                return Err(Error::Corrupt(said));
            }
        }
        Ok(())
    }

    /// Makes the volume one that keeps a copy of every metadata block
    /// (version 16, J116): every directory, inode, index and attribute
    /// block of the live tree and of each snapshot is written again with
    /// its copy, and the free map too, in the commit that raises the
    /// version - so on a volume of 16 every one has its copy. The data
    /// blocks stay where they are, with none. Asked for, as the other
    /// raises are: it costs a block for every block of metadata.
    pub fn allow_copies(&mut self) -> Result<()> {
        if self.copies {
            return Ok(());
        }
        // (Raised straight to 16 by the one commit: a volume too full
        // for the copies is left as it was, version and all - but for one
        // below 8, raised to 8 first, whose layouts the copies are in. A
        // volume of 17 stays 17, its features word saying copies.)
        self.allow_checksums()?;
        self.commit_held_first()?;
        let version = self.sb.version.max(VERSION_COPIES);
        self.copies = true;
        let result = self.change(|v| {
            let root = v.committed_root();
            let new = v.upgrade_directory(root, 0, &mut BTreeMap::new())?;
            v.commit_as(new, version)
        });
        if let Err(error) = result {
            if !self.sb.copies() {
                self.copies = false;
                // What the failed rewrite took is free again; walked, as
                // the rule for copies changed back.
                let _ = self.rebuild_free_map();
            }
            return Err(error);
        }
        // The other slot too, as `raise_version` does.
        self.commit_as(self.committed_root(), version)?;
        self.lowest = version;
        Ok(())
    }

    /// Makes the volume one without copies of its metadata (version 17,
    /// J118): the copies are free blocks once it commits. A volume of 16
    /// has them by its number, so it is raised to 17 first, whose
    /// features word says whether there are copies. Both slots, as
    /// `allow_copies` does. Nothing is written but the free map.
    pub fn drop_copies(&mut self) -> Result<()> {
        if !self.copies {
            return Ok(());
        }
        self.raise_version(VERSION_LIMITS)?;
        self.commit_held_first()?;
        self.copies = false;
        let version = self.sb.version;
        if let Err(error) = self.commit_as(self.committed_root(), version) {
            if self.sb.copies() {
                self.copies = true;
                let _ = self.rebuild_free_map();
            }
            return Err(error);
        }
        self.commit_as(self.committed_root(), version)
    }

    /// Makes the volume `total` blocks (J118): bigger, the blocks past
    /// the old end free; or smaller. The device must already have them.
    /// One commit, the tree unchanged: only the superblock's count and
    /// the free map differ. A power cut leaves the old size or the new.
    ///
    /// Smaller over blocks in use (shrink-1): what is at or past the new
    /// end is moved below it first, in a commit of its own
    /// (`move_below`) - every tree, the snapshots and clones too. A cut
    /// leaves the old size with all of it where it was, or moved, or the
    /// new size. If it does not fit, `Error::InUse` says how many blocks
    /// are past the end, and nothing changed.
    ///
    /// A volume bigger than its version allows is raised first: to 8
    /// past 4 GiB, to 17 past about 32 GiB. Copies (version 16) are
    /// where `copy_of` says for the size, so a volume with them has them
    /// dropped first and made again after, at their new places - in
    /// between, a power cut leaves a sound volume without them, and
    /// `allow_copies` makes them again.
    pub fn resize(&mut self, total: u32) -> Result<()> {
        self.not_in_clone()?;
        if total == self.sb.total_blocks {
            return Ok(());
        }
        // A held file's blocks (J29 part 2) are in no tree a move would
        // follow: nothing is made smaller while one is held.
        if total < self.sb.total_blocks && !self.holds.is_empty() {
            return Err(Error::Held);
        }
        if self.encrypted() && total > self.sb.total_blocks {
            // Its new seal tree is written past the old one first
            // (grow-crypt-1): checked before anything is written. No block
            // moves, so per-user keys are no matter.
            let least = self.device.grows_from().unwrap_or(0);
            if total < least {
                return Err(Error::SealGrowth(least));
            }
        } else if self.encrypted() {
            // Per-user keys (K184): moving a user's blocks would need their
            // key, and must keep it; not done.
            if self.has_user_keys() {
                return Err(Error::Encrypted("not made smaller: it has per-user keys, and moving a user's blocks is not done"));
            }
            // Checked before anything moves (`resize_now` tells the device).
            let most = self.device.shrinks_to().unwrap_or(u32::MAX);
            if total > most {
                return Err(Error::SealRoom(most));
            }
        }
        if !(8..=MAX_BLOCKS17).contains(&total) {
            return Err(Error::BadSize);
        }
        if total > max_blocks(self.sb.version) {
            if total > MAX_BLOCKS8 {
                self.raise_version(VERSION_LIMITS)?;
            } else {
                self.allow_checksums()?;
            }
        }
        self.commit_held_first()?;
        if !self.copies {
            return self.resize_now(total);
        }
        let old = self.sb.total_blocks;
        self.drop_copies()?;
        if let Err(error) = self.resize_now(total) {
            self.allow_copies()?;
            return Err(error);
        }
        if let Err(error) = self.allow_copies() {
            // Too small for the copies: the old size again, which had
            // room for them.
            self.resize_now(old)?;
            self.allow_copies()?;
            return Err(error);
        }
        Ok(())
    }

    /// Every block of every tree at or past `limit` moved below it (J118,
    /// shrink-1): the live tree, the snapshots and the clones, walked as
    /// `mark_tree` walks them. A moved block is copied to a new place and
    /// each block that points to it written again, up to the root: the
    /// copy-on-write of any change, so one commit, and a cut leaves the
    /// tree before or the tree after. A block reached from two trees is
    /// moved once, and stays shared (`moves`). Nothing at or past `limit`
    /// is handed out meanwhile (`ceiling`). `Error::Full` if it does not
    /// fit below, nothing changed. On a volume without copies.
    fn move_below(&mut self, limit: u32) -> Result<()> {
        debug_assert!(!self.copies, "blocks are moved only on a volume without copies: `resize` drops them first");
        let before = self.ceiling;
        self.ceiling = limit;
        let result = self.spending(Spending::Commit, |v| {
            v.change(|v| {
                let mut moves = Moves { limit, moved: BTreeMap::new() };
                let root = v.committed_root();
                let new_root = v.moved_dir(root, How::Tree { depth: 0, whole: true }, &mut moves)?;
                // The free map too, when it is past the limit: written
                // again below it by the commit (`write_map_blocks`).
                if new_root != root || v.map_blocks().iter().any(|&n| n >= limit) {
                    v.commit_as(new_root, v.sb.version)?;
                }
                Ok(())
            })
        });
        self.ceiling = before;
        self.own_indexes = None;
        result
    }

    /// The directory that starts at `first`, its blocks and what they
    /// reach below `moves.limit`: its new first block (the same, if
    /// nothing under it moved).
    fn moved_dir(&mut self, first: Ptr, how: How, moves: &mut Moves) -> Result<Ptr> {
        if let Some(&to) = moves.moved.get(&first.0) {
            return Ok(to);
        }
        if let How::Tree { depth, .. } = how {
            if depth > MAX_DEPTH {
                return Err(Error::Corrupt(format!("directories nest deeper than {MAX_DEPTH}")));
            }
        }
        let to = match self.hashed_index(first)? {
            // A hashed directory (version 7): its index's bucket
            // pointers, each a chain.
            Some(buckets) => {
                let mut block = self.read_checked(first)?;
                let eight = get_u32(&block, 0) == HASH_MAGIC8;
                let mut changed = first.0 >= moves.limit;
                // Its attributes (version 23), named in the index.
                if let Some(mut dir) = dir_meta(&block).filter(|d| d.attributes.0 != 0) {
                    let to = self.moved_attributes(dir.attributes, moves)?;
                    if to != dir.attributes {
                        changed = true;
                        dir.attributes = to;
                        put_dir_meta(&mut block, &dir);
                    }
                }
                for (b, bucket) in buckets.into_iter().enumerate() {
                    if bucket.0 == 0 {
                        continue;
                    }
                    let to = self.moved_chain(bucket, how, moves)?;
                    if to != bucket {
                        changed = true;
                        if eight {
                            put_pointer(&mut block, HASH8_HEADER + POINTER * b, to.0, to.1);
                        } else {
                            put_u32(&mut block, HASH_HEADER + 4 * b, to.0);
                        }
                    }
                }
                if changed { self.write_meta(&block)? } else { first }
            }
            None => self.moved_chain(first, how, moves)?,
        };
        moves.moved.insert(first.0, to);
        Ok(to)
    }

    /// One chain of directory blocks, from its last block back to
    /// `start`, each written again if it or anything it names moved: the
    /// new pointer to `start`.
    fn moved_chain(&mut self, start: Ptr, how: How, moves: &mut Moves) -> Result<Ptr> {
        let mut chain = Vec::new();
        self.follow_chain(start, &mut BTreeSet::new(), &mut chain)?;
        // Each block's pointer: `start`, then each block's `next`.
        let mut pointers = vec![start];
        pointers.extend(chain.iter().take(chain.len().saturating_sub(1)).map(|(_, dir)| (dir.next, dir.next_check)));
        let mut next: Ptr = (0, 0);
        for ((number, mut dir), pointer) in chain.into_iter().zip(pointers).rev() {
            // A block already moved: two versions of a directory share
            // the blocks after the first one a change wrote.
            if let Some(&to) = moves.moved.get(&number) {
                next = to;
                continue;
            }
            let mut changed = number >= moves.limit;
            // A directory's first block: its attributes (version 23). (A
            // block after the first, or a bucket's, names none.)
            if let Some(meta) = dir.meta.as_mut().filter(|d| d.attributes.0 != 0) {
                let to = self.moved_attributes(meta.attributes, moves)?;
                if to != meta.attributes {
                    changed = true;
                    meta.attributes = to;
                }
            }
            if dir.next != next.0 || (dir.magic == MAGIC_DIR8 && dir.next_check != next.1) {
                changed = true;
                dir.next = next.0;
                dir.next_check = if dir.magic == MAGIC_DIR8 { next.1 } else { 0 };
            }
            for entry in dir.entries.iter_mut().filter(|e| e.inode != 0) {
                let from = (entry.inode, entry.check);
                let to = match (entry.kind, how) {
                    // A name in the inode table (J109): the table's.
                    (TYPE_LINKED, _) => continue,
                    (_, How::Blocks) => continue,
                    (TYPE_DIR, How::Trees) => self.moved_dir(from, How::Tree { depth: 0, whole: false }, moves)?,
                    (TYPE_DIR, How::Tree { depth: 0, whole }) if entry.is_named(SNAPSHOTS_DIR) => {
                        // The whole volume's: each tree in it. A snapshot's
                        // own (if one had it): its blocks alone, as
                        // `mark_one_tree` reaches them.
                        self.moved_dir(from, if whole { How::Trees } else { How::Blocks }, moves)?
                    }
                    (TYPE_DIR, How::Tree { depth, whole }) => self.moved_dir(from, How::Tree { depth: depth + 1, whole }, moves)?,
                    (_, How::Trees) => {
                        return Err(Error::Corrupt(format!("the snapshots' directory holds {:?}, which is no tree", entry.name_lossy())));
                    }
                    _ => self.moved_inode(from, moves)?,
                };
                if to != from {
                    changed = true;
                    entry.inode = to.0;
                    entry.check = if dir.magic == MAGIC_DIR8 { to.1 } else { 0 };
                }
            }
            next = if changed { self.write_meta(&dir.to_block())? } else { pointer };
            moves.moved.insert(number, next);
        }
        Ok(next)
    }

    /// A file's inode and every block it reaches - its attribute block,
    /// index blocks, data - moved below the limit: its new pointer.
    fn moved_inode(&mut self, pointer: Ptr, moves: &mut Moves) -> Result<Ptr> {
        if let Some(&to) = moves.moved.get(&pointer.0) {
            return Ok(to);
        }
        let mut inode = self.read_inode(pointer)?;
        let mut changed = pointer.0 >= moves.limit;
        if inode.attributes.0 != 0 {
            let to = self.moved_attributes(inode.attributes, moves)?;
            if to != inode.attributes {
                changed = true;
                inode.attributes = to;
            }
        }
        let blockless = inode.kind == TYPE_SYMLINK || inode.inline.is_some();
        if !blockless && inode.is_v8() {
            // Each pointer leads through `depth` levels of index blocks,
            // and covers INDEX8_POINTERS^depth blocks of the file.
            let per = (INDEX8_POINTERS as u64).pow(u32::from(inode.depth));
            let mut left = inode.block_count;
            for slot in 0..inode.blocks.len() {
                let from = (inode.blocks[slot], inode.checks.get(slot).copied().unwrap_or(0));
                let to = self.moved_pointer(from, inode.depth, left.min(per), moves)?;
                left = left.saturating_sub(per);
                if to != from {
                    changed = true;
                    inode.blocks[slot] = to.0;
                    if let Some(check) = inode.checks.get_mut(slot) {
                        *check = to.1;
                    }
                }
            }
        } else if !blockless && inode.is_big() {
            // Before version 8: index blocks of INDEX_BLOCKS numbers.
            let mut left = inode.block_count as usize;
            for slot in 0..inode.blocks.len() {
                let here = left.min(INDEX_BLOCKS);
                left -= here;
                let from = (inode.blocks[slot], 0);
                if let Some(&to) = moves.moved.get(&from.0) {
                    changed |= to.0 != from.0;
                    inode.blocks[slot] = to.0;
                    continue;
                }
                let mut block = self.read_index(from)?;
                let mut inner = from.0 >= moves.limit;
                for i in 0..here {
                    let data = get_u32(&block, i * 4);
                    let to = self.moved_block((data, 0), false, moves)?;
                    if to.0 != data {
                        inner = true;
                        put_u32(&mut block, i * 4, to.0);
                    }
                }
                let to = if inner { self.write_meta(&block)? } else { from };
                moves.moved.insert(from.0, to);
                if inner {
                    changed = true;
                    inode.blocks[slot] = to.0;
                }
            }
        } else if !blockless {
            for slot in 0..inode.blocks.len() {
                let to = self.moved_block((inode.blocks[slot], 0), false, moves)?;
                if to.0 != inode.blocks[slot] {
                    changed = true;
                    inode.blocks[slot] = to.0;
                }
            }
        }
        let to = if changed { self.write_meta(&inode.to_block())? } else { pointer };
        moves.moved.insert(pointer.0, to);
        Ok(to)
    }

    /// A version-8 pointer `levels` index blocks above `count` data
    /// blocks, moved below the limit with all under it. A hole, or a
    /// compressed cluster's marker (block 0), stays.
    fn moved_pointer(&mut self, pointer: Ptr, levels: u16, count: u64, moves: &mut Moves) -> Result<Ptr> {
        if pointer.0 == 0 {
            return Ok(pointer);
        }
        if levels == 0 {
            return self.moved_block(pointer, false, moves);
        }
        if let Some(&to) = moves.moved.get(&pointer.0) {
            return Ok(to);
        }
        let per = (INDEX8_POINTERS as u64).pow(u32::from(levels - 1));
        let here = count.div_ceil(per) as usize;
        let mut block = self.read_index(pointer)?;
        let mut changed = pointer.0 >= moves.limit;
        let mut left = count;
        for (i, from) in index8_pointers(pointer.0, &block, here)?.into_iter().enumerate() {
            let to = self.moved_pointer(from, levels - 1, left.min(per), moves)?;
            left = left.saturating_sub(per);
            if to != from {
                changed = true;
                put_pointer(&mut block, i * POINTER, to.0, to.1);
            }
        }
        let to = if changed { self.write_meta(&block)? } else { pointer };
        moves.moved.insert(pointer.0, to);
        Ok(to)
    }

    /// One block with nothing under it - data, or an attribute block
    /// (`meta`) - copied below the limit if it is at or past it.
    /// An attribute list - a file's or a directory's - moved below the
    /// limit: its new pointer.
    /// A big list (version 24): each block after the first moved, and
    /// the first written again if it is past the limit or names one that
    /// moved.
    fn moved_attributes(&mut self, pointer: Ptr, moves: &mut Moves) -> Result<Ptr> {
        if pointer.0 == 0 || self.sb.version < VERSION_BIG_ATTRIBUTES {
            return self.moved_block(pointer, true, moves);
        }
        if let Some(&to) = moves.moved.get(&pointer.0) {
            return Ok(to);
        }
        let mut first = self.read_checked(pointer)?;
        let Some(more) = big_attributes_more(&first) else {
            return self.moved_block(pointer, true, moves);
        };
        let more = more.map_err(|why| Error::Corrupt(format!("attribute block {}: {why}", pointer.0)))?;
        let mut changed = pointer.0 >= moves.limit;
        let mut moved = Vec::with_capacity(more.len());
        for &block in &more {
            let to = self.moved_block(block, true, moves)?;
            changed |= to != block;
            moved.push(to);
        }
        let to = if changed {
            put_big_attributes_more(&mut first, &moved);
            self.write_meta(&first)?
        } else {
            pointer
        };
        moves.moved.insert(pointer.0, to);
        Ok(to)
    }

    fn moved_block(&mut self, pointer: Ptr, meta: bool, moves: &mut Moves) -> Result<Ptr> {
        if pointer.0 == 0 || pointer.0 < moves.limit {
            return Ok(pointer);
        }
        if let Some(&to) = moves.moved.get(&pointer.0) {
            return Ok(to);
        }
        let block = self.read_checked(pointer)?;
        let to = if meta { self.write_meta(&block)? } else { self.write_new(&block)? };
        moves.moved.insert(pointer.0, to);
        Ok(to)
    }

    /// `resize`'s commit, on a volume without copies.
    ///
    /// (On one with them, `resize` gives back the old size, its copies
    /// made again, if the new one has no room for them: `Error::Full`.)
    fn resize_now(&mut self, total: u32) -> Result<()> {
        let old = self.sb.total_blocks;
        if total < old {
            // The map's own blocks are written again below the end; the
            // tree's are moved there first.
            let in_use = |v: &Self| {
                let map = v.map_blocks();
                (total..old).filter(|&n| v.used.get(n as usize) == Some(true) && !map.contains(&n)).count() as u32
            };
            let past = in_use(self);
            // What it holds, and what any change leaves free (`reserve`):
            // else a volume as full as that could not be made emptier.
            if self.used_count + self.reserve_at(total, Spending::Change) > total {
                return Err(if past > 0 { Error::InUse(past) } else { Error::Full });
            }
            // An encrypted volume's seal tree is written between the new
            // end and the old before the switch (shrink-2): the free map
            // on the disk must not be there either.
            let map_past = self.encrypted() && self.map_blocks().iter().any(|&n| n >= total);
            if past > 0 || map_past {
                match self.move_below(total) {
                    Err(Error::Full) => return Err(Error::InUse(past)),
                    result => result?,
                }
                let left = in_use(self);
                if left > 0 {
                    return Err(Error::Corrupt(format!("{left} blocks past the new end are still in use after moving")));
                }
            }
        }
        if total > old {
            // The device has them: its last block reads (`grow_own`'s
            // default) - or, encrypted, the last of the seal tree for the
            // new size, past the old tree (grow-crypt-1).
            self.device.grow_own(total).map_err(Error::Device)?;
        }
        if total < old {
            self.device.shrink_own(total).map_err(Error::Device)?;
        }
        let saved = (self.sb, self.used.clone(), self.used_count, core::mem::take(&mut self.fresh));
        self.pinned = None;
        self.sb.total_blocks = total;
        self.names.get_mut().forget(); // the free map replaced: blocks may be free again (`NameCache`)
        self.used = self.used.resized(total as usize);
        self.used_count = self.used.count();
        let version = self.sb.version;
        // An encrypted volume grown: nothing this commit writes - the
        // free map's blocks - goes at or past the old end, where the
        // committed seal tree still is until the superblock switches.
        let ceiling = self.ceiling;
        if total > old && self.encrypted() {
            self.ceiling = self.ceiling.min(old);
        }
        let result = self.commit_as(self.committed_root(), version);
        self.ceiling = ceiling;
        if result.is_err() {
            (self.sb, self.used, self.used_count, self.fresh) = saved;
            self.names.get_mut().keep_used(&self.used); // what the resize took is free again (`NameCache`)
        }
        result
    }

    // ---- a file's blocks --------------------------------------------

    /// Every data block of a file, in order, with its check (0 where
    /// the layout carries none): the inode's own list for a small file,
    /// or what its index blocks hold for a big one.
    fn file_blocks(&mut self, inode: &Inode) -> Result<Vec<Ptr>> {
        Ok(self.file_layout(inode)?.1)
    }

    /// The blocks of a file: its index blocks (every level), and its
    /// data blocks in order, each with its check.
    fn file_layout(&mut self, inode: &Inode) -> Result<(Vec<u32>, Vec<Ptr>)> {
        if inode.is_v8() {
            return self.file_layout8(inode);
        }
        let unchecked = |blocks: &[u32]| blocks.iter().map(|&b| (b, 0)).collect::<Vec<Ptr>>();
        if !inode.is_big() {
            return Ok((Vec::new(), unchecked(&inode.blocks)));
        }
        let count = inode.block_count as usize;
        if count > inode.slots() * INDEX_BLOCKS || inode.blocks.len() != count.div_ceil(INDEX_BLOCKS) {
            return Err(Error::Corrupt(format!("a file says it has {count} blocks")));
        }
        let mut blocks = Vec::with_capacity(count);
        for &index in &inode.blocks {
            let block = self.read_index((index, 0))?;
            let here = (count - blocks.len()).min(INDEX_BLOCKS);
            blocks.extend((0..here).map(|i| (get_u32(&block, i * 4), 0)));
        }
        Ok((inode.blocks.clone(), blocks))
    }

    /// The same for a version-8 inode: its pointers lead through `depth`
    /// levels of index blocks, each read through its pointer's check. A
    /// symbolic link has no blocks: its target is in the inode.
    ///
    /// The attribute block (version 10), if it has one, is the first of
    /// the index blocks: a block of the file's own, not of its data.
    fn file_layout8(&mut self, inode: &Inode) -> Result<(Vec<u32>, Vec<Ptr>)> {
        // Its attribute blocks (J111): the first, and from version 24
        // those it names - metadata, as index blocks are.
        let mut index = self.attribute_blocks(inode.attributes)?;
        // A symbolic link, and an inline file (version 19): no blocks.
        if inode.kind == TYPE_SYMLINK || inode.inline.is_some() {
            return Ok((index, Vec::new()));
        }
        let count = inode.block_count;
        let depth = u32::from(inode.depth);
        let per = INDEX8_POINTERS as u64;
        if depth > 2 || count > INODE8_POINTERS as u64 * per.pow(depth) || inode.blocks.len() != Inode::pointers8(count, inode.depth) {
            return Err(Error::Corrupt(format!("a file says it has {count} blocks under {depth} levels of index")));
        }
        let mut level: Vec<Ptr> = inode.blocks.iter().copied().zip(inode.checks.iter().copied()).collect();
        // Down a level at a time: the pointers of the level below are as
        // many as the blocks under each of them divide the file into.
        for below in (0..depth).rev() {
            let wanted = count.div_ceil(per.pow(below)) as usize;
            let mut next = Vec::with_capacity(wanted);
            for &pointer in &level {
                let here = (wanted - next.len()).min(INDEX8_POINTERS);
                // A hole: every block under it is one too.
                if pointer.0 == 0 {
                    next.resize(next.len() + here, (0, 0));
                    continue;
                }
                index.push(pointer.0);
                let block = self.read_index(pointer)?;
                next.extend(index8_pointers(pointer.0, &block, here)?);
            }
            level = next;
        }
        Ok((index, level))
    }

    /// Data block `n` of a file, with its check, without reading every
    /// index block: None past its end. `cache` keeps the index block last
    /// read at each level, so a run of blocks reads each one once.
    fn data_pointer(&self, inode: &Inode, n: usize, cache: &mut [Option<(u32, Block)>; 2]) -> Result<Option<Ptr>> {
        if !inode.is_big() {
            return Ok(inode.blocks.get(n).map(|&b| (b, inode.checks.get(n).copied().unwrap_or(0))));
        }
        if n >= inode.block_count as usize {
            return Ok(None);
        }
        if !inode.is_v8() {
            let Some(&index) = inode.blocks.get(n / INDEX_BLOCKS) else { return Ok(None) };
            let block = self.cached_index(&mut cache[0], (index, 0))?;
            return Ok(Some((get_u32(block, (n % INDEX_BLOCKS) * 4), 0)));
        }
        let depth = u32::from(inode.depth);
        if depth > 2 {
            return Err(Error::Corrupt(format!("a file has {depth} levels of index")));
        }
        let slot = n / INDEX8_POINTERS.pow(depth);
        let Some(&number) = inode.blocks.get(slot) else { return Ok(None) };
        let mut pointer = (number, inode.checks.get(slot).copied().unwrap_or(0));
        for level in 0..depth {
            if pointer.0 == 0 {
                return Ok(Some((0, 0))); // under a hole, a hole
            }
            // How many data blocks each pointer in this index block covers.
            let span = INDEX8_POINTERS.pow(depth - 1 - level);
            let block = self.cached_index(&mut cache[level as usize], pointer)?;
            pointer = get_pointer(block, (n / span % INDEX8_POINTERS) * POINTER)
                .ok_or_else(|| Error::Corrupt(format!("index block {} names a block past the volume", pointer.0)))?;
        }
        Ok(Some(pointer))
    }

    /// The index block `pointer` points to: from `slot` if it is the one
    /// last read there, else read (and checked) into it.
    fn cached_index<'a>(&self, slot: &'a mut Option<(u32, Block)>, pointer: Ptr) -> Result<&'a Block> {
        if slot.as_ref().is_none_or(|(number, _)| *number != pointer.0) {
            *slot = Some((pointer.0, self.read_index(pointer)?));
        }
        Ok(&slot.as_ref().expect("just read").1)
    }

    /// An index block, checked to be inside the volume, and against its
    /// pointer's check.
    fn read_index(&self, pointer: Ptr) -> Result<Block> {
        let number = pointer.0;
        if number < FIRST_DATA || number >= self.sb.total_blocks {
            return Err(Error::Corrupt(format!("index block {number} is outside the volume")));
        }
        self.read_checked(pointer)
    }

    /// How many levels of index blocks a version-8 inode of `count` data
    /// blocks has: none while its own pointers name them all, one while
    /// its pointers to index blocks do, else two.
    fn depth8(&self, count: usize) -> u16 {
        #[cfg(test)]
        let (one, two) = self.depths;
        #[cfg(not(test))]
        let (one, two) = (INODE8_POINTERS, INODE8_POINTERS * INDEX8_POINTERS);
        if count <= one {
            0
        } else if count <= two {
            1
        } else {
            2
        }
    }

    /// Writes a new inode for a file of `size` bytes in `blocks` (each
    /// with the check its old parent carried, or 0): the blocks named in
    /// it, or - more than it holds - index blocks, new ones, written
    /// first. Returns the inode's block and check. A big file needs a
    /// version-3 volume: the caller made sure (`allow_big_files`). On a
    /// version-4 volume the inode is stamped with the coming commit's
    /// generation, and names two blocks fewer itself. On a version-8
    /// volume it is a version-8 inode (`write_inode8`); `old`, the inode
    /// it replaces, gives it its owner, group and mode.
    fn write_inode(&mut self, size: u64, kind: u32, blocks: Vec<Ptr>, old: Option<&Inode>) -> Result<Ptr> {
        if self.checksumming() {
            return self.write_inode8(size, kind, blocks, old);
        }
        let blocks: Vec<u32> = blocks.into_iter().map(|p| p.0).collect();
        let inode = if blocks.len() <= self.direct_slots() {
            Inode::new(size, kind, blocks)
        } else {
            debug_assert!(self.sb.version >= VERSION_BIG_FILES);
            let mut index = Vec::with_capacity(blocks.len().div_ceil(INDEX_BLOCKS));
            for chunk in blocks.chunks(INDEX_BLOCKS) {
                let mut block = empty_block();
                for (i, &number) in chunk.iter().enumerate() {
                    put_u32(&mut block, i * 4, number);
                }
                index.push(self.write_meta(&block)?.0);
            }
            Inode::big(size, kind, blocks.len() as u64, index)
        };
        let inode = if self.timing() {
            let time = self.time_now();
            inode.timed(self.next_stamp(), time)
        } else if self.stamping() {
            inode.stamped(self.next_stamp())
        } else {
            inode
        };
        self.write_meta(&inode.to_block())
    }

    /// A version-8 inode: each data block named with its check, through
    /// as many levels of index blocks as it needs (`depth8`), written
    /// from the bottom up so each knows the checks of the level below.
    /// It keeps the owner, group and mode of the inode it replaces, and
    /// how many names it has (J109) and its attributes (J111), if that
    /// was one of version 8; and it changed now.
    fn write_inode8(&mut self, size: u64, kind: u32, blocks: Vec<Ptr>, old: Option<&Inode>) -> Result<Ptr> {
        let time = self.time_now();
        let stamp = self.next_stamp();
        let old = old.filter(|inode| inode.is_v8());
        let mut meta = old.map_or(Meta { key: self.new_file_key, ..Meta::new(MODE_FILE) }, |inode| inode.meta);
        meta.changed = time;
        let links = old.map_or(1, |inode| inode.links);
        let attributes = old.map_or((0, 0), |inode| inode.attributes);
        self.write_inode8_as(size, kind, blocks, meta, stamp, time, links, attributes)
    }

    /// The same, with the metadata, stamp, time, link count and
    /// attribute block given.
    #[allow(clippy::too_many_arguments)]
    fn write_inode8_as(&mut self, size: u64, kind: u32, blocks: Vec<Ptr>, meta: Meta, stamp: u64, time: u64, links: u16, attributes: Ptr) -> Result<Ptr> {
        let count = blocks.len();
        let mut level = Vec::with_capacity(count);
        for (number, known) in blocks {
            level.push((number, self.check_of(number, known)));
        }
        let depth = self.depth8(count);
        for _ in 0..depth {
            let mut up = Vec::with_capacity(level.len().div_ceil(INDEX8_POINTERS));
            for chunk in level.chunks(INDEX8_POINTERS) {
                // An index block of nothing but holes is a hole itself.
                if chunk.iter().all(|p| p.0 == 0) {
                    up.push((0, 0));
                } else {
                    up.push(self.write_meta(&index8_block(chunk))?);
                }
            }
            level = up;
        }
        let inode = Inode { links, attributes, ..Inode::new8(size, kind, count as u64, depth, level, meta, stamp, time) };
        self.write_meta(&inode.to_block())
    }

    /// Runs a change. If it fails partway, the blocks it allocated were
    /// never committed, so the free map goes back to what it was before
    /// it - kept aside first, a copy of a bit a block.
    ///
    /// (It was rebuilt by walking the whole tree. That cost a read of
    /// every directory and inode for each failed request, and on a
    /// volume holding one damaged file anywhere the walk stopped at it,
    /// with the map half built: the next change could have been given a
    /// block in use.)
    ///
    /// `impl FnOnce(&mut Self) -> Result<T>` accepts any closure that
    /// takes the volume. The change itself is written inline at each
    /// call site; this wrapper supplies the cleanup, once.
    fn change<T>(&mut self, operation: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.id_first_use()?;
        self.record_first_use()?;
        let before = (self.used.clone(), self.used_count, self.fresh.len(), self.sb.generation);
        let result = operation(self);
        if result.is_err() {
            if self.sb.generation == before.3 {
                // Nothing committed: what it took is given back.
                (self.used, self.used_count) = (before.0, before.1);
                self.fresh.truncate(before.2);
                // What it took is free again: no answer read from it stays.
                self.names.get_mut().keep_used(&self.used);
            } else {
                // A commit landed and something after it failed: the map
                // is that commit's; walk to be sure. (The original error
                // is the one worth reporting.)
                let _ = self.rebuild_free_map();
            }
        }
        result
    }

    /// The first block of each directory on the way down `dirs`: the
    /// root's, then one per name. Fails if a name is missing, or is a
    /// file.
    fn descend(&self, dirs: &[&str]) -> Result<Vec<Ptr>> {
        self.descend_from(self.root(), dirs)
    }

    /// The same, down a tree whose root directory starts at `root` -
    /// which need not be the committed one: a change made of two steps
    /// walks, for its second, the tree its first step wrote.
    fn descend_from(&self, root: Ptr, dirs: &[&str]) -> Result<Vec<Ptr>> {
        let mut firsts = vec![root];
        for name in dirs {
            let here = firsts[firsts.len() - 1];
            let entry = self.find_in(here, name)?.ok_or(Error::NotFound)?;
            if entry.kind != TYPE_DIR {
                return Err(Error::NotDirectory);
            }
            firsts.push((entry.inode, entry.check));
        }
        Ok(firsts)
    }

    /// The entry called `leaf` in the directory `dirs` leads to, if
    /// there is one.
    ///
    /// A name of a file in the inode table (J109) comes back as that
    /// file: the table's inode, size and kind, under the name asked for
    /// (`find_name` gives the name itself).
    fn find(&self, dirs: &[&str], leaf: &str) -> Result<Option<DirEntry>> {
        let root = self.root();
        match self.find_name(dirs, leaf)? {
            Some(entry) => self.resolve(root, entry).map(Some),
            None => Ok(None),
        }
    }

    /// The entry called `leaf` in the directory `dirs` leads to, as it
    /// is: a name of a file in the inode table is TYPE_LINKED, its
    /// number.
    fn find_name(&self, dirs: &[&str], leaf: &str) -> Result<Option<DirEntry>> {
        let firsts = self.descend(dirs)?;
        self.find_in(firsts[dirs.len()], leaf)
    }

    // ---- hard links (J109) ---------------------------------------------

    /// The inode table's entry for the file numbered `number`, in the
    /// tree at `root`. A name for a number the table has not is damage.
    fn table_entry(&self, root: Ptr, number: u32) -> Result<DirEntry> {
        let missing = || Error::Corrupt(format!("a name for file {number}, which the inode table has not"));
        let table = self.find_in(root, TABLE_NAME)?.filter(|t| t.kind == TYPE_DIR).ok_or_else(missing)?;
        let entry = self.find_in((table.inode, table.check), &table_name(number))?.ok_or_else(missing)?;
        if entry.kind != TYPE_FILE && entry.kind != TYPE_SYMLINK && entry.kind != TYPE_SOCKET {
            return Err(Error::Corrupt(format!("the inode table's file {number} is neither a file, a symbolic link nor a socket")));
        }
        Ok(entry)
    }

    /// `entry` as the file it names: itself, or - a name of a file in
    /// the inode table - that file's entry under this name.
    fn resolve(&self, root: Ptr, entry: DirEntry) -> Result<DirEntry> {
        if entry.kind != TYPE_LINKED {
            return Ok(entry);
        }
        let file = self.table_entry(root, entry.inode)?;
        Ok(DirEntry { name: entry.name, ..file })
    }

    /// A number no file in the tree at `root`'s inode table has: one
    /// past the highest (from 1: 0 marks an unused slot).
    fn next_number(&mut self, root: Ptr) -> Result<u32> {
        let Some(table) = self.find_in(root, TABLE_NAME)?.filter(|t| t.kind == TYPE_DIR) else { return Ok(1) };
        let mut highest = 0u32;
        for entry in self.entries((table.inode, table.check))? {
            let number = entry.name_lossy();
            let number = u32::from_str_radix(&number, 16).map_err(|_| Error::Corrupt(format!("the inode table holds {number:?}, not a number")))?;
            highest = highest.max(number);
        }
        highest.checked_add(1).ok_or(Error::Full)
    }

    /// The tree at `root` with an inode table: as it is if it has one,
    /// else with an empty one added.
    fn with_table(&mut self, root: Ptr) -> Result<Ptr> {
        if self.find_in(root, TABLE_NAME)?.is_some() {
            return Ok(root);
        }
        let time = self.time_seen();
        let meta = Meta { changed: time, ..Meta::new(MODE_DIR) };
        let first = self.write_meta(&DirBlock::new8(Vec::new(), 0, 0, Some(DirMeta::new(meta, time))).to_block())?;
        self.rewrite_path_from(root, &[], TABLE_NAME, Some(DirEntry::new(TABLE_NAME, first.0, 0, TYPE_DIR).checked(first.1)))
    }

    /// A new copy of the inode at `pointer`, of version 8's layout, with
    /// `links` names.
    fn inode_with_links(&mut self, pointer: Ptr, links: u16) -> Result<Ptr> {
        let mut inode = self.read_inode(pointer)?;
        if !inode.is_v8() {
            let upgraded = self.inode_with_meta(pointer, |_, _| {})?;
            inode = self.read_inode(upgraded)?;
        }
        self.write_meta(&Inode { links, ..inode }.to_block())
    }

    /// In the tree at `root`, one name fewer for the file numbered
    /// `number`: its link count one less - or, its last name gone, its
    /// entry out of the table, and with it (once committed) its blocks.
    fn unlink_number(&mut self, root: Ptr, number: u32) -> Result<Ptr> {
        let file = self.table_entry(root, number)?;
        let name = table_name(number);
        let inode = self.read_inode((file.inode, file.check))?;
        if inode.links <= 1 {
            return self.rewrite_path_from(root, &[TABLE_NAME], &name, None);
        }
        let fewer = self.inode_with_links((file.inode, file.check), inode.links - 1)?;
        self.rewrite_path_from(root, &[TABLE_NAME], &name, Some(DirEntry { inode: fewer.0, check: fewer.1, ..file }))
    }

    /// Whether file `number`, in the tree at `root`, has one name left.
    fn is_last_name(&mut self, root: Ptr, number: u32) -> Result<bool> {
        let file = self.table_entry(root, number)?;
        Ok(self.read_inode((file.inode, file.check))?.links <= 1)
    }

    /// Gives the file `from` names a second name, `to` (`link`, J109):
    /// both are the same file from then on - a write through one is
    /// read through the other, and it is gone only when every name is.
    /// A file or a symbolic link; not a directory (IsDirectory), and not
    /// to a name that is there (Exists). One commit; the volume is raised
    /// to version 9 first.
    ///
    /// A file with one name keeps its inode where its directory says. At
    /// its second, the inode moves into the inode table under a new
    /// number, its link count 2, and both names become that number.
    pub fn link(&mut self, from: &str, to: &str) -> Result<()> {
        let (from_dirs, from_name) = split_leaf(from)?;
        let (to_dirs, to_name) = split_leaf(to)?;
        let entry = self.find_name(&from_dirs, from_name)?.ok_or(Error::NotFound)?;
        if entry.kind == TYPE_DIR {
            return Err(Error::IsDirectory);
        }
        // A socket's node keeps its one name (unix-named-2): the file
        // service keeps its listener by that name.
        if entry.kind == TYPE_SOCKET {
            return Err(Error::IsSocket);
        }
        if self.find_name(&to_dirs, to_name)?.is_some() {
            return Err(Error::Exists);
        }
        self.allow_name(to_name)?;
        self.allow_checksums()?;
        self.raise_version(VERSION_LINKS)?;
        self.change(|v| {
            let root = v.root();
            let (number, root) = if entry.kind == TYPE_LINKED {
                let file = v.table_entry(root, entry.inode)?;
                let links = v.read_inode((file.inode, file.check))?.links;
                let more = links.checked_add(1).ok_or(Error::TooBig)?;
                let new = v.inode_with_links((file.inode, file.check), more)?;
                let name = table_name(entry.inode);
                let root = v.rewrite_path_from(root, &[TABLE_NAME], &name, Some(DirEntry { inode: new.0, check: new.1, ..file }))?;
                (entry.inode, root)
            } else {
                let number = v.next_number(root)?;
                let new = v.inode_with_links((entry.inode, entry.check), 2)?;
                let root = v.with_table(root)?;
                let name = table_name(number);
                let file = DirEntry::new(&name, new.0, entry.size, entry.kind).checked(new.1);
                let root = v.rewrite_path_from(root, &[TABLE_NAME], &name, Some(file))?;
                let first = DirEntry::new(from_name, number, 0, TYPE_LINKED);
                (number, v.rewrite_path_from(root, &from_dirs, from_name, Some(first))?)
            };
            let second = DirEntry::new(to_name, number, 0, TYPE_LINKED);
            let root = v.rewrite_path_from(root, &to_dirs, to_name, Some(second))?;
            // The names the indexes know it by (J112).
            let (from_path, to_path) = (join(&from_dirs, from_name), join(&to_dirs, to_name));
            let root = v.index_linked(root, number, &[&from_path, &to_path])?;
            v.commit(root)
        })
    }

    /// Changes one entry of the directory `dirs` leads to - and, because
    /// nothing committed is ever written over, every directory above it.
    ///
    /// The directory gets a new copy with the entry changed. That copy
    /// starts at a new block, so the entry that names this directory in
    /// its parent must change too - which is a change to the parent, and
    /// so on up. What comes back is the first block of a new root: one
    /// new path from the top of the tree down to the change, with
    /// everything off that path shared, untouched, with the old tree.
    /// Committing that root publishes the whole change at once.
    fn rewrite_path(&mut self, dirs: &[&str], leaf: &str, replacement: Option<DirEntry>) -> Result<Ptr> {
        self.rewrite_path_from(self.root(), dirs, leaf, replacement)
    }

    /// The same, starting from the tree whose root directory starts at
    /// `root`. Nothing of that tree is written over either, committed
    /// or not: the result is one more new root.
    ///
    /// A file replaced under a name of a file in the inode table (J109)
    /// - a write, a truncation, new metadata: an entry of the same name
    /// that is not itself a linked one - is replaced in the table, so
    /// every name sees it.
    fn rewrite_path_from(&mut self, root: Ptr, dirs: &[&str], leaf: &str, replacement: Option<DirEntry>) -> Result<Ptr> {
        let firsts = self.descend_from(root, dirs)?;
        // The volume's own files - the inode table, the indexes - are
        // no user's: no index holds them.
        let own = match dirs.first() {
            Some(&first) => hidden_in_root(first),
            None => hidden_in_root(leaf),
        };
        let mut was = None;
        if let Some(new) = replacement.filter(|e| e.kind != TYPE_LINKED && e.is_named(leaf)) {
            was = self.find_in(firsts[dirs.len()], leaf)?;
            if let Some(linked) = was.filter(|e| e.kind == TYPE_LINKED) {
                let name = table_name(linked.inode);
                // (Only a file or a symbolic link: nothing else is
                // ever given a second name.)
                if new.kind == TYPE_DIR {
                    return Err(Error::Corrupt(format!("a directory written over a name of file {}", linked.inode)));
                }
                let before = self.table_entry(root, linked.inode)?;
                let in_table = DirEntry::new(&name, new.inode, new.size, new.kind).checked(new.check);
                let root = self.rewrite_path_from(root, &[TABLE_NAME], &name, Some(in_table))?;
                return self.own_changed(root, linked.inode, &before, &new);
            }
        }
        let mut new = self.rewrite_directory(firsts[dirs.len()], leaf, replacement)?;
        for depth in (0..dirs.len()).rev() {
            let entry = DirEntry::new(dirs[depth], new.0, 0, TYPE_DIR).checked(new.1);
            new = self.rewrite_directory(firsts[depth], dirs[depth], Some(entry))?;
        }
        // A new regular file, where its own fields are indexed: numbered,
        // and in the indexes.
        match replacement {
            Some(file) if !own && file.kind == TYPE_FILE && was.is_none_or(|w| w.kind == TYPE_FILE) && self.own_indexed(new)? => self.own_made(new, dirs, leaf, file),
            _ => Ok(new),
        }
    }

    /// Whether the tree at `root` keeps an index of a file's own name,
    /// size or time. Asked of every write: the answer is kept with the
    /// indexes' directory it was read from.
    fn own_indexed(&mut self, root: Ptr) -> Result<bool> {
        let Some(dir) = self.find_in(root, INDEX_DIR)? else { return Ok(false) };
        let at = (dir.inode, dir.check);
        if let Some((seen, own)) = self.own_indexes.filter(|(seen, _)| *seen == at) {
            let _ = seen;
            return Ok(own);
        }
        let own = self.load_indexes(root)?.is_some_and(|indexes| indexes.list.iter().any(|i| built_in_kind(&i.name).is_some()));
        self.own_indexes = Some((at, own));
        Ok(own)
    }

    /// The indexes of a file's own size and time kept true as file
    /// `number`, numbered, goes from `before` to `after` (its entries in
    /// the inode table). The new root.
    fn own_changed(&mut self, root: Ptr, number: u32, before: &DirEntry, after: &DirEntry) -> Result<Ptr> {
        if after.kind != TYPE_FILE || !self.own_indexed(root)? {
            return Ok(root);
        }
        let old = self.read_inode((before.inode, before.check))?;
        let new = self.read_inode((after.inode, after.check))?;
        if (old.size, old.time / 1_000_000_000) == (new.size, new.time / 1_000_000_000) {
            return Ok(root);
        }
        let Some(mut indexes) = self.load_indexes(root)? else { return Ok(root) };
        for index in indexes.list.iter_mut().filter(|i| i.name == "size" || i.name == "modified") {
            let keys = |inode: &Inode| Indexed { attributes: &[], own: Some((inode.size, inode.time, &[])) }.keys(&index.name, index.kind);
            let (from, to) = (keys(&old), keys(&new));
            if from != to {
                for key in from {
                    self.index_remove(index, &(key, number))?;
                }
                for key in to {
                    self.index_insert(index, key, number)?;
                }
            }
        }
        self.store_indexes(root, &mut indexes)
    }

    /// A regular file `entry` just written at `dirs`/`leaf` in the tree
    /// at `root`, with no number, where a file's own fields are indexed:
    /// numbered, named, and put in every index that holds it. The new
    /// root.
    fn own_made(&mut self, root: Ptr, dirs: &[&str], leaf: &str, entry: DirEntry) -> Result<Ptr> {
        let (number, root) = self.number_name(root, dirs, leaf, entry)?;
        let Some(mut indexes) = self.load_indexes(root)? else { return Ok(root) };
        let path = if dirs.is_empty() { String::from(leaf) } else { format!("{}/{leaf}", dirs.join("/")) };
        self.names_insert(&mut indexes, number, &path)?;
        let inode = self.read_inode((entry.inode, entry.check))?;
        let attributes = self.attributes_of(&inode)?;
        let leaves = [leaf];
        let file = Indexed { attributes: &attributes, own: Some((inode.size, inode.time, &leaves[..])) };
        for index in indexes.list.iter_mut() {
            for key in file.keys(&index.name, index.kind) {
                self.index_insert(index, key, number)?;
            }
        }
        self.store_indexes(root, &mut indexes)
    }

    /// The tree at `root` with many entries of the directory `dirs`
    /// leads to changed at once (`edits`, as `rewrite_directory`'s, each
    /// a name and its replacement): the directory written once, whole,
    /// and the path above it. No name in it may be one of a file in the
    /// inode table that an edit writes over (`rewrite_path_from` turns
    /// that into a change to the table; this does not).
    fn rewrite_many(&mut self, root: Ptr, dirs: &[&str], edits: &[(String, Option<DirEntry>)]) -> Result<Ptr> {
        let firsts = self.descend_from(root, dirs)?;
        let first = firsts[dirs.len()];
        let block = self.first_block(first)?;
        let meta = dir_meta(&block).or(Some(DirMeta::new(Meta::new(MODE_DIR), 0)));
        let mut entries = self.entries(first)?;
        let mut changed = false;
        for (name, edit) in edits {
            changed |= change_entries(&mut entries, name.as_bytes(), *edit)?;
        }
        let meta = self.touched(meta, changed);
        let eight = self.checksumming();
        let mut new = if pack_as(&entries, eight).len() > HASH_FROM_BLOCKS && self.lowest >= VERSION_FREE_MAP {
            self.write_hashed(entries, HASH_BUCKETS_MIN, meta)?
        } else {
            self.write_chain(&entries, meta)?
        };
        for depth in (0..dirs.len()).rev() {
            let entry = DirEntry::new(dirs[depth], new.0, 0, TYPE_DIR).checked(new.1);
            new = self.rewrite_directory(firsts[depth], dirs[depth], Some(entry))?;
        }
        Ok(new)
    }

    /// Writes a complete new copy of the directory that starts at
    /// `first` with one entry replaced, added (`replacement` named
    /// something new) or removed (`replacement` None), and returns the
    /// copy's first block.
    ///
    /// On a volume of version 8 the copy is written in its layouts, with
    /// the directory's metadata from its first block (or, from a block of
    /// an older layout, which has none, a directory's defaults).
    fn rewrite_directory(&mut self, first: Ptr, name: &str, replacement: Option<DirEntry>) -> Result<Ptr> {
        let eight = self.checksumming();
        let block = self.first_block(first)?;
        let meta = dir_meta(&block).or(Some(DirMeta::new(Meta::new(MODE_DIR), 0)));
        let most = if eight { HASH8_BUCKETS_MAX } else { HASH_BUCKETS_MAX };
        let key = name.as_bytes();
        // A hashed directory: only the bucket the name is in changes, and
        // the index that points to it (J72) - unless the bucket would
        // need a second block, and then it has twice the buckets.
        if let Some(mut buckets) = self.index_of(first.0, &block)? {
            // More buckets than version 8's index holds (version 7's
            // most): hashed again, all of it.
            if buckets.len() > most {
                let mut all = Vec::new();
                for &chain in buckets.iter().filter(|b| b.0 != 0) {
                    all.extend(self.chain_entries(chain)?);
                }
                let changed = change_entries(&mut all, key, replacement)?;
                let meta = self.touched(meta, changed);
                return self.write_hashed(all, HASH_BUCKETS_MIN, meta);
            }
            // A new name for an entry is the old one taken out of its
            // bucket and the new one put into its own: in another bucket,
            // as often as not. (Replaced where it stood, the entry was in
            // a bucket its name does not lead to, and could not be found.)
            let mut edits: Vec<(&[u8], Option<DirEntry>)> = vec![(key, replacement)];
            let renamed = replacement.filter(|e| !e.is_named(name));
            if let Some(entry) = &renamed {
                if bucket_of(entry.name_bytes(), buckets.len()) != bucket_of(key, buckets.len()) {
                    edits = vec![(key, None), (entry.name_bytes(), renamed)];
                }
            }
            let mut changed = false;
            for (i, &(key, edit)) in edits.iter().enumerate() {
                let bucket = bucket_of(key, buckets.len());
                let mut entries = match buckets[bucket] {
                    (0, _) => Vec::new(),
                    chain => self.chain_entries(chain)?,
                };
                changed |= change_entries(&mut entries, key, edit)?;
                if pack_as(&entries, eight).len() > 1 && buckets.len() < most {
                    let mut all = Vec::new();
                    for (other, &chain) in buckets.iter().enumerate() {
                        if other != bucket && chain.0 != 0 {
                            all.extend(self.chain_entries(chain)?);
                        }
                    }
                    all.extend(entries);
                    for &(key, edit) in &edits[i + 1..] {
                        changed |= change_entries(&mut all, key, edit)?;
                    }
                    let meta = self.touched(meta, changed);
                    return self.write_hashed(all, buckets.len() * 2, meta);
                }
                buckets[bucket] = if entries.is_empty() { (0, 0) } else { self.write_chain(&entries, None)? };
            }
            let meta = self.touched(meta, changed);
            return self.write_hash_index(&buckets, meta);
        }

        let mut entries = self.chain_entries(first)?;
        let changed = change_entries(&mut entries, key, replacement)?;
        let meta = self.touched(meta, changed);

        // Big enough to hash, on a volume that may hold hashed
        // directories (version 7 in both slots).
        if pack_as(&entries, eight).len() > HASH_FROM_BLOCKS && self.lowest >= VERSION_FREE_MAP {
            return self.write_hashed(entries, HASH_BUCKETS_MIN, meta);
        }
        self.write_chain(&entries, meta)
    }

    /// A directory's metadata after a change to it: if names in it came
    /// or went (`changed`), on a volume of version 8, it was modified and
    /// changed now (POSIX's directory times); else as it was - a new copy
    /// of a directory because something below it changed is no change to
    /// it.
    fn touched(&mut self, meta: Option<DirMeta>, changed: bool) -> Option<DirMeta> {
        match meta {
            Some(dir) if changed && self.checksumming() => {
                let now = self.time_seen();
                Some(DirMeta { meta: Meta { changed: now, ..dir.meta }, modified: now, ..dir })
            }
            other => other,
        }
    }

    /// Writes `entries` as a hashed directory of at least `buckets`
    /// buckets - doubled until each holds one block of names, or there
    /// are as many as its index holds - and returns its index's block.
    fn write_hashed(&mut self, entries: Vec<DirEntry>, mut buckets: usize, meta: Option<DirMeta>) -> Result<Ptr> {
        let eight = self.checksumming();
        let most = if eight { HASH8_BUCKETS_MAX } else { HASH_BUCKETS_MAX };
        let split = |buckets: usize| {
            let mut split: Vec<Vec<DirEntry>> = vec![Vec::new(); buckets];
            for entry in &entries {
                split[bucket_of(entry.name_bytes(), buckets)].push(*entry);
            }
            split
        };
        let mut names = split(buckets);
        while buckets < most && names.iter().any(|bucket| pack_as(bucket, eight).len() > 1) {
            buckets *= 2;
            names = split(buckets);
        }
        let mut firsts = vec![(0, 0); buckets];
        for (bucket, list) in names.iter().enumerate() {
            if !list.is_empty() {
                firsts[bucket] = self.write_chain(list, None)?;
            }
        }
        self.write_hash_index(&firsts, meta)
    }

    /// Writes `entries` as a new chain of directory blocks, and returns
    /// its first block. A directory, or a bucket, of more than
    /// MAX_DIR_BLOCKS blocks is refused.
    ///
    /// On a volume of version 8: JAF8 blocks, each entry with the check
    /// of what it names, and `meta` - the directory's metadata - in the
    /// first (a bucket of a hashed directory has none: its index keeps
    /// it).
    fn write_chain(&mut self, entries: &[DirEntry], meta: Option<DirMeta>) -> Result<Ptr> {
        let eight = self.checksumming();
        let mut entries = entries.to_vec();
        if eight {
            for entry in entries.iter_mut().filter(|e| e.inode != 0) {
                entry.check = self.check_of(entry.inode, entry.check);
            }
        }
        // Where each block's entries start.
        let starts: Vec<usize> = pack_as(&entries, eight).iter().scan(0, |at, chunk| Some(core::mem::replace(at, *at + chunk.len()))).collect();
        if starts.len() > MAX_DIR_BLOCKS {
            return Err(Error::Full);
        }

        // Allocate every block first, so each one can be written once,
        // already pointing at the next. C streams instead, patching the
        // previous block's `next` afterwards - to keep a 4 KB-per-entry
        // array off a small ring-3 stack. The host has room, and the
        // blocks come out identical either way.
        let mut numbers = Vec::with_capacity(starts.len());
        for _ in 0..starts.len() {
            numbers.push(self.allocate_meta()?);
        }

        // Each block's entries taken off the end of the list, the first
        // block's the list itself (j115-8: not each 280-byte entry copied
        // once more into a block's own list).
        let mut blocks = Vec::with_capacity(starts.len());
        for &start in starts.iter().rev() {
            blocks.push(if start == 0 { core::mem::take(&mut entries) } else { entries.split_off(start) });
        }
        blocks.reverse();
        if !eight {
            let mut check = 0;
            for (i, chunk) in blocks.into_iter().enumerate() {
                let next = numbers.get(i + 1).copied().unwrap_or(0);
                let block = DirBlock::new(chunk, next).to_block();
                let written = self.write_meta_at(numbers[i], &block)?.1;
                if i == 0 {
                    check = written;
                }
            }
            return Ok((numbers[0], check));
        }
        // Version 8: the last block first, so that each block, written
        // once, carries the check of the one after it.
        let mut next = (0, 0);
        for (i, chunk) in blocks.into_iter().enumerate().rev() {
            let block = DirBlock::new8(chunk, next.0, next.1, if i == 0 { meta } else { None }).to_block();
            next = self.write_meta_at(numbers[i], &block)?;
        }
        Ok(next)
    }

    /// Writes a new index of a hashed directory, its buckets starting
    /// at `buckets`, and returns its block: the directory's first. On a
    /// volume of version 8 it is a JAH8 index: each bucket with its
    /// check, and the directory's metadata.
    fn write_hash_index(&mut self, buckets: &[Ptr], meta: Option<DirMeta>) -> Result<Ptr> {
        let mut block = empty_block();
        if self.checksumming() {
            put_u32(&mut block, 0, HASH_MAGIC8);
            put_u32(&mut block, 4, buckets.len() as u32);
            if let Some(meta) = &meta {
                put_dir_meta(&mut block, meta);
            }
            for (bucket, &(first, known)) in buckets.iter().enumerate() {
                let check = self.check_of(first, known);
                put_pointer(&mut block, HASH8_HEADER + POINTER * bucket, first, check);
            }
        } else {
            put_u32(&mut block, 0, HASH_MAGIC);
            put_u32(&mut block, 4, buckets.len() as u32);
            for (bucket, &(first, _)) in buckets.iter().enumerate() {
                put_u32(&mut block, HASH_HEADER + 4 * bucket, first);
            }
        }
        self.write_meta(&block)
    }

    // ---- reading ----------------------------------------------------

    /// What is in the root directory.
    pub fn list(&mut self) -> Result<Vec<FileInfo>> {
        self.list_in("")
    }

    /// What is in the directory `path` names ("" is the root).
    ///
    /// The root's inode table (J109) is not listed; a name of a file in
    /// it is listed as that file.
    pub fn list_in(&mut self, path: &str) -> Result<Vec<FileInfo>> {
        let root = self.root();
        self.list_in_tree(root, path)
    }

    /// The same, in the tree at `root`.
    fn list_in_tree(&self, root: Ptr, path: &str) -> Result<Vec<FileInfo>> {
        let dirs = components(path)?;
        let firsts = self.descend_from(root, &dirs)?;
        let mut listed = Vec::new();
        for entry in self.entries(firsts[dirs.len()])? {
            if dirs.is_empty() && [TABLE_NAME, INDEX_DIR, SNAPSHOTS_DIR, QUOTAS_FILE, WIPE_OWED_FILE, RESEAL_OWED_FILE].iter().any(|name| entry.is_named(name)) {
                continue;
            }
            // A name in the inode table: its number, before `resolve`
            // gives the file's own entry in its place.
            let number = if entry.kind == TYPE_LINKED { entry.inode } else { 0 };
            let entry = self.resolve(root, entry)?;
            listed.push(FileInfo { number, ..FileInfo::from(&entry).in_directory(&dirs) });
        }
        Ok(listed)
    }

    /// The file or directory `path` names. The root itself is a
    /// directory with no name.
    pub fn lookup(&mut self, path: &str) -> Result<FileInfo> {
        let root = self.root();
        self.lookup_in_tree(root, path)
    }

    /// The same, in the tree at `root`.
    fn lookup_in_tree(&self, root: Ptr, path: &str) -> Result<FileInfo> {
        let mut dirs = components(path)?;
        let Some(leaf) = dirs.pop() else {
            let (inode, check) = root;
            return Ok(FileInfo { name: String::new(), inode, check, size: 0, kind: TYPE_DIR, path: String::new(), number: 0 });
        };
        let firsts = self.descend_from(root, &dirs)?;
        let Some(entry) = self.find_in(firsts[dirs.len()], leaf)? else { return Err(Error::NotFound) };
        let entry = self.resolve(root, entry)?;
        Ok(FileInfo::from(&entry).in_directory(&dirs))
    }

    /// The number in the inode table of the file `path` names, if it has
    /// more than one name (J109): the same for each of its names, and
    /// for as long as it has them - its inode's block moves with every
    /// change, copy-on-write, so that is no name for it. None for a file
    /// with one name, which its path names well enough (locks-1: two names
    /// of one file share their locks).
    pub fn link_number(&mut self, path: &str) -> Result<Option<u32>> {
        let mut dirs = components(path)?;
        let Some(leaf) = dirs.pop() else { return Ok(None) };
        let entry = self.find_name(&dirs, leaf)?.ok_or(Error::NotFound)?;
        Ok((entry.kind == TYPE_LINKED).then_some(entry.inode))
    }

    /// What `path` is (J76): its kind, size, owner, group, mode, times,
    /// stamp and links - from its inode, or a directory's first block.
    pub fn metadata(&mut self, path: &str) -> Result<Metadata> {
        let root = self.root();
        self.metadata_in_tree(root, path)
    }

    /// The same, in the tree at `root`.
    fn metadata_in_tree(&self, root: Ptr, path: &str) -> Result<Metadata> {
        let names = components(path)?;
        let (pointer, kind, number) = match names.split_last() {
            None => (root, TYPE_DIR, 0),
            Some((leaf, dirs)) => {
                // `find`, in two: the name as it is, then the file.
                let firsts = self.descend_from(root, dirs)?;
                let named = self.find_in(firsts[dirs.len()], leaf)?.ok_or(Error::NotFound)?;
                let number = if named.kind == TYPE_LINKED { named.inode } else { 0 };
                let entry = self.resolve(root, named)?;
                ((entry.inode, entry.check), entry.kind, number)
            }
        };
        // The number is the name's, not the block's: set on what the
        // cache keeps by block (`NameCache`) as it is handed out, never
        // kept with it.
        if let Some(found) = self.names.lock().metadata(pointer, kind) {
            return Ok(Metadata { number, ..found });
        }
        let found = if kind == TYPE_DIR {
            let block = self.first_block(pointer)?;
            let DirMeta { meta, modified, .. } = dir_meta(&block).unwrap_or(DirMeta::new(Meta::new(MODE_DIR), 0));
            Metadata::new(kind, 0, meta, modified, 0, 2)
        } else {
            let inode = self.read_inode(pointer)?;
            let (meta, links) = if inode.is_v8() { (inode.meta, inode.links) } else { (Meta::new(MODE_FILE), 1) };
            Metadata::new(kind, inode.size, meta, inode.time, inode.stamp, links)
        };
        // Kept under the block it came from, as `NameCache` says.
        self.names.lock().put_metadata(pointer, found);
        Ok(Metadata { number, ..found })
    }

    /// Sets the permission bits of `path` (`chmod`; 0o7777 at most, the
    /// rest ignored) - a file, a directory or the root - in one commit.
    /// Metadata is version 8's: an older volume is raised to it first,
    /// as `allow_checksums` does. It changed now.
    pub fn set_mode(&mut self, path: &str, mode: u16) -> Result<()> {
        self.set_meta(path, true, |meta, _, _| meta.mode = mode & 0o7777)
    }

    /// Sets who `path` belongs to (`chown`), in one commit, as `set_mode`.
    pub fn set_owner(&mut self, path: &str, owner: u32, group: u32) -> Result<()> {
        self.set_meta(path, true, |meta, _, _| {
            meta.owner = owner;
            meta.group = group;
        })
    }

    /// Sets when `path` was last read and last modified (`utimensat`):
    /// each one given, the rest as they are - in one commit, as
    /// `set_mode`.
    pub fn set_times(&mut self, path: &str, accessed: Option<u64>, modified: Option<u64>) -> Result<()> {
        self.set_meta(path, true, |meta, time, _| {
            if let Some(accessed) = accessed {
                meta.accessed = accessed;
            }
            if let Some(modified) = modified {
                *time = modified;
            }
        })
    }

    /// Whether reading a file keeps the time it was read (`atime`): off
    /// unless asked, since every read then costs a commit.
    pub fn keep_access_times(&mut self, on: bool) {
        self.access_times = on;
    }

    /// Changes the metadata of `path` with `change` - given its metadata,
    /// its modified time and the time now - and, if `changes`, makes it
    /// changed now (`ctime`): one commit, the new inode or first block,
    /// and the directories above it.
    fn set_meta(&mut self, path: &str, changes: bool, change: impl FnOnce(&mut Meta, &mut u64, u64)) -> Result<()> {
        let names = components(path)?;
        if let Some((leaf, dirs)) = names.split_last() {
            self.find(dirs, leaf)?.ok_or(Error::NotFound)?;
        }
        self.allow_checksums()?;
        self.change(|v| {
            let now = v.time_now();
            let change = |meta: &mut Meta, time: &mut u64| {
                change(meta, time, now);
                if changes {
                    meta.changed = now;
                }
            };
            let root = match names.split_last() {
                None => {
                    let root = v.root();
                    v.dir_with_meta(root, change)?
                }
                Some((leaf, dirs)) => {
                    let entry = v.find(dirs, leaf)?.ok_or(Error::NotFound)?;
                    let pointer = (entry.inode, entry.check);
                    let new = if entry.kind == TYPE_DIR { v.dir_with_meta(pointer, change)? } else { v.inode_with_meta(pointer, change)? };
                    // The same name, the same place in its directory: no
                    // change to the directory's own times.
                    let replaced = DirEntry { inode: new.0, check: new.1, ..entry };
                    v.rewrite_path(dirs, leaf, Some(replaced))?
                }
            };
            v.commit(root)
        })
    }

    /// A new copy of the first block of the directory at `first` - or of
    /// its hashed index - with its metadata changed; the rest of it is
    /// shared. A directory of an older layout is written again whole, in
    /// version 8's.
    fn dir_with_meta(&mut self, first: Ptr, change: impl FnOnce(&mut Meta, &mut u64)) -> Result<Ptr> {
        self.dir_with(first, |dir| change(&mut dir.meta, &mut dir.modified))
    }

    /// `dir_with_meta`, given all the first block keeps of the directory:
    /// its attribute block too (version 23).
    fn dir_with(&mut self, first: Ptr, change: impl FnOnce(&mut DirMeta)) -> Result<Ptr> {
        let mut block = self.first_block(first)?;
        let mut dir = dir_meta(&block).unwrap_or(DirMeta::new(Meta::new(MODE_DIR), 0));
        change(&mut dir);
        self.newest = self.newest.max(dir.modified);
        let magic = get_u32(&block, 0);
        if magic == MAGIC_DIR8 || magic == HASH_MAGIC8 {
            put_dir_meta(&mut block, &dir);
            return self.write_meta(&block);
        }
        match self.index_of(first.0, &block)? {
            Some(buckets) => self.write_hash_index(&buckets, Some(dir)),
            None => {
                let entries = self.chain_entries(first)?;
                self.write_chain(&entries, Some(dir))
            }
        }
    }

    /// A new copy of the inode at `pointer` with its metadata changed:
    /// a version-8 inode, its blocks shared; one of an older layout is
    /// written again in version 8's, its blocks and stamp kept.
    fn inode_with_meta(&mut self, pointer: Ptr, change: impl FnOnce(&mut Meta, &mut u64)) -> Result<Ptr> {
        let inode = self.read_inode(pointer)?;
        let mut meta = if inode.is_v8() { inode.meta } else { Meta { changed: inode.time, ..Meta::new(MODE_FILE) } };
        let mut modified = inode.time;
        change(&mut meta, &mut modified);
        // The volume's times only grow (`time_now`): a time set later
        // than any is the newest one now.
        self.newest = self.newest.max(modified);
        if inode.is_v8() {
            return self.write_meta(&Inode { meta, time: modified, ..inode }.to_block());
        }
        let blocks = self.file_blocks(&inode)?;
        // (An inode of an older layout has one name.)
        self.write_inode8_as(inode.size, inode.kind, blocks, meta, inode.stamp, modified, 1, inode.attributes)
    }

    // ---- attributes (J111) ---------------------------------------------

    /// The attributes of the file, symbolic link or directory at `path`
    /// ("" is the root), by name. A directory's are version 23's: one on
    /// an older volume has none.
    pub fn attributes(&mut self, path: &str) -> Result<Vec<Attribute>> {
        let names = components(path)?;
        let Some((leaf, dirs)) = names.split_last() else {
            let root = self.root();
            return self.dir_attributes_of(root);
        };
        let entry = self.find(dirs, leaf)?.ok_or(Error::NotFound)?;
        if entry.kind == TYPE_DIR {
            return self.dir_attributes_of((entry.inode, entry.check));
        }
        let inode = self.read_inode((entry.inode, entry.check))?;
        self.attributes_of(&inode)
    }

    /// The attributes of the directory whose first block is `first`
    /// (version 23), named by that block.
    fn dir_attributes_of(&mut self, first: Ptr) -> Result<Vec<Attribute>> {
        let block = self.first_block(first)?;
        let pointer = dir_meta(&block).map_or((0, 0), |dir| dir.attributes);
        self.attribute_list(pointer, VERSION_DIR_ATTRIBUTES)
    }

    /// One attribute of `path`: None if it has no such one.
    pub fn attribute(&mut self, path: &str, name: &str) -> Result<Option<Attribute>> {
        Ok(self.attributes(path)?.into_iter().find(|a| a.name == name))
    }

    /// An inode's attributes, read through their block's check.
    fn attributes_of(&mut self, inode: &Inode) -> Result<Vec<Attribute>> {
        if inode.attributes.0 != 0 && !inode.is_v8() {
            return Err(Error::Corrupt(format!("an inode of an older layout names attribute block {}", inode.attributes.0)));
        }
        self.attribute_list(inode.attributes, VERSION_ATTRIBUTES)
    }

    /// The attribute list whose first block `pointer` is, read through
    /// its check: none for (0, 0). One on a volume older than `since` -
    /// the version that may have it - is damage, not attributes.
    fn attribute_list(&mut self, pointer: Ptr, since: u32) -> Result<Vec<Attribute>> {
        if pointer.0 == 0 {
            return Ok(Vec::new());
        }
        if self.sb.version < since {
            return Err(Error::Corrupt(format!("attribute block {} on a volume of version {}", pointer.0, self.sb.version)));
        }
        let block = self.read_checked(pointer)?;
        let corrupt = |why: String| Error::Corrupt(format!("attribute block {}: {why}", pointer.0));
        // A big list (version 24): its first block, and those it names,
        // each read through its check.
        if let Some(more) = big_attributes_more(&block) {
            if self.sb.version < VERSION_BIG_ATTRIBUTES {
                return Err(corrupt(format!("a big list, on a volume of version {}", self.sb.version)));
            }
            let mut blocks = Vec::new();
            for pointer in more.map_err(corrupt)? {
                blocks.push(self.read_checked(pointer)?);
            }
            return parse_big_attributes(&block, &blocks).map_err(corrupt);
        }
        parse_attributes(&block).map_err(corrupt)
    }

    /// Gives `path` the attribute `attribute`, in place of one of the
    /// same name: one commit - its attribute block, its inode and the
    /// directories above it. The file is changed now (`ctime`); its
    /// stamp and modified time stay, so `make` sees no change to it.
    ///
    /// A directory's (and the root's, "") are kept in the same way, named
    /// by its first block (version 23, raised to before the first): one
    /// commit, its new first block - the rest of it shared - and the
    /// directories above it. Indexes (J112) hold files only: a
    /// directory's attributes are in none, and a query names no
    /// directory.
    ///
    /// Refused: a name that is not one (Name), a value its type does
    /// not allow (BadSize), and attributes that would no longer fit
    /// their block (TooBig).
    pub fn set_attribute(&mut self, path: &str, attribute: Attribute) -> Result<()> {
        if !valid_attribute_name(&attribute.name) {
            return Err(Error::Name);
        }
        if !valid_attribute_value(attribute.kind, attribute.value.len()) {
            return Err(Error::BadSize);
        }
        if attribute.name == COMPRESS_ATTRIBUTE {
            self.allow_compression()?;
        }
        self.change_attributes(path, |list| {
            match list.binary_search_by(|a| a.name.as_str().cmp(&attribute.name)) {
                Ok(at) if list[at] == attribute => return false,
                Ok(at) => list[at] = attribute,
                Err(at) => list.insert(at, attribute),
            }
            true
        })
        .map(|_| ())
    }

    /// Takes the attribute `name` from `path`: whether it had it. One
    /// commit, as `set_attribute`; none if it had not.
    pub fn remove_attribute(&mut self, path: &str, name: &str) -> Result<bool> {
        self.change_attributes(path, |list| {
            let before = list.len();
            list.retain(|a| a.name != name);
            list.len() != before
        })
    }

    /// Gives `path` exactly the attributes `list` - what a copy does.
    pub fn set_attributes(&mut self, path: &str, mut list: Vec<Attribute>) -> Result<()> {
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list.dedup_by(|a, b| a.name == b.name);
        if list.iter().any(|a| !valid_attribute_name(&a.name)) {
            return Err(Error::Name);
        }
        if list.iter().any(|a| !valid_attribute_value(a.kind, a.value.len())) {
            return Err(Error::BadSize);
        }
        if list.iter().any(|a| a.name == COMPRESS_ATTRIBUTE) {
            self.allow_compression()?;
        }
        self.change_attributes(path, |now| {
            let changed = *now != list;
            *now = list;
            changed
        })
        .map(|_| ())
    }

    /// The attributes of `path` changed by `edit`, which says whether it
    /// changed them; if it did, one commit. Whether it did.
    fn change_attributes(&mut self, path: &str, edit: impl FnOnce(&mut Vec<Attribute>) -> bool) -> Result<bool> {
        let names = components(path)?;
        let entry = match names.split_last() {
            Some((leaf, dirs)) => self.find(dirs, leaf)?.ok_or(Error::NotFound)?,
            None => return self.change_dir_attributes(&names, edit),
        };
        if entry.kind == TYPE_DIR {
            return self.change_dir_attributes(&names, edit);
        }
        let (dirs, leaf) = split_leaf(path)?;
        let inode = self.read_inode((entry.inode, entry.check))?;
        let old = self.attributes_of(&inode)?;
        let mut list = old.clone();
        if !edit(&mut list) {
            return Ok(false);
        }
        let big = Self::attributes_need(&list)?;
        // Raised before the first attribute is written, as every version
        // is: older code must not mount a volume with blocks it cannot see.
        // To 24 only for a list that needs more than one block.
        self.allow_checksums()?;
        self.raise_version(if big { VERSION_BIG_ATTRIBUTES } else { VERSION_ATTRIBUTES })?;
        self.change(|v| {
            let named = v.find_name(&dirs, leaf)?.ok_or(Error::NotFound)?;
            let entry = v.resolve(v.root(), named)?;
            let mut pointer = (entry.inode, entry.check);
            if !v.read_inode(pointer)?.is_v8() {
                pointer = v.inode_with_meta(pointer, |_, _| {})?;
            }
            let mut inode = v.read_inode(pointer)?;
            inode.attributes = if list.is_empty() { (0, 0) } else { v.write_attribute_list(&list)? };
            inode.meta.changed = v.time_now();
            let new = v.write_meta(&inode.to_block())?;
            let replaced = DirEntry { inode: new.0, check: new.1, ..entry };
            let root = v.rewrite_path(&dirs, leaf, Some(replaced))?;
            // The indexes (J112), in the same commit.
            let number = (named.kind == TYPE_LINKED).then_some(named.inode);
            let root = v.index_attributes(root, &dirs, leaf, number, &old, &list)?;
            v.commit(root)
        })?;
        Ok(true)
    }

    /// `change_attributes` for the directory `names` leads to (none: the
    /// root), version 23: the new attribute block, the directory's first
    /// block written again naming it - its metadata, entries and buckets
    /// as they were, changed now (`ctime`) - and the path above. No index
    /// holds a directory, so none changes.
    fn change_dir_attributes(&mut self, names: &[&str], edit: impl FnOnce(&mut Vec<Attribute>) -> bool) -> Result<bool> {
        let first = match names.split_last() {
            None => self.root(),
            Some((leaf, dirs)) => self.find(dirs, leaf)?.map(|e| (e.inode, e.check)).ok_or(Error::NotFound)?,
        };
        let old = self.dir_attributes_of(first)?;
        let mut list = old;
        if !edit(&mut list) {
            return Ok(false);
        }
        let big = Self::attributes_need(&list)?;
        // Raised first, as every version is: code of 22 must not mount a
        // volume whose directories name blocks it cannot see (nor code of
        // 23 one with a big list).
        self.allow_checksums()?;
        self.raise_version(if big { VERSION_BIG_ATTRIBUTES } else { VERSION_DIR_ATTRIBUTES })?;
        self.change(|v| {
            let attributes = if list.is_empty() { (0, 0) } else { v.write_attribute_list(&list)? };
            let now = v.time_now();
            let named = |dir: &mut DirMeta| {
                dir.attributes = attributes;
                dir.meta.changed = now;
            };
            let root = match names.split_last() {
                None => {
                    let root = v.root();
                    v.dir_with(root, named)?
                }
                Some((leaf, dirs)) => {
                    let entry = v.find(dirs, leaf)?.filter(|e| e.kind == TYPE_DIR).ok_or(Error::NotFound)?;
                    let new = v.dir_with((entry.inode, entry.check), named)?;
                    v.rewrite_path(dirs, leaf, Some(DirEntry { inode: new.0, check: new.1, ..entry }))?
                }
            };
            v.commit(root)
        })?;
        Ok(true)
    }

    // ---- indexes and queries (J112) ---------------------------------

    /// The attributes indexed on the volume, and the type of each.
    pub fn indexes(&mut self) -> Result<Vec<(String, u32)>> {
        let root = self.root();
        let Some(indexes) = self.load_indexes(root)? else { return Ok(Vec::new()) };
        let mut list: Vec<(String, u32)> = indexes.list.iter().map(|index| (index.name.clone(), index.kind)).collect();
        list.sort();
        Ok(list)
    }

    /// Indexes the attribute `name` of type `kind` (`mkindex`): every
    /// file with an attribute of that name and type is in it from then
    /// on, found by a query on its value. One commit, which walks the
    /// whole tree once for the files that have one already; the volume
    /// is raised to version 11 first.
    ///
    /// A file's own `name`, `size` or `modified` is indexed too, as a
    /// string, an int64 and a time: every regular file is numbered, and
    /// the volume raised to version 14 (an index of an attribute alone
    /// raises it to 13).
    ///
    /// Refused: a name that is not one: Name; a type that is not
    /// indexed (RAW), or not a file's own field's: BadSize; an index
    /// there already: Exists.
    pub fn make_index(&mut self, name: &str, kind: u32) -> Result<()> {
        self.make_index_as(name, kind, if built_in_kind(name).is_some() { VERSION_OWN_INDEXES } else { VERSION_NAME_TREES })
    }

    /// The same, the volume raised to `version` only: 11 makes an index
    /// as version 11 did, a list (the tests' volumes of that version).
    pub(crate) fn make_index_as(&mut self, name: &str, kind: u32, version: u32) -> Result<()> {
        if !valid_attribute_name(name) {
            return Err(Error::Name);
        }
        // A file's own field: of its one type only.
        if !indexable(kind) || built_in_kind(name).is_some_and(|wanted| wanted != kind) {
            return Err(Error::BadSize);
        }
        // (Nothing before 14 keeps a file's own fields' indexes.)
        let version = if built_in_kind(name).is_some() { version.max(VERSION_OWN_INDEXES) } else { version };
        if self.indexes()?.iter().any(|(have, _)| have == name) {
            return Err(Error::Exists);
        }
        self.allow_checksums()?;
        self.raise_version(version)?;
        self.change(|v| {
            let root = v.root();
            let mut indexes = v.load_indexes(root)?.unwrap_or_default();
            let mut taken = 0;
            for index in &indexes.list {
                taken = taken.max(u32::from_str_radix(&index.file, 16).unwrap_or(0));
            }
            let trees = v.lowest >= VERSION_INDEX_TREES;
            indexes.list.push(IndexFile::new(index_file_name(taken + 1), name, kind, trees));
            let root = v.build_indexes(root, indexes)?;
            v.commit(root)
        })
    }

    /// Drops the index of the attribute `name`: whether there was one.
    /// The files keep their attributes, and their numbers.
    pub fn remove_index(&mut self, name: &str) -> Result<bool> {
        let root = self.root();
        let Some(indexes) = self.load_indexes(root)? else { return Ok(false) };
        let Some(IndexFile { file, .. }) = indexes.list.into_iter().find(|index| index.name == name) else { return Ok(false) };
        self.spending(Spending::Removal, |v| v.change(|v| {
            let root = v.root();
            let root = v.rewrite_path_from(root, &[INDEX_DIR], &file, None)?;
            v.commit(root)
        }))?;
        Ok(true)
    }

    /// The files under the directory `dir` ("" is the root) that match
    /// the query `text` (see `query`), as paths from `dir`, in order.
    ///
    /// Answered from the indexes: the query's plan says which records
    /// of which indexes hold every file it can find, and only those
    /// files are read - each one's attributes, to check it against the
    /// whole query. Nothing else of the tree is walked. A query with no
    /// term an index can answer is refused (NotIndexed), as one that
    /// does not parse is (Query).
    pub fn query(&mut self, dir: &str, text: &str) -> Result<Vec<String>> {
        let query = Query::parse(text).map_err(Error::Query)?;
        let dirs = components(dir)?;
        self.descend(&dirs)?;
        let root = self.root();
        let mut indexes = self.load_indexes(root)?.ok_or(Error::NotIndexed)?;
        let plan = query.plan(&|name| indexes.list.iter().find(|i| i.name == name).map(|i| i.kind)).ok_or(Error::NotIndexed)?;
        let numbers = self.run_plan(&mut indexes, &plan)?;
        let under = dirs.join("/");
        let mut found = Vec::new();
        for number in numbers {
            let all = self.names_paths(&mut indexes, number)?;
            let paths: Vec<&str> = all
                .iter()
                .filter_map(|path| if under.is_empty() { Some(path.as_str()) } else { path.strip_prefix(under.as_str())?.strip_prefix('/') })
                .collect();
            if paths.is_empty() {
                continue;
            }
            let file = self.table_entry(root, number)?;
            let inode = self.read_inode((file.inode, file.check))?;
            let attributes = self.attributes_of(&inode)?;
            for path in paths {
                let leaf = path.rsplit('/').next().unwrap_or(path);
                let mut field = |name: &str| match name {
                    "name" => Some(Field::Text(String::from(leaf))),
                    "size" => Some(Field::Int(inode.size.min(i64::MAX as u64) as i64)),
                    "modified" => Some(Field::Int((inode.time / 1_000_000_000) as i64)),
                    _ => attributes.iter().find(|a| a.name == name).and_then(Field::of),
                };
                if query.matches(&mut field) {
                    found.push(String::from(path));
                }
            }
        }
        found.sort();
        Ok(found)
    }

    /// The other names of the file at `path` (J109's hard links), from
    /// the root, for a live query (J113, live-links-1): a change made
    /// through one name changes what a query finds at every name, and a
    /// live query on a directory that holds only another of them must
    /// be told. Empty for a file with one name, a directory, nothing, or
    /// a name past a symbolic link.
    ///
    /// What it costs is kept to what the file is: a file with no number
    /// (no hard link, no index) is known by its entry alone - the
    /// lookup the change's own request has just made, from the name
    /// cache; a numbered one by its inode's count of names; only a file
    /// with two or more reads the names map. The map holds every
    /// numbered file's names while there are indexes (`index_linked`);
    /// with none there is no query, live or not, to tell.
    pub fn other_names(&mut self, path: &str) -> Result<Vec<String>> {
        let names = components(path)?;
        let Some((leaf, parents)) = names.split_last() else { return Ok(Vec::new()) };
        let entry = match self.find_name(parents, leaf) {
            Ok(Some(entry)) => entry,
            Ok(None) | Err(Error::NotFound | Error::NotDirectory | Error::IsLink) => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        if entry.kind != TYPE_LINKED {
            return Ok(Vec::new());
        }
        let root = self.root();
        let file = self.table_entry(root, entry.inode)?;
        if self.read_inode((file.inode, file.check))?.links < 2 {
            return Ok(Vec::new());
        }
        let Some(mut indexes) = self.load_indexes(root)? else { return Ok(Vec::new()) };
        let whole = names.join("/");
        Ok(self.names_paths(&mut indexes, entry.inode)?.into_iter().filter(|name| *name != whole).collect())
    }

    /// What `query(dir, text)` says of one file (J113: a live query's
    /// difference worked out from the changes): for the file at `path`,
    /// from `dir`, each of its names under `dir` and whether the query
    /// finds it there. None if `path` names no file - nothing, a
    /// directory, or a name past a symbolic link.
    ///
    /// The same answer `query` would give, worked out for the one file:
    /// its keys (`Indexed`, as the indexes hold them - all of its names'
    /// last parts for `name`) inside the plan's ranges (`Plan::holds`,
    /// as `run_plan` reads them), and the whole query matched for each
    /// name. A file with no number is in no index, so `query` never
    /// finds it. Refused as `query` is: NotIndexed, Query.
    pub fn query_file(&mut self, dir: &str, path: &str, text: &str) -> Result<Option<Vec<(String, bool)>>> {
        let query = Query::parse(text).map_err(Error::Query)?;
        let dirs = components(dir)?;
        self.descend(&dirs)?;
        let root = self.root();
        let mut indexes = self.load_indexes(root)?.ok_or(Error::NotIndexed)?;
        let plan = query.plan(&|name| indexes.list.iter().find(|i| i.name == name).map(|i| i.kind)).ok_or(Error::NotIndexed)?;
        let under = dirs.join("/");
        let whole = if under.is_empty() { String::from(path) } else { format!("{under}/{path}") };
        let names = components(&whole)?;
        let Some((leaf, parents)) = names.split_last() else { return Ok(None) };
        let entry = match self.find_name(parents, leaf) {
            Ok(Some(entry)) => entry,
            Ok(None) | Err(Error::NotFound | Error::NotDirectory | Error::IsLink) => return Ok(None),
            Err(error) => return Err(error),
        };
        match entry.kind {
            TYPE_DIR => return Ok(None),
            TYPE_LINKED => {}
            _ => return Ok(Some(alloc::vec![(String::from(path), false)])),
        }
        let number = entry.inode;
        let all = self.names_paths(&mut indexes, number)?;
        let file = self.table_entry(root, number)?;
        let inode = self.read_inode((file.inode, file.check))?;
        let attributes = self.attributes_of(&inode)?;
        let leaves: Vec<&str> = all.iter().map(|p| p.rsplit('/').next().unwrap_or(p)).collect();
        let own = (file.kind == TYPE_FILE).then_some((inode.size, inode.time, &leaves[..]));
        let indexed = Indexed { attributes: &attributes, own };
        let held = plan.holds(&mut |index| indexes.list.iter().find(|i| i.name == index).map_or(Vec::new(), |i| indexed.keys(&i.name, i.kind)));
        let mut said = Vec::new();
        for name in &all {
            let Some(here) = (if under.is_empty() { Some(name.as_str()) } else { name.strip_prefix(under.as_str()).and_then(|p| p.strip_prefix('/')) }) else {
                continue;
            };
            let leaf = here.rsplit('/').next().unwrap_or(here);
            let mut field = |name: &str| match name {
                "name" => Some(Field::Text(String::from(leaf))),
                "size" => Some(Field::Int(inode.size.min(i64::MAX as u64) as i64)),
                "modified" => Some(Field::Int((inode.time / 1_000_000_000) as i64)),
                _ => attributes.iter().find(|a| a.name == name).and_then(Field::of),
            };
            said.push((String::from(here), held && query.matches(&mut field)));
        }
        Ok(Some(said))
    }

    /// The indexes of the tree at `root`: None if it has none (no
    /// INDEX_DIR). A list is read whole; of a tree, only its header. The
    /// names map is read when it is needed (`load_names`).
    fn load_indexes(&mut self, root: Ptr) -> Result<Option<Indexes>> {
        let Some(dir) = self.find_in(root, INDEX_DIR)? else { return Ok(None) };
        if dir.kind != TYPE_DIR {
            return Err(Error::Corrupt("the indexes' directory is not one".into()));
        }
        let mut indexes = Indexes::default();
        for entry in self.entries((dir.inode, dir.check))? {
            let file = entry.name_lossy();
            if file == NAMES_FILE {
                indexes.names_entry = Some(entry);
                continue;
            }
            let corrupt = |why: String| Error::Corrupt(format!("the indexes' {file}: {why}"));
            if entry.kind != TYPE_FILE {
                return Err(corrupt("not a file".into()));
            }
            let inode = self.read_inode((entry.inode, entry.check))?;
            let first = match self.data_pointer(&inode, 0, &mut [None, None])? {
                Some(pointer) if pointer.0 != 0 => Some(self.read_checked(pointer)?),
                _ => None,
            };
            let body = match first {
                Some(block) if btree::is_tree(&block) => IndexBody::Tree(Tree::parse_header(&block).map_err(corrupt)?),
                _ => IndexBody::List(Index::parse(&self.read_whole(&entry)?).map_err(corrupt)?),
            };
            let (name, kind) = match &body {
                IndexBody::List(index) => (index.name.clone(), index.kind),
                IndexBody::Tree(tree) => (tree.name.clone(), tree.kind),
            };
            indexes.list.push(IndexFile { file, name, kind, body, inode: Some(inode), changed: false });
        }
        if indexes.names_entry.is_none() {
            return Err(Error::Corrupt("the indexes have no names map".into()));
        }
        Ok(Some(indexes))
    }

    /// The names map of `indexes`, read now if it was not: a list
    /// whole, a tree only its header. On a volume of version 13 a list
    /// is a tree from now on (written as one if it changes).
    fn load_names(&mut self, indexes: &mut Indexes) -> Result<()> {
        if indexes.names.is_some() {
            return Ok(());
        }
        let entry = indexes.names_entry.clone().ok_or_else(|| Error::Corrupt("the indexes have no names map".into()))?;
        let corrupt = |why: String| Error::Corrupt(format!("the indexes' {NAMES_FILE}: {why}"));
        if entry.kind != TYPE_FILE {
            return Err(corrupt("not a file".into()));
        }
        let inode = self.read_inode((entry.inode, entry.check))?;
        let first = match self.data_pointer(&inode, 0, &mut [None, None])? {
            Some(pointer) if pointer.0 != 0 => Some(self.read_checked(pointer)?),
            _ => None,
        };
        indexes.names = Some(match first {
            Some(block) if btree::is_tree(&block) => {
                indexes.names_inode = Some(inode);
                NameMap::Tree(NameTree::parse_header(&block).map_err(corrupt)?)
            }
            _ => {
                let list = Names::parse(&self.read_whole(&entry)?).map_err(corrupt)?;
                if self.lowest >= VERSION_NAME_TREES {
                    NameMap::Tree(NameTree::from_names(&list))
                } else {
                    NameMap::List(list)
                }
            }
        });
        Ok(())
    }

    /// Adds the name `path` of file `number` to the names map; false if
    /// it was there.
    fn names_insert(&mut self, indexes: &mut Indexes, number: u32, path: &str) -> Result<bool> {
        self.load_names(indexes)?;
        let Indexes { names, names_inode, names_changed, .. } = indexes;
        let done = match names.as_mut().expect("read above") {
            NameMap::List(list) => list.insert(number, path),
            NameMap::Tree(tree) => tree.insert(&mut FileNodes { volume: self, inode: names_inode.as_ref(), cache: [None, None] }, number, path)?,
        };
        *names_changed |= done;
        Ok(done)
    }

    /// Takes the name `path` of file `number` out of the names map;
    /// whether it was there.
    fn names_remove(&mut self, indexes: &mut Indexes, number: u32, path: &str) -> Result<bool> {
        self.load_names(indexes)?;
        let Indexes { names, names_inode, names_changed, .. } = indexes;
        let done = match names.as_mut().expect("read above") {
            NameMap::List(list) => list.remove(number, path),
            NameMap::Tree(tree) => tree.remove(&mut FileNodes { volume: self, inode: names_inode.as_ref(), cache: [None, None] }, number, path)?,
        };
        *names_changed |= done;
        Ok(done)
    }

    /// A rename in the names map: `from` - the name of file `number`, or
    /// (None) a directory - is `to`. Whether the map had it.
    fn names_moved(&mut self, indexes: &mut Indexes, number: Option<u32>, from: &str, to: &str) -> Result<bool> {
        self.load_names(indexes)?;
        let Indexes { names, names_inode, names_changed, .. } = indexes;
        let done = match names.as_mut().expect("read above") {
            NameMap::List(list) => list.moved(from, to),
            NameMap::Tree(tree) => {
                let nodes = &mut FileNodes { volume: self, inode: names_inode.as_ref(), cache: [None, None] };
                match number {
                    Some(number) => tree.moved_file(nodes, number, from, to)?,
                    None => tree.moved_dir(nodes, from, to)?,
                }
            }
        };
        *names_changed |= done;
        Ok(done)
    }

    /// The directory `path` is gone: out of a names tree too (a list
    /// has no directories of its own). Whether it was in it.
    fn names_dir_removed(&mut self, indexes: &mut Indexes, path: &str) -> Result<bool> {
        if self.lowest < VERSION_NAME_TREES {
            return Ok(false);
        }
        self.load_names(indexes)?;
        let Indexes { names, names_inode, names_changed, .. } = indexes;
        let done = match names.as_mut().expect("read above") {
            NameMap::List(_) => false,
            NameMap::Tree(tree) => tree.dir_removed(&mut FileNodes { volume: self, inode: names_inode.as_ref(), cache: [None, None] }, path)?,
        };
        *names_changed |= done;
        Ok(done)
    }

    /// The paths of file `number`, from the names map.
    fn names_paths(&mut self, indexes: &mut Indexes, number: u32) -> Result<Vec<String>> {
        self.load_names(indexes)?;
        let Indexes { names, names_inode, .. } = indexes;
        match names.as_mut().expect("read above") {
            NameMap::List(list) => Ok(list.paths(number).map(String::from).collect()),
            NameMap::Tree(tree) => tree.paths(&mut FileNodes { volume: self, inode: names_inode.as_ref(), cache: [None, None] }, number),
        }
    }

    /// Puts the record (key, number) in an index; false if it was there.
    fn index_insert(&mut self, index: &mut IndexFile, key: Vec<u8>, number: u32) -> Result<bool> {
        let inserted = match &mut index.body {
            IndexBody::List(list) => list.insert(key, number),
            IndexBody::Tree(tree) => tree.insert(&mut FileNodes { volume: self, inode: index.inode.as_ref(), cache: [None, None] }, (key, number))?,
        };
        index.changed |= inserted;
        Ok(inserted)
    }

    /// Takes the record (key, number) out of an index; whether it was
    /// there.
    fn index_remove(&mut self, index: &mut IndexFile, record: &Record) -> Result<bool> {
        let removed = match &mut index.body {
            IndexBody::List(list) => list.remove(&record.0, record.1),
            IndexBody::Tree(tree) => tree.remove(&mut FileNodes { volume: self, inode: index.inode.as_ref(), cache: [None, None] }, record)?,
        };
        index.changed |= removed;
        Ok(removed)
    }

    /// The numbers of the files an index holds with keys from `from` to
    /// `to` (both included; None: no bound).
    fn index_range(&mut self, index: &mut IndexFile, from: Option<&[u8]>, to: Option<&[u8]>) -> Result<Vec<u32>> {
        match &mut index.body {
            IndexBody::List(list) => Ok(list.range(from, to).collect()),
            IndexBody::Tree(tree) => {
                let records = tree.range(&mut FileNodes { volume: self, inode: index.inode.as_ref(), cache: [None, None] }, from, to)?;
                Ok(records.into_iter().map(|(_, number)| number).collect())
            }
        }
    }

    /// The numbers of the files a plan's records hold.
    fn run_plan(&mut self, indexes: &mut Indexes, plan: &Plan) -> Result<BTreeSet<u32>> {
        Ok(match plan {
            Plan::Range { index, from, to } => match indexes.list.iter_mut().find(|i| i.name == *index) {
                Some(index) => self.index_range(index, from.as_deref(), to.as_deref())?.into_iter().collect(),
                None => BTreeSet::new(),
            },
            Plan::Both(a, b) => {
                let a = self.run_plan(indexes, a)?;
                a.intersection(&self.run_plan(indexes, b)?).copied().collect()
            }
            Plan::Either(a, b) => {
                let a = self.run_plan(indexes, a)?;
                a.union(&self.run_plan(indexes, b)?).copied().collect()
            }
        })
    }

    /// Writes what of `indexes` changed into the tree at `root`, which
    /// has INDEX_DIR: the new root. On a volume of version 12 a list is
    /// written as a tree, and a tree only as far as it changed.
    fn store_indexes(&mut self, mut root: Ptr, indexes: &mut Indexes) -> Result<Ptr> {
        if indexes.names_changed {
            let entry = match indexes.names.as_mut().expect("a names map changed is one read") {
                NameMap::List(list) => self.write_whole(NAMES_FILE, &list.to_bytes())?,
                NameMap::Tree(tree) => self.write_tree(NAMES_FILE, &mut tree.tree, indexes.names_inode.as_ref())?,
            };
            root = self.rewrite_path_from(root, &[INDEX_DIR], NAMES_FILE, Some(entry))?;
        }
        let trees = self.lowest >= VERSION_INDEX_TREES;
        for index in indexes.list.iter_mut().filter(|index| index.changed) {
            if let (true, IndexBody::List(list)) = (trees, &index.body) {
                index.body = IndexBody::Tree(Tree::from_records(&list.name, list.kind, list.records.iter().cloned()));
                index.inode = None;
            }
            let entry = match &mut index.body {
                IndexBody::List(list) => self.write_whole(&index.file, &list.to_bytes())?,
                IndexBody::Tree(tree) => self.write_tree(&index.file, tree, index.inode.as_ref())?,
            };
            root = self.rewrite_path_from(root, &[INDEX_DIR], &index.file, Some(entry))?;
        }
        Ok(root)
    }

    /// An index tree's file, named `name`, with the nodes changed since
    /// it was read written anew and the rest as `inode` has them (none:
    /// a tree new in memory): its entry.
    fn write_tree(&mut self, name: &str, tree: &mut Tree, inode: Option<&Inode>) -> Result<DirEntry> {
        let count = tree.node_count() as usize;
        let mut blocks = match inode {
            Some(inode) => self.file_blocks(inode)?,
            None => Vec::new(),
        };
        blocks.resize(count, (0, 0));
        for (number, block) in tree.written() {
            blocks[number as usize] = self.write_new(&block)?;
        }
        if let Some(at) = blocks.iter().position(|b| b.0 == 0) {
            return Err(Error::Corrupt(format!("index tree {name} has a node {at} never written")));
        }
        let size = (count * BLOCK_SIZE) as u64;
        let new = self.write_inode(size, TYPE_FILE, blocks, inode)?;
        Ok(DirEntry::new(name, new.0, size, TYPE_FILE).checked(new.1))
    }

    /// A file's whole contents, from its entry.
    fn read_whole(&mut self, entry: &DirEntry) -> Result<Vec<u8>> {
        if entry.kind != TYPE_FILE {
            return Err(Error::Corrupt(format!("{} is not a file", entry.name_lossy())));
        }
        let file = FileInfo::from(entry);
        let mut data = vec![0u8; file.size as usize];
        let got = self.read_file(&file, 0, &mut data)?;
        data.truncate(got);
        Ok(data)
    }

    /// A new file named `name` holding `data`, not yet in any
    /// directory: its entry.
    fn write_whole(&mut self, name: &str, data: &[u8]) -> Result<DirEntry> {
        let mut blocks = Vec::with_capacity(data.len().div_ceil(BLOCK_SIZE));
        for chunk in data.chunks(BLOCK_SIZE) {
            let mut block = empty_block();
            block[..chunk.len()].copy_from_slice(chunk);
            blocks.push(self.write_new(&block)?);
        }
        let inode = self.write_inode(data.len() as u64, TYPE_FILE, blocks, None)?;
        Ok(DirEntry::new(name, inode.0, data.len() as u64, TYPE_FILE).checked(inode.1))
    }

    /// The tree at `root` with every index of `indexes` - and the names
    /// map - made again from the tree, which is walked once: each file
    /// with an attribute one of them indexes is numbered (`number_name`)
    /// if it is not, and put in it. The new root.
    fn build_indexes(&mut self, root: Ptr, mut indexes: Indexes) -> Result<Ptr> {
        let wanted = |file: &Indexed, indexes: &Indexes| -> Vec<(usize, Vec<u8>)> {
            let mut keys = Vec::new();
            for (at, index) in indexes.list.iter().enumerate() {
                keys.extend(file.keys(&index.name, index.kind).into_iter().map(|key| (at, key)));
            }
            keys
        };
        // Each made again from nothing: a tree on a volume that has them.
        let trees = self.lowest >= VERSION_INDEX_TREES;
        for index in indexes.list.iter_mut() {
            *index = IndexFile::new(core::mem::take(&mut index.file), &index.name, index.kind, trees);
        }
        indexes.names = Some(if self.lowest >= VERSION_NAME_TREES { NameMap::Tree(NameTree::new()) } else { NameMap::List(Names::default()) });
        indexes.names_inode = None;
        // Walked with a list, not by a function calling itself; the
        // depth the mount allows bounds it.
        let mut to_number: Vec<(Vec<String>, String, DirEntry, Vec<(usize, Vec<u8>)>)> = Vec::new();
        let mut to_visit: Vec<(Vec<String>, Ptr)> = vec![(Vec::new(), root)];
        while let Some((dirs, first)) = to_visit.pop() {
            if dirs.len() > MAX_DEPTH {
                return Err(Error::Corrupt(format!("directories nest deeper than {MAX_DEPTH}")));
            }
            for entry in self.entries(first)? {
                let name = entry.name_lossy();
                if dirs.is_empty() && hidden_in_root(&name) {
                    continue;
                }
                let path = if dirs.is_empty() { name.clone() } else { format!("{}/{name}", dirs.join("/")) };
                match entry.kind {
                    TYPE_DIR => {
                        let mut deeper = dirs.clone();
                        deeper.push(name);
                        to_visit.push((deeper, (entry.inode, entry.check)));
                    }
                    TYPE_LINKED => {
                        self.names_insert(&mut indexes, entry.inode, &path)?;
                        let file = self.table_entry(root, entry.inode)?;
                        let inode = self.read_inode((file.inode, file.check))?;
                        let attributes = self.attributes_of(&inode)?;
                        let leaf = [name.as_str()];
                        let own = (file.kind == TYPE_FILE).then_some((inode.size, inode.time, &leaf[..]));
                        for (at, key) in wanted(&Indexed { attributes: &attributes, own }, &indexes) {
                            self.index_insert(&mut indexes.list[at], key, entry.inode)?;
                        }
                    }
                    _ => {
                        let inode = self.read_inode((entry.inode, entry.check))?;
                        let attributes = self.attributes_of(&inode)?;
                        let leaf = [name.as_str()];
                        let own = (entry.kind == TYPE_FILE).then_some((inode.size, inode.time, &leaf[..]));
                        let keys = wanted(&Indexed { attributes: &attributes, own }, &indexes);
                        if !keys.is_empty() {
                            to_number.push((dirs.clone(), name, entry, keys));
                        }
                    }
                }
            }
        }
        // Numbered as `number_name` does - but each directory written
        // once, with all its new names: one at a time, one change would
        // write a whole copy of a big directory, and of the inode table,
        // for every file in it.
        let mut root = root;
        if !to_number.is_empty() {
            root = self.with_table(root)?;
            let mut number = self.next_number(root)?;
            let mut table = Vec::with_capacity(to_number.len());
            let mut by_directory: BTreeMap<Vec<String>, Vec<(String, Option<DirEntry>)>> = BTreeMap::new();
            for (dirs, name, entry, keys) in to_number {
                let new = self.inode_with_links((entry.inode, entry.check), 1)?;
                let in_table = table_name(number);
                table.push((in_table.clone(), Some(DirEntry::new(&in_table, new.0, entry.size, entry.kind).checked(new.1))));
                let path = if dirs.is_empty() { name.clone() } else { format!("{}/{name}", dirs.join("/")) };
                self.names_insert(&mut indexes, number, &path)?;
                for (at, key) in keys {
                    self.index_insert(&mut indexes.list[at], key, number)?;
                }
                let linked = DirEntry::new(&name, number, 0, TYPE_LINKED);
                by_directory.entry(dirs).or_default().push((name, Some(linked)));
                number = number.checked_add(1).ok_or(Error::Full)?;
            }
            root = self.rewrite_many(root, &[TABLE_NAME], &table)?;
            for (dirs, edits) in by_directory {
                let dirs: Vec<&str> = dirs.iter().map(String::as_str).collect();
                root = self.rewrite_many(root, &dirs, &edits)?;
            }
        }
        root = self.with_index_dir(root)?;
        indexes.names_changed = true;
        for index in indexes.list.iter_mut() {
            index.changed = true;
        }
        self.store_indexes(root, &mut indexes)
    }

    /// The tree at `root` with INDEX_DIR: as it is if it has one, else
    /// with an empty one added (its names map written by the caller).
    fn with_index_dir(&mut self, root: Ptr) -> Result<Ptr> {
        if self.find_in(root, INDEX_DIR)?.is_some() {
            return Ok(root);
        }
        let time = self.time_seen();
        let meta = Meta { changed: time, ..Meta::new(MODE_DIR) };
        let first = self.write_meta(&DirBlock::new8(Vec::new(), 0, 0, Some(DirMeta::new(meta, time))).to_block())?;
        self.rewrite_path_from(root, &[], INDEX_DIR, Some(DirEntry::new(INDEX_DIR, first.0, 0, TYPE_DIR).checked(first.1)))
    }

    /// Gives the file `entry` - in the directory `dirs` leads to, named
    /// `leaf`, in the tree at `root`, with one name - a number in the
    /// inode table, as its second name would (`link`), its link count
    /// staying 1: what an index knows it by. The number, and the new
    /// root.
    fn number_name(&mut self, root: Ptr, dirs: &[&str], leaf: &str, entry: DirEntry) -> Result<(u32, Ptr)> {
        let number = self.next_number(root)?;
        let new = self.inode_with_links((entry.inode, entry.check), 1)?;
        let root = self.with_table(root)?;
        let name = table_name(number);
        let file = DirEntry::new(&name, new.0, entry.size, entry.kind).checked(new.1);
        let root = self.rewrite_path_from(root, &[TABLE_NAME], &name, Some(file))?;
        let linked = DirEntry::new(leaf, number, 0, TYPE_LINKED);
        Ok((number, self.rewrite_path_from(root, dirs, leaf, Some(linked))?))
    }

    /// The indexes kept true, in the tree at `root`, as a file's
    /// attributes go from `old` to `new`: the file at `dirs`/`leaf`,
    /// numbered `number` if it has a number. Numbered now if an index
    /// is to hold it. The new root.
    #[allow(clippy::too_many_arguments)]
    fn index_attributes(&mut self, root: Ptr, dirs: &[&str], leaf: &str, number: Option<u32>, old: &[Attribute], new: &[Attribute]) -> Result<Ptr> {
        let Some(mut indexes) = self.load_indexes(root)? else { return Ok(root) };
        // (A file's own fields do not change with its attributes: those
        // indexes are kept by `own_changed`.)
        let key = |list: &[Attribute], index: &IndexFile| Indexed { attributes: list, own: None }.keys(&index.name, index.kind).pop();
        let changes: Vec<(usize, Option<Vec<u8>>, Option<Vec<u8>>)> = indexes
            .list
            .iter()
            .enumerate()
            .map(|(at, index)| (at, key(old, index), key(new, index)))
            .filter(|(_, before, after)| before != after)
            .collect();
        if changes.is_empty() {
            return Ok(root);
        }
        let mut root = root;
        let number = match number {
            Some(number) => number,
            None => {
                // (A file without a number was in no index: only an
                // index to put it in gets here.)
                let firsts = self.descend_from(root, dirs)?;
                let entry = self.find_in(firsts[dirs.len()], leaf)?.ok_or(Error::NotFound)?;
                let (number, new) = self.number_name(root, dirs, leaf, entry)?;
                root = new;
                let path = if dirs.is_empty() { String::from(leaf) } else { format!("{}/{leaf}", dirs.join("/")) };
                self.names_insert(&mut indexes, number, &path)?;
                number
            }
        };
        for (at, before, after) in changes {
            let index = &mut indexes.list[at];
            if let Some(before) = before {
                self.index_remove(index, &(before, number))?;
            }
            if let Some(after) = after {
                self.index_insert(index, after, number)?;
            }
        }
        self.store_indexes(root, &mut indexes)
    }

    /// The indexes kept true as the name `path` of file `number` goes:
    /// out of the names map, and its `name` key if no other of its names
    /// ends the same - and, its last name (`gone`: the file as it was,
    /// read before it went), out of every index. The new root.
    fn index_unlinked(&mut self, root: Ptr, number: u32, path: &str, gone: Option<&LastFile>) -> Result<Ptr> {
        let Some(mut indexes) = self.load_indexes(root)? else { return Ok(root) };
        self.names_remove(&mut indexes, number, path)?;
        let leaf = path.rsplit('/').next().unwrap_or(path);
        let leaves = [leaf];
        let still = match gone {
            Some(_) => Vec::new(),
            None => self.names_paths(&mut indexes, number)?,
        };
        for index in indexes.list.iter_mut() {
            let keys = match (gone, &mut index.body) {
                (Some(_), IndexBody::List(list)) => {
                    index.changed |= list.remove_number(number);
                    continue;
                }
                (Some(last), _) => {
                    let own = last.file.then_some((last.size, last.time, &leaves[..]));
                    Indexed { attributes: &last.attributes, own }.keys(&index.name, index.kind)
                }
                // One name of several: only the `name` key of this one,
                // if no other name has it too.
                (None, _) if index.name == "name" && !still.iter().any(|p| p.rsplit('/').next() == Some(leaf)) => {
                    Indexed { attributes: &[], own: Some((0, 0, &leaves[..])) }.keys(&index.name, index.kind)
                }
                (None, _) => continue,
            };
            for key in keys {
                self.index_remove(index, &(key, number))?;
            }
        }
        self.store_indexes(root, &mut indexes)
    }

    /// File `number` (in the inode table of the tree at `root`) as it
    /// is, if its name `gone_last` is its last: what `index_unlinked`
    /// takes it out of the indexes by.
    fn last_attributes(&mut self, root: Ptr, number: u32, gone_last: bool) -> Result<Option<LastFile>> {
        if !gone_last {
            return Ok(None);
        }
        let file = self.table_entry(root, number)?;
        let inode = self.read_inode((file.inode, file.check))?;
        let attributes = self.attributes_of(&inode)?;
        Ok(Some(LastFile { attributes, size: inode.size, time: inode.time, file: file.kind == TYPE_FILE }))
    }

    /// The names map kept true as `from` - the name of file `number`,
    /// or (None) a directory - is renamed `to`. The new root.
    fn index_moved(&mut self, root: Ptr, number: Option<u32>, from: &str, to: &str) -> Result<Ptr> {
        let Some(mut indexes) = self.load_indexes(root)? else { return Ok(root) };
        self.names_moved(&mut indexes, number, from, to)?;
        let (old, new) = (from.rsplit('/').next().unwrap_or(from), to.rsplit('/').next().unwrap_or(to));
        if let (Some(number), Some(at), true) = (number, indexes.list.iter().position(|i| i.name == "name"), old != new) {
            if self.table_entry(root, number)?.kind == TYPE_FILE {
                let still = self.names_paths(&mut indexes, number)?;
                let key = |leaf: &str| index_key(crate::format::attribute_type::STRING, leaf.as_bytes());
                if let Some(key) = key(old).filter(|_| !still.iter().any(|p| p.rsplit('/').next() == Some(old))) {
                    self.index_remove(&mut indexes.list[at], &(key, number))?;
                }
                if let Some(key) = key(new) {
                    self.index_insert(&mut indexes.list[at], key, number)?;
                }
            }
        }
        self.store_indexes(root, &mut indexes)
    }

    /// The names map kept true as the directory `path` goes (a tree's
    /// records of it). The new root.
    fn index_dir_removed(&mut self, root: Ptr, path: &str) -> Result<Ptr> {
        if self.lowest < VERSION_NAME_TREES {
            return Ok(root);
        }
        let Some(mut indexes) = self.load_indexes(root)? else { return Ok(root) };
        self.names_dir_removed(&mut indexes, path)?;
        self.store_indexes(root, &mut indexes)
    }

    /// The names map kept true as file `number` gets the names `paths`.
    fn index_linked(&mut self, root: Ptr, number: u32, paths: &[&str]) -> Result<Ptr> {
        let Some(mut indexes) = self.load_indexes(root)? else { return Ok(root) };
        let file = self.table_entry(root, number)?.kind == TYPE_FILE;
        for path in paths {
            self.names_insert(&mut indexes, number, path)?;
            let leaf = path.rsplit('/').next().unwrap_or(path);
            if let (true, Some(at), Some(key)) = (file, indexes.list.iter().position(|i| i.name == "name"), index_key(crate::format::attribute_type::STRING, leaf.as_bytes())) {
                self.index_insert(&mut indexes.list[at], key, number)?;
            }
        }
        self.store_indexes(root, &mut indexes)
    }

    /// The indexes and the names map made again from the tree (repair,
    /// `check::repair`): what an index cannot be trusted to have, it
    /// gets. An index file that is not even one - its attribute's name
    /// and type cannot be read - is dropped. One commit, or none if the
    /// volume has no indexes.
    pub(crate) fn rebuild_indexes(&mut self) -> Result<()> {
        let root = self.root();
        let Some(dir) = self.find_in(root, INDEX_DIR)?.filter(|d| d.kind == TYPE_DIR) else { return Ok(()) };
        let mut indexes = Indexes::default();
        // (Read whole here, past whatever is wrong with them: only which
        // attribute each is of is wanted.)
        let mut dropped = Vec::new();
        for entry in self.entries((dir.inode, dir.check))? {
            let file = entry.name_lossy();
            if file == NAMES_FILE {
                continue;
            }
            match self.read_whole(&entry).ok().and_then(|bytes| btree::read_index_header(&bytes).ok()) {
                Some((name, kind)) => indexes.list.push(IndexFile::new(file, &name, kind, false)),
                None => dropped.push(file),
            }
        }
        self.change(|v| {
            let mut root = root;
            for file in &dropped {
                root = v.rewrite_path_from(root, &[INDEX_DIR], file, None)?;
            }
            let root = v.build_indexes(root, indexes)?;
            v.commit(root)
        })
    }

    /// When the file last changed: the generation of the commit that
    /// did it, or 0 for a directory and for a file not changed since
    /// the volume began stamping (see `Inode`).
    pub fn stamp(&mut self, file: &FileInfo) -> Result<u64> {
        if file.kind == TYPE_DIR {
            return Ok(0);
        }
        Ok(self.read_inode((file.inode, file.check))?.stamp)
    }

    /// The time the file last changed, in nanoseconds since 1970: 0 for
    /// a directory and for a file not changed since the volume began
    /// timing (version 6).
    pub fn time(&mut self, file: &FileInfo) -> Result<u64> {
        if file.kind == TYPE_DIR {
            return Ok(0);
        }
        Ok(self.read_inode((file.inode, file.check))?.time)
    }

    /// Reads from `offset` into `buffer`; returns how many bytes it got.
    /// If the volume keeps access times (`keep_access_times`), the file
    /// was read now: a commit of its own (or held with the rest, while
    /// holding). That it could not be kept does not undo the read.
    pub fn read_at(&mut self, file: &FileInfo, offset: u64, buffer: &mut [u8]) -> Result<usize> {
        let done = self.read_file(file, offset, buffer)?;
        if self.access_times && self.checksumming() {
            let _ = self.set_meta(&file.path, false, |meta, _, now| meta.accessed = now);
        }
        Ok(done)
    }

    fn read_file(&self, file: &FileInfo, offset: u64, buffer: &mut [u8]) -> Result<usize> {
        if file.kind == TYPE_DIR {
            return Err(Error::IsDirectory);
        }
        // The volume does not follow a symbolic link: it has no data.
        if file.kind == TYPE_SYMLINK {
            return Err(Error::IsLink);
        }
        if file.kind == TYPE_SOCKET {
            return Err(Error::IsSocket);
        }
        if offset >= file.size {
            return Ok(0);
        }
        let length = (file.size - offset).min(buffer.len() as u64) as usize;
        let inode = self.read_inode((file.inode, file.check))?;
        // An inline file (version 19): its bytes are in the inode, read
        // with it. (Past what the inode holds, which only damage leaves:
        // zeros, as past a short file's blocks.)
        if let Some(data) = &inode.inline {
            let from = (offset as usize).min(data.len());
            let have = data.len().saturating_sub(from).min(length);
            buffer[..have].copy_from_slice(&data[from..from + have]);
            buffer[have..length].fill(0);
            return Ok(length);
        }
        // A big file's index blocks, read once for every block they name.
        let mut cache = [None, None];
        let mut done = 0;
        // Which block each piece of the buffer comes from, gathered
        // first: then a run of neighbouring blocks - a file written in
        // one go is mostly one - is read from the device in one go.
        // (A piece of a compressed cluster (J117) carries its block's
        // index and its cluster's stream length: it is read from the
        // cluster, decompressed once.)
        let mut pieces: Vec<(Ptr, usize, usize, Option<(usize, usize)>)> = Vec::new();
        let slots = slot_count(&inode);
        let mut cluster_seen: Option<(usize, Option<usize>)> = None;

        while done < length {
            let at = offset + done as u64;
            let block_index = (at / BLOCK_SIZE as u64) as usize;
            let within = (at % BLOCK_SIZE as u64) as usize;
            let chunk = (BLOCK_SIZE - within).min(length - done);

            // A file shorter than its size claims ends early rather
            // than reading garbage. `let ... else`: take the block if
            // there is one, otherwise leave the loop.
            let Some(pointer) = self.data_pointer(&inode, block_index, &mut cache)? else {
                break;
            };
            let mut compressed = None;
            if self.compression {
                let c = block_index / CLUSTER_BLOCKS;
                if cluster_seen.is_none_or(|(seen, _)| seen != c) {
                    let range = cluster_range(c, slots);
                    let last = match range.end.checked_sub(1) {
                        Some(last) if last >= range.start => self.data_pointer(&inode, last, &mut cache)?,
                        _ => None,
                    };
                    let m = last.and_then(marker_of).filter(|&m| m < range.len());
                    cluster_seen = Some((c, m));
                }
                compressed = cluster_seen.and_then(|(_, m)| m).map(|m| (block_index, m));
            }
            pieces.push((pointer, within, chunk, compressed));
            done += chunk;
        }

        let mut at = 0;
        // A block only partly wanted is read whole into this.
        let mut run = empty_block();
        // The checks of a run of whole blocks.
        let mut checks: Vec<u32> = Vec::new();
        let mut piece = 0;
        let mut decoded: Option<(usize, Vec<u8>)> = None;
        while piece < pieces.len() {
            if let Some((index, m)) = pieces[piece].3 {
                let c = index / CLUSTER_BLOCKS;
                if decoded.as_ref().is_none_or(|(seen, _)| *seen != c) {
                    let mut stream = Vec::with_capacity(m);
                    for k in 0..m {
                        stream.push(self.data_pointer(&inode, c * CLUSTER_BLOCKS + k, &mut cache)?.unwrap_or((0, 0)));
                    }
                    let bytes = self.read_stream(&stream, cluster_range(c, slots).len())?;
                    decoded = Some((c, bytes));
                }
                let bytes = &decoded.as_ref().expect("decoded just now").1;
                let (_, within, chunk, _) = pieces[piece];
                let from = (index % CLUSTER_BLOCKS) * BLOCK_SIZE + within;
                // (Past what the stream makes: zeros.)
                let have = bytes.len().saturating_sub(from).min(chunk);
                if have > 0 {
                    buffer[at..at + have].copy_from_slice(&bytes[from..from + have]);
                }
                buffer[at + have..at + chunk].fill(0);
                at += chunk;
                piece += 1;
                continue;
            }
            let first = pieces[piece].0 .0;
            // A hole (version 8): zeros, read from nowhere.
            if first == 0 {
                let chunk = pieces[piece].2;
                buffer[at..at + chunk].fill(0);
                at += chunk;
                piece += 1;
                continue;
            }
            // A run of whole blocks - every block of a read but its
            // first and last, unless they are whole too - is read from
            // the device straight into `buffer` and checked there
            // (K212, taajfs-read-1): no buffer of the run's size made
            // and zero-filled for each run, and no copy out of it, which
            // were two thirds of a cached read's time (MaK-WSL's stamps,
            // mailbox 367). A block only partly wanted is read whole
            // into `run`, one block, and its piece copied.
            let whole_piece = |p: &(Ptr, usize, usize, Option<(usize, usize)>)| p.1 == 0 && p.2 == BLOCK_SIZE;
            if !whole_piece(&pieces[piece]) {
                let ((number, check), within, chunk, _) = pieces[piece];
                // Checked whole, though only a piece is wanted: a block
                // that is not what was written is not read from at all.
                // By the device (j115-files-1): a cache that saw these bytes
                // match this check before answers without summing them.
                match self.device.read_checked_blocks(first, &mut run[..], &[check]) {
                    Ok(None) => {}
                    Ok(Some(_)) => return Err(Error::Checksum(number)),
                    Err(error) => return Err(sealed_error(first, error)),
                }
                buffer[at..at + chunk].copy_from_slice(&run[within..within + chunk]);
                at += chunk;
                piece += 1;
                continue;
            }
            let mut end = piece + 1;
            while end < pieces.len()
                && end - piece < READ_RUN_MAX
                && pieces[end].3.is_none()
                && whole_piece(&pieces[end])
                && pieces[end].0 .0 == first + (end - piece) as u32
            {
                end += 1;
            }
            let target = &mut buffer[at..at + (end - piece) * BLOCK_SIZE];
            // Each block checked against its pointer, by the device
            // (j115-files-1): a cache sums only bytes it has not seen match
            // that check, so a file read again from memory is copied,
            // not summed again (~2 us a block on TheTaaJ).
            checks.clear();
            checks.extend(pieces[piece..end].iter().map(|&((_, check), ..)| check));
            let read = match self.device.read_checked_blocks(first, target, &checks) {
                Ok(None) => Ok(()),
                Ok(Some(n)) => Err(Error::Checksum(pieces[piece + n].0 .0)),
                Err(error) => Err(sealed_error(first, error)),
            };
            if let Err(error) = read {
                // What the device put there is not given out: a block
                // that is not what was written may be another file's
                // (a write that went astray), and a failed read may have
                // filled part of it.
                target.fill(0);
                return Err(error);
            }
            at += target.len();
            piece = end;
        }
        Ok(done)
    }

    /// A reader's look at the tree the volume reads as now (J78): see
    /// `View`. Only on a device with reads through `&self`
    /// (`BlockDevice::SHARED`: a volume on a `Cache`); on any other it
    /// does not build. Panics if the program has not set the locks' yield
    /// hook (`taajfs::sync::set_yield`, j78-cache-2): readers need it.
    pub fn view(&self) -> View<'_, D> {
        self.view_at(self.root())
    }

    /// A reader's look at the tree whose root directory is at `root` -
    /// one the volume read as earlier, say (`View::root`). Its blocks
    /// must not have been given out again since: a tree still committed
    /// or held, or a file held (`hold_file`).
    ///
    /// Crate-private (j78-cache-2): a view's read mends a bad metadata
    /// block from its copy, a write. Given a root whose tree was since
    /// replaced and its blocks given out again, that mend would put the
    /// old tree's block over a block the live tree uses now. Until
    /// epochs (J78 step 3) say which old roots are still whole, only the
    /// volume's own code - which knows - names one.
    pub(crate) fn view_at(&self, root: (u32, u32)) -> View<'_, D> {
        const { assert!(D::SHARED, "a View needs a device with reads through &self (a Cache)") };
        // Views are how readers come: the yield hook first (sync.rs's
        // rule), or their waits spin out whole time slices.
        assert!(crate::sync::yield_set(), "a View before taajfs::sync::set_yield");
        View { volume: self, root }
    }

    /// The whole file.
    pub fn read_all(&mut self, file: &FileInfo) -> Result<Vec<u8>> {
        let mut data = vec![0u8; file.size as usize];
        let got = self.read_at(file, 0, &mut data)?;
        data.truncate(got);
        Ok(data)
    }

    // ---- changing ---------------------------------------------------
    //
    // Each of these commits before returning: success means it reached
    // the disk, and failure - at ANY point - leaves the previous state.

    /// An empty file. The same as `TfsCreate`.
    pub fn create(&mut self, path: &str) -> Result<()> {
        let (dirs, name) = split_leaf(path)?;
        if self.find(&dirs, name)?.is_some() {
            return Err(Error::Exists);
        }

        self.allow_name(name)?;
        let key = self.dir_key(&dirs)?;
        self.change(|v| {
            let inode = v.write_file_inode(0, Vec::new(), None, key)?;
            let root = v.rewrite_path(&dirs, name, Some(DirEntry::new(name, inode.0, 0, TYPE_FILE).checked(inode.1)))?;
            v.commit(root)
        })
    }

    /// Marks a file changed now, as `touch` does, without changing what
    /// is in it: a new inode, with the same blocks and a new stamp, in
    /// one commit. A file of an inode from before stamping, too big for
    /// a stamped inode's own list, gets index blocks.
    pub fn touch(&mut self, path: &str) -> Result<()> {
        let (dirs, name) = split_leaf(path)?;
        let file = self.find(&dirs, name)?.as_ref().map(FileInfo::from).ok_or(Error::NotFound)?;
        if file.kind == TYPE_DIR {
            return Err(Error::IsDirectory);
        }
        // The volume does not follow a symbolic link: it has no data.
        if file.kind == TYPE_SYMLINK {
            return Err(Error::IsLink);
        }
        if file.kind == TYPE_SOCKET {
            return Err(Error::IsSocket);
        }
        let inode = self.read_inode((file.inode, file.check))?;
        let blocks = self.file_blocks(&inode)?;
        if blocks.len() > self.direct_slots() {
            self.allow_big_files()?;
        }
        self.change(|v| {
            let new_inode = match &inode.inline {
                Some(data) => v.write_inline(data, Some(&inode))?,
                None => v.write_inode(file.size, inode.kind, blocks, Some(&inode))?,
            };
            let entry = DirEntry::new(&file.name, new_inode.0, file.size, TYPE_FILE).checked(new_inode.1);
            let root = v.rewrite_path(&dirs, &file.name, Some(entry))?;
            v.commit(root)
        })
    }

    /// An empty directory. Its parent must exist: one call makes one
    /// directory.
    pub fn make_directory(&mut self, path: &str) -> Result<()> {
        let (dirs, name) = split_leaf(path)?;
        if dirs.len() >= MAX_DEPTH {
            return Err(Error::Name); // it would be deeper than a path can reach
        }
        if self.find(&dirs, name)?.is_some() {
            return Err(Error::Exists);
        }

        self.allow_directories()?;
        self.allow_name(name)?;
        let key = self.dir_key(&dirs)?;
        self.change(|v| {
            // An empty directory is one block with no entries - as the
            // root of a fresh volume is. On a volume of version 8 that
            // block holds the directory's metadata too: a directory's
            // mode, and made now.
            let block = if v.checksumming() {
                let time = v.time_seen();
                // A directory made in one with a user's key takes it (K184).
                let meta = Meta { changed: time, key, ..Meta::new(MODE_DIR) };
                DirBlock::new8(Vec::new(), 0, 0, Some(DirMeta::new(meta, time)))
            } else {
                DirBlock::new(Vec::new(), 0)
            };
            let first = v.write_meta(&block.to_block())?;
            let root = v.rewrite_path(&dirs, name, Some(DirEntry::new(name, first.0, 0, TYPE_DIR).checked(first.1)))?;
            v.commit(root)
        })
    }

    /// The biggest file the volume holds: on a volume of version 8, what
    /// two levels of index blocks reach (MAX_FILE_SIZE8, J75), but no
    /// more than the volume itself; below, just under 4 GiB, what a
    /// 32-bit size says (MAX_FILE_SIZE).
    pub fn max_file_size(&self) -> u64 {
        if self.checksumming() {
            MAX_FILE_SIZE8.min(u64::from(self.sb.total_blocks) * BLOCK_SIZE as u64)
        } else {
            MAX_FILE_SIZE as u64
        }
    }

    /// Where a write of `length` bytes at `offset` ends: TooBig past what
    /// a file may reach (`max_file_size`).
    fn end_of(&self, offset: u64, length: usize) -> Result<u64> {
        offset.checked_add(length as u64).filter(|&end| end <= self.max_file_size()).ok_or(Error::TooBig)
    }

    /// What a block of a file no data was ever written to holds: on a
    /// volume of version 8, nothing - a hole, the pointer (0, 0), read as
    /// zeros (block 0 is a superblock, never a file's) - so a file may
    /// have a gap far bigger than the volume; below version 8, where
    /// older code would read block 0, a real block of zeros.
    fn gap_block(&mut self) -> Result<Ptr> {
        if self.checksumming() {
            Ok((0, 0))
        } else {
            self.write_new(&empty_block())
        }
    }

    /// A symbolic link at `path` to `target` (half of J77): an inode of
    /// TYPE_SYMLINK holding the target - 1 to SYMLINK_MAX bytes, taken
    /// as they are - under an entry of that kind, in one commit. Version
    /// 8's: an older volume is raised first. The volume never follows a
    /// link: a path through one is NotDirectory, reading or writing one
    /// IsLink; whoever resolves paths reads it (`read_link`) and follows
    /// it.
    pub fn symlink(&mut self, path: &str, target: &[u8]) -> Result<()> {
        let (dirs, name) = split_leaf(path)?;
        if target.is_empty() {
            return Err(Error::Name);
        }
        if target.len() > SYMLINK_MAX {
            return Err(Error::TooBig);
        }
        if self.find(&dirs, name)?.is_some() {
            return Err(Error::Exists);
        }
        self.allow_checksums()?;
        self.allow_name(name)?;
        self.change(|v| {
            let time = v.time_now();
            let meta = Meta { changed: time, ..Meta::new(MODE_SYMLINK) };
            let inode = Inode::symlink(target, meta, v.next_stamp(), time);
            let inode = v.write_meta(&inode.to_block())?;
            let entry = DirEntry::new(name, inode.0, target.len() as u64, TYPE_SYMLINK).checked(inode.1);
            let root = v.rewrite_path(&dirs, name, Some(entry))?;
            v.commit(root)
        })
    }

    /// A socket's node at `path` (version 25, unix-named-1): an inode of
    /// TYPE_SOCKET, no bytes and no blocks, `mode` its permission bits,
    /// under an entry of that kind, in one commit. The first one raises
    /// the volume to 25 (in commits of its own first, `raise_version`'s
    /// way); a volume that never has one stays as it was. A name taken -
    /// by a socket too - is Exists: `bind` gives EADDRINUSE. A node its
    /// owner's quota has no room for is refused before the raise
    /// (unix-named-2): a bind refused leaves the version as it was - for
    /// a name taken, a missing directory, a quota. What can still fail
    /// after the raise is the change itself - no room for its inode or
    /// its directory's blocks (NoSpace), the device failing, the held
    /// changes before it not committing - which leaves the volume at 25
    /// with no socket, as every raise of TaajFS leaves its version when
    /// the change it was for fails (`raise_version`'s way: its commits
    /// first). This implementation reads such a volume as before; only
    /// one that does not know 25 refuses it. Its stamp is one no other
    /// socket's node of the volume has: held changes are committed
    /// before it.
    pub fn make_socket(&mut self, path: &str, mode: u16) -> Result<()> {
        let (dirs, name) = split_leaf(path)?;
        if self.find(&dirs, name)?.is_some() {
            return Err(Error::Exists);
        }
        // What its inode charges (`Inode::charge`): one block, one file,
        // its owner Meta::new's.
        self.quota_allows(Meta::new(mode).owner, 1, 1)?;
        self.allow_sockets()?;
        self.allow_name(name)?;
        // Its stamp is its identity to the file service (unix-named-2):
        // the changes held so far committed first, so it is in a commit
        // no other socket's node was made in - its stamp (`next_stamp`)
        // one no other socket of this volume has. (Generations only go
        // up, roll backs too being commits; a u32's worth of commits.)
        self.commit_held_first()?;
        self.change(|v| {
            let time = v.time_now();
            let meta = Meta { changed: time, ..Meta::new(mode & 0o7777) };
            let inode = Inode::new8(0, TYPE_SOCKET, 0, 0, Vec::new(), meta, v.next_stamp(), time);
            let inode = v.write_meta(&inode.to_block())?;
            let entry = DirEntry::new(name, inode.0, 0, TYPE_SOCKET).checked(inode.1);
            let root = v.rewrite_path(&dirs, name, Some(entry))?;
            v.commit(root)
        })
    }

    /// The volume made one that may hold sockets' nodes (version 25): of
    /// version 8 first (checked pointers, the free map on the disk - what
    /// the records of version 22 need, which 25 has too), then 25.
    pub fn allow_sockets(&mut self) -> Result<()> {
        self.allow_checksums()?;
        self.raise_version(VERSION_SOCKETS)
    }

    /// What the symbolic link at `path` points to, as it was given.
    pub fn read_link(&mut self, path: &str) -> Result<Vec<u8>> {
        let (dirs, name) = split_leaf(path)?;
        let entry = self.find(&dirs, name)?.ok_or(Error::NotFound)?;
        if entry.kind != TYPE_SYMLINK {
            return Err(Error::NotLink);
        }
        let inode = self.read_inode((entry.inode, entry.check))?;
        if inode.kind != TYPE_SYMLINK {
            return Err(Error::Corrupt(format!("block {} is named a symbolic link and is not one", entry.inode)));
        }
        Ok(inode.target)
    }

    /// Writes `data` at `offset` into an existing file, growing it if
    /// needed. The same as `TfsWriteFile`, block for block.
    pub fn write_at(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<usize> {
        let end = self.end_of(offset, data.len())?;
        let (dirs, name) = split_leaf(path)?;
        let file = self.find(&dirs, name)?.as_ref().map(FileInfo::from).ok_or(Error::NotFound)?;
        if file.kind == TYPE_DIR {
            return Err(Error::IsDirectory);
        }
        // The volume does not follow a symbolic link: it has no data.
        if file.kind == TYPE_SYMLINK {
            return Err(Error::IsLink);
        }
        if file.kind == TYPE_SOCKET {
            return Err(Error::IsSocket);
        }
        if end.div_ceil(BLOCK_SIZE as u64) > self.direct_slots() as u64 {
            self.allow_big_files()?;
        }
        self.inline_first_use(file.size.max(end))?;

        self.change(|v| {
            let inode = v.read_inode((file.inode, file.check))?;
            let key = v.file_key(Some(&inode), 0)?;
            let new_size = file.size.max(end);
            // Small enough for its inode (version 19): the whole file,
            // changed, in a new one - no data block. Not a file with a
            // user's key (K184): its inode is sealed with the volume's.
            if v.inlined(new_size) && key == 0 {
                let mut bytes = v.file_head(&file, new_size)?;
                bytes[offset as usize..end as usize].copy_from_slice(data);
                let new_inode = v.write_inline(&bytes, Some(&inode))?;
                let entry = DirEntry::new(&file.name, new_inode.0, new_size, TYPE_FILE).checked(new_inode.1);
                let root = v.rewrite_path(&dirs, &file.name, Some(entry))?;
                v.commit(root)?;
                return Ok(data.len());
            }
            let mut blocks = v.file_blocks_out(&inode, key)?;
            let mut done = 0;
            // The blocks written in one stretch, looked for first just
            // past the file's block before them (alloc-runs-1): a file
            // that grows a write at a time stays in one piece where it
            // can.
            let first = (offset / BLOCK_SIZE as u64) as usize;
            let want = u32::try_from(end.div_ceil(BLOCK_SIZE as u64) - first as u64).unwrap_or(u32::MAX);
            let goal = first.checked_sub(1).and_then(|before| blocks.get(before)).map_or(0, |&(number, _)| if number == 0 { 0 } else { number + 1 });
            // A write at the end of a file with data asks for room to
            // grow into, as long as the file is (8 blocks at least): a
            // file that grows a piece at a time then moves to new room
            // less often. Not a file's first write: a small file stays
            // where the lowest free blocks are, as written before.
            let ahead = if first >= blocks.len() && !blocks.is_empty() { (blocks.len() as u32).clamp(8, RUN_MOST) } else { 0 };
            // A write that starts in a block the file has (a tail filled
            // in, a change in the middle) writes that block again
            // somewhere new, and the place after the block before it is
            // the old block's own: no stretch keeps that in one piece.
            // There the lowest free block does better, as before - it is
            // often one the last commit freed beside the file (measured:
            // 100 small appends, 26 pieces that way, 100 with a stretch).
            let rewrites = blocks.get(first).is_some_and(|&(number, _)| number != 0);
            let want = if rewrites { 0 } else { want };
            v.with_data_run(goal, want, ahead, |v| {
                // A volume that may hold compressed clusters: written a
                // cluster at a time (J117).
                if v.compression {
                    let compress = v.wants_compression(&inode)?;
                    v.write_clusters(&mut blocks, offset, data, compress, key)?;
                    done = data.len();
                }

                while done < data.len() {
                    let at = offset + done as u64;
                    let index = (at / BLOCK_SIZE as u64) as usize;
                    let within = (at % BLOCK_SIZE as u64) as usize;
                    let chunk = (BLOCK_SIZE - within).min(data.len() - done);

                    // Start from the old contents, so the bytes of the block
                    // this write does not touch survive...
                    let mut block = match blocks.get(index) {
                        Some(&old) if old.0 != 0 => v.read_checked(old)?,
                        _ => empty_block(),
                    };
                    block[within..within + chunk].copy_from_slice(&data[done..done + chunk]);

                    // ...and write the result somewhere NEW. The old block is
                    // untouched: the committed tree still points at it.
                    let new = v.write_data(&block, key)?;

                    if index < blocks.len() {
                        blocks[index] = new;
                    } else {
                        // A write past the end can leave a gap: holes on a
                        // volume of version 8, else real zeroed blocks
                        // (`gap_block`).
                        let gap_start = blocks.len();
                        blocks.resize(index + 1, (0, 0));
                        blocks[index] = new;
                        for slot in gap_start..index {
                            blocks[slot] = v.gap_block()?;
                        }
                    }
                    done += chunk;
                }
                Ok(())
            })?;

            let new_inode = v.write_inode(new_size, inode.kind, blocks, Some(&inode))?;

            // `file.name` came from the disk, so it is already in its
            // stored form. (C passes the caller's name here, and a
            // leading '/' would make it add a second entry instead of
            // replacing the first.)
            let entry = DirEntry::new(&file.name, new_inode.0, new_size, TYPE_FILE).checked(new_inode.1);
            let root = v.rewrite_path(&dirs, &file.name, Some(entry))?;
            v.commit(root)?;
            Ok(done)
        })
    }

    /// Replaces a file's whole contents - creating it if needed - in ONE
    /// commit.
    ///
    /// The C tool does `put` as create-then-write: two commits, and an
    /// overwrite with shorter data keeps the old tail, because writing
    /// at offset 0 never shrinks a file. Building a fresh inode instead
    /// makes `put` both atomic and exact.
    pub fn put(&mut self, path: &str, data: &[u8]) -> Result<()> {
        self.put_at(path, 0, data)
    }

    /// The same, the file's contents `offset` zero bytes and then `data`:
    /// a file made and written past its start in one commit (the file
    /// service's write to a file that is not there yet). The zeros are
    /// holes on a volume of version 8 (`gap_block`), so `offset` may be
    /// far bigger than the volume's free space.
    pub fn put_at(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<()> {
        let (dirs, name) = split_leaf(path)?;
        let end = self.end_of(offset, data.len())?;
        // A file may replace a file. Replacing a directory would drop
        // everything in it in passing: that takes `delete`, and an empty
        // directory.
        let existing = self.find(&dirs, name)?;
        if existing.is_some_and(|entry| entry.kind == TYPE_DIR) {
            return Err(Error::IsDirectory);
        }
        // Nor is a symbolic link replaced by a file in passing: what it
        // names is not followed, and the link would just be gone.
        if existing.is_some_and(|entry| entry.kind == TYPE_SYMLINK) {
            return Err(Error::IsLink);
        }
        // Nor a socket's node (version 25): open(O_CREAT | O_TRUNC) of
        // one is ENXIO on Linux, not a file in its place.
        if existing.is_some_and(|entry| entry.kind == TYPE_SOCKET) {
            return Err(Error::IsSocket);
        }
        // A file replaced keeps its owner, group and mode (version 8), as
        // a file opened to be written from the start does.
        let old = match existing {
            // A damaged one is replaced all the same: with defaults.
            Some(entry) if self.checksumming() => match self.read_inode((entry.inode, entry.check)) {
                Ok(inode) => Some(inode),
                Err(error) if damage(&error) => None,
                Err(error) => return Err(error),
            },
            _ => None,
        };
        let count = end.div_ceil(BLOCK_SIZE as u64);
        if count > self.direct_slots() as u64 {
            self.allow_big_files()?;
        }
        self.allow_name(name)?;
        let compress = match &old {
            Some(inode) => self.wants_compression(inode)?,
            None => false,
        };
        self.inline_first_use(end)?;
        // A file made new takes its directory's key (K184).
        let parent_key = self.dir_key(&dirs)?;
        let key = self.file_key(old.as_ref(), parent_key)?;

        self.change(|v| {
            // Small enough for its inode (version 19) - unless it has a
            // user's key (K184).
            if v.inlined(end) && key == 0 {
                let mut bytes = vec![0u8; end as usize];
                bytes[offset as usize..].copy_from_slice(data);
                let inode = v.write_inline(&bytes, old.as_ref())?;
                let entry = DirEntry::new(name, inode.0, end, TYPE_FILE).checked(inode.1);
                let root = v.rewrite_path(&dirs, name, Some(entry))?;
                return v.commit(root);
            }
            let mut blocks = Vec::with_capacity(count as usize);
            // The data in one stretch of free blocks, if one is there
            // (alloc-runs-1): the blocks before `offset` are holes.
            let want = u32::try_from(count - (offset / BLOCK_SIZE as u64).min(count)).unwrap_or(u32::MAX);
            v.with_data_run(0, want, 0, |v| {
                if compress {
                    v.write_clusters(&mut blocks, offset, data, true, key)?;
                    blocks.resize(count as usize, (0, 0));
                }
                for i in blocks.len() as u64..count {
                    let (from, to) = (i * BLOCK_SIZE as u64, (i + 1) * BLOCK_SIZE as u64);
                    if to <= offset {
                        blocks.push(v.gap_block()?);
                        continue;
                    }
                    // The part of `data` in this block.
                    let (start, stop) = (from.max(offset), to.min(end));
                    let mut block = empty_block();
                    block[(start - from) as usize..(stop - from) as usize].copy_from_slice(&data[(start - offset) as usize..(stop - offset) as usize]);
                    blocks.push(v.write_data(&block, key)?);
                }
                Ok(())
            })?;

            let inode = v.write_file_inode(end, blocks, old.as_ref(), key)?;
            let entry = DirEntry::new(name, inode.0, end, TYPE_FILE).checked(inode.1);
            let root = v.rewrite_path(&dirs, name, Some(entry))?;
            v.commit(root)
        })
    }

    /// Makes a file `length` bytes long, in one commit: cut short, or
    /// grown with zeros (holes, on a volume of version 8). What it keeps
    /// is not read or copied - only the inode, and the last block if the
    /// cut falls inside it, are written.
    pub fn truncate(&mut self, path: &str, length: u64) -> Result<()> {
        if length > self.max_file_size() {
            return Err(Error::TooBig);
        }
        let (dirs, name) = split_leaf(path)?;
        let file = self.find(&dirs, name)?.as_ref().map(FileInfo::from).ok_or(Error::NotFound)?;
        if file.kind == TYPE_DIR {
            return Err(Error::IsDirectory);
        }
        // The volume does not follow a symbolic link: it has no data.
        if file.kind == TYPE_SYMLINK {
            return Err(Error::IsLink);
        }
        if file.kind == TYPE_SOCKET {
            return Err(Error::IsSocket);
        }
        let count = length.div_ceil(BLOCK_SIZE as u64) as usize;
        if count > self.direct_slots() {
            self.allow_big_files()?;
        }
        // Made shorter, it gives room back: it may use what a full
        // volume keeps for that.
        let spending = if length < file.size { Spending::Removal } else { Spending::Change };
        self.inline_first_use(length)?;
        self.spending(spending, |v| v.change(|v| {
            let inode = v.read_inode((file.inode, file.check))?;
            let key = v.file_key(Some(&inode), 0)?;
            // Small enough for its inode (version 19): what it keeps,
            // zeros after, in a new one. (A file cut small moves in -
            // unless it has a user's key, K184.)
            if v.inlined(length) && key == 0 {
                let bytes = v.file_head(&file, length)?;
                let new_inode = v.write_inline(&bytes, Some(&inode))?;
                let entry = DirEntry::new(&file.name, new_inode.0, length, TYPE_FILE).checked(new_inode.1);
                let root = v.rewrite_path(&dirs, &file.name, Some(entry))?;
                return v.commit(root);
            }
            let mut blocks = v.file_blocks_out(&inode, key)?;
            // A compressed cluster (J117) the cut falls in, or the file
            // grows past the end of: read whole, cut, written again.
            let old_count = blocks.len();
            let mut cluster = None;
            let reaching = if count <= old_count { count.checked_sub(1) } else { old_count.checked_sub(1) };
            if let Some(c) = reaching.map(|n| n / CLUSTER_BLOCKS).filter(|_| v.compression) {
                let old_range = cluster_range(c, old_count);
                if compressed_in(&blocks[old_range.clone()]).is_some() {
                    let range = cluster_range(c, count);
                    let mut bytes = v.cluster_bytes(&blocks[old_range])?;
                    bytes.resize(range.len() * BLOCK_SIZE, 0);
                    let keep = (length - (range.start * BLOCK_SIZE) as u64).min(bytes.len() as u64) as usize;
                    bytes[keep..].fill(0);
                    let compress = v.wants_compression(&inode)?;
                    cluster = Some((range, v.store_cluster(&bytes, compress, key)?));
                }
            }
            blocks.truncate(count);
            // A cut inside a block: the bytes after it are zeroed, in a
            // new copy of the block - past a file's end there are only
            // zeros, which a file grown again later reads.
            let tail = (length % BLOCK_SIZE as u64) as usize;
            if length < file.size && tail != 0 && cluster.is_none() {
                if let Some(&last) = blocks.get(count - 1).filter(|p| p.0 != 0) {
                    let mut block = v.read_checked(last)?;
                    block[tail..].fill(0);
                    blocks[count - 1] = v.write_data(&block, key)?;
                }
            }
            while blocks.len() < count {
                let gap = v.gap_block()?;
                blocks.push(gap);
            }
            if let Some((range, slots)) = cluster {
                blocks[range].copy_from_slice(&slots);
            }
            let new_inode = v.write_inode(length, inode.kind, blocks, Some(&inode))?;
            let entry = DirEntry::new(&file.name, new_inode.0, length, TYPE_FILE).checked(new_inode.1);
            let root = v.rewrite_path(&dirs, &file.name, Some(entry))?;
            v.commit(root)
        }))
    }

    /// Removes a file, or a directory with nothing in it. Nothing is
    /// erased: the entry is simply missing from the new directory, so
    /// its blocks become unreachable - and therefore free - the moment
    /// the commit lands.
    ///
    /// A directory must be empty first. Removing a whole tree in one
    /// call would be easy here - drop one entry and everything under it
    /// is unreachable - which is exactly why it is not offered: one
    /// mistyped name should not cost more than one thing.
    pub fn delete(&mut self, path: &str) -> Result<()> {
        let (dirs, name) = split_leaf(path)?;
        let entry = self.find_name(&dirs, name)?.ok_or(Error::NotFound)?;
        if entry.kind == TYPE_DIR && !self.entries((entry.inode, entry.check))?.is_empty() {
            return Err(Error::NotEmpty);
        }
        // It gives room back: it may use what a full volume keeps for
        // that.
        self.spending(Spending::Removal, |v| v.change(|v| {
            let mut root = v.rewrite_path(&dirs, name, None)?;
            // One of a file's names (J109): the file goes with its last,
            // and out of the indexes (J112).
            if entry.kind == TYPE_LINKED {
                let gone = v.is_last_name(root, entry.inode)?;
                let attributes = v.last_attributes(root, entry.inode, gone)?;
                root = v.unlink_number(root, entry.inode)?;
                root = v.index_unlinked(root, entry.inode, &join(&dirs, name), attributes.as_ref())?;
            }
            // A directory, out of a names tree (version 13).
            if entry.kind == TYPE_DIR {
                root = v.index_dir_removed(root, &join(&dirs, name))?;
            }
            v.commit(root)
        }))
    }

    // ---- held files (J29 part 2) ------------------------------------------

    /// Holds the file `path` names as it is now, for a program paged from
    /// it (the file service's pager): read it with `read_held`, whatever
    /// happens to the file meanwhile - written, cut, removed, replaced by
    /// a rename, rolled back. Its blocks stay used for as long as it is
    /// held, even once no tree reaches them, and are free again at
    /// `release_hold`. Nothing is written: a hold is in memory only, and
    /// costs a look at the file's inode and index blocks. Its id.
    ///
    /// Blocks kept for a hold alone are on the disk's free map as used
    /// until the next commit after it goes; should the machine stop
    /// before, they stay so until the next walk of the free map (a
    /// snapshot taken or deleted, a check's repair) - space, never data.
    pub fn hold_file(&mut self, path: &str) -> Result<u64> {
        let file = self.lookup(path)?;
        if file.kind == TYPE_DIR {
            return Err(Error::IsDirectory);
        }
        if file.kind == TYPE_SYMLINK {
            return Err(Error::IsLink);
        }
        if file.kind == TYPE_SOCKET {
            return Err(Error::IsSocket);
        }
        let mut blocks = Vec::new();
        self.push_meta(&mut blocks, file.inode);
        let inode = self.read_inode((file.inode, file.check))?;
        let (index, data) = self.file_layout(&inode)?;
        let version = HeldVersion::of(file.size, (file.inode, file.check), &data);
        for block in index.into_iter().filter(|&b| b != 0) {
            self.push_meta(&mut blocks, block);
        }
        blocks.extend(data.into_iter().map(|p| p.0).filter(|&b| b != 0));
        blocks.sort_unstable();
        blocks.dedup();
        let id = self.next_hold;
        self.next_hold += 1;
        self.holds.push(Held { id, file, version, blocks });
        Ok(id)
    }

    /// The version of the file held as `id` (k88-restart-1): what tells
    /// it from every other version of the file. None for no such hold.
    pub fn held_version(&self, id: u64) -> Option<HeldVersion> {
        self.holds.iter().find(|held| held.id == id).map(|held| held.version)
    }

    /// Holds the file `path` names again (`hold_file`), but only if it is
    /// still `version` (k88-restart-1): the file service started again,
    /// for the paged objects its last process made from that version and
    /// programs still run from. Its new hold's id; None if the file there
    /// now is another version.
    ///
    /// Only the version the tree still reaches can be held again. An
    /// older one - written over, cut, removed while the last process held
    /// it - was kept in that process's memory alone (`retained`), and its
    /// blocks are free on the disk: they may have been given out since,
    /// by that process's last commit or by this one's, and nothing could
    /// tell a block still the version's from one written over with other
    /// bytes. Its programs' pages not read yet cannot be had (the file
    /// service tells the kernel so: SIGBUS at their touch).
    pub fn hold_version(&mut self, path: &str, version: HeldVersion) -> Result<Option<u64>> {
        let id = self.hold_file(path)?;
        if self.held_version(id) != Some(version) {
            self.release_hold(id);
            return Ok(None);
        }
        Ok(Some(id))
    }

    /// Reads the file held as `id` as it was when it was held (as
    /// `read_at`, but no access time is kept). NotFound for no such hold.
    ///
    /// `&mut self` (j78-cache-2): on a device without reads through
    /// `&self` the read takes the device as `&mut D`, which a `&D` from
    /// `device()` beside it would alias. Readers through `&self` use
    /// `View::read_held`, which only a device with shared reads gives.
    pub fn read_held(&mut self, id: u64, offset: u64, buffer: &mut [u8]) -> Result<usize> {
        self.held_read(id, offset, buffer)
    }

    /// `read_held` through `&self`: for this file's code and `View` only
    /// (see `DevCell`'s rule).
    fn held_read(&self, id: u64, offset: u64, buffer: &mut [u8]) -> Result<usize> {
        let file = self.holds.iter().find(|held| held.id == id).map(|held| held.file.clone()).ok_or(Error::NotFound)?;
        self.read_file(&file, offset, buffer)
    }

    /// The size of the file held as `id`, as it was when it was held.
    pub fn held_size(&self, id: u64) -> Option<u64> {
        self.holds.iter().find(|held| held.id == id).map(|held| held.file.size)
    }

    /// Lets the hold `id` go: the blocks kept for it alone are free (on
    /// the disk at the next commit). Nothing if there is no such hold.
    pub fn release_hold(&mut self, id: u64) {
        let Some(at) = self.holds.iter().position(|held| held.id == id) else { return };
        let held = self.holds.swap_remove(at);
        for number in held.blocks {
            if self.retained.contains(&number) && !self.is_held(number) {
                self.retained.remove(&number);
                self.mark_free(number);
            }
        }
    }

    /// How many files are held, and how many blocks are kept for them
    /// alone.
    pub fn holds(&self) -> (usize, usize) {
        (self.holds.len(), self.retained.len())
    }

    // ---- snapshots (J114) ----------------------------------------------

    /// Keeps the tree as it is now as the snapshot `name`: read only,
    /// and nearly free - one directory entry, and (once there are
    /// snapshots) a copy of the root's directory without the snapshots'
    /// one. Every block stays shared with the live tree until a change
    /// replaces it there; the snapshot keeps it until it is deleted. Not
    /// a copy, so not a backup: a block that goes bad is bad in both.
    pub fn snapshot(&mut self, name: &str) -> Result<()> {
        self.not_in_clone()?;
        snapshot_name(name)?;
        let root = self.root();
        if let Some(dir) = self.snapshots_dir(root)? {
            if self.find_in(dir, name)?.is_some() {
                return Err(Error::Exists);
            }
        }
        self.allow_checksums()?;
        self.raise_version(VERSION_SNAPSHOTS)?;
        let taken = self.clock_now();
        self.change(|v| {
            let root = v.root();
            let (kept, root) = match v.find_in(root, SNAPSHOTS_DIR)? {
                // The root as it is, less the snapshots: a snapshot holds
                // none of its own.
                Some(_) => (v.rewrite_path_from(root, &[], SNAPSHOTS_DIR, None)?, root),
                None => {
                    let time = v.time_seen();
                    let meta = Meta { changed: time, ..Meta::new(MODE_DIR) };
                    let first = v.write_meta(&DirBlock::new8(Vec::new(), 0, 0, Some(DirMeta::new(meta, time))).to_block())?;
                    let entry = DirEntry::new(SNAPSHOTS_DIR, first.0, 0, TYPE_DIR).checked(first.1);
                    (root, v.rewrite_path_from(root, &[], SNAPSHOTS_DIR, Some(entry))?)
                }
            };
            // When it was taken (j114-rest-1): in its entry's size, which
            // a directory's entry has no other use for.
            let entry = DirEntry::new(name, kept.0, taken, TYPE_DIR).checked(kept.1);
            let root = v.rewrite_path_from(root, &[SNAPSHOTS_DIR], name, Some(entry))?;
            v.commit(root)
        })
    }

    /// The names of the snapshots, in no particular order (not the
    /// clones, whose entries are in the same directory: `clones`).
    pub fn snapshots(&mut self) -> Result<Vec<String>> {
        let root = self.whole_root();
        let Some(dir) = self.snapshots_dir(root)? else { return Ok(Vec::new()) };
        Ok(self.entries(dir)?.iter().map(DirEntry::name_lossy).filter(|name| !name.starts_with(CLONE_MARK)).collect())
    }

    /// Deletes the snapshot `name`: what only it reached is free once it
    /// is committed. The live tree, and every other snapshot, are as
    /// they were.
    pub fn delete_snapshot(&mut self, name: &str) -> Result<()> {
        self.not_in_clone()?;
        snapshot_name(name)?;
        self.delete_tree(name)
    }

    /// The tree whose entry in the snapshots' directory is `name` (a
    /// snapshot's, or a clone's) deleted.
    fn delete_tree(&mut self, name: &str) -> Result<()> {
        let root = self.root();
        let dir = self.snapshots_dir(root)?.ok_or(Error::NotFound)?;
        self.find_in(dir, name)?.ok_or(Error::NotFound)?;
        let last = self.entries(dir)?.len() == 1;
        self.spending(Spending::Removal, |v| {
            v.change(|v| {
                // The last one: the directory goes too, and the root is as
                // a volume's that never had one.
                let root = match last {
                    true => v.rewrite_path_from(root, &[], SNAPSHOTS_DIR, None)?,
                    false => v.rewrite_path_from(root, &[SNAPSHOTS_DIR], name, None)?,
                };
                v.commit(root)
            })
        })
    }

    /// Makes the live tree the snapshot `name` again: every change since
    /// it was taken is gone - what only those changes reached is free -
    /// and the snapshots, that one among them, stay. For an update that
    /// failed (J102): a snapshot before, a roll back after.
    pub fn roll_back(&mut self, name: &str) -> Result<()> {
        self.roll_back_keeping(name, None)
    }

    /// `roll_back`, and in the same commit the live tree as it was kept
    /// as the snapshot `keep` (snap-2): one superblock write replaces the
    /// live root, so a cut leaves either the tree before, or the
    /// snapshot's with the old one kept - never one without the other.
    pub fn roll_back_keeping(&mut self, name: &str, keep: Option<&str>) -> Result<()> {
        self.not_in_clone()?;
        let kept = self.snapshot_root(name)?;
        let root = self.root();
        let mut snapshots = self.find_in(root, SNAPSHOTS_DIR)?.ok_or(Error::NotFound)?;
        if let Some(keep) = keep {
            snapshot_name(keep)?;
            if self.find_in((snapshots.inode, snapshots.check), keep)?.is_some() {
                return Err(Error::Exists);
            }
        }
        // (No quota refuses it (J117): the way back from a failed update
        // must not be shut by what the update deleted. The use is
        // counted, and the limits are today's.)
        self.over_quota_allowed = true;
        let taken = self.clock_now();
        let result = self.spending(Spending::Removal, |v| {
            v.change(|v| {
                if let Some(keep) = keep {
                    // The live tree less the snapshots, as `snapshot`
                    // keeps it; its entry in the snapshots' directory.
                    let old = v.rewrite_path_from(root, &[], SNAPSHOTS_DIR, None)?;
                    let entry = DirEntry::new(keep, old.0, taken, TYPE_DIR).checked(old.1);
                    let with = v.rewrite_path_from(root, &[SNAPSHOTS_DIR], keep, Some(entry))?;
                    snapshots = v.find_in(with, SNAPSHOTS_DIR)?.ok_or(Error::NotFound)?;
                }
                let root = v.rewrite_path_from(kept, &[], SNAPSHOTS_DIR, Some(snapshots))?;
                v.commit(root)
            })
        });
        self.over_quota_allowed = false;
        result
    }

    /// The name a roll back keeps the live tree by when given none: when
    /// it was rolled back, in seconds (`rolled-back-1765540000`), and a
    /// number after it if that is taken.
    pub fn rollback_name(&mut self) -> Result<String> {
        let seconds = self.time_seen() / 1_000_000_000;
        let taken = self.snapshots()?;
        let mut name = format!("rolled-back-{seconds}");
        let mut n = 2;
        while taken.contains(&name) {
            name = format!("rolled-back-{seconds}-{n}");
            n += 1;
        }
        Ok(name)
    }

    // ---- writable clones (snap-2) ---------------------------------------

    /// A writable clone of the snapshot `snapshot`, named `name`: a tree
    /// of its own that starts as the snapshot's and shares every block
    /// with it, copy-on-write, until a change in the clone (`in_clone`)
    /// replaces one. Its entry is in the snapshots' directory, under a
    /// name no snapshot can have (CLONE_MARK first), so everything that
    /// keeps a snapshot's blocks - the free map's walk and `pinned`, the
    /// check, the scrub, grow - keeps a clone's: a block is free only
    /// when neither the live tree, nor a snapshot, nor a clone reaches it.
    pub fn clone_snapshot(&mut self, snapshot: &str, name: &str) -> Result<()> {
        self.not_in_clone()?;
        snapshot_name(name)?;
        let from = self.snapshot_root(snapshot)?;
        let entry_name = format!("{CLONE_MARK}{name}");
        let root = self.root();
        let dir = self.snapshots_dir(root)?.ok_or(Error::NotFound)?;
        if self.find_in(dir, &entry_name)?.is_some() {
            return Err(Error::Exists);
        }
        let made = self.clock_now();
        self.change(|v| {
            let entry = DirEntry::new(&entry_name, from.0, made, TYPE_DIR).checked(from.1);
            let root = v.rewrite_path_from(root, &[SNAPSHOTS_DIR], &entry_name, Some(entry))?;
            v.commit(root)
        })
    }

    /// The names of the writable clones, in no particular order.
    pub fn clones(&mut self) -> Result<Vec<String>> {
        let root = self.whole_root();
        let Some(dir) = self.snapshots_dir(root)? else { return Ok(Vec::new()) };
        Ok(self.entries(dir)?.iter().filter_map(|e| e.name_lossy().strip_prefix(CLONE_MARK).map(String::from)).collect())
    }

    /// Each snapshot's name and when it was taken (j114-rest-1), in
    /// nanoseconds since 1970 by the volume's clock: 0 if not known - one
    /// taken by older code, or with no clock. In no particular order.
    pub fn snapshot_times(&mut self) -> Result<Vec<(String, u64)>> {
        Ok(self.trees()?.into_iter().filter(|(name, _)| !name.starts_with(CLONE_MARK)).collect())
    }

    /// Each clone's name and when it was made, as `snapshot_times`.
    pub fn clone_times(&mut self) -> Result<Vec<(String, u64)>> {
        Ok(self.trees()?.into_iter().filter_map(|(name, time)| name.strip_prefix(CLONE_MARK).map(|name| (String::from(name), time))).collect())
    }

    /// Every entry of the snapshots' directory: its name and its time.
    fn trees(&mut self) -> Result<Vec<(String, u64)>> {
        let root = self.whole_root();
        let Some(dir) = self.snapshots_dir(root)? else { return Ok(Vec::new()) };
        Ok(self.entries(dir)?.iter().map(|entry| (entry.name_lossy(), entry.size)).collect())
    }

    /// Deletes the clone `name`: what only it reached is free.
    pub fn delete_clone(&mut self, name: &str) -> Result<()> {
        self.not_in_clone()?;
        snapshot_name(name)?;
        self.delete_tree(&format!("{CLONE_MARK}{name}"))
    }

    /// Runs `work` on the clone `name` as if it were the live tree: what
    /// it reads is the clone's, and what it changes goes to the clone,
    /// each change committed as the volume's are (one superblock write),
    /// the live tree and the snapshots untouched. Snapshots, roll backs
    /// and clones are not taken inside one (Error::InClone).
    ///
    /// A commit in a clone walks the trees for the free map, as one that
    /// takes a snapshot does: the clone's blocks gone may be the live
    /// tree's still, or another tree's, and only a walk knows.
    pub fn in_clone<T>(&mut self, name: &str, work: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.not_in_clone()?;
        snapshot_name(name)?;
        let entry_name = format!("{CLONE_MARK}{name}");
        let whole = self.whole_root();
        let dir = self.snapshots_dir(whole)?.ok_or(Error::NotFound)?;
        let entry = self.find_in(dir, &entry_name)?.ok_or(Error::NotFound)?;
        if entry.kind != TYPE_DIR {
            return Err(Error::Corrupt(format!("the clone {name:?} is no tree")));
        }
        self.clone = Some((entry_name, (entry.inode, entry.check), entry.size));
        let result = work(self);
        self.clone = None;
        result
    }

    /// Error::InClone inside `in_clone`.
    fn not_in_clone(&self) -> Result<()> {
        match self.clone {
            Some(_) => Err(Error::InClone("snapshots, roll backs and clones are the whole volume's")),
            None => Ok(()),
        }
    }

    /// The root directory of the snapshot `name`.
    fn snapshot_root(&mut self, name: &str) -> Result<Ptr> {
        snapshot_name(name)?;
        let root = self.root();
        let dir = self.snapshots_dir(root)?.ok_or(Error::NotFound)?;
        let entry = self.find_in(dir, name)?.ok_or(Error::NotFound)?;
        if entry.kind != TYPE_DIR {
            return Err(Error::Corrupt(format!("the snapshot {name:?} is no tree")));
        }
        Ok((entry.inode, entry.check))
    }

    /// What the directory `path` held when the snapshot `snapshot` was
    /// taken (as `list_in`).
    pub fn snapshot_list(&mut self, snapshot: &str, path: &str) -> Result<Vec<FileInfo>> {
        let root = self.snapshot_root(snapshot)?;
        Ok(self.list_in_tree(root, path)?.into_iter().map(|file| in_snapshot(snapshot, file)).collect())
    }

    /// What `path` named when the snapshot `snapshot` was taken (as
    /// `lookup`). Read it with `snapshot_read_at`.
    pub fn snapshot_lookup(&mut self, snapshot: &str, path: &str) -> Result<FileInfo> {
        let root = self.snapshot_root(snapshot)?;
        Ok(in_snapshot(snapshot, self.lookup_in_tree(root, path)?))
    }

    /// Reads a file of a snapshot (`snapshot_lookup`), as `read_at` -
    /// but no access time is kept: a snapshot is not changed, and the
    /// path is not the live tree's.
    pub fn snapshot_read_at(&mut self, file: &FileInfo, offset: u64, buffer: &mut [u8]) -> Result<usize> {
        self.read_file(file, offset, buffer)
    }

    /// How many directories deep the tree under the directory starting
    /// at `first` goes: 0 if it holds no directories, 1 if it holds
    /// some that hold none, and so on. Walked with a list, not by a
    /// function calling itself, and with the same limit as the mount.
    fn height(&mut self, first: Ptr) -> Result<usize> {
        let mut highest = 0;
        let mut to_visit = vec![(first, 0usize)];
        while let Some((first, depth)) = to_visit.pop() {
            if depth > MAX_DEPTH {
                return Err(Error::Corrupt(format!("directories nest deeper than {MAX_DEPTH}")));
            }
            highest = highest.max(depth);
            for entry in self.entries(first)? {
                if entry.kind == TYPE_DIR {
                    to_visit.push(((entry.inode, entry.check), depth + 1));
                }
            }
        }
        Ok(highest)
    }

    /// Gives what `from` names the name `to` instead: a new name in the
    /// same directory, or a place in another one. A file or a whole
    /// directory moves the same way, and nothing in it is read or
    /// copied - an entry is a name and a block number, and only the
    /// name's place changes.
    ///
    /// It is one commit. Taking the entry out of one directory and
    /// putting it into another are two changes to the tree, and between
    /// them the thing would be in neither place (or in both): so the
    /// second change is made to the tree the first one wrote, which
    /// nobody can see yet, and only the root that has both is
    /// committed. A power cut leaves it wholly in the old place or
    /// wholly in the new.
    ///
    /// What `to` already names is replaced, in the same commit, as
    /// POSIX's rename does (version 6, entry 101): a file by a file, an
    /// empty directory by a directory. Refused: a file onto a directory
    /// (IsDirectory), a directory onto a file (NotDirectory) or onto one
    /// that is not empty (NotEmpty); a directory moved to inside itself,
    /// which would cut it loose from the tree; and a move that would put
    /// directories deeper than MAX_DEPTH, where no path could reach them
    /// and the next mount would refuse the volume.
    pub fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        let (from_dirs, from_name) = split_leaf(from)?;
        let (to_dirs, to_name) = split_leaf(to)?;
        // The names as they are: a name of a file in the inode table
        // (J109) moves as its number.
        let entry = self.find_name(&from_dirs, from_name)?.ok_or(Error::NotFound)?;
        let same_directory = from_dirs == to_dirs;
        if same_directory && from_name == to_name {
            return Ok(()); // it is there already
        }
        if entry.kind == TYPE_DIR {
            // Inside itself: the way to the new place leads through the
            // old one. (Slices compare element by element.)
            let through = from_dirs.len() + 1;
            if to_dirs.len() >= through && to_dirs[..through - 1] == from_dirs[..] && to_dirs[through - 1] == from_name {
                return Err(Error::IntoItself);
            }
            if to_dirs.len() + 1 + self.height((entry.inode, entry.check))? > MAX_DEPTH {
                return Err(Error::Name);
            }
        }
        // Something there already is replaced, as POSIX's rename does:
        // a file by a file, an empty directory by a directory - in the
        // same commit, so that the name never stops being there. Other
        // pairs are refused, as Unix refuses them.
        let target = self.find_name(&to_dirs, to_name)?;
        if let Some(target) = &target {
            if target.inode == entry.inode && target.kind == entry.kind {
                return Ok(()); // two names for one thing: nothing to do
            }
            match (entry.kind == TYPE_DIR, target.kind == TYPE_DIR) {
                (false, true) => return Err(Error::IsDirectory),
                (true, false) => return Err(Error::NotDirectory),
                (true, true) if !self.entries((target.inode, target.check))?.is_empty() => return Err(Error::NotEmpty),
                _ => {}
            }
        }

        self.allow_name(to_name)?;
        self.change(|v| {
            let moved = DirEntry::new(to_name, entry.inode, entry.size, entry.kind).checked(entry.check);
            let root = if same_directory {
                // One directory changes: the entry is replaced, where
                // it stands, by itself under the new name - after the
                // one it replaces, if any, is taken out.
                match target {
                    Some(_) => {
                        let without = v.rewrite_path(&to_dirs, to_name, None)?;
                        v.rewrite_path_from(without, &from_dirs, from_name, Some(moved))?
                    }
                    None => v.rewrite_path(&from_dirs, from_name, Some(moved))?,
                }
            } else {
                // (What it replaces is taken out first here too: put
                // over a name of a file in the inode table, J109, it
                // would be written into the table, as a write is.)
                let mut without = v.rewrite_path(&from_dirs, from_name, None)?;
                if target.is_some() {
                    without = v.rewrite_path_from(without, &to_dirs, to_name, None)?;
                }
                v.rewrite_path_from(without, &to_dirs, to_name, Some(moved))?
            };
            // What it replaced was one of a file's names (J109): one fewer.
            let root = match target {
                Some(replaced) if replaced.kind == TYPE_LINKED => {
                    let gone = v.is_last_name(root, replaced.inode)?;
                    let attributes = v.last_attributes(root, replaced.inode, gone)?;
                    let root = v.unlink_number(root, replaced.inode)?;
                    v.index_unlinked(root, replaced.inode, &join(&to_dirs, to_name), attributes.as_ref())?
                }
                _ => root,
            };
            // The names the indexes know it by (J112): its own, or those
            // of the files under it.
            let root = match entry.kind {
                TYPE_LINKED | TYPE_DIR => v.index_moved(root, (entry.kind == TYPE_LINKED).then_some(entry.inode), &join(&from_dirs, from_name), &join(&to_dirs, to_name))?,
                _ => root,
            };
            v.commit(root)
        })
    }

    // ---- repair (E1, `check::repair`) ----------------------------------

    /// The volume to repair: the slot `slot`'s superblock live, nothing
    /// walked. The blocks in use until the first commit are those the
    /// check found the tree reaches (`reached`), the superblocks, and
    /// what the map on the disk marks, if it can be read - so nothing a
    /// damaged file may still have is given out before the commit that
    /// lets it go. Every commit then writes a map walked from its new
    /// tree (`repairing`).
    pub(crate) fn open_for_repair(device: D, slot: u32, reached: &Bitmap, newest: u64) -> core::result::Result<Volume<D>, (D, Error)> {
        let mut volume = Self::open(device, Some(slot))?;
        if volume.sb.free_map() == 0 || volume.read_free_map().is_err() {
            volume.map = None;
            volume.used = Bitmap::new(volume.sb.total_blocks as usize);
        }
        volume.stale_map = volume.named_by_map();
        for number in [SUPER_A, SUPER_B].into_iter().chain(volume.stale_map.clone()) {
            volume.used.set(number as usize, true);
        }
        volume.used.add(reached);
        volume.used_count = volume.used.count();
        volume.newest = volume.newest.max(newest);
        volume.repairing = true;
        // The quotas as stored, if they read (none counted while
        // repairing: `repair` counts them again after).
        if volume.quotas_on() {
            let root = volume.root();
            volume.quotas = Some(volume.stored_quotas(root).ok().flatten().unwrap_or_default());
        }
        volume.hold();
        Ok(volume)
    }

    /// The entries of the directory at `first` that can still be read: a
    /// chain, or each bucket's, followed until a block that cannot be -
    /// the names in it and after it are lost.
    fn salvage_entries(&mut self, first: Ptr) -> Result<Vec<DirEntry>> {
        let chains = self.hashed_index(first)?.unwrap_or_else(|| vec![first]);
        let mut entries = Vec::new();
        let mut seen = BTreeSet::new();
        for start in chains.into_iter().filter(|c| c.0 != 0) {
            let mut chain = Vec::new();
            match self.follow_chain(start, &mut seen, &mut chain) {
                Err(error) if !damage(&error) => return Err(error),
                _ => {}
            }
            entries.extend(chain.into_iter().flat_map(|(_, dir)| dir.entries).filter(|e| e.inode != 0));
        }
        Ok(entries)
    }

    /// Writes the directory `dirs` leads to again, with what of it can be
    /// read, without the entries named in `remove`, and with the sizes in
    /// `sizes` - held, for `finish_repair` to commit.
    pub(crate) fn repair_directory(&mut self, dirs: &[&str], remove: &[Vec<u8>], sizes: &[(Vec<u8>, u64)]) -> Result<()> {
        let firsts = self.descend(dirs)?;
        let first = firsts[dirs.len()];
        let block = self.first_block(first)?;
        let mut meta = dir_meta(&block).or(Some(DirMeta::new(Meta::new(MODE_DIR), 0)));
        // Attributes (version 23) that cannot be read are dropped: they
        // are what of it cannot be (the check's Kind::Directory).
        if let Some(dir) = meta.as_mut().filter(|d| d.attributes.0 != 0) {
            match self.attribute_list(dir.attributes, VERSION_DIR_ATTRIBUTES) {
                Err(error) if damage(&error) => dir.attributes = (0, 0),
                result => {
                    result?;
                }
            }
        }
        let hashed = self.index_of(first.0, &block)?.is_some();
        let mut entries = self.salvage_entries(first)?;
        entries.retain(|e| !remove.iter().any(|name| name.as_slice() == e.name_bytes()));
        for entry in entries.iter_mut() {
            if let Some((_, size)) = sizes.iter().find(|(name, _)| name.as_slice() == entry.name_bytes()) {
                entry.size = *size;
            }
        }
        let eight = self.checksumming();
        let new = if hashed || (pack_as(&entries, eight).len() > HASH_FROM_BLOCKS && self.lowest >= VERSION_FREE_MAP) {
            self.write_hashed(entries, HASH_BUCKETS_MIN, meta)?
        } else {
            self.write_chain(&entries, meta)?
        };
        let root = match dirs.split_last() {
            None => new,
            Some((leaf, above)) => {
                let entry = self.find(above, leaf)?.ok_or(Error::NotFound)?;
                self.rewrite_path(above, leaf, Some(DirEntry { inode: new.0, check: new.1, ..entry }))?
            }
        };
        self.commit(root)
    }

    /// (For a test: the link count of file `number` written as `links`,
    /// committed, whatever the names say.)
    #[cfg(test)]
    fn repair_links_for_test(&mut self, root: Ptr, number: u32, links: u16) {
        let file = self.table_entry(root, number).unwrap();
        let new = self.inode_with_links((file.inode, file.check), links).unwrap();
        let root = self.rewrite_path_from(root, &[TABLE_NAME], &table_name(number), Some(DirEntry { inode: new.0, check: new.1, ..file })).unwrap();
        self.commit(root).unwrap();
    }

    /// Sets the link count of the inode table's file `number` (J109) to
    /// `links`, the number of names the check found it has.
    pub(crate) fn repair_links(&mut self, number: u32, links: u16) -> Result<()> {
        let root = self.root();
        let file = self.table_entry(root, number)?;
        let new = self.inode_with_links((file.inode, file.check), links)?;
        let root = self.rewrite_path_from(root, &[TABLE_NAME], &table_name(number), Some(DirEntry { inode: new.0, check: new.1, ..file }))?;
        self.commit(root)
    }

    /// Commits what the repair held - or, if nothing, the tree as it is:
    /// either way with a free map walked from the tree (the leaked blocks
    /// free again). Returns how many blocks the map marks in use.
    pub(crate) fn finish_repair(&mut self) -> Result<u32> {
        if self.pending.is_none() {
            let root = self.committed_root();
            self.pending = Some(root);
        }
        self.commit_held()?;
        self.repairing = false;
        Ok(self.used_count)
    }

    /// Writes every block of the tree again in the newest layout (E1's
    /// `--upgrade`): a volume raised from an older version keeps its old
    /// blocks, unchecked, until a change writes them; this writes them
    /// all, data blocks read once to be summed, so every pointer carries
    /// its block's check. One commit. The data blocks themselves stay
    /// where they are: a block of data has no layout.
    pub fn upgrade(&mut self) -> Result<()> {
        self.allow_checksums()?;
        self.change(|v| {
            let root = v.root();
            let new = v.upgrade_directory(root, 0, &mut BTreeMap::new())?;
            v.commit(new)
        })
    }

    ///
    /// `done` keeps what each directory and file was written again as, by
    /// its old block (shrink-1): a snapshot shares its blocks with the
    /// live tree and the others, and each is written again once, not once
    /// for each tree that reaches it - which made every snapshot cost the
    /// copies of all of its metadata.
    fn upgrade_directory(&mut self, first: Ptr, depth: usize, done: &mut BTreeMap<u32, Ptr>) -> Result<Ptr> {
        if depth > MAX_DEPTH {
            return Err(Error::Corrupt(format!("directories nest deeper than {MAX_DEPTH}")));
        }
        if let Some(&to) = done.get(&first.0) {
            return Ok(to);
        }
        let to = self.upgrade_directory_once(first, depth, done)?;
        done.insert(first.0, to);
        Ok(to)
    }

    /// An attribute list written again whole, as metadata (`write_meta`:
    /// with its copies, where blocks have them): its new pointer.
    /// A big list's blocks after the first too (version 24), the first
    /// naming their new places.
    fn attributes_copied(&mut self, pointer: Ptr) -> Result<Ptr> {
        let mut block = self.read_checked(pointer)?;
        if self.sb.version >= VERSION_BIG_ATTRIBUTES {
            if let Some(more) = big_attributes_more(&block) {
                let more = more.map_err(|why| Error::Corrupt(format!("attribute block {}: {why}", pointer.0)))?;
                let mut copied = Vec::with_capacity(more.len());
                for pointer in more {
                    let piece = self.read_checked(pointer)?;
                    copied.push(self.write_meta(&piece)?);
                }
                put_big_attributes_more(&mut block, &copied);
            }
        }
        self.write_meta(&block)
    }

    /// `upgrade_directory`'s work, for a directory not yet written again.
    fn upgrade_directory_once(&mut self, first: Ptr, depth: usize, done: &mut BTreeMap<u32, Ptr>) -> Result<Ptr> {
        let block = self.first_block(first)?;
        let mut meta = dir_meta(&block).or(Some(DirMeta::new(Meta::new(MODE_DIR), 0)));
        // Its attributes (version 23), where blocks get copies: metadata,
        // written again for theirs, as a file's are.
        if let Some(dir) = meta.as_mut().filter(|d| d.attributes.0 != 0 && self.copies) {
            dir.attributes = self.attributes_copied(dir.attributes)?;
        }
        let hashed = self.index_of(first.0, &block)?.is_some();
        let mut entries = self.entries(first)?;
        for entry in entries.iter_mut() {
            if entry.kind != TYPE_DIR && entry.kind != TYPE_LINKED {
                if let Some(&to) = done.get(&entry.inode) {
                    (entry.inode, entry.check) = to;
                    continue;
                }
            }
            let old = entry.inode;
            let new = match entry.kind {
                TYPE_DIR => self.upgrade_directory((entry.inode, entry.check), depth + 1, done)?,
                TYPE_FILE => {
                    let inode = self.read_inode((entry.inode, entry.check))?;
                    let mut blocks = self.file_blocks(&inode)?;
                    for block in blocks.iter_mut().filter(|b| b.0 != 0 && b.1 == 0) {
                        block.1 = block_check(&self.read(block.0)?);
                    }
                    let meta = if inode.is_v8() { inode.meta } else { Meta { changed: inode.time, ..Meta::new(MODE_FILE) } };
                    let links = if inode.is_v8() { inode.links } else { 1 };
                    // Its attribute block too, where blocks get copies
                    // (`allow_copies`): it is metadata.
                    let attributes = match inode.attributes {
                        pointer if pointer.0 != 0 && self.copies => self.attributes_copied(pointer)?,
                        pointer => pointer,
                    };
                    // An inline file (version 19): its bytes are the
                    // inode's, written again with it.
                    if inode.inline.is_some() {
                        self.write_meta(&Inode { attributes, ..inode }.to_block())?
                    } else {
                        self.write_inode8_as(inode.size, inode.kind, blocks, meta, inode.stamp, inode.time, links, attributes)?
                    }
                }
                // A name of a file in the inode table (J109): a number,
                // no block; the table's entry is upgraded as a file.
                TYPE_LINKED => continue,
                // A symbolic link is of version 8 already; its check is
                // known, or summed when its entry is written. Where blocks
                // get copies, written again for its own (its attribute
                // block with it).
                TYPE_SYMLINK | TYPE_SOCKET if self.copies => {
                    let inode = self.read_inode((entry.inode, entry.check))?;
                    let attributes = match inode.attributes {
                        pointer if pointer.0 != 0 => self.attributes_copied(pointer)?,
                        pointer => pointer,
                    };
                    self.write_meta(&Inode { attributes, ..inode }.to_block())?
                }
                _ => (entry.inode, entry.check),
            };
            (entry.inode, entry.check) = new;
            if entry.check == 0 {
                entry.check = block_check(&self.read(entry.inode)?);
            }
            if entry.kind != TYPE_DIR {
                done.insert(old, (entry.inode, entry.check));
            }
        }
        if hashed || pack_as(&entries, true).len() > HASH_FROM_BLOCKS {
            self.write_hashed(entries, HASH_BUCKETS_MIN, meta)
        } else {
            self.write_chain(&entries, meta)
        }
    }

}

// ---- tests ----------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::Cache;
    use crate::device::{CachingDisk, MemDevice};
    use crate::format::VERSION;

    const TOTAL: u32 = 512;

    fn fresh() -> Volume<MemDevice> {
        let mut device = MemDevice::new(TOTAL);
        format(&mut device, TOTAL).unwrap();
        Volume::mount(device).unwrap()
    }

    /// Unmount and mount again, so a test sees only what reached "disk".
    fn remount(volume: Volume<MemDevice>) -> Volume<MemDevice> {
        Volume::mount(volume.into_device()).unwrap()
    }

    /// Bytes that differ at every position, so a misplaced block shows.
    fn pattern(len: usize, seed: u8) -> Vec<u8> {
        (0..len)
            .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
            .collect()
    }

    fn contents<D: BlockDevice>(volume: &mut Volume<D>, name: &str) -> Vec<u8> {
        let file = volume.lookup(name).unwrap();
        volume.read_all(&file).unwrap()
    }

    // ---- change stamps (version 4) ------------------------------------

    use crate::format::STAMPED_BLOCKS;

    fn stamp_of(volume: &mut Volume<MemDevice>, name: &str) -> u64 {
        let file = volume.lookup(name).unwrap();
        volume.stamp(&file).unwrap()
    }

    #[test]
    fn a_volume_stamps_only_once_it_is_asked_to() {
        let mut v = fresh_big();
        v.put("old", b"before").unwrap();
        assert_eq!(stamp_of(&mut v, "old"), 0);
        assert_eq!(v.superblock().version, VERSION, "an unasked volume stays one the C tool reads");

        v.allow_stamps().unwrap();
        v.put("new", b"after").unwrap();
        let generation = u64::from(v.superblock().generation);
        let device = v.into_device();
        assert_eq!(slot_versions(&device), [VERSION_STAMPS, VERSION_STAMPS]);
        let mut v = Volume::mount(device).unwrap();
        assert_eq!(stamp_of(&mut v, "new"), generation, "the stamp is the commit's generation");
        assert_eq!(stamp_of(&mut v, "old"), 0);
        assert_eq!(contents(&mut v, "old"), b"before");
    }

    #[test]
    fn what_changed_later_has_the_higher_stamp() {
        let mut v = fresh_big();
        v.allow_stamps().unwrap();
        v.put("source.c", b"int x;").unwrap();
        v.put("source.o", b"object").unwrap();
        assert!(stamp_of(&mut v, "source.o") > stamp_of(&mut v, "source.c"));

        // Changed in the middle, grown, created: each newer than all before.
        v.write_at("source.c", 4, b"y;").unwrap();
        let c = stamp_of(&mut v, "source.c");
        assert!(c > stamp_of(&mut v, "source.o"));
        v.create("empty").unwrap();
        assert!(stamp_of(&mut v, "empty") > c);

        // A new name is no change to the file; a directory has none.
        v.make_directory("d").unwrap();
        v.rename("source.c", "d/moved.c").unwrap();
        assert_eq!(stamp_of(&mut v, "d/moved.c"), c);
        assert_eq!(stamp_of(&mut v, "d"), 0);
        let mut v = remount(v);
        assert_eq!(stamp_of(&mut v, "d/moved.c"), c);
        assert_eq!(contents(&mut v, "d/moved.c"), b"int y;");
    }

    #[test]
    fn touch_gives_a_new_stamp_and_keeps_the_contents() {
        let mut v = fresh_big();
        v.allow_stamps().unwrap();
        let data = pattern(3 * BLOCK_SIZE + 5, 9);
        v.put("a", &data).unwrap();
        v.put("b", b"b").unwrap();
        v.touch("a").unwrap();
        assert!(stamp_of(&mut v, "a") > stamp_of(&mut v, "b"));
        let mut v = remount(v);
        assert_eq!(contents(&mut v, "a"), data);
        assert!(matches!(v.touch("nothere"), Err(Error::NotFound)));
        v.make_directory("d").unwrap();
        assert!(matches!(v.touch("d"), Err(Error::IsDirectory)));
    }

    #[test]
    fn a_stamped_inode_holds_two_blocks_fewer_and_a_full_old_one_is_kept_whole() {
        // 1020 blocks: one inode before stamping, too many for a stamped
        // one. Touched after stamping begins, it gets an index block.
        let mut v = fresh_big();
        let full = pattern(INODE_BLOCKS * BLOCK_SIZE, 4);
        v.put("full", &full).unwrap();
        v.allow_stamps().unwrap();
        v.touch("full").unwrap();
        // 1019 blocks, written stamped: a big file.
        let just_over = pattern((STAMPED_BLOCKS + 1) * BLOCK_SIZE - 1, 5);
        v.put("over", &just_over).unwrap();
        let mut v = remount(v);
        assert_eq!(contents(&mut v, "full"), full);
        assert_eq!(contents(&mut v, "over"), just_over);
        assert!(stamp_of(&mut v, "over") > stamp_of(&mut v, "full"));
        assert!(stamp_of(&mut v, "full") > 0);
        // Every block is accounted for: delete both, and all are free.
        let free = {
            let mut fresh = fresh_big();
            fresh.allow_stamps().unwrap();
            fresh.free_blocks()
        };
        v.delete("full").unwrap();
        v.delete("over").unwrap();
        assert_eq!(v.free_blocks(), free);
    }

    #[test]
    fn a_power_cut_while_stamping_begins_leaves_a_volume_that_mounts() {
        // allow_stamps commits twice. Cut after the first: one slot of
        // each version, the same tree; it mounts, and writes unstamped,
        // as version-3 code would, until asked again.
        let mut v = fresh_big();
        v.put("f", b"data").unwrap();
        let mut device = v.into_device();
        device.writes_left = Some(1);
        let mut v = Volume::mount(device).unwrap();
        assert!(v.allow_stamps().is_err());
        let mut device = v.into_device();
        device.writes_left = None;
        let mut v = Volume::mount(device).unwrap();
        v.put("g", b"more").unwrap();
        assert_eq!(stamp_of(&mut v, "g"), 0);
        v.allow_stamps().unwrap();
        v.put("h", b"most").unwrap();
        assert!(stamp_of(&mut v, "h") > 0);
        assert_eq!(contents(&mut v, "f"), b"data");
    }

    // ---- damage the volume finds and refuses (taajfs-tests-1) ---------

    /// The live superblock slot's, as it is on `device`.
    fn live_slot(device: &MemDevice) -> u32 {
        let generation = |n: u32| Superblock::parse(&device.blocks[n as usize]).generation;
        if Superblock::block_is_valid(&device.blocks[SUPER_B as usize]) && generation(SUPER_B) > generation(SUPER_A) { SUPER_B } else { SUPER_A }
    }

    #[test]
    fn a_directory_chain_that_leaves_the_volume_or_loops_is_refused_and_nothing_changes() {
        // No checks (version 4): a chain is what its blocks say. The
        // damage is made under the mounted volume, as a disk going bad
        // would (a mount walks the tree, and would refuse it).
        let mut good = fresh_big();
        good.make_directory("d").unwrap();
        good.put("d/f", b"in d").unwrap();
        good.put("kept", b"elsewhere").unwrap();
        assert!(good.superblock().version < VERSION_CHECKSUMS);
        let total = good.superblock().total_blocks;
        let d = good.lookup("d").unwrap().inode;
        let root = good.superblock().root_dir;
        let good = good.into_device();
        let forged = |change: &dyn Fn(&mut MemDevice)| {
            let mut v = mounted(&good);
            change(&mut v.device);
            v
        };
        for (next, what) in [(total + 5, "is outside the volume"), (d, "loops at block")] {
            let mut v = forged(&|device: &mut MemDevice| {
                let mut dir = DirBlock::parse(&device.blocks[d as usize]);
                dir.next = next;
                device.blocks[d as usize] = dir.to_block();
            });
            let generation = v.superblock().generation;
            assert!(matches!(v.list_in("d"), Err(Error::Corrupt(ref why)) if why.contains(what)), "{what}");
            assert!(matches!(v.put("d/g", b"new"), Err(Error::Corrupt(_))), "{what}");
            assert_eq!(v.superblock().generation, generation, "{what}: nothing committed");
            assert_eq!(read(&mut v, "kept"), b"elsewhere", "{what}: the rest reads");
        }
        // A name for a directory whose block is past the volume; one for a
        // file whose block is no inode.
        let mut v = forged(&|device: &mut MemDevice| {
            let mut dir = DirBlock::parse(&device.blocks[root as usize]);
            for entry in dir.entries.iter_mut() {
                if entry.is_named("d") {
                    entry.inode = total + 9;
                }
                if entry.is_named("kept") {
                    entry.inode = total - 2;
                }
            }
            device.blocks[root as usize] = dir.to_block();
        });
        assert!(matches!(v.list_in("d"), Err(Error::Corrupt(ref why)) if why.contains(&format!("directory block {} is outside the volume", total + 9))));
        let kept = v.lookup("kept").unwrap();
        assert!(matches!(v.read_all(&kept), Err(Error::Magic)));
    }

    #[test]
    fn a_generation_at_its_last_value_commits_nothing() {
        let mut v = fresh_big();
        v.put("before", b"there").unwrap();
        let mut device = v.into_device();
        let live = live_slot(&device);
        let mut sb = Superblock::parse(&device.blocks[live as usize]);
        sb.generation = u32::MAX;
        device.blocks[live as usize] = sb.sealed().to_block();
        let mut v = Volume::mount(device).unwrap();
        assert_eq!(v.superblock().generation, u32::MAX);
        assert!(matches!(v.put("after", b"never"), Err(Error::Corrupt(ref why)) if why.contains("generation")));
        let mut v = Volume::mount(v.into_device()).unwrap();
        assert!(v.lookup("after").is_err(), "nothing committed");
        assert_eq!(read(&mut v, "before"), b"there");
    }

    #[test]
    fn a_scrub_whose_volume_lost_its_copies_stops_and_commits_stop_telling_it() {
        let mut v = with_copies();
        let mut scrub = v.scrub_start().unwrap();
        assert!(!v.scrub_step(&mut scrub, 1).unwrap());
        assert!(v.scrub_log.is_some(), "commits tell a scrub under way what they free");
        // The copies dropped under it: the next step says so, and the
        // scrub is no longer told anything.
        v.drop_copies().unwrap();
        assert!(matches!(v.scrub_step(&mut scrub, 1), Err(Error::NoCopies)));
        assert!(v.scrub_log.is_none());
        v.put("after", b"no scrub told").unwrap();
        assert!(v.scrub_log.is_none() && v.scrub_pending.is_none());
        // Given up by its caller: the same.
        v.allow_copies().unwrap();
        let mut scrub = v.scrub_start().unwrap();
        assert!(!v.scrub_step(&mut scrub, 1).unwrap());
        v.scrub_stop();
        assert!(v.scrub_log.is_none());
        assert_eq!(read(&mut v, "big"), bytes(30 * BLOCK_SIZE + 5, 7));
    }

    #[test]
    fn every_error_says_what_went_wrong() {
        // What tfstool, fsck and the file service's log print.
        let said = |e: Error| e.to_string();
        assert_eq!(said(Error::Magic), "not a TaajFS volume");
        assert!(said(Error::NoSuper).contains("superblock"));
        assert!(said(Error::Full).contains("free"));
        assert!(said(Error::NotFound).contains("not found"));
        assert!(said(Error::Exists).contains("exists"));
        assert!(said(Error::Name).contains(&LONG_NAME_MAX.to_string()));
        assert!(said(Error::TooBig).contains("size"));
        assert!(said(Error::BadSize).contains(&MAX_BLOCKS17.to_string()));
        assert!(said(Error::NotDirectory).contains("not a directory"));
        assert!(said(Error::IsDirectory).contains("is a directory"));
        assert!(said(Error::NotEmpty).contains("not empty"));
        assert!(said(Error::IntoItself).contains("into itself"));
        assert!(said(Error::Corrupt("a loop".into())).ends_with("a loop"));
        assert!(said(Error::Checksum(77)).contains("block 77"));
        assert!(said(Error::IsLink).contains("symbolic link"));
        assert!(said(Error::NotLink).contains("not a symbolic link"));
        assert!(said(Error::Query("no term".into())).ends_with("no term"));
        assert!(said(Error::NotIndexed).contains("index"));
        assert!(said(Error::Quota(1000)).contains("owner 1000"));
        assert!(said(Error::NoCopies).contains("copies"));
        assert!(said(Error::InUse(12)).starts_with("12 blocks"));
        assert!(said(Error::Encrypted("why")).ends_with("why"));
        assert!(said(Error::InClone("why")).ends_with("why"));
        assert!(said(Error::SealRoom(7680)).contains("7680 blocks or fewer"));
        assert!(said(Error::Device(DeviceError::new("gone"))).contains("gone"));
    }

    #[test]
    fn attributes_with_a_bad_name_or_value_are_refused_and_the_old_ones_kept() {
        let mut v = fresh_big();
        v.put("f", b"x").unwrap();
        v.set_attribute("f", Attribute::new("kept", attribute_type::STRING, b"yes")).unwrap();
        let before = v.attributes("f").unwrap();
        let generation = v.superblock().generation;
        let bad_name = vec![Attribute::new("", attribute_type::STRING, b"v")];
        assert!(matches!(v.set_attributes("f", bad_name), Err(Error::Name)));
        let too_big = vec![Attribute::new("int", attribute_type::INT32, b"five bytes")];
        assert!(matches!(v.set_attributes("f", too_big), Err(Error::BadSize)));
        assert_eq!(v.attributes("f").unwrap(), before);
        assert_eq!(v.superblock().generation, generation);
    }

    // ---- big files (version 3) ----------------------------------------

    use crate::format::{DIRECT_MAX, VERSION_BIG_FILES};

    /// A volume with room for big files: 16 MiB.
    const BIG_TOTAL: u32 = 4096;

    fn fresh_big() -> Volume<MemDevice> {
        let mut device = MemDevice::new(BIG_TOTAL);
        format(&mut device, BIG_TOTAL).unwrap();
        Volume::mount(device).unwrap()
    }

    /// A tree damaged in the newest slot: refused (Corrupt) where that
    /// slot is the only one; with the older slot there, the mount takes
    /// that one and says why (taajfs-fallback-1).
    fn refused_at_mount(device: MemDevice) {
        let sbs: Vec<(u32, Superblock)> =
            [SUPER_A, SUPER_B].into_iter().filter(|&n| Superblock::block_is_valid(&device.blocks[n as usize])).map(|n| (n, Superblock::parse(&device.blocks[n as usize]))).collect();
        assert_eq!(sbs.len(), 2, "two slots");
        let newest = if sbs[1].1.generation > sbs[0].1.generation { sbs[1].0 } else { sbs[0].0 };
        let mut alone = MemDevice { blocks: device.blocks.clone(), writes_left: None };
        alone.blocks[if newest == SUPER_A { SUPER_B } else { SUPER_A } as usize] = empty_block();
        assert!(matches!(Volume::mount(alone), Err(Error::Corrupt(_))), "the damaged slot alone mounted");
        let v = Volume::mount(device).expect("the older slot mounts");
        assert_ne!(v.slot, newest);
        assert!(v.fallen_back().unwrap().contains("does not read"), "{:?}", v.fallen_back());
    }

    /// The version each valid superblock slot says.
    fn slot_versions(device: &MemDevice) -> Vec<u32> {
        [SUPER_A, SUPER_B]
            .iter()
            .map(|&slot| Superblock::parse(&device.blocks[slot as usize]))
            .filter(|sb| sb.is_valid())
            .map(|sb| sb.version)
            .collect()
    }

    #[test]
    fn a_file_bigger_than_an_inode_reaches_survives_a_remount() {
        // Just small; one block too many for the inode; one data block
        // into a second index block; three index blocks.
        for blocks in [INODE_BLOCKS, INODE_BLOCKS + 1, INDEX_BLOCKS + 1, 2100] {
            let mut v = fresh_big();
            let data = pattern(blocks * BLOCK_SIZE - 7, blocks as u8);
            v.put("f", &data).unwrap();
            let mut v = remount(v);
            assert_eq!(contents(&mut v, "f"), data, "{blocks} blocks");
            // A few bytes at a time across the end of the first index
            // block, as the file service reads.
            let file = v.lookup("f").unwrap();
            for at in [0, INDEX_BLOCKS * BLOCK_SIZE - 3, (INODE_BLOCKS - 1) * BLOCK_SIZE + 4090] {
                if at + 10 > data.len() {
                    continue;
                }
                let mut buffer = [0u8; 10];
                assert_eq!(v.read_at(&file, at as u64, &mut buffer).unwrap(), 10);
                assert_eq!(&buffer, &data[at..at + 10], "{blocks} blocks, at {at}");
            }
        }
    }

    // ---- long names (version 5) --------------------------------------

    /// A name of `len` bytes that says which one it is.
    fn long_name(n: usize, len: usize) -> String {
        let head = format!("name-{n}-");
        format!("{head}{}", "x".repeat(len - head.len()))
    }

    /// The slots each block of the directory at `first` uses, in order.
    fn slots_per_block(v: &mut Volume<MemDevice>, first: u32) -> Vec<u32> {
        let mut used = Vec::new();
        let mut number = first;
        while number != 0 {
            let dir = DirBlock::parse(&v.read(number).unwrap());
            used.push(dir.count);
            number = dir.next;
        }
        used
    }

    #[test]
    fn long_names_survive_a_remount_and_make_the_volume_version_5() {
        let mut v = fresh();
        v.put("short", b"s").unwrap();
        v.put(&"a".repeat(NAME_MAX - 1), b"27").unwrap();
        let device = v.into_device();
        assert_eq!(slot_versions(&device), [VERSION, VERSION], "27 bytes still fits a slot");

        let mut v = Volume::mount(device).unwrap();
        let file = long_name(1, 40);
        let most = long_name(2, OLD_LONG_NAME_MAX);
        let directory = long_name(3, NAME_MAX);
        v.put(&file, b"forty").unwrap();
        v.create(&most).unwrap();
        v.make_directory(&directory).unwrap();
        v.put(&format!("{directory}/{file}"), b"inside").unwrap();
        let device = v.into_device();
        assert_eq!(slot_versions(&device), [VERSION_LONG_NAMES, VERSION_LONG_NAMES]);

        let mut v = Volume::mount(device).unwrap();
        let mut names: Vec<String> = v.list().unwrap().into_iter().map(|f| f.name).collect();
        names.sort();
        let mut expected = vec!["short".to_string(), "a".repeat(NAME_MAX - 1), file.clone(), most.clone(), directory.clone()];
        expected.sort();
        assert_eq!(names, expected);
        assert_eq!(contents(&mut v, &file), b"forty");
        assert_eq!(contents(&mut v, &format!("/{directory}/{file}")), b"inside");
        assert_eq!(v.lookup(&most).unwrap().size, 0);
        assert!(matches!(v.lookup(&file[..NAME_MAX]), Err(Error::NotFound)), "its first slot alone is not its name");

        // Raised once: another long name is one commit, as any change.
        let generation = v.superblock().generation;
        v.create(&long_name(4, 50)).unwrap();
        assert_eq!(v.superblock().generation, generation + 1);
    }

    #[test]
    fn a_long_name_can_be_renamed_to_and_from_and_deleted() {
        let mut v = fresh();
        v.put("f", b"data").unwrap();
        let long = long_name(1, 60);
        v.rename("f", &long).unwrap();
        assert_eq!(v.superblock().version, VERSION_LONG_NAMES);
        v.make_directory("d").unwrap();
        let moved = format!("d/{}", long_name(2, 33));
        v.rename(&long, &moved).unwrap();
        let mut v = remount(v);
        assert_eq!(contents(&mut v, &moved), b"data");
        assert!(matches!(v.lookup(&long), Err(Error::NotFound)));
        v.rename(&moved, "d/g").unwrap();
        v.put(&long, b"again").unwrap();
        v.delete(&long).unwrap();
        let mut v = remount(v);
        assert_eq!(v.list().unwrap().len(), 1);
        assert_eq!(contents(&mut v, "d/g"), b"data");
    }

    #[test]
    fn a_long_name_is_never_split_between_blocks() {
        let short: Vec<DirEntry> = (0..DIR_ENTRIES - 1).map(|n| DirEntry::new(&format!("s{n}"), 5, 0, TYPE_FILE)).collect();
        let long = DirEntry::new(&long_name(0, 40), 5, 0, TYPE_FILE);
        // 101 slots used: the long name's two do not fit, so it begins
        // the next block.
        let mut entries = short.clone();
        entries.push(long);
        assert_eq!(pack(&entries).iter().map(|b| b.len()).collect::<Vec<_>>(), [DIR_ENTRIES - 1, 1]);
        // First, it and 100 short names fill a block's 102 slots
        // exactly; the other two short ones go on to the next.
        let mut entries = short.clone();
        entries.insert(0, long);
        entries.push(DirEntry::new("last", 5, 0, TYPE_FILE));
        assert_eq!(pack(&entries).iter().map(|b| b.len()).collect::<Vec<_>>(), [DIR_ENTRIES - 1, 2]);
        // Only short names: as C cuts them.
        let many: Vec<DirEntry> = (0..250).map(|n| DirEntry::new(&format!("s{n}"), 5, 0, TYPE_FILE)).collect();
        assert_eq!(pack(&many).iter().map(|b| b.len()).collect::<Vec<_>>(), [DIR_ENTRIES, DIR_ENTRIES, 250 - 2 * DIR_ENTRIES]);
        assert_eq!(pack(&[]).len(), 1, "an empty directory is still a block");
    }

    #[test]
    fn a_directory_of_long_and_short_names_fills_its_blocks() {
        let mut v = fresh_big();
        v.make_directory("d").unwrap();
        let names: Vec<String> =
            (0..160).map(|n| if n % 3 == 0 { format!("s{n}") } else { long_name(n, 28 + n % 37) }).collect();
        for name in &names {
            v.create(&format!("d/{name}")).unwrap();
        }
        // Gone from the middle, and renamed long to short and back.
        for n in (10..160).step_by(25) {
            v.delete(&format!("d/{}", names[n])).unwrap();
        }
        v.rename(&format!("d/{}", names[1]), "d/was-long").unwrap();
        v.rename("d/s3", &format!("d/{}", long_name(1000, 64))).unwrap();

        let mut v = remount(v);
        let mut listed: Vec<String> = v.list_in("d").unwrap().into_iter().map(|f| f.name).collect();
        let mut expected: Vec<String> = names
            .iter()
            .enumerate()
            .filter(|&(n, _)| !(n >= 10 && (n - 10) % 25 == 0) && n != 1 && n != 3)
            .map(|(_, name)| name.clone())
            .chain(["was-long".to_string(), long_name(1000, 64)])
            .collect();
        listed.sort();
        expected.sort();
        assert_eq!(listed, expected);

        let first = v.lookup("d").unwrap().inode;
        let used = slots_per_block(&mut v, first);
        assert!(used.len() >= 3, "{used:?}");
        assert!(used.iter().all(|&n| n as usize <= DIR_ENTRIES), "{used:?}");
        assert!(used[..used.len() - 1].iter().all(|&n| n as usize >= DIR_ENTRIES - 1), "full but for a long name's slot: {used:?}");
    }

    /// Whenever the power goes while the first long name is written, no
    /// slot an older implementation trusts may point at a tree with it.
    #[test]
    fn the_first_long_name_locks_old_readers_out_before_it_exists() {
        let mut v = fresh();
        v.put("keep", b"safe").unwrap();
        let base = v.into_device();
        let long = long_name(1, 45);
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let made = v.put(&long, b"long").is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let below: Vec<u32> = slot_versions(&device).into_iter().filter(|&n| n < VERSION_LONG_NAMES).collect();
            let mut v = Volume::mount(device).expect("volume must always mount");
            assert_eq!(contents(&mut v, "keep"), b"safe");
            if v.lookup(&long).is_ok() {
                assert!(below.is_empty(), "after {writes_allowed} writes: a long name, and a slot saying {below:?}");
            }
            if made {
                assert_eq!(contents(&mut v, &long), b"long");
                break;
            }
        }
    }

    #[test]
    fn the_first_big_file_raises_both_slots_to_version_3() {
        let mut v = fresh_big();
        v.put("small", &pattern(DIRECT_MAX, 1)).unwrap();
        let device = v.into_device();
        assert_eq!(slot_versions(&device), [VERSION, VERSION], "the most an inode holds is not big");
        let mut v = Volume::mount(device).unwrap();
        v.put("big", &pattern(DIRECT_MAX + 1, 2)).unwrap();
        // More changes after it must not bring an older version back.
        v.delete("big").unwrap();
        v.put("x", b"x").unwrap();
        let device = v.into_device();
        assert_eq!(slot_versions(&device), [VERSION_BIG_FILES, VERSION_BIG_FILES]);
        // And directories are still allowed, without lowering it.
        let mut v = Volume::mount(device).unwrap();
        v.make_directory("d").unwrap();
        assert_eq!(slot_versions(&v.into_device()), [VERSION_BIG_FILES, VERSION_BIG_FILES]);
    }

    #[test]
    fn a_write_can_grow_a_file_into_a_big_one_and_change_its_middle() {
        let mut v = fresh_big();
        let mut expected = pattern(1000 * BLOCK_SIZE, 3);
        v.put("f", &expected).unwrap();
        // Past the end, beyond what an inode holds: the gap is zeros.
        let far = 1500 * BLOCK_SIZE + 123;
        v.write_at("f", far as u64, b"far out").unwrap();
        expected.resize(far, 0);
        expected.extend_from_slice(b"far out");
        // Across the boundary between the first two index blocks.
        let middle = INDEX_BLOCKS * BLOCK_SIZE - 4;
        v.write_at("f", middle as u64, b"straddles").unwrap();
        expected[middle..middle + 9].copy_from_slice(b"straddles");
        let mut v = remount(v);
        assert_eq!(contents(&mut v, "f"), expected);
    }

    #[test]
    fn deleting_a_big_file_returns_every_block_index_blocks_too() {
        let mut v = fresh_big();
        let free = v.free_blocks();
        let blocks = 2100;
        v.put("f", &pattern(blocks * BLOCK_SIZE, 4)).unwrap();
        // The data, three index blocks and the inode (the directory is
        // rewritten, not grown).
        assert_eq!(free - v.free_blocks(), blocks as u32 + 3 + 1);
        v.delete("f").unwrap();
        assert_eq!(v.free_blocks(), free);
        assert_eq!(remount(v).free_blocks(), free);
    }

    #[test]
    fn a_damaged_big_inode_is_refused_at_mount() {
        let mut v = fresh_big();
        v.put("f", &pattern((INODE_BLOCKS + 5) * BLOCK_SIZE, 5)).unwrap();
        let inode = v.lookup("f").unwrap().inode as usize;
        let good = v.into_device();

        // More blocks than its index blocks could name.
        let mut device = MemDevice { blocks: good.blocks.clone(), writes_left: None };
        put_u32(&mut device.blocks[inode], 12, u32::MAX);
        refused_at_mount(device);

        // An index block outside the volume.
        let mut device = MemDevice { blocks: good.blocks.clone(), writes_left: None };
        put_u32(&mut device.blocks[inode], 16, BIG_TOTAL + 1);
        refused_at_mount(device);
    }

    #[test]
    fn a_power_cut_during_a_big_put_leaves_old_or_new_state() {
        let mut v = fresh_big();
        v.put("keep", b"safe").unwrap();
        let base = v.into_device();
        let data = pattern((INODE_BLOCKS + 80) * BLOCK_SIZE, 6);

        // Every write would be some 1100 boots of a 16 MiB volume: the
        // first writes (raising the version), every 37th, and the last.
        let mut tried = 0;
        let mut writes_allowed = 0;
        loop {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let finished = v.put("big", &data).is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let versions = slot_versions(&device);
            let mut v = Volume::mount(device).expect("volume must always mount");
            let at = format!("after {writes_allowed} writes");

            assert_eq!(contents(&mut v, "keep"), b"safe", "{at}");
            if v.lookup("big").is_ok() {
                assert_eq!(contents(&mut v, "big"), data, "{at}");
                assert_eq!(versions, [VERSION_BIG_FILES, VERSION_BIG_FILES], "{at}");
            }
            assert_eq!(v.lookup("big").is_ok(), finished, "{at}");
            if finished {
                break;
            }
            tried += 1;
            writes_allowed += if (8..=INODE_BLOCKS + 75).contains(&writes_allowed) { 37 } else { 1 };
        }
        assert!(tried > 30, "only {tried} cut points were tried");
    }

    #[test]
    fn a_fresh_volume_is_empty() {
        let mut v = fresh();
        assert!(v.list().unwrap().is_empty());
        assert_eq!(v.superblock().generation, 1);
        // Two superblocks and the root directory are in use.
        assert_eq!(v.free_blocks(), TOTAL - 3);
    }

    #[test]
    fn format_rejects_impossible_sizes() {
        let mut device = MemDevice::new(8);
        assert!(matches!(format(&mut device, 7), Err(Error::BadSize)));
        assert!(matches!(
            format(&mut device, MAX_BLOCKS + 1),
            Err(Error::BadSize)
        ));
    }

    #[test]
    fn put_and_read_back_survive_a_remount() {
        let mut v = fresh();
        let data = pattern(3 * BLOCK_SIZE + 100, 7);
        v.put("big.bin", &data).unwrap();
        v.put("small.txt", b"hello").unwrap();

        let mut v = remount(v);
        assert_eq!(contents(&mut v, "big.bin"), data);
        assert_eq!(contents(&mut v, "/small.txt"), b"hello");
        assert_eq!(v.list().unwrap().len(), 2);
    }

    /// Reads at every alignment give the file's bytes (taajfs-read-1):
    /// whole blocks read straight into the buffer, partial first and
    /// last blocks through one block, runs longer than READ_RUN_MAX.
    #[test]
    fn reads_at_every_alignment_give_the_files_bytes() {
        // Checksummed (version 8): each block read straight is checked.
        let mut v = checked();
        let data = pattern((READ_RUN_MAX + 5) * BLOCK_SIZE + 123, 9);
        v.put("f", &data).unwrap();
        let file = v.lookup("f").unwrap();
        let b = BLOCK_SIZE;
        for offset in [0, 1, b - 1, b, b + 7, 3 * b, data.len() - 1] {
            for length in [1, b - 1, b, b + 1, 2 * b, 2 * b + 5, (READ_RUN_MAX + 2) * b, data.len()] {
                let mut buffer = vec![0xAAu8; length];
                let got = v.read_at(&file, offset as u64, &mut buffer).unwrap();
                let want = &data[offset..(offset + length).min(data.len())];
                assert_eq!(got, want.len(), "offset {offset}, length {length}");
                assert!(buffer[..got] == *want, "offset {offset}, length {length}");
            }
        }
    }

    /// A block that is not what was written gives none of its bytes to
    /// the reader, read straight into the buffer or through one block
    /// (taajfs-read-1): the part read straight is zeroed, and nothing
    /// is copied from a partial block that fails.
    #[test]
    fn a_damaged_blocks_bytes_never_reach_the_reader() {
        let mut v = checked();
        // Block k is all 0x10 + k: the damaged one's bytes are 0x12 (and
        // the one byte `flip` changes, 0x52).
        let data: Vec<u8> = (0..4u8).flat_map(|k| [0x10 + k; BLOCK_SIZE]).collect();
        v.put("f", &data).unwrap();
        // Mounted again: the cache has not the block as written.
        let mut v = mounted(&v.into_device());
        let damaged = inode_of(&mut v, "f").blocks[2];
        flip(&mut v, damaged);
        let file = v.lookup("f").unwrap();
        let none_of_it = |buffer: &[u8]| !buffer.iter().any(|&byte| byte == 0x12 || byte == 0x52);

        let mut buffer = vec![0xAAu8; 4 * BLOCK_SIZE];
        says_checksum(v.read_at(&file, 0, &mut buffer), damaged);
        assert!(none_of_it(&buffer), "a byte of the damaged block reached the reader");
        // From inside the block, through one block and straight after.
        let mut buffer = vec![0xAAu8; 2 * BLOCK_SIZE];
        says_checksum(v.read_at(&file, 2 * BLOCK_SIZE as u64 + 10, &mut buffer), damaged);
        assert!(none_of_it(&buffer), "a byte of the partial block reached the reader");
        assert!(buffer[..BLOCK_SIZE - 10].iter().all(|&byte| byte == 0xAA), "the partial block's piece was written");

        // The blocks before it are still read.
        let mut buffer = vec![0u8; 2 * BLOCK_SIZE];
        assert_eq!(v.read_at(&file, 0, &mut buffer).unwrap(), 2 * BLOCK_SIZE);
        assert!(buffer == data[..2 * BLOCK_SIZE]);
    }

    #[test]
    fn put_replaces_the_whole_file() {
        let mut v = fresh();
        v.put("f", &pattern(10_000, 1)).unwrap();
        v.put("f", b"short").unwrap();

        assert_eq!(contents(&mut v, "f"), b"short");
        assert_eq!(v.list().unwrap().len(), 1);
    }

    #[test]
    fn write_at_changes_only_the_bytes_it_covers() {
        let mut v = fresh();
        let mut expected = pattern(2 * BLOCK_SIZE, 3);
        v.put("f", &expected).unwrap();

        // Straddles the boundary between block 0 and block 1.
        v.write_at("f", BLOCK_SIZE as u64 - 2, b"XYZW").unwrap();
        expected[BLOCK_SIZE - 2..BLOCK_SIZE + 2].copy_from_slice(b"XYZW");

        assert_eq!(contents(&mut v, "f"), expected);
    }

    #[test]
    fn writing_past_the_end_fills_the_gap_with_zeros() {
        let mut v = fresh();
        v.create("f").unwrap();
        v.write_at("f", 3 * BLOCK_SIZE as u64, b"end").unwrap();

        let data = contents(&mut v, "f");
        assert_eq!(data.len(), 3 * BLOCK_SIZE + 3);
        assert!(data[..3 * BLOCK_SIZE].iter().all(|&b| b == 0));
        assert_eq!(&data[3 * BLOCK_SIZE..], b"end");
    }

    #[test]
    fn a_leading_slash_names_the_same_file() {
        let mut v = fresh();
        v.create("a").unwrap();
        v.write_at("/a", 0, b"one").unwrap();

        assert_eq!(v.list().unwrap().len(), 1);
        assert_eq!(contents(&mut v, "a"), b"one");
    }

    #[test]
    fn create_refuses_duplicates_and_bad_names() {
        let mut v = fresh();
        v.create("a").unwrap();
        assert!(matches!(v.create("a"), Err(Error::Exists)));
        assert!(matches!(v.create(""), Err(Error::Name)));
        assert!(matches!(v.create("/"), Err(Error::Name)));
        assert!(matches!(v.create(&"n".repeat(LONG_NAME_MAX + 1)), Err(Error::Name)));
        v.create(&"n".repeat(LONG_NAME_MAX)).unwrap();
    }

    #[test]
    fn a_rename_replaces_what_unix_lets_it() {
        let mut v = fresh();
        v.put("new", &pattern(3 * BLOCK_SIZE, 1)).unwrap();
        v.put("old", &pattern(5 * BLOCK_SIZE, 2)).unwrap();
        let free = v.free_blocks();
        let generation = v.superblock().generation;

        // A file over a file, in one directory: one commit, and the old
        // one's blocks free.
        v.rename("new", "old").unwrap();
        assert_eq!(v.superblock().generation, generation + 1, "one commit: the name was never missing");
        assert_eq!(contents(&mut v, "old"), pattern(3 * BLOCK_SIZE, 1));
        assert!(matches!(v.lookup("new"), Err(Error::NotFound)));
        assert_eq!(v.free_blocks(), free + 6, "the replaced file's five blocks and its inode");

        // Across directories.
        v.make_directory("d").unwrap();
        v.put("d/x", b"inside").unwrap();
        v.rename("old", "d/x").unwrap();
        assert_eq!(contents(&mut v, "d/x"), pattern(3 * BLOCK_SIZE, 1));
        assert_eq!(v.list().unwrap().len(), 1, "only d is left in the root");

        // A directory over an empty one.
        v.make_directory("empty").unwrap();
        v.rename("d", "empty").unwrap();
        assert_eq!(contents(&mut v, "empty/x"), pattern(3 * BLOCK_SIZE, 1));
        assert!(matches!(v.lookup("d"), Err(Error::NotFound)));

        let mut v = remount(v);
        assert_eq!(contents(&mut v, "empty/x"), pattern(3 * BLOCK_SIZE, 1));
        let after = v.free_blocks();
        v.rebuild_free_map().unwrap();
        assert_eq!(v.free_blocks(), after, "the free map kept up with every replacement");
    }

    // ---- times (version 6) --------------------------------------------

    fn clock_at_1000() -> u64 {
        1000
    }

    fn clock_at_5000() -> u64 {
        5000
    }

    fn clock_at_9000() -> u64 {
        9000
    }

    #[test]
    fn times_come_from_the_clock_and_never_go_back() {
        let mut v = fresh();
        v.put("before", b"untimed").unwrap();
        v.set_clock(clock_at_5000);
        v.allow_times().unwrap();
        assert_eq!(v.superblock().version, VERSION_TIMES);
        let before = v.lookup("before").unwrap();
        assert_eq!(v.time(&before).unwrap(), 0, "written before timing: no time");

        v.put("a", b"first").unwrap();
        let a = v.lookup("a").unwrap();
        assert_eq!(v.time(&a).unwrap(), 5000);
        // A clock behind the volume (another machine's): the next time
        // is just after the newest, so later is still newer.
        v.set_clock(clock_at_1000);
        v.put("b", b"second").unwrap();
        let b = v.lookup("b").unwrap();
        assert_eq!(v.time(&b).unwrap(), 5001);
        assert!(v.stamp(&b).unwrap() > v.stamp(&a).unwrap(), "stamps still order");

        // The newest time is found again at mount.
        let mut v = remount(v);
        v.set_clock(clock_at_1000);
        v.put("c", b"third").unwrap();
        let c = v.lookup("c").unwrap();
        assert_eq!(v.time(&c).unwrap(), 5002);
        let root = v.lookup("").unwrap();
        assert!(matches!(v.time(&root), Ok(0)), "a directory has none");
    }

    #[test]
    fn a_timed_volume_holds_big_files_with_four_fewer_slots() {
        let mut v = fresh_big();
        v.set_clock(clock_at_5000);
        v.allow_times().unwrap();
        // One block more than a timed inode holds itself: a big file.
        let size = (TIMED_BLOCKS + 1) * BLOCK_SIZE;
        v.put("big", &pattern(size, 4)).unwrap();
        let mut v = remount(v);
        assert_eq!(contents(&mut v, "big"), pattern(size, 4));
        let file = v.lookup("big").unwrap();
        let inode = v.read_inode((file.inode, file.check)).unwrap();
        assert!(inode.is_timed() && inode.is_big());
        // Exactly what a timed inode holds itself: a small one.
        v.put("edge", &pattern(TIMED_BLOCKS * BLOCK_SIZE, 5)).unwrap();
        let file = v.lookup("edge").unwrap();
        assert!(!v.read_inode((file.inode, file.check)).unwrap().is_big());
        assert_eq!(contents(&mut v, "edge"), pattern(TIMED_BLOCKS * BLOCK_SIZE, 5));
    }

    #[test]
    fn delete_returns_every_block() {
        let mut v = fresh();
        let free_before = v.free_blocks();
        v.put("f", &pattern(5 * BLOCK_SIZE, 9)).unwrap();
        assert!(v.free_blocks() < free_before);

        v.delete("f").unwrap();
        assert_eq!(v.free_blocks(), free_before);
        assert!(matches!(v.lookup("f"), Err(Error::NotFound)));
        assert!(matches!(v.delete("f"), Err(Error::NotFound)));
    }

    #[test]
    fn a_directory_can_span_several_blocks() {
        let mut v = fresh();
        let count = DIR_ENTRIES * 2 + 5; // three directory blocks
        for i in 0..count {
            v.create(&format!("file{i}")).unwrap();
        }

        let mut v = remount(v);
        assert_eq!(v.list().unwrap().len(), count);
        assert!(v.lookup(&format!("file{}", count - 1)).is_ok());
    }

    #[test]
    fn running_out_of_space_changes_nothing() {
        let mut device = MemDevice::new(16);
        format(&mut device, 16).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.put("keep", b"safe").unwrap();
        let free_before = v.free_blocks();

        assert!(matches!(
            v.put("huge", &pattern(64 * BLOCK_SIZE, 0)),
            Err(Error::Full)
        ));

        // The failed attempt's blocks went back to the free map...
        assert_eq!(v.free_blocks(), free_before);
        // ...and the volume on disk is exactly as it was.
        let mut v = remount(v);
        assert_eq!(v.list().unwrap().len(), 1);
        assert_eq!(contents(&mut v, "keep"), b"safe");
    }

    /// The property copy-on-write exists for.
    ///
    /// Cut the power after 0 writes, then after 1, then 2, and so on,
    /// until the change completes. After every cut, mount the disk
    /// fresh. It must show either the complete old state or the complete
    /// new state - never anything in between, never a damaged volume.
    #[test]
    fn a_power_cut_at_any_write_leaves_old_or_new_state() {
        power_cuts(VERSION);
    }

    #[test]
    fn a_power_cut_at_any_write_leaves_old_or_new_state_with_stamps_too() {
        power_cuts(VERSION_STAMPS);
    }

    #[test]
    fn a_power_cut_at_any_write_leaves_old_or_new_state_at_version_8() {
        power_cuts(crate::format::VERSION_CHECKSUMS);
    }

    /// The power-cut property on a volume raised to `version` first: as
    /// made (1), stamping (4), or with checksums (8).
    fn power_cuts(version: u32) {
        let stamping = version >= VERSION_STAMPS;
        let mut base = MemDevice::new(TOTAL);
        format(&mut base, TOTAL).unwrap();
        let mut v = Volume::mount(base).unwrap();
        match version {
            VERSION => {}
            VERSION_STAMPS => v.allow_stamps().unwrap(),
            _ => v.allow_checksums().unwrap(),
        }
        v.put("old", b"before").unwrap();
        let base = v.into_device();

        let new_data = pattern(2 * BLOCK_SIZE + 10, 5);
        let mut cuts = 0;

        for writes_allowed in 0.. {
            let device = MemDevice {
                blocks: base.blocks.clone(),
                writes_left: Some(writes_allowed),
            };
            let mut v = Volume::mount(device).unwrap();

            // Overwrite "old" and add "new" - two separate commits.
            let first = v.put("old", b"after");
            let second = first.is_ok().then(|| v.put("new", &new_data));
            let finished = matches!(second, Some(Ok(())));

            let mut device = v.into_device();
            device.writes_left = None; // power is back
            let mut v = Volume::mount(device).expect("volume must always mount");

            let old = contents(&mut v, "old");
            let has_new = v.lookup("new").is_ok();

            if first.is_err() {
                // Cut during the first change: nothing of it is visible.
                assert_eq!(old, b"before", "after {writes_allowed} writes");
                assert!(!has_new);
            } else {
                // The first change committed, completely.
                assert_eq!(old, b"after", "after {writes_allowed} writes");
                assert_eq!(has_new, finished, "after {writes_allowed} writes");
                let file = v.lookup("old").unwrap();
                assert_eq!(v.stamp(&file).unwrap() > 0, stamping, "after {writes_allowed} writes");
                if has_new {
                    assert_eq!(contents(&mut v, "new"), new_data);
                }
            }

            if finished {
                break;
            }
            cuts += 1;
        }

        // Make sure the loop really exercised failures, not just success.
        assert!(cuts > 5, "only {cuts} cut points were tried");
    }

    /// The same property on a disk with a write cache, which writes it
    /// out in whatever order it likes (CachingDisk): a commit must
    /// flush the new tree before writing the superblock that points to
    /// it, and flush the superblock before saying it is done.
    ///
    /// Cut the power at every request - each write, and each flush - and
    /// each time let the worst thing
    /// happen to the cache - only the superblocks in it reached the
    /// medium (a superblock without its tree), or nothing did (a change
    /// said to be done, gone). The volume must mount, with the old
    /// state or the new; and a change that returned Ok must be there.
    #[test]
    fn a_disk_that_reorders_its_cache_still_leaves_old_or_new_state() {
        reordering_cuts(false);
    }

    #[test]
    fn a_disk_that_reorders_its_cache_still_leaves_old_or_new_state_at_version_8() {
        reordering_cuts(true);
    }

    fn reordering_cuts(checksums: bool) {
        let mut base = MemDevice::new(TOTAL);
        format(&mut base, TOTAL).unwrap();
        let mut v = Volume::mount(base).unwrap();
        if checksums {
            v.allow_checksums().unwrap();
        }
        v.put("old", b"before").unwrap();
        let base = v.into_device();
        let new_data = pattern(3 * BLOCK_SIZE + 7, 9);

        for only_superblocks in [true, false] {
            let mut cuts = 0;
            for requests_allowed in 0.. {
                let device = CachingDisk::new(base.blocks.clone(), Some(requests_allowed));
                let mut v = Volume::mount(device).unwrap();
                let finished = v.put("old", &new_data).is_ok();

                let mut device = v.into_device();
                device.lose_power(|n| only_superblocks && (n == SUPER_A || n == SUPER_B));
                let mut v = Volume::mount(device).expect("volume must always mount");
                let old = contents(&mut v, "old");
                if finished {
                    assert_eq!(old, new_data, "a change that returned Ok was lost (after {requests_allowed} requests)");
                    break;
                }
                assert!(old == b"before" || old == new_data, "after {requests_allowed} requests: neither state");
                cuts += 1;
            }
            assert!(cuts > 3, "only {cuts} cut points were tried");
        }
    }

    /// The same, through a block cache that holds writes until a flush
    /// (J78) - a small one, so that a change also writes to make room
    /// before its commit. Dropping the cache at the cut is its memory
    /// lost with the power.
    #[test]
    fn a_cache_that_holds_writes_still_leaves_old_or_new_state() {
        use crate::cache::Cache;
        let mut base = MemDevice::new(TOTAL);
        format(&mut base, TOTAL).unwrap();
        let mut v = Volume::mount(base).unwrap();
        v.allow_checksums().unwrap();
        v.put("old", b"before").unwrap();
        let base = v.into_device();
        let new_data = pattern(20 * BLOCK_SIZE + 7, 9);
        for only_superblocks in [true, false] {
            let mut cuts = 0;
            for requests_allowed in 0.. {
                let device = CachingDisk::new(base.blocks.clone(), Some(requests_allowed));
                let mut v = Volume::mount(Cache::new(device, 8)).unwrap();
                let finished = v.put("old", &new_data).is_ok() && v.put("new", b"also").is_ok();
                let mut device = v.into_device().into_device();
                device.lose_power(|n| only_superblocks && (n == SUPER_A || n == SUPER_B));
                let mut v = Volume::mount(device).expect("volume must always mount");
                let old = contents(&mut v, "old");
                if finished {
                    assert_eq!((old, contents(&mut v, "new")), (new_data.clone(), b"also".to_vec()), "changes that returned Ok were lost");
                    break;
                }
                assert!(old == b"before" || old == new_data, "after {requests_allowed} requests: neither state");
                cuts += 1;
            }
            assert!(cuts > 10, "only {cuts} cut points were tried");
        }
    }

    /// A disk with a write cache and Force Unit Access (j115-commit-2):
    /// `write_runs_durable` as the file service's disk (`Region` in
    /// user/src/disk.rs) does it - with nothing written since the last
    /// flush, each block a FUA write and no flush; else the writes, then
    /// a flush. A FUA write is a request of its own, may or may not have
    /// landed if the power goes before the call returns (it waits in the
    /// cache, where `lose_power` decides), and is on the medium once the
    /// call returns - it alone: the other writes cached stay cached.
    struct FuaDisk {
        inner: CachingDisk,
        unflushed: bool,
        /// Durable writes done by FUA alone, and with a flush.
        by_fua: usize,
        by_flush: usize,
        /// A test of the test: FUA even with writes not yet flushed - the
        /// rule broken, which must lose a change that returned Ok.
        ignore_unflushed: bool,
    }

    impl BlockDevice for FuaDisk {
        fn read_block(&mut self, number: u32, buffer: &mut Block) -> core::result::Result<(), DeviceError> {
            self.inner.read_block(number, buffer)
        }
        fn write_block(&mut self, number: u32, buffer: &Block) -> core::result::Result<(), DeviceError> {
            self.unflushed = true;
            self.inner.write_block(number, buffer)
        }
        fn flush(&mut self) -> core::result::Result<(), DeviceError> {
            self.inner.flush()?;
            self.unflushed = false;
            Ok(())
        }
        fn write_runs_durable(&mut self, runs: &[(u32, &[u8])]) -> core::result::Result<(), DeviceError> {
            if self.unflushed && !self.ignore_unflushed {
                self.by_flush += 1;
                self.write_runs(runs)?;
                return self.flush();
            }
            let mut sent = Vec::new();
            for &(first, bytes) in runs {
                for (n, part) in bytes.chunks_exact(BLOCK_SIZE).enumerate() {
                    let block: Block = part.try_into().unwrap();
                    // In flight: landed or not, if the power goes now.
                    self.inner.write_block(first + n as u32, &block)?;
                    sent.push((first + n as u32, block));
                }
            }
            // All answered: these on the medium, and only these.
            for (number, block) in sent {
                self.inner.blocks[number as usize] = block;
                if let Some(at) = self.inner.cached.iter().rposition(|&(n, _)| n == number) {
                    self.inner.cached.remove(at);
                }
            }
            self.by_fua += 1;
            Ok(())
        }
    }

    fn fua_cuts(ignore_unflushed: bool) -> (usize, usize) {
        use crate::cache::Cache;
        let mut base = MemDevice::new(TOTAL);
        format(&mut base, TOTAL).unwrap();
        let mut v = Volume::mount(base).unwrap();
        v.allow_checksums().unwrap();
        v.put("old", b"before").unwrap();
        let base = v.into_device();
        let new_data = pattern(20 * BLOCK_SIZE + 7, 9);
        let (mut by_fua, mut by_flush) = (0, 0);
        for only_superblocks in [true, false] {
            let mut cuts = 0;
            for requests_allowed in 0.. {
                let device = FuaDisk { inner: CachingDisk::new(base.blocks.clone(), Some(requests_allowed)), unflushed: false, by_fua: 0, by_flush: 0, ignore_unflushed };
                // A small cache: the big file's blocks are written to
                // make room before the commit, unflushed - and the small
                // file's commit after it has nothing else to write.
                let mut v = Volume::mount(Cache::new(device, 8)).unwrap();
                let finished = v.put("old", &new_data).is_ok() && v.put("new", b"also").is_ok() && v.put("third", b"3").is_ok();
                let disk = v.into_device().into_device();
                by_fua += disk.by_fua;
                by_flush += disk.by_flush;
                let mut device = disk.inner;
                device.lose_power(|n| only_superblocks && (n == SUPER_A || n == SUPER_B));
                let mut v = Volume::mount(device).expect("volume must always mount");
                let old = contents(&mut v, "old");
                if finished {
                    assert_eq!((old, contents(&mut v, "new"), contents(&mut v, "third")), (new_data.clone(), b"also".to_vec(), b"3".to_vec()), "changes that returned Ok were lost");
                    break;
                }
                assert!(old == b"before" || old == new_data, "after {requests_allowed} requests: neither state");
                cuts += 1;
            }
            assert!(cuts > 10, "only {cuts} cut points were tried");
        }
        (by_fua, by_flush)
    }

    /// j115-commit-2: a commit's blocks and superblock written with Force
    /// Unit Access and no flush, where nothing else waits unflushed - the
    /// power cut at every request, and the worst let happen to the cache:
    /// old state or new, and a change that returned Ok there.
    #[test]
    fn commits_written_with_fua_still_leave_old_or_new_state() {
        let (by_fua, by_flush) = fua_cuts(false);
        assert!(by_fua > 10, "only {by_fua} durable writes by FUA alone");
        assert!(by_flush > 10, "only {by_flush} with writes unflushed before them");
    }

    /// The test of the test: FUA with earlier writes not flushed loses a
    /// change that returned Ok, and the test above sees it.
    #[test]
    fn fua_with_writes_not_yet_flushed_is_caught() {
        let caught = std::panic::catch_unwind(|| fua_cuts(true)).is_err();
        assert!(caught, "the rule broken, and no cut found a change lost");
    }

    /// The names in a directory, sorted, directories marked with a "/".
    fn names(volume: &mut Volume<MemDevice>, path: &str) -> Vec<String> {
        let mut names: Vec<String> = volume
            .list_in(path)
            .unwrap()
            .iter()
            .map(|e| if e.kind == TYPE_DIR { format!("{}/", e.name) } else { e.name.clone() })
            .collect();
        names.sort();
        names
    }

    #[test]
    fn directories_hold_files_and_directories() {
        let mut v = fresh();
        v.make_directory("docs").unwrap();
        v.make_directory("docs/notes").unwrap();
        v.put("docs/notes/today", b"deep").unwrap();
        v.put("docs/plan", &pattern(3 * BLOCK_SIZE, 4)).unwrap();
        v.put("top", b"root").unwrap();

        let free = v.free_blocks();
        let mut v = remount(v);
        // What mounting works out from the tree is what the running
        // volume believed: nothing leaked, nothing counted twice.
        assert_eq!(v.free_blocks(), free);

        assert_eq!(names(&mut v, ""), ["docs/", "top"]);
        assert_eq!(names(&mut v, "docs"), ["notes/", "plan"]);
        assert_eq!(names(&mut v, "/docs/notes/"), ["today"]);
        assert_eq!(contents(&mut v, "docs/notes/today"), b"deep");
        assert_eq!(contents(&mut v, "docs/plan"), pattern(3 * BLOCK_SIZE, 4));
        assert_eq!(v.lookup("docs").unwrap().kind, TYPE_DIR);
        assert_eq!(v.lookup("").unwrap().kind, TYPE_DIR);
        assert_eq!(v.lookup("docs/plan").unwrap().kind, TYPE_FILE);
    }

    #[test]
    fn the_same_name_in_two_directories_is_two_files() {
        let mut v = fresh();
        v.make_directory("a").unwrap();
        v.make_directory("b").unwrap();
        v.put("a/note", b"in a").unwrap();
        v.put("b/note", b"in b").unwrap();
        v.put("note", b"at the top").unwrap();

        v.write_at("b/note", 3, b"B!").unwrap();
        v.delete("a/note").unwrap();

        let mut v = remount(v);
        assert!(matches!(v.lookup("a/note"), Err(Error::NotFound)));
        assert_eq!(contents(&mut v, "b/note"), b"in B!");
        assert_eq!(contents(&mut v, "note"), b"at the top");
    }

    #[test]
    fn a_path_must_lead_through_directories() {
        let mut v = fresh();
        v.make_directory("d").unwrap();
        v.put("f", b"file").unwrap();

        // Through a file, or through nothing.
        assert!(matches!(v.put("f/x", b""), Err(Error::NotDirectory)));
        assert!(matches!(v.lookup("f/x"), Err(Error::NotDirectory)));
        assert!(matches!(v.list_in("f"), Err(Error::NotDirectory)));
        assert!(matches!(v.put("missing/x", b""), Err(Error::NotFound)));
        assert!(matches!(v.make_directory("missing/x"), Err(Error::NotFound)));

        // A directory is not a file.
        assert!(matches!(v.put("d", b"x"), Err(Error::IsDirectory)));
        assert!(matches!(v.write_at("d", 0, b"x"), Err(Error::IsDirectory)));
        let d = v.lookup("d").unwrap();
        assert!(matches!(v.read_at(&d, 0, &mut [0u8; 4]), Err(Error::IsDirectory)));

        // One name, one thing.
        assert!(matches!(v.make_directory("d"), Err(Error::Exists)));
        assert!(matches!(v.make_directory("f"), Err(Error::Exists)));
        assert!(matches!(v.create("d"), Err(Error::Exists)));

        // Names that mean "here" and "up" are not names on the disk.
        for bad in [".", "..", "d/..", "d/./x", "../f"] {
            assert!(matches!(v.put(bad, b""), Err(Error::Name)), "{bad}");
            assert!(matches!(v.make_directory(bad), Err(Error::Name)), "{bad}");
        }

        // None of the refusals changed anything.
        let mut v = remount(v);
        assert_eq!(names(&mut v, ""), ["d/", "f"]);
        assert_eq!(names(&mut v, "d"), Vec::<String>::new());
    }

    #[test]
    fn only_an_empty_directory_can_be_removed() {
        let mut v = fresh();
        let free_before = v.free_blocks();
        v.make_directory("d").unwrap();
        v.make_directory("d/inner").unwrap();
        v.put("d/inner/f", &pattern(2 * BLOCK_SIZE, 1)).unwrap();

        assert!(matches!(v.delete("d"), Err(Error::NotEmpty)));
        assert!(matches!(v.delete("d/inner"), Err(Error::NotEmpty)));
        assert_eq!(contents(&mut v, "d/inner/f"), pattern(2 * BLOCK_SIZE, 1));

        v.delete("d/inner/f").unwrap();
        v.delete("d/inner").unwrap();
        v.delete("d").unwrap();
        assert!(matches!(v.delete("d"), Err(Error::NotFound)));
        assert!(matches!(v.delete(""), Err(Error::Name)));

        // Every block came back, and a fresh mount agrees.
        assert_eq!(v.free_blocks(), free_before);
        assert_eq!(remount(v).free_blocks(), free_before);
    }

    #[test]
    fn a_directory_inside_a_directory_can_span_several_blocks() {
        let mut v = fresh();
        v.make_directory("many").unwrap();
        let count = DIR_ENTRIES * 2 + 3;
        for i in 0..count {
            v.create(&format!("many/file{i}")).unwrap();
        }
        v.put("many/file7", b"seven").unwrap();

        let free = v.free_blocks();
        let mut v = remount(v);
        assert_eq!(v.free_blocks(), free);
        assert_eq!(v.list_in("many").unwrap().len(), count);
        assert_eq!(contents(&mut v, "many/file7"), b"seven");
        assert_eq!(names(&mut v, ""), ["many/"]);
    }

    #[test]
    fn directories_nest_to_the_limit_and_no_further() {
        let mut v = fresh();
        let mut path = String::new();
        for level in 0..MAX_DEPTH {
            path.push_str(&format!("/d{level}"));
            v.make_directory(&path).unwrap();
        }
        // A file fits in the deepest one; another directory does not.
        v.put(&format!("{path}/leaf"), b"bottom").unwrap();
        assert!(matches!(v.make_directory(&format!("{path}/more")), Err(Error::Name)));
        assert!(matches!(v.put(&format!("{path}/more/leaf"), b""), Err(Error::Name)));

        // And a volume as deep as the limit allows still mounts.
        let mut v = remount(v);
        assert_eq!(contents(&mut v, &format!("{path}/leaf")), b"bottom");
    }

    /// What a disk says is not to be believed: a directory that contains
    /// itself, or one reached by two names, must stop the mount - not
    /// send it round for ever, and not let two directories share blocks.
    #[test]
    fn a_damaged_tree_is_refused_at_mount() {
        // A directory whose entry leads back to the root.
        let mut v = fresh();
        v.make_directory("d").unwrap();
        let inside = v.lookup("d").unwrap().inode;
        let root = v.superblock().root_dir;
        let mut device = v.into_device();
        let back = DirEntry::new("back", root, 0, TYPE_DIR);
        device.blocks[inside as usize] = DirBlock::new(vec![back], 0).to_block();
        refused_at_mount(device);

        // Two names for one directory.
        let mut v = fresh();
        v.make_directory("one").unwrap();
        let shared = v.lookup("one").unwrap().inode;
        let root = v.superblock().root_dir;
        let mut device = v.into_device();
        let entries = vec![
            DirEntry::new("one", shared, 0, TYPE_DIR),
            DirEntry::new("two", shared, 0, TYPE_DIR),
        ];
        device.blocks[root as usize] = DirBlock::new(entries, 0).to_block();
        refused_at_mount(device);
    }

    /// A slot whose inode is 0 is unused: never a name, whether it is
    /// the directory's first entry or not - in a lookup, a listing, a
    /// change of the directory and the free map that change keeps
    /// (j115-8: the first block's entries are kept in their own vector,
    /// the unused ones taken out in place).
    #[test]
    fn an_unused_slot_is_no_name_wherever_it_is() {
        let mut v = fresh();
        for name in ["a", "b", "c", "d"] {
            v.put(name, name.as_bytes()).unwrap();
        }
        let root = v.superblock().root_dir;
        let mut device = v.into_device();
        let mut dir = DirBlock::parse(&device.blocks[root as usize]);
        assert_eq!(dir.entries.len(), 4);
        dir.entries[0].inode = 0;
        dir.entries[2].inode = 0;
        device.blocks[root as usize] = dir.to_block();
        let mut v = Volume::mount(device).unwrap();
        let names = |v: &mut Volume<MemDevice>| v.list().unwrap().into_iter().map(|f| f.name).collect::<Vec<_>>();
        assert_eq!(names(&mut v), ["b", "d"]);
        assert!(matches!(v.lookup("a"), Err(Error::NotFound)));
        assert!(matches!(v.lookup("c"), Err(Error::NotFound)));
        // Changes to the directory: each commit's free map is checked
        // against a walk of the tree (the test build).
        v.put("a", b"new a").unwrap();
        v.delete("b").unwrap();
        v.put("e", b"e").unwrap();
        let mut v = remount(v);
        assert_eq!(names(&mut v), ["d", "a", "e"]);
        assert_eq!(contents(&mut v, "a"), b"new a");
        assert_eq!(contents(&mut v, "d"), b"d");
        assert!(matches!(v.lookup("b"), Err(Error::NotFound)));
        assert!(matches!(v.lookup("c"), Err(Error::NotFound)));
    }

    /// The superblock slots an implementation that knows only version 1
    /// would accept, newest first: the first is the one it would mount.
    fn version_1_slots(device: &MemDevice) -> Vec<Superblock> {
        let mut slots: Vec<Superblock> = [SUPER_A, SUPER_B]
            .iter()
            .map(|&slot| Superblock::parse(&device.blocks[slot as usize]))
            .filter(|sb| sb.is_valid() && sb.version == VERSION)
            .collect();
        slots.sort_by_key(|sb| core::cmp::Reverse(sb.generation));
        slots
    }

    #[test]
    fn a_volume_without_directories_stays_version_1() {
        let mut v = fresh();
        v.put("a", b"1").unwrap();
        v.write_at("a", 1, b"2").unwrap();
        v.create("b").unwrap();
        v.delete("b").unwrap();
        assert_eq!(v.superblock().version, VERSION);
        assert_eq!(version_1_slots(&v.into_device()).len(), 2);
    }

    /// The first directory changes the format's version - and at no
    /// moment, whenever the power goes, may the disk hold a directory
    /// while a slot still says "version 1": that slot is all an old
    /// implementation would see.
    #[test]
    fn the_first_directory_locks_old_readers_out_before_it_exists() {
        let mut v = fresh();
        v.put("keep", b"safe").unwrap();
        let base = v.into_device();
        let mut cuts = 0;

        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let made = v.make_directory("d").is_ok();
            // More changes after it, if it got that far: they must not
            // bring version 1 back.
            let finished = made && v.put("d/f", b"x").is_ok() && v.delete("d/f").is_ok() && v.delete("d").is_ok();

            let mut device = v.into_device();
            device.writes_left = None;
            let old_slots = version_1_slots(&device);
            let mut v = Volume::mount(device).expect("volume must always mount");
            let at = format!("after {writes_allowed} writes");

            assert_eq!(contents(&mut v, "keep"), b"safe", "{at}");
            let has_directory = v.lookup("d").is_ok();
            if has_directory {
                assert!(old_slots.is_empty(), "{at}: a directory, and a slot an old reader would mount");
            }
            // If an old reader would still mount the volume, what it
            // mounts is the tree as it is - not an older one, whose
            // free blocks the live tree may be using.
            if let Some(theirs) = old_slots.first() {
                assert_eq!(theirs.root_dir, v.superblock().root_dir, "{at}");
            }
            if made {
                assert_eq!(v.superblock().version, VERSION_DIRECTORIES, "{at}");
            }
            if finished {
                // Empty of directories again - and still version 2.
                assert_eq!(v.superblock().version, VERSION_DIRECTORIES);
                break;
            }
            cuts += 1;
        }
        assert!(cuts > 6, "only {cuts} cut points were tried");
    }

    /// The power-cut property again, for a change deep in the tree. Such
    /// a change rewrites every directory above it, so there are more
    /// writes to be cut between - and still nothing may show until the
    /// one write that commits it all.
    #[test]
    fn a_rename_in_place_changes_only_the_name() {
        let mut v = fresh();
        v.put("first", b"one").unwrap();
        v.put("draft", &pattern(3 * BLOCK_SIZE, 9)).unwrap();
        v.put("last", b"three").unwrap();
        let free = v.free_blocks();
        let generation = v.superblock().generation;

        v.rename("draft", "final").unwrap();
        assert_eq!(v.superblock().generation, generation + 1, "one commit");
        // The same blocks under another name: none taken, none lost.
        assert_eq!(v.free_blocks(), free);
        let mut v = remount(v);
        assert_eq!(v.free_blocks(), free);
        assert_eq!(names(&mut v, ""), ["final", "first", "last"]);
        assert_eq!(contents(&mut v, "final"), pattern(3 * BLOCK_SIZE, 9));
        assert!(matches!(v.lookup("draft"), Err(Error::NotFound)));
        // Where it stood in the directory, it still stands.
        let order: Vec<String> = v.list().unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(order, ["first", "final", "last"]);
        // A volume with no directories is still one the old tool reads.
        assert_eq!(v.superblock().version, VERSION);
    }

    #[test]
    fn a_rename_moves_between_directories() {
        let mut v = fresh();
        v.make_directory("a").unwrap();
        v.make_directory("a/b").unwrap();
        v.make_directory("c").unwrap();
        v.put("a/b/file", b"deep").unwrap();
        v.put("top", b"root").unwrap();
        let free = v.free_blocks();

        // Down, up, sideways - and with a new name on the way.
        v.rename("top", "a/b/top").unwrap();
        v.rename("a/b/file", "file").unwrap();
        v.rename("a/b/top", "c/moved").unwrap();
        assert_eq!(v.free_blocks(), free);
        let mut v = remount(v);
        assert_eq!(v.free_blocks(), free);
        assert_eq!(names(&mut v, ""), ["a/", "c/", "file"]);
        assert!(names(&mut v, "a/b").is_empty());
        assert_eq!(names(&mut v, "c"), ["moved"]);
        assert_eq!(contents(&mut v, "file"), b"deep");
        assert_eq!(contents(&mut v, "c/moved"), b"root");
    }

    #[test]
    fn a_directory_moves_with_everything_in_it() {
        let mut v = fresh();
        v.make_directory("docs").unwrap();
        v.make_directory("docs/notes").unwrap();
        v.put("docs/notes/today", b"deep").unwrap();
        v.put("docs/plan", &pattern(2 * BLOCK_SIZE, 4)).unwrap();
        v.make_directory("archive").unwrap();
        let free = v.free_blocks();

        v.rename("docs", "archive/old").unwrap();
        assert_eq!(v.free_blocks(), free);
        let mut v = remount(v);
        assert_eq!(v.free_blocks(), free);
        assert_eq!(names(&mut v, ""), ["archive/"]);
        assert_eq!(names(&mut v, "archive/old"), ["notes/", "plan"]);
        assert_eq!(contents(&mut v, "archive/old/notes/today"), b"deep");
        assert_eq!(contents(&mut v, "archive/old/plan"), pattern(2 * BLOCK_SIZE, 4));

        // And out again, from inside what its parent was.
        v.rename("archive/old/notes", "notes").unwrap();
        v.rename("archive", "notes/archive").unwrap();
        let mut v = remount(v);
        assert_eq!(names(&mut v, ""), ["notes/"]);
        assert_eq!(names(&mut v, "notes"), ["archive/", "today"]);
        assert_eq!(names(&mut v, "notes/archive/old"), ["plan"]);
    }

    #[test]
    fn a_rename_that_cannot_be_changes_nothing() {
        let mut v = fresh();
        v.make_directory("d").unwrap();
        v.make_directory("d/inner").unwrap();
        v.make_directory("dd").unwrap();
        v.put("dd/full", b"so not empty").unwrap();
        v.put("d/f", b"file").unwrap();
        v.put("g", b"other").unwrap();
        let free = v.free_blocks();
        let generation = v.superblock().generation;

        assert!(matches!(v.rename("nothing", "x"), Err(Error::NotFound)));
        assert!(matches!(v.rename("g", "nowhere/x"), Err(Error::NotFound)));
        assert!(matches!(v.rename("g", "d/f/x"), Err(Error::NotDirectory)));
        assert!(matches!(v.rename("g/x", "y"), Err(Error::NotDirectory)));
        // What rename may not replace (a_rename_replaces_what_unix_lets_it
        // has what it may): a directory by a file, a file by a
        // directory, a directory with something in it.
        assert!(matches!(v.rename("g", "d"), Err(Error::IsDirectory)));
        assert!(matches!(v.rename("d", "g"), Err(Error::NotDirectory)));
        assert!(matches!(v.rename("d", "dd"), Err(Error::NotEmpty)));
        // Into itself, at any depth - but not into a neighbour whose
        // name merely starts the same way.
        assert!(matches!(v.rename("d", "d/x"), Err(Error::IntoItself)));
        assert!(matches!(v.rename("d", "d/inner/x"), Err(Error::IntoItself)));
        assert!(matches!(v.rename("d/inner", "d/inner/inner"), Err(Error::IntoItself)));
        for bad in ["", "/", ".", "d/..", "a/./b", &"n".repeat(LONG_NAME_MAX + 1)[..]] {
            assert!(matches!(v.rename("g", bad), Err(Error::Name)), "{bad:?}");
            assert!(matches!(v.rename(bad, "x"), Err(Error::Name)), "{bad:?}");
        }
        // To where it already is: nothing to do, and nothing done.
        v.rename("g", "/g").unwrap();
        v.rename("d/inner", "d//inner/").unwrap();

        assert_eq!(v.superblock().generation, generation, "nothing was committed");
        assert_eq!(v.free_blocks(), free);
        let mut v = remount(v);
        assert_eq!(names(&mut v, ""), ["d/", "dd/", "g"]);
        assert_eq!(names(&mut v, "d"), ["f", "inner/"]);

        // The neighbour: "dd" is not inside "d".
        v.rename("d", "dd/d").unwrap();
        assert_eq!(names(&mut v, "dd/d"), ["f", "inner/"]);
    }

    #[test]
    fn a_move_cannot_put_directories_out_of_reach() {
        let mut v = fresh();
        let mut path = String::new();
        for level in 0..MAX_DEPTH - 1 {
            path.push_str(&format!("/d{level}"));
            v.make_directory(&path).unwrap();
        }
        // `path` is one short of the limit: a directory with nothing in
        // it fits there, one holding a directory does not - a file can
        // go anywhere a directory is.
        v.make_directory("flat").unwrap();
        v.make_directory("tall").unwrap();
        v.make_directory("tall/inner").unwrap();
        v.put("tall/inner/file", b"x").unwrap();
        assert!(matches!(v.rename("tall", &format!("{path}/tall")), Err(Error::Name)));
        v.rename("flat", &format!("{path}/flat")).unwrap();
        v.rename("tall/inner/file", &format!("{path}/flat/file")).unwrap();
        assert!(matches!(v.rename("tall/inner", &format!("{path}/flat/inner")), Err(Error::Name)));
        // Whatever was allowed, the volume still mounts.
        let mut v = remount(v);
        assert_eq!(contents(&mut v, &format!("{path}/flat/file")), b"x");
        assert_eq!(names(&mut v, "tall"), ["inner/"]);
    }

    #[test]
    fn a_rename_with_no_room_changes_nothing() {
        // A move needs free blocks for the directories it rewrites,
        // though it keeps none of them.
        let mut device = MemDevice::new(16);
        format(&mut device, 16).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.make_directory("a").unwrap();
        v.put("f", b"x").unwrap();
        while v.free_blocks() > 2 {
            let n = v.free_blocks();
            v.put(&format!("fill{n}"), b"").unwrap();
        }
        let free = v.free_blocks();
        assert!(matches!(v.rename("f", "a/f"), Err(Error::Full)));
        assert_eq!(v.free_blocks(), free, "what the failed move took is back");
        let mut v = remount(v);
        assert_eq!(contents(&mut v, "f"), b"x");
        assert!(names(&mut v, "a").is_empty());
    }

    /// A move is two changes to the tree and one commit: at no cut is
    /// the thing in both places, or in neither.
    #[test]
    fn a_power_cut_during_a_move_leaves_it_in_one_place() {
        let mut v = fresh();
        v.make_directory("from").unwrap();
        v.make_directory("from/sub").unwrap();
        v.make_directory("to").unwrap();
        v.make_directory("to/deep").unwrap();
        v.put("from/sub/file", b"contents").unwrap();
        v.put("from/sub/other", b"stays").unwrap();
        let base = v.into_device();
        let mut cuts = 0;

        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            // A file across the tree, then the directory it came from.
            let first = v.rename("from/sub/file", "to/deep/file");
            let second = first.is_ok().then(|| v.rename("from/sub", "to/sub"));
            let done = usize::from(first.is_ok()) + usize::from(matches!(second, Some(Ok(()))));

            let mut device = v.into_device();
            device.writes_left = None; // power is back
            let mut v = Volume::mount(device).expect("volume must always mount");
            let at = format!("after {writes_allowed} writes, {done} moves done");

            assert_eq!(v.lookup("to/deep/file").is_ok(), done >= 1, "{at}");
            assert_eq!(v.lookup("from/sub/file").is_ok(), done == 0, "{at}");
            assert_eq!(contents(&mut v, if done >= 1 { "to/deep/file" } else { "from/sub/file" }), b"contents", "{at}");
            assert_eq!(v.lookup("to/sub").is_ok(), done == 2, "{at}");
            assert_eq!(v.lookup("from/sub").is_ok(), done < 2, "{at}");
            assert_eq!(contents(&mut v, if done == 2 { "to/sub/other" } else { "from/sub/other" }), b"stays", "{at}");

            if done == 2 {
                break;
            }
            cuts += 1;
        }
        assert!(cuts > 6, "only {cuts} cut points were tried");
    }

    #[test]
    fn a_power_cut_during_a_nested_change_leaves_old_or_new_state() {
        let mut v = fresh();
        v.make_directory("docs").unwrap();
        v.make_directory("docs/notes").unwrap();
        v.put("docs/notes/old", b"before").unwrap();
        v.put("docs/keep", b"untouched").unwrap();
        let base = v.into_device();

        let new_data = pattern(2 * BLOCK_SIZE + 10, 5);
        let mut cuts = 0;

        for writes_allowed in 0.. {
            let device = MemDevice {
                blocks: base.blocks.clone(),
                writes_left: Some(writes_allowed),
            };
            let mut v = Volume::mount(device).unwrap();

            // Four changes, each its own commit; each is tried only if
            // the one before it finished.
            let mut done = 0;
            type Step<'a> = &'a dyn Fn(&mut Volume<MemDevice>) -> Result<()>;
            let steps: [Step; 4] = [
                &|v| v.put("docs/notes/old", b"after"),
                &|v| v.make_directory("docs/notes/deep"),
                &|v| v.put("docs/notes/deep/new", &new_data),
                &|v| v.delete("docs/keep"),
            ];
            for step in steps {
                if step(&mut v).is_err() {
                    break;
                }
                done += 1;
            }

            let mut device = v.into_device();
            device.writes_left = None; // power is back
            let mut v = Volume::mount(device).expect("volume must always mount");
            let at = format!("after {writes_allowed} writes, {done} changes done");

            // Exactly the finished changes are visible, each complete.
            let old = contents(&mut v, "docs/notes/old");
            assert_eq!(old, if done >= 1 { &b"after"[..] } else { &b"before"[..] }, "{at}");
            assert_eq!(v.lookup("docs/notes/deep").is_ok(), done >= 2, "{at}");
            assert_eq!(v.lookup("docs/notes/deep/new").is_ok(), done >= 3, "{at}");
            if done >= 3 {
                assert_eq!(contents(&mut v, "docs/notes/deep/new"), new_data, "{at}");
            }
            assert_eq!(v.lookup("docs/keep").is_ok(), done < 4, "{at}");
            if done < 4 {
                assert_eq!(contents(&mut v, "docs/keep"), b"untouched", "{at}");
            }

            if done == 4 {
                break;
            }
            cuts += 1;
        }

        assert!(cuts > 12, "only {cuts} cut points were tried");
    }

    // ---- group commits (J71) ------------------------------------------

    fn read<D: BlockDevice>(volume: &mut Volume<D>, path: &str) -> Vec<u8> {
        let file = volume.lookup(path).unwrap();
        volume.read_all(&file).unwrap()
    }

    /// The changes the group tests make: every kind of change, each on
    /// the tree the one before it made.
    fn some_changes(v: &mut Volume<MemDevice>) {
        v.create("new").unwrap();
        v.write_at("new", 0, b"written").unwrap();
        v.make_directory("dir").unwrap();
        v.put("dir/inner", b"inside").unwrap();
        v.write_at("old", 6, b" and after").unwrap();
        v.rename("dir/inner", "moved").unwrap();
        v.delete("gone").unwrap();
    }

    fn holding_volume() -> Volume<MemDevice> {
        let mut v = fresh_big();
        v.allow_stamps().unwrap();
        v.put("old", b"before").unwrap();
        v.put("gone", b"soon").unwrap();
        v
    }

    #[test]
    fn held_changes_are_one_commit_and_the_same_tree() {
        let mut held = holding_volume();
        let generation = held.superblock().generation;
        assert_eq!(held.held_blocks(), 0, "nothing held");
        held.hold();
        some_changes(&mut held);
        // Nothing committed, and every change read back as made.
        assert_eq!(held.superblock().generation, generation);
        assert!(held.has_held_changes());
        // The blocks the held changes were given, counted (write-batch-1's
        // back-pressure), and out of what is free.
        assert!(held.held_blocks() > 0);
        assert_eq!(read(&mut held, "new"), b"written");
        assert_eq!(read(&mut held, "old"), b"before and after");
        assert!(matches!(held.lookup("gone"), Err(Error::NotFound)));
        held.commit_held().unwrap();
        assert_eq!(held.superblock().generation, generation + 1, "one commit for all of them");
        assert!(!held.has_held_changes());
        assert_eq!(held.held_blocks(), 0, "committed: none held");
        // Every change in it carries that commit's stamp.
        assert_eq!(stamp_of(&mut held, "new"), u64::from(generation) + 1);
        assert_eq!(stamp_of(&mut held, "moved"), u64::from(generation) + 1);

        // The same changes one commit each: the same files, and the same
        // blocks free - nothing a held change made is lost or kept.
        let mut one_by_one = holding_volume();
        some_changes(&mut one_by_one);
        let mut held = remount(held);
        for path in ["new", "old", "moved"] {
            assert_eq!(read(&mut held, path), read(&mut one_by_one, path), "{path}");
        }
        assert!(held.lookup("dir").is_ok());
        assert!(matches!(held.lookup("dir/inner"), Err(Error::NotFound)));
        assert_eq!(held.free_blocks(), one_by_one.free_blocks());
        // And holding is over: the next change commits on its own.
        held.put("after", b"x").unwrap();
        assert_eq!(held.superblock().generation, generation + 2);
    }

    #[test]
    fn a_change_that_fails_while_holding_keeps_the_ones_before() {
        let mut v = holding_volume();
        v.hold();
        v.put("first", b"kept").unwrap();
        // Too big for what is left: it fails inside the change, after
        // allocating, and the free map is rebuilt - which must still
        // count "first"'s blocks as used.
        let huge = vec![7u8; (v.free_blocks() as usize + 8) * BLOCK_SIZE];
        assert!(matches!(v.put("huge", &huge), Err(Error::Full)));
        v.put("second", b"also kept").unwrap();
        v.commit_held().unwrap();
        let mut v = remount(v);
        assert_eq!(read(&mut v, "first"), b"kept");
        assert_eq!(read(&mut v, "second"), b"also kept");
        assert_eq!(read(&mut v, "old"), b"before");
        assert!(matches!(v.lookup("huge"), Err(Error::NotFound)));
        // No block lost or kept by the failure: as many free as after
        // the two changes made one by one.
        let mut one_by_one = holding_volume();
        one_by_one.put("first", b"kept").unwrap();
        one_by_one.put("second", b"also kept").unwrap();
        assert_eq!(v.free_blocks(), one_by_one.free_blocks());
    }

    #[test]
    fn holding_with_nothing_changed_writes_nothing() {
        let mut v = holding_volume();
        let generation = v.superblock().generation;
        v.device.writes_left = Some(0);
        v.hold();
        assert_eq!(read(&mut v, "old"), b"before");
        assert!(!v.has_held_changes());
        v.commit_held().unwrap();
        assert_eq!(v.superblock().generation, generation);
    }

    #[test]
    fn a_power_cut_while_holding_leaves_none_or_all_of_the_changes() {
        // The power goes after `writes` writes - during a change, or the
        // commit - and the volume mounts as it was before the first held
        // change, or with every one of them: never some.
        let mut cuts = 0;
        for writes in 0.. {
            let mut v = holding_volume();
            v.hold();
            v.device.writes_left = Some(writes);
            let mut failed = false;
            for change in [
                &mut |v: &mut Volume<MemDevice>| v.put("a", b"one").map(|_| ()),
                &mut |v: &mut Volume<MemDevice>| v.write_at("old", 0, b"BEFORE").map(|_| ()),
                &mut |v: &mut Volume<MemDevice>| v.delete("gone"),
            ] as [&mut dyn FnMut(&mut Volume<MemDevice>) -> Result<()>; 3]
            {
                failed |= change(&mut v).is_err();
            }
            // (Every change failing holds nothing: then commit_held has
            // nothing to write, and succeeds.)
            let committed = v.commit_held().is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let mut v = Volume::mount(device).unwrap();
            if committed && !failed {
                assert_eq!(read(&mut v, "a"), b"one");
                assert_eq!(read(&mut v, "old"), b"BEFORE");
                assert!(v.lookup("gone").is_err());
                break;
            }
            // Not all of them committed: none of them is there.
            assert!(v.lookup("a").is_err(), "cut after {writes} writes");
            assert_eq!(read(&mut v, "old"), b"before", "cut after {writes} writes");
            assert_eq!(read(&mut v, "gone"), b"soon", "cut after {writes} writes");
            cuts += 1;
        }
        assert!(cuts > 5, "only {cuts} cut points were tried");
    }

    #[test]
    fn a_version_raised_while_holding_commits_the_changes_before_it() {
        // A name too long for one slot raises the volume to version 5.
        // The change held before it is committed first, under the old
        // version; the long name and what follows wait for commit_held.
        let long = "a-name-longer-than-one-slot-holds";
        assert!(long.len() > crate::format::NAME_MAX);
        let mut v = fresh_big();
        v.put("old", b"before").unwrap();
        let generation = v.superblock().generation;
        v.hold();
        v.put("short", b"first").unwrap();
        v.put(long, b"second").unwrap();
        v.put("last", b"third").unwrap();
        // One commit for "short", two to raise the version.
        assert_eq!(v.superblock().generation, generation + 3);
        assert!(v.has_held_changes());
        v.commit_held().unwrap();
        let mut v = remount(v);
        assert_eq!(read(&mut v, "short"), b"first");
        assert_eq!(read(&mut v, long), b"second");
        assert_eq!(read(&mut v, "last"), b"third");

        // If that first commit fails, commit_held says so at the end,
        // though nothing was held after it, and none of them is there.
        let mut v = fresh_big();
        v.put("old", b"before").unwrap();
        v.hold();
        v.put("short", b"first").unwrap();
        v.device.writes_left = Some(0);
        assert!(v.put(long, b"second").is_err());
        v.device.writes_left = None;
        v.put("last", b"third").unwrap();
        assert!(v.commit_held().is_err());
        let mut v = remount(v);
        assert!(v.lookup("short").is_err());
        assert!(v.lookup("last").is_err());
        assert_eq!(read(&mut v, "old"), b"before");
    }

    // ---- the free map on the disk (version 7, J73) ---------------------

    use crate::format::VERSION_FREE_MAP;

    fn mapped() -> Volume<MemDevice> {
        let mut v = fresh_big();
        v.set_clock(clock_at_5000);
        v.allow_free_map().unwrap();
        assert_eq!(v.superblock().version, VERSION_FREE_MAP);
        v
    }

    #[test]
    fn a_volume_raised_to_7_keeps_its_map_and_mounts_from_it() {
        let mut v = mapped();
        assert!(v.map.is_some());
        v.put("a", b"one").unwrap();
        v.make_directory("d").unwrap();
        v.put("d/b", &vec![9u8; 3 * BLOCK_SIZE]).unwrap();
        let free = v.free_blocks();
        // Mounting reads the map (the test build compares it with a walk
        // of the tree): the same blocks free.
        let mut v = remount(v);
        assert!(v.map.is_some(), "mounted from the map");
        assert_eq!(v.free_blocks(), free);
        assert_eq!(read(&mut v, "d/b"), vec![9u8; 3 * BLOCK_SIZE]);
    }

    #[test]
    fn a_damaged_map_is_passed_over_for_the_walk() {
        let mut v = mapped();
        v.put("a", b"one").unwrap();
        let index = v.superblock().free_map();
        let free = v.free_blocks();
        let mut device = v.into_device();
        device.blocks[index as usize][0] ^= 0xFF;
        let mut v = Volume::mount(device).unwrap();
        assert!(v.map.is_none(), "not believed");
        assert_eq!(v.free_blocks(), free, "the walk finds the same");
        // The next commit writes a whole new map, and the volume mounts
        // from it again.
        v.put("b", b"two").unwrap();
        let v = remount(v);
        assert!(v.map.is_some());
    }

    #[test]
    fn many_changes_on_a_mapped_volume_keep_the_map_true() {
        // Every kind of change, in a pseudo-random order, remounting now
        // and then: the test build checks the map against a walk at every
        // commit and every mount.
        let mut v = mapped();
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        v.make_directory("d").unwrap();
        for round in 0..400 {
            let name = format!("{}f{}", if next(2) == 0 { "d/" } else { "" }, next(40));
            let _ = match next(6) {
                0 | 1 => v.put(&name, &vec![round as u8; next(3 * BLOCK_SIZE as u64) as usize]),
                2 => v.write_at(&name, next(2 * BLOCK_SIZE as u64) as u64, b"in the middle").map(|_| ()),
                3 => v.delete(&name),
                4 => v.rename(&name, &format!("d/r{}", next(40))),
                _ => v.touch(&name),
            };
            if round % 50 == 49 {
                v = remount(v);
                assert!(v.map.is_some());
            }
        }
    }

    #[test]
    fn a_power_cut_on_a_mapped_volume_leaves_a_true_map() {
        let mut cuts = 0;
        for writes in 0.. {
            let mut v = mapped();
            v.put("old", b"before").unwrap();
            v.device.writes_left = Some(writes);
            let done = v.put("new", &vec![3u8; 2 * BLOCK_SIZE]).is_ok() && v.delete("old").is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            // The test build's mount checks the map it reads against the
            // tree: whatever landed, the map on the disk is the tree's.
            let mut v = Volume::mount(device).unwrap();
            if done {
                assert!(v.lookup("old").is_err());
                assert_eq!(read(&mut v, "new"), vec![3u8; 2 * BLOCK_SIZE]);
                break;
            }
            cuts += 1;
        }
        assert!(cuts > 5, "only {cuts} cuts");
    }

    #[test]
    fn held_changes_on_a_mapped_volume_write_one_map() {
        let mut v = mapped();
        v.put("old", b"before").unwrap();
        v.hold();
        for n in 0..20 {
            v.put(&format!("f{n}"), b"held").unwrap();
        }
        v.delete("old").unwrap();
        v.commit_held().unwrap();
        let mut v = remount(v);
        assert_eq!(read(&mut v, "f19"), b"held");
        assert!(v.lookup("old").is_err());
    }

    #[test]
    fn the_newest_time_outlives_a_remount() {
        // Mounting from the map learns no times from the inodes: the map
        // keeps the newest, so a file written after a remount, with a
        // clock behind, is still newer than every file before it.
        let mut v = mapped();
        v.put("a", b"first").unwrap();
        let a = v.lookup("a").unwrap();
        let first = v.time(&a).unwrap();
        let mut v = remount(v);
        v.set_clock(clock_at_5000);
        v.put("b", b"second").unwrap();
        let b = v.lookup("b").unwrap();
        assert!(v.time(&b).unwrap() > first);
    }

    #[test]
    fn a_volume_past_the_index_bits_keeps_chunks_after_it() {
        // A volume 100 blocks bigger than the index's own bits reach: its
        // map has one chunk after the index. A file filling the index's
        // part puts the next changes in that chunk; each commit moves it,
        // and mounting reads both (the test build checks the map against
        // a walk at every commit and every mount).
        use crate::format::{map_chunks, INLINE_BITS};
        let total = (INLINE_BITS + 100) as u32;
        assert_eq!(map_chunks(total), 1);
        let mut device = MemDevice::new(total);
        format(&mut device, total).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.allow_free_map().unwrap();
        // Its data and index blocks reach past the index's bits.
        let big = vec![1u8; (INLINE_BITS - 8) * BLOCK_SIZE];
        v.put("big", &big).unwrap();
        let chunk_before = v.map.as_ref().unwrap().chunks[0].0;
        v.put("past", b"in the chunk after the index").unwrap();
        let chunk_after = v.map.as_ref().unwrap().chunks[0].0;
        assert_ne!(chunk_before, chunk_after, "the chunk changed, so it moved");
        let free = v.free_blocks();
        let mut v = remount(v);
        assert!(v.map.is_some());
        assert_eq!(v.free_blocks(), free);
        assert_eq!(read(&mut v, "past"), b"in the chunk after the index");
        v.delete("big").unwrap();
        let mut v = remount(v);
        assert!(v.map.is_some());
        // Raised to version 8, the next commit writes the map in its
        // layout, and every block of the old one - index and chunk - is
        // free (the test build checks it against a walk).
        v.allow_checksums().unwrap();
        v.put("eight", b"8").unwrap();
        assert!(v.map.as_ref().is_some_and(|m| m.eight && m.chunks.len() == crate::format::map8_chunks(total)));
        let mut v = remount(v);
        assert!(v.map.as_ref().is_some_and(|m| m.eight), "mounted from the map of version 8");
        assert_eq!(read(&mut v, "past"), b"in the chunk after the index");
    }

    // ---- hashed directories (version 7, J72) ---------------------------

    fn is_hashed(v: &mut Volume<MemDevice>, path: &str) -> bool {
        let first = if path.is_empty() {
            v.root()
        } else {
            let file = v.lookup(path).unwrap();
            (file.inode, file.check)
        };
        v.hashed_index(first).unwrap().is_some()
    }

    #[test]
    fn a_big_directory_becomes_hashed_on_version_7() {
        let mut v = mapped();
        v.make_directory("big").unwrap();
        // About 400 names fill four blocks: hashed from the next.
        for n in 0..600 {
            v.put(&format!("big/name{n:04}"), &[n as u8]).unwrap();
        }
        assert!(is_hashed(&mut v, "big"));
        let mut v = remount(v);
        for n in 0..600 {
            assert_eq!(read(&mut v, &format!("big/name{n:04}")), [n as u8], "name{n:04}");
        }
        assert!(matches!(v.lookup("big/nobody"), Err(Error::NotFound)));
        assert_eq!(v.list_in("big").unwrap().len(), 600);
        // Emptied, it is empty, and can go.
        for n in 0..600 {
            v.delete(&format!("big/name{n:04}")).unwrap();
        }
        assert!(v.list_in("big").unwrap().is_empty());
        v.delete("big").unwrap();
        assert!(v.lookup("big").is_err());
    }

    #[test]
    fn below_version_7_a_directory_stays_a_chain() {
        let mut v = fresh_big();
        v.make_directory("big").unwrap();
        for n in 0..600 {
            v.put(&format!("big/name{n:04}"), b"x").unwrap();
        }
        assert!(!is_hashed(&mut v, "big"), "what older code reads");
    }

    #[test]
    fn hashed_directories_hold_long_names_directories_and_renames() {
        let mut v = mapped();
        v.make_directory("a").unwrap();
        v.make_directory("b").unwrap();
        for n in 0..500 {
            v.put(&format!("a/a-rather-long-name-of-a-file-number-{n:04}"), b"long").unwrap();
        }
        v.make_directory("a/inner").unwrap();
        v.put("a/inner/deep", b"down").unwrap();
        for n in 0..500 {
            v.put(&format!("b/f{n}"), b"b").unwrap();
        }
        assert!(is_hashed(&mut v, "a") && is_hashed(&mut v, "b"));
        // Between two hashed directories, and a directory moved into one.
        v.rename("a/a-rather-long-name-of-a-file-number-0007", "b/moved").unwrap();
        v.rename("a/inner", "b/inner").unwrap();
        let mut v = remount(v);
        assert_eq!(read(&mut v, "b/moved"), b"long");
        assert_eq!(read(&mut v, "b/inner/deep"), b"down");
        assert!(v.lookup("a/a-rather-long-name-of-a-file-number-0007").is_err());
        assert_eq!(v.list_in("a").unwrap().len(), 499);
        assert_eq!(v.list_in("b").unwrap().len(), 502);
    }

    #[test]
    fn a_name_added_to_a_big_hashed_directory_writes_a_few_blocks() {
        let mut v = mapped();
        v.make_directory("many").unwrap();
        for n in 0..2000 {
            v.put(&format!("many/n{n:04}"), b"").unwrap();
        }
        assert!(is_hashed(&mut v, "many"));
        // A plain chain of 2000 names is 20 blocks, all written again
        // for each change. Hashed: the file's inode, the bucket, the
        // index, the root above it, the map, the superblock.
        v.device.writes_left = Some(1_000_000);
        v.put("many/one-more", b"").unwrap();
        let writes = 1_000_000 - v.device.writes_left.unwrap();
        assert!(writes <= 8, "{writes} blocks written");
    }

    #[test]
    fn a_power_cut_while_a_directory_turns_hashed_leaves_one_or_the_other() {
        // Fill a directory to just below hashing, then cut the power at
        // every write of the change that hashes it.
        let mut base = mapped();
        base.make_directory("d").unwrap();
        let mut n = 0;
        while pack(&base.list_in("d").unwrap().iter().map(|f| DirEntry::new(&f.name, 1, 0, TYPE_FILE)).collect::<Vec<_>>()).len() <= HASH_FROM_BLOCKS
            && !is_hashed(&mut base, "d")
        {
            base.put(&format!("d/f{n:04}"), b"x").unwrap();
            n += 1;
        }
        // The last put hashed it: undo by starting from one name fewer.
        base.delete(&format!("d/f{:04}", n - 1)).unwrap();
        let count = n - 1;
        let device = base.into_device();
        let mut cuts = 0;
        for writes in 0.. {
            let mut copy = MemDevice::new(BIG_TOTAL);
            copy.blocks = device.blocks.clone();
            copy.writes_left = Some(writes);
            let mut v = Volume::mount(copy).unwrap();
            let done = v.put("d/the-last-straw", b"y").is_ok();
            let mut copy = v.into_device();
            copy.writes_left = None;
            let mut v = Volume::mount(copy).unwrap();
            let names = v.list_in("d").unwrap().len();
            if done {
                assert_eq!(names, count + 1);
                assert_eq!(read(&mut v, "d/the-last-straw"), b"y");
                break;
            }
            assert_eq!(names, count, "after {writes} writes");
            cuts += 1;
        }
        assert!(cuts > 3, "only {cuts} cuts");
    }

    #[test]
    fn a_hashed_directory_has_as_many_buckets_as_its_names_need() {
        let mut v = mapped();
        v.make_directory("many").unwrap();
        for n in 0..2000 {
            v.put(&format!("many/n{n:04}"), b"").unwrap();
        }
        let file = v.lookup("many").unwrap();
        let buckets = v.hashed_index((file.inode, file.check)).unwrap().unwrap();
        // 2000 names are 20 blocks as a chain: a few times that many
        // buckets, each one block - not 512, nearly all empty.
        assert!((32..=128).contains(&buckets.len()), "{} buckets", buckets.len());
        for &bucket in buckets.iter().filter(|b| b.0 != 0) {
            let mut chain = Vec::new();
            v.follow_chain(bucket, &mut BTreeSet::new(), &mut chain).unwrap();
            assert_eq!(chain.len(), 1, "a bucket of one block");
        }
        assert_eq!(v.list_in("many").unwrap().len(), 2000);
    }

    // ---- checksums, metadata (version 8, J74-J76) ----------------------

    use crate::format::{Superblock as Super, MAGIC_INODE8, MAGIC_TIMED, MODE_SYMLINK};

    /// A 16 MiB volume raised to version 8, with a clock.
    fn checked() -> Volume<MemDevice> {
        let mut v = fresh_big();
        v.set_clock(clock_at_5000);
        v.allow_checksums().unwrap();
        assert_eq!(v.superblock().version, VERSION_CHECKSUMS);
        v
    }

    fn magic_of(v: &mut Volume<MemDevice>, number: u32) -> u32 {
        get_u32(&v.read(number).unwrap(), 0)
    }

    fn inode_of(v: &mut Volume<MemDevice>, path: &str) -> Inode {
        let file = v.lookup(path).unwrap();
        v.read_inode((file.inode, file.check)).unwrap()
    }

    /// A mounted copy of `device`, as it is.
    fn mounted(device: &MemDevice) -> Volume<MemDevice> {
        Volume::mount(MemDevice { blocks: device.blocks.clone(), writes_left: None }).unwrap()
    }

    /// One byte of block `number` changed behind the volume's back: what
    /// a disk returning wrong data looks like.
    fn flip(v: &mut Volume<MemDevice>, number: u32) {
        v.device.blocks[number as usize][100] ^= 0x40;
    }

    fn says_checksum<T: core::fmt::Debug>(result: Result<T>, number: u32) {
        match result {
            Err(Error::Checksum(n)) if n == number => {}
            other => panic!("block {number}: expected a checksum error, got {other:?}"),
        }
    }

    #[test]
    fn a_volume_only_looked_at_reads_and_never_writes() {
        let mut v = checked();
        let big = pattern(90 * BLOCK_SIZE + 5, 3);
        v.put("big", &big).unwrap();
        let before = v.device.blocks.clone();
        let device = MemDevice { blocks: before.clone(), writes_left: None };
        let mut look = Volume::mount(crate::device::Look(device)).unwrap();
        assert_eq!(read(&mut look, "big"), big);
        assert!(matches!(look.put("new", b"x"), Err(Error::Device(_))));
        assert!(look.write_at("big", 7, b"x").is_err());
        assert!(look.delete("big").is_err());
        assert!(look.device.0.blocks == before, "the disk was changed");
        // (What was refused left nothing behind: it is still mounted.)
        assert_eq!(read(&mut look, "big"), big);
    }

    /// A second disk written (j67-taajfs-1): its own commits keep the
    /// guard's superblocks the medium's, so it writes on and on, and the
    /// result mounts again, everything there.
    #[test]
    fn a_guarded_volume_writes_while_nobody_else_does() {
        use crate::device::{Guard, WATCHED_BYTES};
        let mut v = checked();
        v.put("old", b"kept").unwrap();
        let device = MemDevice { blocks: v.device.blocks.clone(), writes_left: None };
        let (guard, watched) = Guard::new(device).unwrap();
        let mut g = Volume::mount(guard).unwrap();
        for n in 0..20 {
            g.put(&format!("f{n}"), &pattern(3 * BLOCK_SIZE + n, n as u8)).unwrap();
        }
        g.write_at("old", 4, b" too").unwrap();
        g.delete("f3").unwrap();
        assert!(!watched.replaced());
        let medium = |g: &Volume<Guard<MemDevice>>| {
            let mut now = [[0u8; WATCHED_BYTES]; 2];
            for (slot, first) in now.iter_mut().enumerate() {
                first.copy_from_slice(&g.device().device.blocks[slot][..WATCHED_BYTES]);
            }
            now
        };
        assert!(watched.still(&medium(&g)), "its own commits were taken for someone else's");
        let mut again = Volume::mount(MemDevice { blocks: g.device().device.blocks.clone(), writes_left: None }).unwrap();
        assert_eq!(read(&mut again, "old"), b"kept too");
        assert_eq!(read(&mut again, "f7"), pattern(3 * BLOCK_SIZE + 7, 7));
        assert!(again.lookup("f3").is_err());
    }

    /// The disk written by another (the installer, mkvol) while mounted:
    /// the next commit is refused, and every one after, and the other's
    /// volume is left as it wrote it.
    #[test]
    fn a_guarded_volume_stops_once_another_wrote_the_disk() {
        use crate::device::Guard;
        let mut v = checked();
        v.put("old", b"kept").unwrap();
        let device = MemDevice { blocks: v.device.blocks.clone(), writes_left: None };
        let (guard, watched) = Guard::new(device).unwrap();
        let mut g = Volume::mount(guard).unwrap();
        g.put("mine", b"before").unwrap();
        // Installed over: a new volume, with superblocks of its own.
        let mut other = fresh();
        other.put("theirs", b"installed").unwrap();
        let theirs = other.device.blocks.clone();
        g.device_mut().device.blocks[..theirs.len()].copy_from_slice(&theirs);
        let installed = g.device().device.blocks.clone();
        assert!(g.put("after", b"lost").is_err(), "a commit landed on the volume put there since");
        assert!(g.write_at("mine", 0, b"x").is_err());
        assert!(g.device().device.blocks == installed, "the other volume was written");

        // Only the superblocks another's (its first commit, say): this
        // side's blocks still read, so its commit gets to the disk - and
        // is refused there, for good.
        let device = MemDevice { blocks: v.device.blocks.clone(), writes_left: None };
        let (guard, watched) = Guard::new(device).unwrap();
        let mut g = Volume::mount(guard).unwrap();
        g.put("mine", b"before").unwrap();
        g.device_mut().device.blocks[0] = theirs[0];
        g.device_mut().device.blocks[1] = theirs[1];
        let then = g.device().device.blocks.clone();
        assert!(g.put("after", b"lost").is_err());
        assert!(watched.replaced());
        // Refused at the commit's first write: not a block of it landed.
        assert!(g.device().device.blocks == then, "the commit wrote blocks before it was refused");
        assert!(g.put("again", b"lost").is_err());
        assert!(g.device().device.blocks == then);
    }

    /// Mounted, then a commit begun, then the disk taken by another
    /// before its superblock: refused at the superblock, the one that
    /// counts (the check made only at a commit's first write misses it).
    #[test]
    fn a_guarded_volume_looks_again_before_its_superblock() {
        use crate::device::{Guard, WATCHED_BYTES};
        let mut v = checked();
        v.put("old", b"kept").unwrap();
        let device = MemDevice { blocks: v.device.blocks.clone(), writes_left: None };
        let (mut guard, watched) = Guard::new(device).unwrap();
        // A data block written (the commit's first): looked at, fine.
        let block = [7u8; BLOCK_SIZE];
        guard.write_block(40, &block).unwrap();
        // Then another writes superblock B.
        guard.device.blocks[1][..WATCHED_BYTES].fill(0x55);
        let superblock = guard.device.blocks[0];
        assert!(guard.write_block(0, &superblock).is_err(), "the superblock was written over another's");
        assert!(watched.replaced());
        // Nothing more, even a data block.
        assert!(guard.write_block(41, &block).is_err());

        // The same for superblock B, written in a run of blocks.
        let device = MemDevice { blocks: v.device.blocks.clone(), writes_left: None };
        let (mut guard, watched) = Guard::new(device).unwrap();
        guard.write_block(40, &block).unwrap();
        guard.device.blocks[0][..WATCHED_BYTES].fill(0x66);
        let superblock = guard.device.blocks[1];
        assert!(guard.write_runs(&[(1, &superblock[..])]).is_err(), "superblock B was written over another's");
        assert!(watched.replaced());
    }

    #[test]
    fn a_volume_raised_to_8_reads_back_exactly() {
        let mut v = checked();
        let free = v.free_blocks();
        let mut small = pattern(3 * BLOCK_SIZE + 5, 1);
        // Past what the inode's own pointers name: one level of index.
        let mut big = pattern((INODE8_POINTERS + 40) * BLOCK_SIZE + 9, 2);
        v.put("small", &small).unwrap();
        v.put("big", &big).unwrap();
        v.make_directory("d").unwrap();
        v.make_directory("d/e").unwrap();
        v.put("d/e/deep", b"deep").unwrap();
        v.create("empty").unwrap();
        v.put(&long_name(1, OLD_LONG_NAME_MAX), b"a long name, two slots").unwrap();
        // Across the end of the first index block, and in a small file.
        let at = INDEX8_POINTERS * BLOCK_SIZE - 3;
        v.write_at("big", at as u64, b"straddles").unwrap();
        big[at..at + 9].copy_from_slice(b"straddles");
        v.write_at("small", 10, b"changed").unwrap();
        small[10..17].copy_from_slice(b"changed");
        v.rename("small", "d/moved").unwrap();
        v.delete("empty").unwrap();
        v.make_directory("h").unwrap();
        for n in 0..400 {
            v.put(&format!("h/name{n:04}"), &[n as u8; 3]).unwrap();
        }
        let used = v.free_blocks();
        let device = v.into_device();
        assert_eq!(slot_versions(&device), [VERSION_CHECKSUMS, VERSION_CHECKSUMS]);

        let mut v = Volume::mount(device).unwrap();
        assert!(v.map.is_some(), "mounted from the map");
        assert_eq!(v.free_blocks(), used);
        assert_eq!(contents(&mut v, "d/moved"), small);
        assert_eq!(contents(&mut v, "big"), big);
        assert_eq!(contents(&mut v, "d/e/deep"), b"deep");
        assert_eq!(contents(&mut v, &long_name(1, OLD_LONG_NAME_MAX)), b"a long name, two slots");
        assert!(v.lookup("small").is_err() && v.lookup("empty").is_err());
        assert_eq!(names(&mut v, "d"), ["e/", "moved"]);
        for n in 0..400 {
            assert_eq!(read(&mut v, &format!("h/name{n:04}")), [n as u8; 3]);
        }
        // Everything is in version 8's layouts, and each pointer's check
        // is its block's.
        let root = v.root();
        assert_eq!(magic_of(&mut v, root.0), MAGIC_DIR8);
        assert_eq!(root.1, block_check(&v.read(root.0).unwrap()));
        let (map, map_check) = (v.superblock().free_map(), v.superblock().map_check);
        assert_eq!(magic_of(&mut v, map), MAP_MAGIC8);
        assert_eq!(map_check, block_check(&v.read(map).unwrap()));
        assert!(is_hashed(&mut v, "h"));
        let h = v.lookup("h").unwrap().inode;
        assert_eq!(magic_of(&mut v, h), HASH_MAGIC8);
        let inode = inode_of(&mut v, "big");
        assert_eq!((inode.magic, inode.depth, inode.blocks.len()), (MAGIC_INODE8, 1, 2));
        assert_eq!(inode.meta.mode, MODE_FILE);
        assert_eq!(inode.meta.changed, inode.time);
        assert_eq!(inode_of(&mut v, "d/moved").depth, 0);

        // Emptied, every block is free again.
        for n in 0..400 {
            v.delete(&format!("h/name{n:04}")).unwrap();
        }
        for path in ["h", "big", "d/moved", "d/e/deep", "d/e", "d", &long_name(1, OLD_LONG_NAME_MAX)] {
            v.delete(path).unwrap();
        }
        assert_eq!(v.free_blocks(), free);
        assert_eq!(remount(v).free_blocks(), free);
    }

    #[test]
    fn a_file_through_two_levels_of_index_reads_back() {
        // Two levels are for files past 445 MiB: the test lowers where
        // each level begins, and the layout is the same.
        let mut v = checked();
        v.depths = (4, 12);
        let free = v.free_blocks();
        let mut data = pattern(40 * BLOCK_SIZE + 11, 3);
        v.put("two", &data).unwrap();
        v.put("one", &pattern(10 * BLOCK_SIZE, 4)).unwrap();
        v.put("none", &pattern(4 * BLOCK_SIZE, 5)).unwrap();
        assert_eq!(inode_of(&mut v, "two").depth, 2);
        assert_eq!(inode_of(&mut v, "one").depth, 1);
        assert_eq!(inode_of(&mut v, "none").depth, 0);
        // In the middle, and past the end.
        v.write_at("two", 17 * BLOCK_SIZE as u64 - 2, b"middle").unwrap();
        data[17 * BLOCK_SIZE - 2..17 * BLOCK_SIZE + 4].copy_from_slice(b"middle");
        let far = 60 * BLOCK_SIZE + 5;
        v.write_at("two", far as u64, b"far").unwrap();
        data.resize(far, 0);
        data.extend_from_slice(b"far");
        let mut v = remount(v);
        assert_eq!(contents(&mut v, "two"), data);
        assert_eq!(contents(&mut v, "one"), pattern(10 * BLOCK_SIZE, 4));
        // A piece at a time, as the file service reads.
        let file = v.lookup("two").unwrap();
        for at in [0, 3 * BLOCK_SIZE + 100, 17 * BLOCK_SIZE - 4, 59 * BLOCK_SIZE] {
            let mut buffer = [0u8; 10];
            assert_eq!(v.read_at(&file, at as u64, &mut buffer).unwrap(), 10);
            assert_eq!(&buffer, &data[at..at + 10], "at {at}");
        }
        for path in ["two", "one", "none"] {
            v.delete(path).unwrap();
        }
        assert_eq!(v.free_blocks(), free);
    }

    #[test]
    fn a_volume_of_version_7_raised_to_8_reads_old_and_new() {
        let mut v = mapped();
        let small = pattern(2 * BLOCK_SIZE + 1, 6);
        let mut big = pattern((TIMED_BLOCKS + 30) * BLOCK_SIZE, 7);
        v.put("old-small", &small).unwrap();
        v.put("old-big", &big).unwrap();
        v.make_directory("d").unwrap();
        v.put("d/f", b"in d").unwrap();
        v.make_directory("h").unwrap();
        for n in 0..500 {
            v.put(&format!("h/name{n:04}"), &[n as u8]).unwrap();
        }
        assert!(is_hashed(&mut v, "h"));
        v.allow_checksums().unwrap();
        // Some changed at version 8, some not.
        v.write_at("old-big", 5 * BLOCK_SIZE as u64, b"changed at 8").unwrap();
        big[5 * BLOCK_SIZE..5 * BLOCK_SIZE + 12].copy_from_slice(b"changed at 8");
        v.put("h/new-at-8", b"new").unwrap();
        v.rename("h/name0003", "d/from-h").unwrap();
        v.put("new", b"eight").unwrap();
        v.touch("old-small").unwrap();
        let free = v.free_blocks();

        let mut v = remount(v);
        assert_eq!(v.free_blocks(), free);
        assert_eq!(contents(&mut v, "old-small"), small);
        assert_eq!(contents(&mut v, "old-big"), big);
        assert_eq!(contents(&mut v, "d/f"), b"in d");
        assert_eq!(contents(&mut v, "d/from-h"), [3]);
        assert_eq!(contents(&mut v, "h/new-at-8"), b"new");
        assert_eq!(contents(&mut v, "new"), b"eight");
        for n in (0..500).filter(|&n| n != 3) {
            assert_eq!(read(&mut v, &format!("h/name{n:04}")), [n as u8]);
        }
        assert_eq!(v.list_in("h").unwrap().len(), 500);
        // Written again at 8: in its layouts; not: as it was.
        assert_eq!(inode_of(&mut v, "old-small").magic, MAGIC_INODE8);
        assert_eq!(inode_of(&mut v, "old-big").magic, MAGIC_INODE8);
        assert_eq!(inode_of(&mut v, "d/f").magic, MAGIC_TIMED);
        let h = v.lookup("h").unwrap().inode;
        assert_eq!(magic_of(&mut v, h), HASH_MAGIC8);
        // A directory written again at 8 for the first time: a
        // directory's mode; a name came into it, so modified then.
        let d = v.lookup("d").unwrap().inode;
        let DirMeta { meta, modified, .. } = dir_meta(&v.read(d).unwrap()).unwrap();
        assert_eq!((meta.mode, meta.owner), (MODE_DIR, 0));
        assert!(modified > 5000 && meta.changed == modified);
        // The entries under a v8 directory carry their checks; under an
        // old one, none.
        assert_ne!(v.lookup("old-small").unwrap().check, 0);
        v.delete("old-big").unwrap();
        v.delete("d/f").unwrap();
        assert_eq!(remount(v).list_in("d").unwrap().len(), 1);
    }

    #[test]
    fn wrong_bytes_from_the_disk_are_an_error_never_data() {
        let mut v = checked();
        v.put("f", &pattern(3 * BLOCK_SIZE, 8)).unwrap();
        v.make_directory("d").unwrap();
        v.put("d/g", b"inside").unwrap();
        v.put("big", &pattern((INODE8_POINTERS + 10) * BLOCK_SIZE, 9)).unwrap();
        v.make_directory("h").unwrap();
        for n in 0..300 {
            v.put(&format!("h/n{n}"), b"x").unwrap();
        }
        assert!(is_hashed(&mut v, "h"));
        let base = v.into_device();

        // A data block.
        let mut v = mounted(&base);
        let data = inode_of(&mut v, "f").blocks[1];
        let file = v.lookup("f").unwrap();
        flip(&mut v, data);
        says_checksum(v.read_all(&file), data);
        // Also when only one byte of the block is wanted.
        says_checksum(v.read_at(&file, (BLOCK_SIZE + 4000) as u64, &mut [0u8; 2]), data);
        assert_eq!(v.read_at(&file, 4, &mut [0u8; 2]).unwrap(), 2, "the blocks around it are fine");
        // And a write that keeps the rest of that block.
        says_checksum(v.write_at("f", BLOCK_SIZE as u64 + 1, b"x"), data);

        // The inode.
        let mut v = mounted(&base);
        let file = v.lookup("f").unwrap();
        flip(&mut v, file.inode);
        says_checksum(v.read_all(&file), file.inode);
        says_checksum(v.stamp(&file), file.inode);

        // An index block.
        let mut v = mounted(&base);
        let index = inode_of(&mut v, "big").blocks[0];
        let file = v.lookup("big").unwrap();
        flip(&mut v, index);
        says_checksum(v.read_at(&file, 0, &mut [0u8; 10]), index);
        says_checksum(v.touch("big"), index);

        // A directory's block, and the root's.
        let mut v = mounted(&base);
        let d = v.lookup("d").unwrap().inode;
        flip(&mut v, d);
        says_checksum(v.lookup("d/g"), d);
        says_checksum(v.put("d/new", b""), d);
        let root = v.root().0;
        flip(&mut v, root);
        says_checksum(v.list(), root);

        // A hashed directory's index, and one of its buckets.
        let mut v = mounted(&base);
        let h = v.lookup("h").unwrap();
        let buckets = v.hashed_index((h.inode, h.check)).unwrap().unwrap();
        let name = "n7";
        let bucket = buckets[bucket_of(name.as_bytes(), buckets.len())].0;
        flip(&mut v, bucket);
        says_checksum(v.lookup("h/n7"), bucket);
        flip(&mut v, h.inode);
        says_checksum(v.lookup("h/n7"), h.inode);

        // A mount reads the root and the map, not the tree under them
        // (taajfs-fallback-1: the test build's walk no longer refuses
        // what the mount never reads): the newer tree is taken, and the
        // damaged directory is that directory's error.
        let mut device = MemDevice { blocks: base.blocks.clone(), writes_left: None };
        device.blocks[d as usize][200] ^= 1;
        let mut v = Volume::mount(device).unwrap();
        assert!(v.fallen_back().is_none());
        says_checksum(v.lookup("d/g"), d);
        assert_eq!(contents(&mut v, "f"), pattern(3 * BLOCK_SIZE, 8));
    }

    #[test]
    fn a_damaged_map_of_version_8_is_passed_over_for_the_walk() {
        // Big enough for a chunk after the index.
        let total = (crate::format::INLINE8_BITS + 200) as u32;
        let mut device = MemDevice::new(total);
        format(&mut device, total).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.allow_checksums().unwrap();
        v.put("f", b"one").unwrap();
        let index = v.superblock().free_map();
        assert_eq!(magic_of(&mut v, index), MAP_MAGIC8);
        let chunk = v.map.as_ref().unwrap().chunks[0].0;
        let free = v.free_blocks();
        let base = v.into_device();

        for damaged in [chunk, index] {
            let mut device = MemDevice { blocks: base.blocks.clone(), writes_left: None };
            device.blocks[damaged as usize][7] ^= 0x10;
            let mut v = Volume::mount(device).unwrap();
            assert!(v.map.is_none(), "not believed");
            assert_eq!(v.free_blocks(), free, "the walk finds the same");
            says_checksum(v.read_free_map(), damaged);
            v.map = None;
            // The next commit writes a whole new map, believed again.
            v.put("g", b"two").unwrap();
            let mut v = remount(v);
            assert!(v.map.is_some());
            assert_eq!(read(&mut v, "f"), b"one");
        }
    }

    #[test]
    fn a_superblock_whose_version_8_part_is_damaged_is_passed_over() {
        let mut v = checked();
        v.put("f", b"one").unwrap();
        v.put("f", b"two").unwrap();
        let live = v.slot;
        let mut device = v.into_device();
        // A byte of the 36 more, past the old superblock's.
        device.blocks[live as usize][crate::format::SUPER_SIZE + 3] ^= 1;
        assert!(Super::parse(&device.blocks[live as usize]).is_valid(), "the old 36 bytes still hold");
        let mut v = Volume::mount(device).unwrap();
        assert_ne!(v.slot, live);
        assert_eq!(read(&mut v, "f"), b"one", "the slot before it");
    }

    #[test]
    fn a_power_cut_while_raising_to_8_leaves_a_volume_that_mounts() {
        let mut v = mapped();
        v.put("keep", &pattern(2 * BLOCK_SIZE, 1)).unwrap();
        v.make_directory("d").unwrap();
        v.put("d/f", b"x").unwrap();
        let base = v.into_device();
        let mut changed = pattern(2 * BLOCK_SIZE, 1);
        changed[3..5].copy_from_slice(b"!!");
        let mut cuts = 0;
        for writes in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes) };
            let mut v = Volume::mount(device).unwrap();
            let done = v.allow_checksums().is_ok() && v.put("new", b"eight").is_ok() && v.write_at("keep", 3, b"!!").is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let versions = slot_versions(&device);
            let mut v = Volume::mount(device).expect("volume must always mount");
            let at = format!("after {writes} writes");
            let keep = read(&mut v, "keep");
            assert!(keep == pattern(2 * BLOCK_SIZE, 1) || keep == changed, "{at}");
            assert_eq!(read(&mut v, "d/f"), b"x", "{at}");
            if v.lookup("new").is_ok() {
                assert_eq!(versions, [VERSION_CHECKSUMS, VERSION_CHECKSUMS], "{at}");
            }
            if done {
                assert_eq!(keep, changed);
                break;
            }
            cuts += 1;
        }
        assert!(cuts > 5, "only {cuts} cuts");
    }

    #[test]
    fn a_power_cut_during_a_nested_change_at_version_8_leaves_old_or_new_state() {
        let mut v = checked();
        v.make_directory("docs").unwrap();
        v.make_directory("docs/notes").unwrap();
        v.put("docs/notes/old", b"before").unwrap();
        v.put("big", &pattern((INODE8_POINTERS + 3) * BLOCK_SIZE, 2)).unwrap();
        let base = v.into_device();
        let mut cuts = 0;
        for writes in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes) };
            let mut v = Volume::mount(device).unwrap();
            let first = v.put("docs/notes/old", b"after").is_ok();
            let second = first && v.write_at("big", 7, b"seven").is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let mut v = Volume::mount(device).expect("volume must always mount");
            let at = format!("after {writes} writes");
            assert_eq!(read(&mut v, "docs/notes/old"), if first { &b"after"[..] } else { &b"before"[..] }, "{at}");
            let big = read(&mut v, "big");
            assert_eq!(&big[7..12] == b"seven", second, "{at}");
            if second {
                break;
            }
            cuts += 1;
        }
        assert!(cuts > 8, "only {cuts} cuts");
    }

    #[test]
    fn held_changes_at_version_8_are_one_commit_and_the_same_tree() {
        let make = || {
            let mut v = checked();
            v.put("old", b"before").unwrap();
            v.put("gone", b"soon").unwrap();
            v
        };
        let mut held = make();
        let generation = held.superblock().generation;
        held.hold();
        some_changes(&mut held);
        assert_eq!(read(&mut held, "new"), b"written", "the pending tree reads, its checks with it");
        held.commit_held().unwrap();
        assert_eq!(held.superblock().generation, generation + 1);
        let mut one_by_one = make();
        some_changes(&mut one_by_one);
        let mut held = remount(held);
        for path in ["new", "old", "moved"] {
            assert_eq!(read(&mut held, path), read(&mut one_by_one, path), "{path}");
        }
        assert_eq!(held.free_blocks(), one_by_one.free_blocks());
    }

    #[test]
    fn many_changes_at_version_8_keep_the_map_and_the_checks_true() {
        // As on version 7: the test build checks the map against a walk -
        // which reads every directory, inode and index block through its
        // check - at every commit and every mount.
        let mut v = checked();
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        v.make_directory("d").unwrap();
        let mut expected = alloc::collections::BTreeMap::new();
        for round in 0..300 {
            let name = format!("{}f{}", if next(2) == 0 { "d/" } else { "" }, next(30));
            match next(5) {
                0 | 1 => {
                    let data = vec![round as u8; next(3 * BLOCK_SIZE as u64) as usize];
                    v.put(&name, &data).unwrap();
                    expected.insert(name, data);
                }
                2 => {
                    if let Some(data) = expected.get_mut(&name) {
                        let at = next(2 * BLOCK_SIZE as u64) as usize;
                        v.write_at(&name, at as u64, b"in the middle").unwrap();
                        if data.len() < at + 13 {
                            data.resize(at + 13, 0);
                        }
                        data[at..at + 13].copy_from_slice(b"in the middle");
                    }
                }
                3 => {
                    if expected.remove(&name).is_some() {
                        v.delete(&name).unwrap();
                    }
                }
                _ => {
                    let to = format!("d/r{}", next(30));
                    if expected.contains_key(&name) && name != to {
                        v.rename(&name, &to).unwrap();
                        let data = expected.remove(&name).unwrap();
                        expected.insert(to, data);
                    }
                }
            }
            if round % 50 == 49 {
                v = remount(v);
                assert!(v.map.is_some());
                for (path, data) in &expected {
                    assert_eq!(&read(&mut v, path), data, "{path}");
                }
            }
        }
    }

    #[test]
    fn a_directory_keeps_its_metadata_and_a_file_gets_its_own() {
        let mut v = checked();
        v.make_directory("d").unwrap();
        let first = v.lookup("d").unwrap().inode;
        let DirMeta { meta, modified, .. } = dir_meta(&v.read(first).unwrap()).unwrap();
        assert_eq!(meta.mode, MODE_DIR);
        assert!(modified >= 5000 && meta.changed == modified, "made now: {meta:?} {modified}");
        // Written again, and hashed: the same metadata, now in the index,
        // modified when the last name came.
        v.put("d/f", b"x").unwrap();
        for n in 0..300 {
            v.create(&format!("d/n{n}")).unwrap();
        }
        assert!(is_hashed(&mut v, "d"));
        let first = v.lookup("d").unwrap().inode;
        assert_eq!(magic_of(&mut v, first), HASH_MAGIC8);
        let DirMeta { meta: after, modified: later, .. } = dir_meta(&v.read(first).unwrap()).unwrap();
        assert_eq!(after, Meta { changed: later, ..meta });
        assert!(later > modified);
        // A file in it written again: no name came or went - the same.
        v.put("d/f", b"y").unwrap();
        let first = v.lookup("d").unwrap().inode;
        assert_eq!(dir_meta(&v.read(first).unwrap()), Some(DirMeta::new(after, later)));

        // A file's inode: a file's mode, changed when written.
        let inode = inode_of(&mut v, "d/f");
        assert_eq!((inode.meta.mode, inode.meta.changed), (MODE_FILE, inode.time));
        // An inode written again keeps the owner, group and mode of the
        // one it replaces (no call sets them yet: set here by hand).
        let mut old = inode.clone();
        old.meta = Meta { owner: 7, group: 8, mode: 0o600, changed: 1, accessed: 2, key: 0 };
        let blocks = v.file_blocks(&old).unwrap();
        let new = v.write_inode(1, TYPE_FILE, blocks, Some(&old)).unwrap();
        let again = v.read_inode(new).unwrap();
        assert_eq!((again.meta.owner, again.meta.group, again.meta.mode, again.meta.accessed), (7, 8, 0o600, 2));
        assert_eq!(again.meta.changed, again.time);
        assert!(again.time > inode.time);
    }

    #[test]
    fn a_symbolic_link_in_the_tree_is_walked_past() {
        // No call makes one yet: made here by hand, as a later one will.
        let mut v = checked();
        let free = v.free_blocks();
        v.put("f", b"file").unwrap();
        let link = Inode::symlink(b"f", Meta::new(MODE_SYMLINK), 1, 2);
        let inode = v.write_new(&link.to_block()).unwrap();
        let entry = DirEntry::new("link", inode.0, 1, TYPE_SYMLINK).checked(inode.1);
        let root = v.rewrite_path(&[], "link", Some(entry)).unwrap();
        v.commit(root).unwrap();
        // Mounting walks it (the test build compares the map with the walk).
        let mut v = remount(v);
        assert_eq!(v.lookup("link").unwrap().kind, TYPE_SYMLINK);
        let found = inode_of(&mut v, "link");
        assert_eq!(found.target, b"f");
        v.delete("link").unwrap();
        v.delete("f").unwrap();
        assert_eq!(v.free_blocks(), free);
    }

    #[test]
    fn a_hashed_directory_of_more_buckets_than_version_8_holds_is_hashed_again() {
        // Version 7's index holds 512 buckets, version 8's 256. Reaching
        // 512 takes tens of thousands of names: made here directly.
        let mut v = mapped();
        let mut entries = Vec::new();
        for n in 0..20 {
            let inode = v.write_inode(0, TYPE_FILE, Vec::new(), None).unwrap();
            entries.push(DirEntry::new(&format!("n{n}"), inode.0, 0, TYPE_FILE));
        }
        let index = v.write_hashed(entries, HASH_BUCKETS_MAX, None).unwrap();
        let root = v.rewrite_path(&[], "h", Some(DirEntry::new("h", index.0, 0, TYPE_DIR))).unwrap();
        v.commit(root).unwrap();
        let h = v.lookup("h").unwrap();
        assert_eq!(v.hashed_index((h.inode, h.check)).unwrap().unwrap().len(), HASH_BUCKETS_MAX);
        v.allow_checksums().unwrap();
        v.create("h/one-more").unwrap();
        let mut v = remount(v);
        let h = v.lookup("h").unwrap();
        assert_eq!(magic_of(&mut v, h.inode), HASH_MAGIC8);
        assert_eq!(v.hashed_index((h.inode, h.check)).unwrap().unwrap().len(), HASH_BUCKETS_MIN);
        assert_eq!(v.list_in("h").unwrap().len(), 21);
        assert!(v.lookup("h/n13").is_ok() && v.lookup("h/one-more").is_ok());
    }

    /// A disk in memory that counts the blocks read from it.
    struct Counting {
        inner: MemDevice,
        reads: usize,
    }

    impl BlockDevice for Counting {
        fn read_block(&mut self, number: u32, buffer: &mut Block) -> core::result::Result<(), DeviceError> {
            self.reads += 1;
            self.inner.read_block(number, buffer)
        }
        fn write_block(&mut self, number: u32, buffer: &Block) -> core::result::Result<(), DeviceError> {
            self.inner.write_block(number, buffer)
        }
        fn flush(&mut self) -> core::result::Result<(), DeviceError> {
            self.inner.flush()
        }
    }

    #[test]
    fn the_first_write_at_version_8_to_an_old_big_file_reads_only_what_it_changes() {
        // times.c on TheTaaJ (J74): 18 bytes written into a 300 MiB file
        // put by the host's tool, on a volume raised to 8 at mount, read
        // all 77,000 of its data blocks to sum them - longer than init
        // lets the file service go unanswered, and the write failed. The
        // same here, smaller: a file of an older layout, raised, written.
        let mut device = Counting { inner: MemDevice::new(BIG_TOTAL), reads: 0 };
        format(&mut device, BIG_TOTAL).unwrap();
        let mut v = Volume::mount(device).unwrap();
        let blocks = 2500;
        let mut data = pattern(blocks * BLOCK_SIZE, 3);
        v.put("big", &data).unwrap();
        v.set_clock(clock_at_5000);
        v.allow_times().unwrap();
        v.allow_free_map().unwrap();
        v.allow_checksums().unwrap();
        let at = 2000 * BLOCK_SIZE + 100;
        v.device.reads = 0;
        v.write_at("big", at as u64, b"written at version 8").unwrap();
        // Its three index blocks, the block written into, the root - and
        // in the test build the walks that check the free map, which read
        // directories, inodes and index blocks, never data.
        assert!(v.device.reads < 100, "{} blocks read for one write", v.device.reads);
        data[at..at + 20].copy_from_slice(b"written at version 8");
        // Its old blocks are named unchecked (0), the new one checked.
        let inode = inode_of_counting(&mut v, "big");
        assert_eq!(inode.depth, 1);
        let all = v.file_blocks(&inode).unwrap();
        assert_eq!(all[0].1, 0, "an old block: its check not known");
        assert_eq!(all[2000].1, block_check(&v.read(all[2000].0).unwrap()), "the block written: checked");
        let mut v = Volume::mount(v.into_device()).unwrap();
        let file = v.lookup("big").unwrap();
        assert_eq!(v.read_all(&file).unwrap(), data);
    }

    fn inode_of_counting(v: &mut Volume<Counting>, path: &str) -> Inode {
        let file = v.lookup(path).unwrap();
        v.read_inode((file.inode, file.check)).unwrap()
    }

    // ---- 64-bit sizes (version 8, J75) ---------------------------------

    /// A disk that keeps only the blocks written to it that are not all
    /// zeros: a volume of many gigabytes, in a few megabytes of memory.
    struct Sparse {
        blocks: alloc::collections::BTreeMap<u32, Block>,
        total: u32,
    }

    impl BlockDevice for Sparse {
        fn read_block(&mut self, number: u32, buffer: &mut Block) -> core::result::Result<(), DeviceError> {
            if number >= self.total {
                return Err(DeviceError::new("past the end"));
            }
            *buffer = self.blocks.get(&number).copied().unwrap_or_else(empty_block);
            Ok(())
        }
        fn write_block(&mut self, number: u32, buffer: &Block) -> core::result::Result<(), DeviceError> {
            if number >= self.total {
                return Err(DeviceError::new("past the end"));
            }
            if buffer.iter().all(|&b| b == 0) {
                self.blocks.remove(&number);
            } else {
                self.blocks.insert(number, *buffer);
            }
            Ok(())
        }
        fn flush(&mut self) -> core::result::Result<(), DeviceError> {
            Ok(())
        }
    }

    #[test]
    fn a_volume_of_8_gib_holds_a_file_past_4_gib() {
        // 8 GiB: twice what a volume of version 7 may be, made straight
        // as version 8.
        let total = 2 << 20;
        assert!(total > MAX_BLOCKS);
        let mut device = Sparse { blocks: Default::default(), total };
        assert!(matches!(format(&mut device, total), Err(Error::BadSize)), "not as version 1");
        assert!(matches!(format8(&mut device, MAX_BLOCKS8 + 1), Err(Error::BadSize)));
        format8(&mut device, total).unwrap();
        let mut v = Volume::mount(device).unwrap();
        assert_eq!((v.superblock().version, v.lowest), (VERSION_CHECKSUMS, VERSION_CHECKSUMS));
        assert_eq!(v.free_blocks(), total - 3);
        assert_eq!(v.max_file_size(), u64::from(total) * BLOCK_SIZE as u64);
        let free = v.free_blocks();
        let far: u64 = 5 << 30;
        v.create("huge").unwrap();
        assert_eq!(v.write_at("huge", far, b"past 4 GiB").unwrap(), 10);
        // A hole before it: a data block, an inode, a few index blocks -
        // and the free map's index and chunks, the directory.
        assert!(free - v.free_blocks() < 80, "{} blocks for a sparse file", free - v.free_blocks());
        let mut v = remount_sparse(v);
        let file = v.lookup("huge").unwrap();
        assert_eq!(file.size, far + 10);
        let mut buffer = [0xAAu8; 14];
        assert_eq!(v.read_at(&file, far - 4, &mut buffer).unwrap(), 14);
        assert_eq!(&buffer, b"\0\0\0\0past 4 GiB");
        assert_eq!(v.read_at(&file, 3 << 30, &mut buffer).unwrap(), 14);
        assert_eq!(buffer, [0; 14], "the hole reads as zeros");
        assert_eq!(v.read_at(&file, far + 10, &mut buffer).unwrap(), 0, "nothing past its end");
        let inode = inode_of_sparse(&mut v, "huge");
        assert_eq!(inode.depth, 2);
        // Made in one go, at an offset, and cut and grown.
        v.put_at("made", (4 << 30) + 1, b"x").unwrap();
        assert_eq!(v.lookup("made").unwrap().size, (4 << 30) + 2);
        v.truncate("huge", far + 4).unwrap();
        v.truncate("huge", far + 8).unwrap();
        let file = v.lookup("huge").unwrap();
        assert_eq!(v.read_at(&file, far, &mut buffer).unwrap(), 8);
        assert_eq!(&buffer[..8], b"past\0\0\0\0", "cut, then grown: zeros, not the old bytes");
        v.delete("huge").unwrap();
        v.delete("made").unwrap();
        let used_by_map = free - v.free_blocks();
        assert!(used_by_map < 70, "only the map's blocks remain: {used_by_map}");
        // Past the volume, or two levels of index: too big.
        assert!(matches!(v.put_at("x", u64::from(total) * BLOCK_SIZE as u64, b"x"), Err(Error::TooBig)));
    }

    fn remount_sparse(v: Volume<Sparse>) -> Volume<Sparse> {
        Volume::mount(v.into_device()).unwrap()
    }

    fn inode_of_sparse(v: &mut Volume<Sparse>, path: &str) -> Inode {
        let file = v.lookup(path).unwrap();
        v.read_inode((file.inode, file.check)).unwrap()
    }

    #[test]
    fn below_version_8_a_file_stays_under_4_gib() {
        let mut v = mapped();
        v.create("f").unwrap();
        assert_eq!(v.max_file_size(), MAX_FILE_SIZE as u64);
        assert!(matches!(v.write_at("f", 1 << 32, b"x"), Err(Error::TooBig)));
        assert!(matches!(v.write_at("f", MAX_FILE_SIZE as u64 - 1, b"xy"), Err(Error::TooBig)));
        assert!(matches!(v.put_at("g", 1 << 32, b""), Err(Error::TooBig)));
        assert!(matches!(v.truncate("f", MAX_FILE_SIZE as u64 + 1), Err(Error::TooBig)));
        assert!(v.lookup("g").is_err());
        // A gap there is real blocks of zeros, as older code reads it.
        let free = v.free_blocks();
        v.write_at("f", 3 * BLOCK_SIZE as u64, b"end").unwrap();
        assert_eq!(free - v.free_blocks(), 4, "three zero blocks and the one written (a new inode for the old)");
        // At version 8, on a volume of 16 MiB: no further than the volume.
        let mut v = checked();
        v.create("f").unwrap();
        assert!(matches!(v.write_at("f", 16 << 20, b"x"), Err(Error::TooBig)));
        v.write_at("f", (16 << 20) - 1, b"x").unwrap();
        assert_eq!(v.lookup("f").unwrap().size, 16 << 20);
    }

    #[test]
    fn truncate_cuts_and_grows_in_one_commit() {
        for eight in [false, true] {
            let mut v = if eight { checked() } else { fresh_big() };
            let data = pattern(5 * BLOCK_SIZE + 300, 4);
            v.put("f", &data).unwrap();
            let free = v.free_blocks();
            let generation = v.superblock().generation;
            v.truncate("f", 2 * BLOCK_SIZE as u64 + 10).unwrap();
            assert_eq!(v.superblock().generation, generation + 1);
            assert_eq!(contents(&mut v, "f"), &data[..2 * BLOCK_SIZE + 10]);
            assert!(v.free_blocks() > free, "the blocks cut off are free");
            v.truncate("f", 4 * BLOCK_SIZE as u64).unwrap();
            let mut expected = data[..2 * BLOCK_SIZE + 10].to_vec();
            expected.resize(4 * BLOCK_SIZE, 0);
            let mut v = remount(v);
            assert_eq!(contents(&mut v, "f"), expected, "grown with zeros, version 8: {eight}");
            v.truncate("f", 0).unwrap();
            assert_eq!(v.lookup("f").unwrap().size, 0);
            assert!(matches!(v.truncate("nothing", 3), Err(Error::NotFound)));
            v.make_directory("d").unwrap();
            assert!(matches!(v.truncate("d", 3), Err(Error::IsDirectory)));
        }
    }

    #[test]
    fn a_gap_at_version_8_is_a_hole() {
        let mut v = checked();
        v.create("f").unwrap();
        let free = v.free_blocks();
        v.write_at("f", 100 * BLOCK_SIZE as u64, b"end").unwrap();
        assert_eq!(free - v.free_blocks(), 1, "the block written (a new inode for the old): no zeros");
        // Written into the hole later: just that block.
        v.write_at("f", 50 * BLOCK_SIZE as u64 + 5, b"middle").unwrap();
        let data = contents(&mut v, "f");
        assert_eq!(data.len(), 100 * BLOCK_SIZE + 3);
        assert_eq!(&data[50 * BLOCK_SIZE + 5..50 * BLOCK_SIZE + 11], b"middle");
        assert!(data[..50 * BLOCK_SIZE + 5].iter().all(|&b| b == 0));
        assert_eq!(&data[100 * BLOCK_SIZE..], b"end");
        v.delete("f").unwrap();
        assert_eq!(remount(v).free_blocks(), free + 1, "the inode of the empty file too");
    }

    #[test]
    fn a_rename_within_a_hashed_directory_can_be_found() {
        // The entry renamed in place stayed in the bucket of its old name
        // (J72's hashing, version 7 too): found by listing, not by name.
        for eight in [false, true] {
            let mut v = if eight { checked() } else { mapped() };
            v.make_directory("h").unwrap();
            for n in 0..500 {
                v.put(&format!("h/n{n}"), &[n as u8]).unwrap();
            }
            assert!(is_hashed(&mut v, "h"));
            for n in 0..40 {
                v.rename(&format!("h/n{n}"), &format!("h/renamed-{n}")).unwrap();
            }
            let mut v = remount(v);
            for n in 0..40 {
                assert_eq!(read(&mut v, &format!("h/renamed-{n}")), [n as u8], "version 8: {eight}");
                assert!(v.lookup(&format!("h/n{n}")).is_err());
            }
            assert_eq!(v.list_in("h").unwrap().len(), 500);
        }
    }

    // ---- metadata (version 8, J76) --------------------------------------

    #[test]
    fn metadata_says_what_a_path_is() {
        let mut v = checked();
        v.put("f", &pattern(3 * BLOCK_SIZE + 1, 1)).unwrap();
        v.make_directory("d").unwrap();
        let f = v.metadata("f").unwrap();
        let inode = inode_of(&mut v, "f");
        assert_eq!((f.kind, f.size, f.mode, f.owner, f.group, f.links), (TYPE_FILE, 3 * BLOCK_SIZE as u64 + 1, MODE_FILE, 0, 0, 1));
        assert_eq!((f.modified, f.changed, f.accessed, f.stamp), (inode.time, inode.time, inode.time, inode.stamp));
        let d = v.metadata("d").unwrap();
        assert_eq!((d.kind, d.size, d.mode, d.links), (TYPE_DIR, 0, MODE_DIR, 2));
        assert!(d.modified >= 5000 && d.changed == d.modified);
        let root = v.metadata("/").unwrap();
        assert_eq!((root.kind, root.mode), (TYPE_DIR, MODE_DIR));
        assert!(root.modified >= d.modified, "d came into it");
        assert!(matches!(v.metadata("nothing"), Err(Error::NotFound)));
        assert!(matches!(v.metadata("f/x"), Err(Error::NotDirectory)));
    }

    #[test]
    fn metadata_of_older_layouts_has_defaults() {
        let mut v = fresh_big();
        v.put("plain", b"x").unwrap();
        v.make_directory("d").unwrap();
        let plain = v.metadata("plain").unwrap();
        assert_eq!((plain.mode, plain.owner, plain.modified, plain.stamp), (MODE_FILE, 0, 0, 0));
        assert_eq!(v.metadata("d").unwrap().mode, MODE_DIR);
        v.set_clock(clock_at_5000);
        v.allow_times().unwrap();
        v.put("timed", b"y").unwrap();
        let timed = v.metadata("timed").unwrap();
        assert_eq!((timed.modified, timed.changed, timed.accessed), (5000, 5000, 5000));
        assert_eq!(v.superblock().version, VERSION_TIMES, "reading metadata raises nothing");
    }

    #[test]
    fn setting_metadata_is_one_commit_and_survives_everything() {
        let mut v = mapped();
        let data = pattern(2 * BLOCK_SIZE, 2);
        v.put("f", &data).unwrap();
        v.make_directory("d").unwrap();
        v.put("d/inner", b"in").unwrap();
        // Below version 8: raised first, as allow_checksums does.
        v.set_mode("f", 0o10600).unwrap();
        assert_eq!(v.superblock().version, VERSION_CHECKSUMS);
        let generation = v.superblock().generation;
        v.set_owner("f", 1000, 100).unwrap();
        assert_eq!(v.superblock().generation, generation + 1, "one commit");
        let before = v.metadata("f").unwrap();
        assert_eq!((before.mode, before.owner, before.group), (0o600, 1000, 100), "only the permission bits");
        assert!(before.changed > before.modified, "changed now, not modified");
        v.set_mode("d", 0o700).unwrap();
        v.set_owner("/", 5, 6).unwrap();
        v.set_times("d/inner", Some(1_000), Some(2_000)).unwrap();
        let inner = v.metadata("d/inner").unwrap();
        assert_eq!((inner.accessed, inner.modified), (1_000, 2_000));
        assert!(inner.changed > 2_000);
        v.set_times("d/inner", None, Some(3_000)).unwrap();
        assert_eq!(v.metadata("d/inner").unwrap().accessed, 1_000, "what is not given stays");
        let d = v.metadata("d").unwrap();
        // Other changes: the parent rewritten, a rename, a write, a move.
        v.put("d/another", b"a").unwrap();
        v.rename("f", "g").unwrap();
        v.write_at("g", 5, b"written").unwrap();
        v.rename("d", "e").unwrap();
        let mut v = remount(v);
        let g = v.metadata("g").unwrap();
        assert_eq!((g.mode, g.owner, g.group), (0o600, 1000, 100));
        assert!(g.modified > before.modified, "written");
        let e = v.metadata("e").unwrap();
        assert_eq!(e.mode, 0o700);
        assert!(e.modified > d.modified, "a name came into it");
        assert_eq!(v.metadata("/").unwrap().owner, 5);
        assert_eq!(v.metadata("/").unwrap().mode, MODE_DIR);
        assert_eq!(v.metadata("e/inner").unwrap().accessed, 1_000);
        assert_eq!(read(&mut v, "e/inner"), b"in");
        assert!(matches!(v.set_mode("nothing", 0o777), Err(Error::NotFound)));
    }

    /// A clock that moves on a microsecond each time it is read.
    fn ticking() -> u64 {
        static NOW: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(1_000_000);
        NOW.fetch_add(1000, core::sync::atomic::Ordering::Relaxed)
    }

    #[test]
    fn metadata_on_a_hashed_directory_and_an_older_one() {
        let mut v = mapped();
        v.set_clock(ticking);
        v.make_directory("h").unwrap();
        for n in 0..500 {
            v.create(&format!("h/n{n}")).unwrap();
        }
        v.make_directory("old").unwrap();
        v.put("old/f", b"old").unwrap();
        v.put("big", &pattern((TIMED_BLOCKS + 3) * BLOCK_SIZE, 5)).unwrap();
        assert!(is_hashed(&mut v, "h"));
        // A JAH index of version 7, a chain of JAF blocks, an old inode
        // with index blocks: each written again in version 8's layout.
        v.set_mode("h", 0o711).unwrap();
        v.set_mode("old", 0o750).unwrap();
        v.set_owner("big", 9, 9).unwrap();
        let mut v = remount(v);
        v.set_clock(ticking);
        assert_eq!(v.metadata("h").unwrap().mode, 0o711);
        let h = v.lookup("h").unwrap().inode;
        assert_eq!(magic_of(&mut v, h), HASH_MAGIC8);
        assert_eq!(v.list_in("h").unwrap().len(), 500);
        assert_eq!(v.metadata("old").unwrap().mode, 0o750);
        assert_eq!(read(&mut v, "old/f"), b"old");
        assert_eq!(v.metadata("big").unwrap().owner, 9);
        assert_eq!(read(&mut v, "big"), pattern((TIMED_BLOCKS + 3) * BLOCK_SIZE, 5));
        // A directory's times move with the names in it, not with what is
        // below them.
        let before = v.metadata("h").unwrap();
        v.put("h/n7", b"rewritten").unwrap();
        assert_eq!(v.metadata("h").unwrap(), before, "a file in it written");
        v.rename("h/n8", "h/eight").unwrap();
        let renamed = v.metadata("h").unwrap();
        assert!(renamed.modified > before.modified && renamed.changed == renamed.modified);
        v.delete("h/n9").unwrap();
        assert!(v.metadata("h").unwrap().modified > renamed.modified);
    }

    #[test]
    fn access_times_are_kept_only_when_asked() {
        let mut v = checked();
        v.make_directory("d").unwrap();
        v.put("d/f", b"read me").unwrap();
        let written = v.metadata("d/f").unwrap();
        let generation = v.superblock().generation;
        assert_eq!(read(&mut v, "d/f"), b"read me");
        assert_eq!(v.superblock().generation, generation, "a read writes nothing");
        assert_eq!(v.metadata("d/f").unwrap(), written);
        v.keep_access_times(true);
        assert_eq!(read(&mut v, "d/f"), b"read me");
        assert_eq!(v.superblock().generation, generation + 1, "a read is a commit");
        let read_now = v.metadata("d/f").unwrap();
        assert!(read_now.accessed > written.modified);
        assert_eq!((read_now.modified, read_now.changed), (written.modified, written.changed), "reading changes nothing else");
        // Held: with the rest.
        v.hold();
        for _ in 0..3 {
            read(&mut v, "d/f");
        }
        v.commit_held().unwrap();
        assert_eq!(v.superblock().generation, generation + 2);
        let mut v = remount(v);
        assert!(v.metadata("d/f").unwrap().accessed > read_now.accessed);
    }

    // ---- symbolic links (version 8, half of J77) ------------------------

    #[test]
    fn a_symbolic_link_is_a_name_of_its_own_kind() {
        let mut v = mapped();
        v.make_directory("d").unwrap();
        v.put("d/f", b"the file").unwrap();
        let free = v.free_blocks();
        // Version 8's: raised first.
        v.symlink("link", b"d/f").unwrap();
        assert_eq!(v.superblock().version, VERSION_CHECKSUMS);
        v.symlink("d/up", b"../link").unwrap();
        v.symlink("dir-link", b"/d").unwrap();
        let long = vec![b'x'; SYMLINK_MAX];
        v.symlink("longest", &long).unwrap();
        let mut v = remount(v);
        assert_eq!(v.read_link("link").unwrap(), b"d/f");
        assert_eq!(v.read_link("d/up").unwrap(), b"../link");
        assert_eq!(v.read_link("longest").unwrap(), long);
        let link = v.lookup("link").unwrap();
        assert_eq!((link.kind, link.size), (TYPE_SYMLINK, 3));
        assert_eq!(names(&mut v, "d"), ["f", "up"]);
        assert!(v.list().unwrap().iter().any(|f| f.name == "dir-link" && f.kind == TYPE_SYMLINK));
        let meta = v.metadata("link").unwrap();
        assert_eq!((meta.kind, meta.size, meta.mode, meta.links), (TYPE_SYMLINK, 3, MODE_SYMLINK, 1));
        // Not followed: not a directory to go through, no data.
        assert!(matches!(v.lookup("dir-link/f"), Err(Error::NotDirectory)));
        assert!(matches!(v.put("dir-link/new", b""), Err(Error::NotDirectory)));
        assert!(matches!(v.read_at(&link, 0, &mut [0u8; 4]), Err(Error::IsLink)));
        assert!(matches!(v.write_at("link", 0, b"x"), Err(Error::IsLink)));
        assert!(matches!(v.put("link", b"x"), Err(Error::IsLink)));
        assert!(matches!(v.truncate("link", 0), Err(Error::IsLink)));
        assert!(matches!(v.touch("link"), Err(Error::IsLink)));
        assert!(matches!(v.read_link("d/f"), Err(Error::NotLink)));
        assert!(matches!(v.read_link("d"), Err(Error::NotLink)));
        assert!(matches!(v.read_link("nothing"), Err(Error::NotFound)));
        // Refused: there already, empty, too long.
        assert!(matches!(v.symlink("link", b"x"), Err(Error::Exists)));
        assert!(matches!(v.symlink("d/f", b"x"), Err(Error::Exists)));
        assert!(matches!(v.symlink("empty", b""), Err(Error::Name)));
        assert!(matches!(v.symlink("long", &[b'y'; SYMLINK_MAX + 1]), Err(Error::TooBig)));
        // Metadata, renames and removal work on the link itself.
        v.set_mode("link", 0o755).unwrap();
        v.set_owner("link", 3, 4).unwrap();
        v.rename("link", "d/moved").unwrap();
        v.rename("d/moved", "renamed").unwrap();
        v.put("over", b"a file").unwrap();
        v.rename("over", "longest").unwrap();
        assert_eq!(read(&mut v, "longest"), b"a file", "a file renamed onto a link replaces it");
        let mut v = remount(v);
        let meta = v.metadata("renamed").unwrap();
        assert_eq!((meta.mode, meta.owner, meta.group), (0o755, 3, 4));
        assert_eq!(v.read_link("renamed").unwrap(), b"d/f");
        assert_eq!(read(&mut v, "d/f"), b"the file", "what it names is untouched");
        for path in ["renamed", "d/up", "dir-link", "longest"] {
            v.delete(path).unwrap();
        }
        assert_eq!(v.free_blocks(), free, "every block back (the map's own count the same)");
    }

    // ---- sockets' nodes (version 25, unix-named-1) ---------------------

    #[test]
    fn a_socket_is_a_node_of_its_own_kind_and_raises_the_volume_only_when_made() {
        let mut v = mapped();
        v.make_directory("run").unwrap();
        v.put("run/file", b"bytes").unwrap();
        let before = v.superblock().version;
        assert!(before < VERSION_SOCKETS, "a volume with no socket stays as it was");
        v.make_socket("run/s", 0o751).unwrap();
        assert_eq!(v.superblock().version, VERSION_SOCKETS, "the first one raises it");
        v.make_socket("t", 0o600).unwrap();
        let mut v = remount(v);
        let node = v.lookup("run/s").unwrap();
        assert_eq!((node.kind, node.size), (TYPE_SOCKET, 0));
        let meta = v.metadata("run/s").unwrap();
        assert_eq!((meta.kind, meta.size, meta.mode, meta.links), (TYPE_SOCKET, 0, 0o751, 1));
        assert!(v.list().unwrap().iter().any(|f| f.name == "t" && f.kind == TYPE_SOCKET));
        // A name taken, by a file or a socket: Exists (bind: EADDRINUSE).
        assert!(matches!(v.make_socket("run/s", 0o700), Err(Error::Exists)));
        assert!(matches!(v.make_socket("run/file", 0o700), Err(Error::Exists)));
        assert!(matches!(v.make_socket("nowhere/s", 0o700), Err(Error::NotFound)));
        // No bytes: not read, written, cut or replaced by a file.
        assert!(matches!(v.read_at(&node, 0, &mut [0u8; 4]), Err(Error::IsSocket)));
        assert!(matches!(v.write_at("run/s", 0, b"x"), Err(Error::IsSocket)));
        assert!(matches!(v.put("run/s", b"x"), Err(Error::IsSocket)));
        assert!(matches!(v.truncate("run/s", 0), Err(Error::IsSocket)));
        assert!(matches!(v.touch("run/s"), Err(Error::IsSocket)));
        assert!(matches!(v.lookup("run/s/under"), Err(Error::NotDirectory)));
        // Metadata, a rename and removal work on the node, and keep its
        // stamp - the file service's identity for it (unix-named-2); a
        // second name is refused: its listener is kept by its one name.
        let made = v.lookup("run/s").unwrap();
        let stamp = v.stamp(&made).unwrap();
        v.set_mode("run/s", 0o700).unwrap();
        v.set_owner("run/s", 5, 6).unwrap();
        v.set_times("run/s", Some(11), Some(12)).unwrap();
        v.rename("run/s", "moved").unwrap();
        assert!(matches!(v.link("moved", "run/again"), Err(Error::IsSocket)));
        let mut v = clean(v);
        let meta = v.metadata("moved").unwrap();
        assert_eq!((meta.kind, meta.mode, meta.owner, meta.group, meta.links), (TYPE_SOCKET, 0o700, 5, 6, 1));
        let moved = v.lookup("moved").unwrap();
        assert_eq!(v.stamp(&moved).unwrap(), stamp, "the stamp it was made with, still");
        assert!(matches!(v.lookup("run/again"), Err(Error::NotFound)));
        v.put("over", b"a file").unwrap();
        v.rename("over", "t").unwrap();
        assert_eq!(read(&mut v, "t"), b"a file", "a file renamed onto a socket replaces it, as on Linux");
        for path in ["moved", "t"] {
            v.delete(path).unwrap();
        }
        let mut v = clean(v);
        assert_eq!(v.superblock().version, VERSION_SOCKETS, "raised for good");
        assert_eq!(read(&mut v, "run/file"), b"bytes");
        // The raise wrote the free map again: what is left is that, never
        // a socket's block.
        let report = crate::check::check(&mut v.into_device()).unwrap();
        assert!(report.problems.is_empty() && report.in_use > 0, "{:?}", report.problems);
    }

    #[test]
    fn a_socket_node_with_bytes_is_damage_a_check_finds() {
        let mut v = mapped();
        v.make_socket("s", 0o700).unwrap();
        v.make_socket("fine", 0o700).unwrap();
        // Forged as a bad writer would leave it: a socket's inode saying
        // 5 bytes, its entry agreeing.
        let (dirs, name) = split_leaf("s").unwrap();
        v.change(|v| {
            let inode = Inode::new8(5, TYPE_SOCKET, 0, 0, Vec::new(), Meta::new(0o700), v.next_stamp(), 1);
            let inode = v.write_meta(&inode.to_block())?;
            let entry = DirEntry::new(name, inode.0, 5, TYPE_SOCKET).checked(inode.1);
            let root = v.rewrite_path(&dirs, name, Some(entry))?;
            v.commit(root)
        })
        .unwrap();
        let report = crate::check::check(&mut v.into_device()).unwrap();
        assert_eq!(report.problems.len(), 1, "{:?}", report.problems);
        assert!(report.problems[0].what.contains("a socket of 5 bytes"), "{:?}", report.problems);
    }

    #[test]
    fn a_socket_counts_against_its_owners_quota_as_an_empty_file() {
        let mut v = mapped();
        v.make_socket("s", 0o700).unwrap();
        let entry = v.lookup("s").unwrap();
        let inode = v.read_inode((entry.inode, entry.check)).unwrap();
        assert_eq!(inode.charge(0), (0, 1), "its inode alone");
    }

    #[test]
    fn a_socket_its_owners_quota_refuses_leaves_the_version_as_it_was() {
        let mut v = mapped();
        v.put("f", b"x").unwrap();
        // Owner 0 at its limit of files: the one it has.
        v.set_quota(0, 0, 1).unwrap();
        let before = v.superblock().version;
        assert!(before < VERSION_SOCKETS);
        assert!(matches!(v.make_socket("s", 0o700), Err(Error::Quota(0))));
        assert_eq!(v.superblock().version, before, "refused before the raise");
        // A name taken, a directory not there: refused before it too.
        assert!(matches!(v.make_socket("f", 0o700), Err(Error::Exists)));
        assert!(v.make_socket("none/s", 0o700).is_err());
        assert_eq!(v.superblock().version, before, "a name taken, a directory missing");
        let mut v = remount(v);
        assert_eq!(v.superblock().version, before, "and on the disk");
        assert!(matches!(v.lookup("s"), Err(Error::NotFound)));
        // Room again: made, and raised.
        v.set_quota(0, 0, 2).unwrap();
        v.make_socket("s", 0o700).unwrap();
        assert_eq!(v.superblock().version, VERSION_SOCKETS);
    }

    /// Sockets' nodes made in one held group (the file service's J71
    /// groups, up to its GROUP_MAX requests) each have a stamp of their
    /// own (unix-named-2's second review): the stamp is a node's identity
    /// to the service, and two the same let a port bound for one be
    /// taken for the other once a roll back or a rename put it at the
    /// path. The held changes before a socket are committed first.
    #[test]
    fn sockets_made_in_one_held_group_each_have_a_stamp_of_their_own() {
        let mut v = mapped();
        v.make_socket("first", 0o700).unwrap();
        v.hold();
        v.make_socket("a", 0o700).unwrap();
        v.put("f", b"between").unwrap();
        v.make_socket("b", 0o700).unwrap();
        v.make_socket("c", 0o700).unwrap();
        v.commit_held().unwrap();
        let mut stamps: Vec<u64> = ["first", "a", "b", "c"].iter().map(|name| {
            let file = v.lookup(name).unwrap();
            v.stamp(&file).unwrap()
        }).collect();
        let kept = stamps.clone();
        stamps.sort_unstable();
        stamps.dedup();
        assert_eq!(stamps.len(), 4, "{kept:?}");
        // What the group held is all there, after a remount too.
        let mut v = remount(v);
        for name in ["first", "a", "b", "c", "f"] {
            v.lookup(name).unwrap();
        }
    }

    #[test]
    fn symbolic_links_in_a_hashed_directory() {
        let mut v = checked();
        v.make_directory("h").unwrap();
        for n in 0..400 {
            v.symlink(&format!("h/l{n}"), format!("target-{n}").as_bytes()).unwrap();
        }
        assert!(is_hashed(&mut v, "h"));
        let mut v = remount(v);
        for n in (0..400).step_by(37) {
            assert_eq!(v.read_link(&format!("h/l{n}")).unwrap(), format!("target-{n}").as_bytes());
        }
        assert_eq!(v.list_in("h").unwrap().len(), 400);
    }

    // ---- a file's data from the cache, not summed again (j115-files-1) -------

    #[test]
    fn a_file_read_again_from_the_cache_is_not_summed_and_damage_is_still_found() {
        let mut v = checked();
        // Three whole blocks (one run) and a piece of a fourth (read
        // whole into a block of its own).
        let data = pattern(3 * BLOCK_SIZE + 100, 7);
        v.put("f", &data).unwrap();
        let blocks = inode_of(&mut v, "f").blocks;
        let mut v = Volume::mount(crate::cache::Cache::with_data_share(v.into_device(), 64, 32)).unwrap();
        let file = v.lookup("f").unwrap();
        assert_eq!(v.read_all(&file).unwrap(), data);
        let saved = v.device().sums_saved();
        assert_eq!(v.read_all(&file).unwrap(), data);
        // The inode and all four blocks of data: nothing summed again.
        assert_eq!(v.device().sums_saved(), saved + 5);
        // Damage on the device, under the cache: still the bytes kept...
        for &number in &blocks[1..] {
            v.device_mut().device_mut().blocks[number as usize][100] ^= 0x40;
        }
        assert_eq!(v.read_all(&file).unwrap(), data);
        // ...and once let go, summed again from the device, and refused:
        // a block of the run, and the last block, read alone.
        v.device_mut().forget_cached();
        says_checksum(v.read_all(&file), blocks[1]);
        let mut piece = [0u8; 50];
        assert!(matches!(v.read_at(&file, (3 * BLOCK_SIZE) as u64, &mut piece), Err(Error::Checksum(n)) if n == blocks[3]));
    }

    // ---- damaged files can go -----------------------------------------

    #[test]
    fn a_damaged_file_can_be_removed_or_replaced() {
        let build = || {
            let mut v = checked();
            v.put("keep", b"safe").unwrap();
            v.put("inode", &pattern(5 * BLOCK_SIZE, 1)).unwrap();
            v.put("index", &pattern((INODE8_POINTERS + 5) * BLOCK_SIZE, 2)).unwrap();
            v.put("replaced", &pattern(3 * BLOCK_SIZE, 3)).unwrap();
            v.put("renamed-over", &pattern(3 * BLOCK_SIZE, 4)).unwrap();
            v.put("mover", b"moves").unwrap();
            v
        };
        let changes = |v: &mut Volume<MemDevice>| {
            v.delete("inode").unwrap();
            v.delete("index").unwrap();
            v.put("replaced", b"new contents").unwrap();
            v.rename("mover", "renamed-over").unwrap();
        };
        let mut healthy = build();
        changes(&mut healthy);

        let mut v = build();
        // Four files, each with a block that is not what was written: an
        // inode, an index block, an inode, an inode.
        let damaged = [
            v.lookup("inode").unwrap().inode,
            inode_of(&mut v, "index").blocks[0],
            v.lookup("replaced").unwrap().inode,
            v.lookup("renamed-over").unwrap().inode,
        ];
        for &block in &damaged {
            flip(&mut v, block);
        }
        let file = v.lookup("inode").unwrap();
        assert!(matches!(v.read_all(&file), Err(Error::Checksum(_))));
        // A change that fails on the volume keeps the map whole: nothing
        // is lost, nothing given out twice (a walk would stop at the
        // damage).
        let free = v.free_blocks();
        assert!(matches!(v.put("too-big", &vec![1u8; (free as usize + 1) * BLOCK_SIZE]), Err(Error::Full)));
        assert_eq!(v.free_blocks(), free);
        // Each change commits.
        changes(&mut v);
        let mut v = remount(v);
        assert_eq!(read(&mut v, "keep"), b"safe");
        assert_eq!(read(&mut v, "replaced"), b"new contents");
        assert_eq!(read(&mut v, "renamed-over"), b"moves");
        assert!(v.lookup("inode").is_err() && v.lookup("index").is_err());
        // What the damaged blocks named stays marked used, for a check of
        // the whole volume to reclaim one day: the data blocks under the
        // three damaged inodes, and all the index file's blocks under its
        // damaged index block, with it. (The damaged inodes themselves
        // are freed: their directory names them.)
        let lost = 5 + 3 + 3 + (1 + INODE8_POINTERS + 5);
        assert_eq!(healthy.free_blocks() - v.free_blocks(), lost as u32);
    }

    // ---- hard links (version 9, J109) ----------------------------------

    /// The volume checked whole: no problem at all.
    fn clean(volume: Volume<MemDevice>) -> Volume<MemDevice> {
        let mut device = volume.into_device();
        let report = crate::check::check(&mut device).unwrap();
        assert!(report.problems.is_empty(), "{:?}", report.problems);
        Volume::mount(device).unwrap()
    }

    fn links_of(volume: &mut Volume<MemDevice>, path: &str) -> u16 {
        volume.metadata(path).unwrap().links
    }

    #[test]
    fn a_second_name_is_the_same_file() {
        let mut v = fresh();
        v.make_directory("docs").unwrap();
        v.put("docs/report", &pattern(10_000, 1)).unwrap();
        let free = v.free_blocks();
        v.link("docs/report", "copy").unwrap();
        assert_eq!(v.superblock().version, VERSION_LINKS);
        assert_eq!(v.free_blocks(), free - 2, "the table's directory block, and the inode written again - no data copied");
        assert_eq!(contents(&mut v, "copy"), pattern(10_000, 1));
        assert_eq!((links_of(&mut v, "copy"), links_of(&mut v, "docs/report")), (2, 2));
        // A write through one name is read through the other - and the
        // size each directory lists is the file's.
        v.write_at("copy", 10_000, b"more").unwrap();
        let mut both = pattern(10_000, 1);
        both.extend_from_slice(b"more");
        assert_eq!(contents(&mut v, "docs/report"), both);
        assert_eq!(v.lookup("docs/report").unwrap().size, 10_004);
        let mut listed: Vec<(String, u64)> = v.list().unwrap().into_iter().map(|f| (f.name, f.size)).collect();
        listed.sort();
        assert_eq!(listed, [("copy".to_string(), 10_004), ("docs".to_string(), 0)], "the inode table is not listed");
        v.truncate("docs/report", 3).unwrap();
        assert_eq!(contents(&mut v, "copy"), pattern(3, 1));
        v.set_mode("copy", 0o600).unwrap();
        assert_eq!(v.metadata("docs/report").unwrap().mode, 0o600);
        // As it is on the disk, and as the check finds it.
        let mut v = clean(remount(v));
        assert_eq!(contents(&mut v, "docs/report"), pattern(3, 1));
        assert_eq!(links_of(&mut v, "copy"), 2);
    }

    #[test]
    fn a_file_goes_with_its_last_name() {
        let mut v = fresh();
        // (Measured at version 9: its free map takes blocks of its own.)
        v.raise_version(VERSION_LINKS).unwrap();
        let empty = v.free_blocks();
        v.put("a", &pattern(50_000, 2)).unwrap();
        v.link("a", "b").unwrap();
        v.link("b", "c").unwrap();
        assert_eq!(links_of(&mut v, "a"), 3);
        v.delete("a").unwrap();
        assert_eq!((links_of(&mut v, "b"), links_of(&mut v, "c")), (2, 2));
        assert_eq!(contents(&mut v, "c"), pattern(50_000, 2));
        v.delete("c").unwrap();
        assert_eq!(links_of(&mut v, "b"), 1);
        assert_eq!(contents(&mut v, "b"), pattern(50_000, 2));
        let mut v = clean(remount(v));
        v.delete("b").unwrap();
        assert!(matches!(v.lookup("b"), Err(Error::NotFound)));
        // Every block given back but the table's own, empty now.
        assert_eq!(v.free_blocks(), empty - 1);
        clean(remount(v));
    }

    #[test]
    fn what_cannot_have_a_second_name() {
        let mut v = fresh();
        v.make_directory("dir").unwrap();
        v.put("file", b"x").unwrap();
        assert!(matches!(v.link("dir", "other"), Err(Error::IsDirectory)));
        assert!(matches!(v.link("file", "dir"), Err(Error::Exists)));
        assert!(matches!(v.link("nothing", "other"), Err(Error::NotFound)));
        assert!(matches!(v.link("file", "nowhere/other"), Err(Error::NotFound)));
        // Nobody reaches the inode table by its name.
        assert!(matches!(v.link("file", "\x7finodes"), Err(Error::Name)));
        assert!(matches!(v.lookup("\x7finodes"), Err(Error::Name)));
        assert!(v.superblock().version < VERSION_LINKS, "refused: the volume as it was");
    }

    #[test]
    fn a_linked_name_moves_and_is_replaced() {
        let mut v = fresh();
        v.make_directory("there").unwrap();
        v.put("one", &pattern(100, 3)).unwrap();
        v.link("one", "two").unwrap();
        // Moved: still a name of the same file.
        v.rename("two", "there/two").unwrap();
        v.write_at("one", 0, b"ZZ").unwrap();
        assert_eq!(&contents(&mut v, "there/two")[..2], b"ZZ");
        // Two names of one file: a rename of one onto the other does
        // nothing (POSIX).
        v.rename("one", "there/two").unwrap();
        assert_eq!(links_of(&mut v, "one"), 2);
        // Another file put over a name: that name of the file is gone,
        // one fewer.
        v.put("other", b"other").unwrap();
        v.rename("other", "there/two").unwrap();
        assert_eq!(contents(&mut v, "there/two"), b"other");
        assert_eq!(links_of(&mut v, "one"), 1);
        // And in the same directory.
        v.link("one", "three").unwrap();
        v.put("four", b"four").unwrap();
        v.rename("four", "three").unwrap();
        assert_eq!(links_of(&mut v, "one"), 1);
        assert_eq!(contents(&mut v, "three"), b"four");
        let mut v = clean(remount(v));
        assert_eq!(&contents(&mut v, "one")[..2], b"ZZ");
    }

    #[test]
    fn a_symbolic_link_may_have_two_names_and_old_inodes_are_raised() {
        let mut v = fresh();
        v.symlink("to", b"some/where").unwrap();
        v.link("to", "also").unwrap();
        assert_eq!(v.read_link("also").unwrap(), b"some/where");
        // A file written before version 8 (an inode of an older layout):
        // its second name raises it.
        let mut device = MemDevice::new(TOTAL);
        format(&mut device, TOTAL).unwrap();
        let mut old = Volume::mount(device).unwrap();
        old.put("old", &pattern(5000, 4)).unwrap();
        assert!(old.superblock().version < VERSION_CHECKSUMS);
        old.link("old", "new").unwrap();
        assert_eq!(contents(&mut old, "new"), pattern(5000, 4));
        assert_eq!(links_of(&mut old, "old"), 2);
        // Every block of the tree written again in the newest layout:
        // the names stay numbers.
        old.upgrade().unwrap();
        assert_eq!(contents(&mut old, "new"), pattern(5000, 4));
        clean(remount(old));
        clean(remount(v));
    }

    #[test]
    fn a_wrong_link_count_is_found_and_repaired() {
        let mut v = fresh();
        v.put("a", b"data").unwrap();
        v.link("a", "b").unwrap();
        // The count written wrong, as a bug or a damaged disk could.
        let root = v.root();
        v.repair_links_for_test(root, 1, 5);
        let mut device = v.into_device();
        let report = crate::check::check(&mut device).unwrap();
        assert!(matches!(report.problems[..], [crate::check::Problem { kind: crate::check::Kind::Links { number: 1, names: 2 }, .. }]), "{:?}", report.problems);
        let (device, done, report) = crate::check::repair(device).map_err(|(_, why)| why).unwrap();
        assert!(report.is_clean(), "{:?}", report.problems);
        assert!(done.iter().any(|d| d.contains("says 2 names now")), "{done:?}");
        let mut v = Volume::mount(device).unwrap();
        assert_eq!(links_of(&mut v, "a"), 2);
        clean(v);
    }

    #[test]
    fn a_power_cut_while_linking_or_unlinking_leaves_old_or_new_state() {
        let mut v = fresh();
        v.make_directory("d").unwrap();
        v.put("d/file", &pattern(20_000, 5)).unwrap();
        let base = v.into_device();
        let mut cuts = 0;
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            // A second name (which raises the version first), a third,
            // then the first name taken away.
            let mut done = 0;
            for step in 0..3 {
                let result = match step {
                    0 => v.link("d/file", "two"),
                    1 => v.link("two", "d/three"),
                    _ => v.delete("d/file"),
                };
                if result.is_err() {
                    break;
                }
                done += 1;
            }
            let mut device = v.into_device();
            device.writes_left = None; // power is back
            let report = crate::check::check(&mut device).unwrap();
            let at = format!("after {writes_allowed} writes, {done} steps done");
            assert!(report.problems.is_empty(), "{at}: {:?}", report.problems);
            let mut v = Volume::mount(device).expect("volume must always mount");
            let names = [("d/file", done < 3), ("two", done >= 1), ("d/three", done >= 2)];
            for (name, there) in names {
                assert_eq!(v.lookup(name).is_ok(), there, "{at}: {name}");
                if there {
                    assert_eq!(contents(&mut v, name), pattern(20_000, 5), "{at}: {name}");
                    let expected = [1, 2, 3, 2][done];
                    assert_eq!(links_of(&mut v, name), expected, "{at}: {name}'s links");
                }
            }
            if done == 3 {
                break;
            }
            cuts += 1;
        }
        assert!(cuts > 6, "only {cuts} cut points were tried");
    }

    #[test]
    fn several_files_each_have_a_number() {
        let mut v = fresh();
        for name in ["a", "b", "c"] {
            v.put(name, name.as_bytes()).unwrap();
        }
        v.link("a", "a2").unwrap();
        v.link("b", "b2").unwrap();
        v.link("c", "c2").unwrap();
        for (name, other) in [("a", "a2"), ("b", "b2"), ("c", "c2")] {
            assert_eq!(contents(&mut v, other), name.as_bytes());
        }
        // The highest's number is not used again while it has a name.
        v.delete("b").unwrap();
        v.delete("b2").unwrap();
        v.put("d", b"d").unwrap();
        v.link("d", "d2").unwrap();
        let root = v.root();
        assert_eq!(v.find_in(root, "d2").unwrap().unwrap().inode, 4);
        clean(remount(v));
    }

    /// A tree damaged as a bug could leave it, committed - for the check.
    fn damaged(v: &mut Volume<MemDevice>, damage: impl FnOnce(&mut Volume<MemDevice>, Ptr) -> Ptr) {
        let root = v.root();
        let root = damage(v, root);
        v.commit(root).unwrap();
    }

    #[test]
    fn names_and_numbers_that_do_not_agree_are_found_and_repaired() {
        // A name for a number the table has not, and a table file no
        // name has: each removed by repair, the rest kept.
        let mut v = fresh();
        v.put("lost", b"x").unwrap();
        v.link("lost", "lost2").unwrap();
        v.put("kept", b"kept").unwrap();
        v.link("kept", "kept2").unwrap();
        damaged(&mut v, |v, root| v.rewrite_path_from(root, &[TABLE_NAME], &table_name(1), None).unwrap());
        assert!(matches!(v.lookup("lost"), Err(Error::Corrupt(_))), "a name that leads nowhere is damage");
        damaged(&mut v, |v, root| {
            let root = v.rewrite_path_from(root, &[], "kept", None).unwrap();
            v.rewrite_path_from(root, &[], "kept2", None).unwrap()
        });
        let mut device = v.into_device();
        let report = crate::check::check(&mut device).unwrap();
        let mut found: Vec<(String, String)> = report.problems.iter().map(|p| (p.path.clone(), p.what.clone())).collect();
        found.sort();
        assert_eq!(
            found,
            [
                ("lost".to_string(), "a name for file 1, which the inode table has not".to_string()),
                ("lost2".to_string(), "a name for file 1, which the inode table has not".to_string()),
                (format!("{TABLE_NAME}/2"), "file 2 of the inode table has no name".to_string()),
            ]
        );
        let (device, _, report) = crate::check::repair(device).map_err(|(_, why)| why).unwrap();
        assert!(report.is_clean(), "{:?}", report.problems);
        let mut v = Volume::mount(device).unwrap();
        assert!(v.list().unwrap().is_empty());

        // Something in the table that is no numbered file.
        let mut v = fresh();
        v.put("a", b"a").unwrap();
        v.link("a", "b").unwrap();
        // (A file of its own, its entry moved into the table under a name
        // that is no number: no block shared with anything else.)
        v.put("z", b"z").unwrap();
        damaged(&mut v, |v, root| {
            let z = v.find_in(root, "z").unwrap().unwrap();
            let root = v.rewrite_path_from(root, &[], "z", None).unwrap();
            v.rewrite_path_from(root, &[TABLE_NAME], "zz", Some(DirEntry { name: DirEntry::new("zz", 0, 0, 0).name, ..z })).unwrap()
        });
        assert!(matches!(v.link("a", "c"), Ok(())), "a name of a numbered file still links");
        assert!(matches!(v.put("other", b"o").and_then(|()| v.link("other", "o2")), Err(Error::Corrupt(_))), "no number from a table that holds a name");
        let mut device = v.into_device();
        let report = crate::check::check(&mut device).unwrap();
        assert!(report.problems.iter().any(|p| p.what == "the inode table holds what is not a numbered file"), "{:?}", report.problems);
    }

    /// Writes 64 KiB at a time to the end of `path` until the volume
    /// says it is full, then a block at a time, as basics.c does after
    /// its first refusal; how long the file is then.
    fn fill(v: &mut Volume<MemDevice>, path: &str) -> u64 {
        let mut written = v.lookup(path).unwrap().size;
        for size in [64 * 1024, BLOCK_SIZE] {
            let chunk = pattern(size, 3);
            loop {
                match v.write_at(path, written, &chunk) {
                    Ok(0) => panic!("nothing written, and no error"),
                    Ok(n) => written += n as u64,
                    Err(Error::Full) => break,
                    Err(error) => panic!("{error}"),
                }
            }
        }
        written
    }

    /// aarch64-basics-test's failure: a program writing more than the
    /// volume holds, its writes held for one commit as the file service
    /// holds them - the last change took the blocks the commit's free
    /// map needed, and the commit failed. Now the change is refused as
    /// full and the commit lands; then the volume can be emptied again.
    #[test]
    fn a_full_volume_still_commits_and_can_be_emptied() {
        for (version, make) in [(VERSION_FREE_MAP, mapped as fn() -> Volume<MemDevice>), (VERSION_CHECKSUMS, checked)] {
            for held in [false, true] {
                let what = format!("version {version}, held {held}");
                let mut v = make();
                v.make_directory("a").unwrap();
                v.make_directory("a/b").unwrap();
                v.put("a/b/small", b"to remove when full").unwrap();
                v.create("big").unwrap();
                if held {
                    v.hold();
                }
                let written = fill(&mut v, "big");
                assert!(written > 0, "{what}");
                // Every block it may have is in use, but what is kept
                // and the few a block's write rewrites above it.
                assert!(v.free_blocks() <= v.reserve(Spending::Change) + 16, "{what}: {} free", v.free_blocks());
                v.commit_held().unwrap();
                let mut v = remount(v);
                assert_eq!(v.lookup("big").unwrap().size, written, "{what}");

                // (A held group's commit frees the copies its changes
                // replaced: filled again, one commit a write.)
                let written = fill(&mut v, "big");
                assert_eq!(v.lookup("big").unwrap().size, written, "{what}");
                // Full: what makes it fuller is refused, and changes nothing...
                let generation = v.superblock().generation;
                assert!(matches!(v.put("more", &[1u8; 16 * BLOCK_SIZE]), Err(Error::Full)), "{what}");
                assert_eq!(v.superblock().generation, generation, "{what}");
                // ...while a removal, a few directories down, and a file
                // made shorter still go through, held or not.
                if held {
                    v.hold();
                }
                v.delete("a/b/small").unwrap();
                v.truncate("big", written / 2).unwrap();
                v.commit_held().unwrap();
                v.delete("big").unwrap();
                let mut v = remount(v);
                assert!(matches!(v.lookup("big"), Err(Error::NotFound)), "{what}");
                assert!(v.free_blocks() > BIG_TOTAL - 64, "{what}: {} free", v.free_blocks());
                let report = crate::check::check(&mut v.into_device()).unwrap();
                assert!(report.problems.is_empty(), "{what}: {:?}", report.problems);
            }
        }
    }

    /// What is kept: the map's worst case, and for any other change a
    /// spare for removals - 1 in 64 blocks, at most REMOVAL_SPARE.
    #[test]
    fn what_a_change_leaves_free() {
        let v = fresh_big();
        let map = 1 + map_chunks(BIG_TOTAL).max(map8_chunks(BIG_TOTAL)) as u32;
        assert_eq!(v.reserve(Spending::Commit), 0);
        assert_eq!(v.reserve(Spending::Removal), map);
        assert_eq!(v.reserve(Spending::Change), map + REMOVAL_SPARE);
        let small = fresh();
        assert_eq!(small.reserve(Spending::Change) - small.reserve(Spending::Removal), TOTAL / 64);
    }

    // ---- attributes (J111) ---------------------------------------------

    use crate::format::attribute_type;

    fn text(name: &str, value: &str) -> Attribute {
        Attribute::new(name, attribute_type::STRING, value.as_bytes())
    }

    fn names_of(v: &mut Volume<MemDevice>, path: &str) -> Vec<String> {
        v.attributes(path).unwrap().into_iter().map(|a| a.name).collect()
    }

    #[test]
    fn attributes_survive_a_remount_and_raise_the_volume_to_version_10() {
        let mut v = checked();
        v.put("mail", b"Hello").unwrap();
        assert_eq!(v.attributes("mail").unwrap(), vec![]);
        assert_eq!(v.superblock().version, VERSION_CHECKSUMS, "no attribute yet, no new version");
        v.set_attribute("mail", text("MAIL:from", "alice")).unwrap();
        v.set_attribute("mail", Attribute::new("rating", attribute_type::INT32, &4i32.to_le_bytes())).unwrap();
        v.set_attribute("mail", text("MAIL:subject", "lunch")).unwrap();
        assert_eq!(v.superblock().version, VERSION_ATTRIBUTES);
        let mut v = remount(v);
        assert_eq!(names_of(&mut v, "mail"), ["MAIL:from", "MAIL:subject", "rating"]);
        assert_eq!(v.attribute("mail", "MAIL:from").unwrap(), Some(text("MAIL:from", "alice")));
        assert_eq!(v.attribute("mail", "nothing").unwrap(), None);
        // In place of one of the same name.
        v.set_attribute("mail", text("MAIL:from", "bob")).unwrap();
        assert_eq!(v.attribute("mail", "MAIL:from").unwrap().unwrap().value, b"bob");
        assert!(v.remove_attribute("mail", "MAIL:subject").unwrap());
        assert!(!v.remove_attribute("mail", "MAIL:subject").unwrap());
        let mut v = remount(v);
        assert_eq!(names_of(&mut v, "mail"), ["MAIL:from", "rating"]);
        assert_eq!(contents(&mut v, "mail"), b"Hello");
    }

    #[test]
    fn setting_an_attribute_keeps_the_stamp_and_the_contents() {
        let mut v = checked();
        v.put("f", &pattern(3 * BLOCK_SIZE, 1)).unwrap();
        let before = inode_of(&mut v, "f");
        v.set_attribute("f", text("a", "1")).unwrap();
        let after = inode_of(&mut v, "f");
        assert_eq!(after.stamp, before.stamp, "make sees no change");
        assert_eq!(after.time, before.time);
        assert_eq!(after.blocks, before.blocks, "the data is shared");
        assert_ne!(after.attributes.0, 0);
        // The same value again changes nothing: no commit.
        let generation = v.superblock().generation;
        v.set_attribute("f", text("a", "1")).unwrap();
        assert_eq!(v.superblock().generation, generation);
    }

    #[test]
    fn writes_truncations_metadata_renames_and_links_keep_attributes() {
        let mut v = checked();
        v.put("f", b"one").unwrap();
        v.set_attribute("f", text("keep", "me")).unwrap();
        v.write_at("f", 100_000, b"far").unwrap();
        v.truncate("f", 2).unwrap();
        v.put("f", b"new contents").unwrap();
        v.set_mode("f", 0o600).unwrap();
        v.set_times("f", Some(1), Some(2)).unwrap();
        v.make_directory("d").unwrap();
        v.rename("f", "d/g").unwrap();
        v.link("d/g", "h").unwrap();
        assert_eq!(names_of(&mut v, "h"), ["keep"]);
        // A change through one name is seen through the other.
        v.set_attribute("h", text("more", "x")).unwrap();
        let mut v = remount(v);
        assert_eq!(names_of(&mut v, "d/g"), ["keep", "more"]);
        assert_eq!(contents(&mut v, "d/g"), b"new contents");
        v.symlink("s", b"h").unwrap();
        v.set_attribute("s", text("on", "a link")).unwrap();
        assert_eq!(names_of(&mut remount(v), "s"), ["on"]);
    }

    #[test]
    fn removing_a_file_with_attributes_returns_every_block() {
        let mut v = checked();
        v.put("keep", b"x").unwrap();
        let free = v.free_blocks();
        v.put("f", &pattern(5 * BLOCK_SIZE, 3)).unwrap();
        v.set_attribute("f", text("a", "1")).unwrap();
        v.set_attribute("f", text("b", "2")).unwrap();
        v.delete("f").unwrap();
        assert_eq!(v.free_blocks(), free);
        v.put("g", b"y").unwrap();
        let free = v.free_blocks();
        v.set_attribute("g", text("a", "1")).unwrap();
        assert!(v.remove_attribute("g", "a").unwrap());
        assert_eq!(v.free_blocks(), free, "the last one gone, its block too");
        assert_eq!(inode_of(&mut v, "g").attributes, (0, 0));
        assert_eq!(remount(v).free_blocks(), free);
    }

    #[test]
    fn what_attributes_cannot_be_is_refused_and_changes_nothing() {
        let mut v = checked();
        v.put("f", b"x").unwrap();
        v.make_directory("d").unwrap();
        v.set_attribute("f", Attribute::new("big", attribute_type::RAW, &[1; 3000])).unwrap();
        let generation = v.superblock().generation;
        let free = v.free_blocks();
        // (3000 bytes and 2000 more fit since version 24, in a list of
        // more than one block: what no longer fits is names past one
        // block, or values past 17.)
        let names: Vec<Attribute> = (0..16u8).map(|i| Attribute::new(&format!("{i:0>255}"), attribute_type::RAW, b"")).collect();
        let too_big = v.set_attributes("f", names);
        assert!(matches!(too_big, Err(Error::TooBig)), "{too_big:?}");
        let two = vec![Attribute::new("a", attribute_type::RAW, &[2; ATTRIBUTE_VALUE_MAX]), Attribute::new("b", attribute_type::RAW, &[3; 4000])];
        assert!(matches!(v.set_attributes("f", two), Err(Error::TooBig)));
        assert!(matches!(v.set_attribute("f", text("", "x")), Err(Error::Name)));
        assert!(matches!(v.set_attribute("f", text("a\0b", "x")), Err(Error::Name)));
        let wrong = Attribute::new("n", attribute_type::INT32, &[1, 2]);
        assert!(matches!(v.set_attribute("f", wrong), Err(Error::BadSize)));
        assert!(matches!(v.set_attribute("nothing", text("a", "b")), Err(Error::NotFound)));
        // (A directory too, version 23: the same limits.)
        let too_big = v.set_attribute("d", Attribute::new("big", attribute_type::RAW, &[1; ATTRIBUTE_VALUE_MAX + 1]));
        assert!(matches!(too_big, Err(Error::BadSize)), "{too_big:?}");
        assert!(matches!(v.set_attribute("d", text("", "x")), Err(Error::Name)));
        assert_eq!(v.superblock().generation, generation);
        assert_eq!(v.free_blocks(), free);
        assert_eq!(names_of(&mut v, "f"), ["big"]);
        assert_eq!(v.attributes("d").unwrap(), vec![]);
        assert_eq!(v.superblock().version, VERSION_ATTRIBUTES, "nothing refused raised it");
    }

    #[test]
    fn set_attributes_gives_exactly_the_list() {
        let mut v = checked();
        v.put("f", b"x").unwrap();
        v.set_attribute("f", text("old", "1")).unwrap();
        v.set_attributes("f", vec![text("z", "1"), text("a", "2")]).unwrap();
        assert_eq!(names_of(&mut v, "f"), ["a", "z"]);
        v.set_attributes("f", Vec::new()).unwrap();
        assert_eq!(inode_of(&mut v, "f").attributes, (0, 0));
    }

    #[test]
    fn an_older_volume_gets_attributes_and_its_file_is_upgraded() {
        let mut v = fresh();
        v.put("f", b"old layout").unwrap();
        assert!(!inode_of(&mut v, "f").is_v8());
        v.set_attribute("f", text("a", "1")).unwrap();
        let mut v = remount(v);
        assert!(inode_of(&mut v, "f").is_v8());
        assert_eq!(v.superblock().version, VERSION_ATTRIBUTES);
        assert_eq!(names_of(&mut v, "f"), ["a"]);
        assert_eq!(contents(&mut v, "f"), b"old layout");
    }

    #[test]
    fn a_damaged_attribute_block_is_an_error_not_wrong_attributes() {
        let mut v = checked();
        v.put("f", b"x").unwrap();
        v.set_attribute("f", text("a", "1")).unwrap();
        let block = inode_of(&mut v, "f").attributes.0;
        flip(&mut v, block);
        assert!(matches!(v.attributes("f"), Err(Error::Checksum(_))), "{:?}", v.attributes("f"));
        assert_eq!(contents(&mut v, "f"), b"x", "the file itself is still read");
    }

    #[test]
    fn a_power_cut_while_setting_attributes_leaves_old_or_new_state() {
        let mut v = checked();
        v.put("f", b"contents").unwrap();
        v.set_attribute("f", text("first", "1")).unwrap();
        let base = v.into_device();
        let mut cuts = 0;
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let done = v.set_attribute("f", text("second", "2")).is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let mut v = Volume::mount(device).expect("volume must always mount");
            let names = names_of(&mut v, "f");
            let at = format!("after {writes_allowed} writes");
            if done {
                assert_eq!(names, ["first", "second"], "{at}");
            } else {
                assert!(names == ["first"] || names == ["first", "second"], "{at}: {names:?}");
            }
            assert_eq!(contents(&mut v, "f"), b"contents", "{at}");
            v.check_against_walk("after a cut").unwrap();
            if done {
                break;
            }
            cuts += 1;
        }
        assert!(cuts > 3, "only {cuts} cut points were tried");
    }

    // ---- directories' attributes (version 23, taajfs-attrs-2) -----------

    use crate::format::{ATTRIBUTE_VALUE_MAX, DIR8_ATTRIBUTES_AT};

    /// The attribute block the first block of the directory at `path`
    /// ("" the root) names.
    fn dir_attributes_at(v: &mut Volume<MemDevice>, path: &str) -> Ptr {
        let first = if path.is_empty() { v.root() } else { let d = v.lookup(path).unwrap(); (d.inode, d.check) };
        dir_meta(&v.read(first.0).unwrap()).map_or((0, 0), |d| d.attributes)
    }

    #[test]
    fn a_directory_keeps_attributes_and_raises_the_volume_to_23_only_then() {
        let mut v = checked();
        v.make_directory("music").unwrap();
        v.put("music/song", b"la").unwrap();
        v.set_attribute("music/song", text("Audio:artist", "someone")).unwrap();
        assert_eq!(v.superblock().version, VERSION_ATTRIBUTES, "a file's attributes alone: 10");
        assert_eq!(v.attributes("music").unwrap(), vec![]);
        assert_eq!(v.attributes("").unwrap(), vec![]);
        v.set_attribute("music", text("window", "10,10,400,300")).unwrap();
        assert_eq!(v.superblock().version, VERSION_DIR_ATTRIBUTES);
        v.set_attribute("", int("root", 1)).unwrap();
        let mut v = remount(v);
        assert_eq!(names_of(&mut v, "music"), ["window"]);
        assert_eq!(names_of(&mut v, ""), ["root"]);
        assert_eq!(names_of(&mut v, "music/song"), ["Audio:artist"]);
        assert_eq!(contents(&mut v, "music/song"), b"la");
        // In place of one of the same name; the same again: no commit.
        v.set_attribute("music", text("window", "0,0,1,1")).unwrap();
        assert_eq!(v.attribute("music", "window").unwrap().unwrap().value, b"0,0,1,1");
        let generation = v.superblock().generation;
        v.set_attribute("music", text("window", "0,0,1,1")).unwrap();
        assert_eq!(v.superblock().generation, generation);
        // The directory changed now; its contents did not.
        let before = v.metadata("music").unwrap();
        v.set_clock(clock_at_9000);
        v.set_attribute("music", text("icon", "a note")).unwrap();
        let after = v.metadata("music").unwrap();
        assert_eq!(after.modified, before.modified, "its modified time stays");
        assert!(after.changed > before.changed, "its ctime moves");
        assert!(v.remove_attribute("music", "window").unwrap());
        assert!(v.remove_attribute("music", "icon").unwrap());
        assert!(!v.remove_attribute("music", "icon").unwrap());
        assert_eq!(dir_attributes_at(&mut v, "music"), (0, 0), "the last one gone, its block too");
        assert!(matches!(v.set_attribute("nothing/here", text("a", "b")), Err(Error::NotFound)));
        clean(v);
    }

    #[test]
    fn a_directorys_attributes_survive_names_hashing_metadata_renames_and_snapshots() {
        let mut v = checked();
        v.make_directory("a").unwrap();
        v.make_directory("a/d").unwrap();
        v.set_attribute("a/d", text("keep", "me")).unwrap();
        v.put("a/d/f", b"x").unwrap();
        // Enough names to hash it (J72): its first block an index now,
        // naming the same attribute block.
        let at = dir_attributes_at(&mut v, "a/d");
        for i in 0..300 {
            v.put(&format!("a/d/n{i}"), b"n").unwrap();
        }
        assert!(is_hashed(&mut v, "a/d"));
        assert_eq!(dir_attributes_at(&mut v, "a/d"), at);
        v.set_attribute("a/d", text("more", "x")).unwrap();
        assert!(is_hashed(&mut v, "a/d"));
        for i in 0..300 {
            v.delete(&format!("a/d/n{i}")).unwrap();
        }
        v.set_mode("a/d", 0o700).unwrap();
        v.set_owner("a/d", 5, 6).unwrap();
        v.set_times("a/d", Some(1), Some(2)).unwrap();
        v.make_directory("b").unwrap();
        v.rename("a/d", "b/e").unwrap();
        v.snapshot("s").unwrap();
        v.set_attribute("b/e", text("keep", "changed")).unwrap();
        v.rename("b", "c").unwrap();
        let mut v = remount(v);
        assert_eq!(names_of(&mut v, "c/e"), ["keep", "more"]);
        assert_eq!(v.attribute("c/e", "keep").unwrap().unwrap().value, b"changed");
        let meta = v.metadata("c/e").unwrap();
        assert_eq!((meta.mode, meta.owner, meta.group), (0o700, 5, 6));
        assert_eq!(contents(&mut v, "c/e/f"), b"x");
        // The snapshot keeps what the directory had when it was taken.
        v.clone_snapshot("s", "then").unwrap();
        let then = v.in_clone("then", |v| v.attribute("b/e", "keep")).unwrap().unwrap();
        assert_eq!(then.value, b"me");
        // A copy is given exactly the list.
        v.make_directory("copy").unwrap();
        let list = v.attributes("c/e").unwrap();
        v.set_attributes("copy", list.clone()).unwrap();
        assert_eq!(v.attributes("copy").unwrap(), list);
        clean(v);
    }

    #[test]
    fn a_directorys_attribute_block_is_given_back_with_it() {
        let mut v = checked();
        v.make_directory("d").unwrap();
        v.set_attribute("d", text("a", "1")).unwrap();
        let free = v.free_blocks();
        v.set_attribute("d", text("b", "2")).unwrap();
        assert_eq!(v.free_blocks(), free, "one block for both, the old one free");
        v.set_attributes("d", Vec::new()).unwrap();
        assert_eq!(v.free_blocks(), free + 1);
        let free = v.free_blocks();
        v.make_directory("e").unwrap();
        v.set_attribute("e", text("a", "1")).unwrap();
        v.set_attribute("", text("on", "the root")).unwrap();
        v.remove_attribute("", "on").unwrap();
        v.delete("e").unwrap();
        assert_eq!(v.free_blocks(), free);
        assert_eq!(remount(v).free_blocks(), free);
    }

    #[test]
    fn a_damaged_directory_attribute_block_is_found_and_repair_drops_only_it() {
        let mut v = checked();
        v.make_directory("d").unwrap();
        v.put("d/f", b"kept").unwrap();
        v.set_attribute("d", text("a", "1")).unwrap();
        // (A commit after it: the commit that wrote the block lists it in
        // its record (version 22), and a block it lists that is not what
        // it says makes that commit one a power cut tore - the slot
        // before is mounted, which has no attributes to be damaged.)
        v.put("later", b"x").unwrap();
        let block = dir_attributes_at(&mut v, "d").0;
        flip(&mut v, block);
        says_checksum(v.attributes("d"), block);
        assert_eq!(contents(&mut v, "d/f"), b"kept", "its names still read");
        let mut device = v.into_device();
        let report = check(&mut device).unwrap();
        let found: Vec<(String, Kind, Option<u32>)> = report.problems.iter().map(|p| (p.path.clone(), p.kind, p.block)).collect();
        assert_eq!(found, [("d".to_string(), Kind::Directory, Some(block))], "{:?}", report.problems);
        let (device, done, report) = repair(device).map_err(|(_, why)| why).unwrap();
        assert!(report.is_clean(), "{done:?} {:?}", report.problems);
        let mut v = Volume::mount(device).unwrap();
        assert_eq!(v.attributes("d").unwrap(), vec![]);
        assert_eq!(contents(&mut v, "d/f"), b"kept");
        // The root's, the same way.
        v.set_attribute("", text("a", "1")).unwrap();
        v.put("later", b"y").unwrap();
        let block = dir_attributes_at(&mut v, "").0;
        flip(&mut v, block);
        let (device, _, report) = repair(v.into_device()).map_err(|(_, why)| why).unwrap();
        assert!(report.is_clean(), "{:?}", report.problems);
        let mut v = Volume::mount(device).unwrap();
        assert_eq!(v.attributes("").unwrap(), vec![]);
        assert_eq!(contents(&mut v, "d/f"), b"kept");
    }

    #[test]
    fn a_power_cut_while_setting_a_directorys_attributes_leaves_old_or_new_state() {
        let mut v = checked();
        v.make_directory("d").unwrap();
        v.put("d/f", b"contents").unwrap();
        v.set_attribute("d", text("first", "1")).unwrap();
        let base = v.into_device();
        let mut cuts = 0;
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let done = v.set_attribute("d", text("second", "2")).is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let mut v = Volume::mount(device).expect("volume must always mount");
            let names = names_of(&mut v, "d");
            let at = format!("after {writes_allowed} writes");
            if done {
                assert_eq!(names, ["first", "second"], "{at}");
            } else {
                assert!(names == ["first"] || names == ["first", "second"], "{at}: {names:?}");
            }
            assert_eq!(contents(&mut v, "d/f"), b"contents", "{at}");
            v.check_against_walk("after a cut").unwrap();
            if done {
                break;
            }
            cuts += 1;
        }
        assert!(cuts > 3, "only {cuts} cut points were tried");
    }

    #[test]
    fn a_power_cut_while_the_volume_is_raised_for_a_directory_leaves_22_or_23() {
        let mut v = checked();
        v.allow_records().unwrap();
        v.make_directory("d").unwrap();
        let base = v.into_device();
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let done = v.set_attribute("d", text("a", "1")).is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let mut v = Volume::mount(device).expect("volume must always mount");
            let version = v.superblock().version;
            let names = names_of(&mut v, "d");
            assert!(version == VERSION_RECORD || version == VERSION_DIR_ATTRIBUTES, "{version}");
            if version == VERSION_RECORD {
                assert!(names.is_empty(), "attributes on a volume of 22: {names:?}");
            }
            if done {
                assert_eq!(names, ["a"]);
                break;
            }
        }
    }

    #[test]
    fn an_older_volume_still_reads_and_stays_its_version_until_a_directory_gets_one() {
        // Version 1, as the C code writes: a directory raises it to 2.
        let mut v = fresh();
        v.make_directory("old").unwrap();
        v.put("old/f", b"old layout").unwrap();
        assert_eq!(v.superblock().version, VERSION_DIRECTORIES);
        assert_eq!(v.attributes("old").unwrap(), vec![]);
        assert_eq!(v.attributes("").unwrap(), vec![]);
        // Everything but a directory's attribute leaves it as it was:
        // nothing raises it to 23.
        v.set_mode("old", 0o700).unwrap();
        v.rename("old", "older").unwrap();
        assert!(v.superblock().version < VERSION_DIR_ATTRIBUTES);
        let mut v = clean(v);
        assert_eq!(contents(&mut v, "older/f"), b"old layout");
        // A directory of the old layout given one: written in version 8's,
        // the volume raised to 23.
        v.set_attribute("older", text("a", "1")).unwrap();
        assert_eq!(v.superblock().version, VERSION_DIR_ATTRIBUTES);
        let mut v = clean(v);
        assert_eq!(names_of(&mut v, "older"), ["a"]);
        assert_eq!(contents(&mut v, "older/f"), b"old layout");
        assert_eq!(v.metadata("older").unwrap().mode, 0o700);
    }

    #[test]
    fn a_directorys_attribute_block_is_in_its_first_blocks_last_eight_bytes() {
        let mut v = checked();
        v.make_directory("d").unwrap();
        v.set_attribute("d", text("a", "1")).unwrap();
        let first = v.lookup("d").unwrap().inode;
        let block = v.read(first).unwrap();
        let at = dir_attributes_at(&mut v, "d");
        assert_ne!(at.0, 0);
        assert_eq!((get_u32(&block, DIR8_ATTRIBUTES_AT), get_u32(&block, DIR8_ATTRIBUTES_AT + 4)), at);
        assert_eq!(at.1, block_check(&v.read(at.0).unwrap()));
    }

    #[test]
    fn a_directorys_attributes_get_copies_and_are_scrubbed() {
        let mut v = checked();
        v.make_directory("d").unwrap();
        for i in 0..300 {
            v.put(&format!("d/n{i}"), b"n").unwrap();
        }
        v.make_directory("plain").unwrap();
        v.set_attribute("d", text("a", "hashed")).unwrap();
        v.set_attribute("plain", text("a", "plain")).unwrap();
        v.snapshot("s").unwrap();
        // Written again with their copies by the raise.
        v.allow_copies().unwrap();
        let total = v.superblock().total_blocks;
        for path in ["d", "plain"] {
            let (number, _) = dir_attributes_at(&mut v, path);
            assert_eq!(v.read(number).unwrap(), v.read(copy_of(total, number)).unwrap(), "{path}'s copy");
        }
        // One of them bad: found and mended by a scrub, which reaches
        // a directory's attribute block as a file's.
        let (number, _) = dir_attributes_at(&mut v, "plain");
        flip(&mut v, number);
        let mut scrub = v.scrub_start().unwrap();
        while !v.scrub_step(&mut scrub, 8).unwrap() {}
        assert_eq!((scrub.counts().mended, scrub.counts().lost), (1, 0), "{:?}", scrub.counts());
        assert_eq!(v.attribute("plain", "a").unwrap(), Some(text("a", "plain")));
        // The other bad: read from its copy.
        let (number, _) = dir_attributes_at(&mut v, "d");
        flip(&mut v, number);
        assert_eq!(v.attribute("d", "a").unwrap(), Some(text("a", "hashed")));
        v.set_attribute("d", text("b", "more")).unwrap();
        let mut v = clean(v);
        assert_eq!(names_of(&mut v, "d"), ["a", "b"]);
        v.clone_snapshot("s", "then").unwrap();
        assert_eq!(v.in_clone("then", |v| v.attributes("d")).unwrap(), [text("a", "hashed")]);
        clean(v);
    }

    #[test]
    fn a_query_names_no_directory_and_the_check_wants_none_in_an_index() {
        let mut v = mailbox();
        v.set_attribute("mail", text("from", "alice")).unwrap();
        v.set_attribute("mail/old", int("rating", 5)).unwrap();
        assert_eq!(found(&mut v, "", r#"from == "alice""#), ["d", "mail/a", "mail/old/c"]);
        assert_eq!(found(&mut v, "", "rating >= 5"), ["mail/a"]);
        assert_eq!(names_of(&mut v, "mail"), ["from"]);
        clean(v);
    }

    // ---- values past one block (version 24, taajfs-attrs-2) --------------

    use crate::format::{ATTRIBUTE_MORE_MAX, ATTRIBUTE_VALUE_MAX8, ATTRIBUTES_ROOM_BIG, ATTRIBUTE_HEAD, BIG_ATTRIBUTES_FIRST, MAGIC_ATTRIBUTES, MAGIC_BIG_ATTRIBUTES};

    /// `len` bytes in which no block repeats another (xorshift): a block
    /// of a list written in the wrong place, or its bytes cut at the
    /// wrong point, cannot read back the same.
    fn unrepeating(len: usize, seed: u32) -> Vec<u8> {
        let mut x = seed.wrapping_mul(2_654_435_761) | 1;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect()
    }

    fn raw(name: &str, len: usize, seed: u32) -> Attribute {
        Attribute::new(name, attribute_type::RAW, &unrepeating(len, seed))
    }

    /// The blocks of the attribute list of the file or the directory at
    /// `path` ("" the root): its first, then those it names.
    fn list_blocks(v: &mut Volume<MemDevice>, path: &str) -> Vec<u32> {
        let pointer = if path.is_empty() || v.lookup(path).unwrap().kind == TYPE_DIR { dir_attributes_at(v, path) } else { inode_of(v, path).attributes };
        v.attribute_blocks(pointer).unwrap()
    }

    /// How many blocks after the first a list of one attribute, of a
    /// name of one byte and a value of `len`, takes.
    fn more_for(len: usize) -> usize {
        (ATTRIBUTE_HEAD + 1 + len).saturating_sub(BLOCK_SIZE - BIG_ATTRIBUTES_FIRST).div_ceil(BLOCK_SIZE)
    }

    #[test]
    fn values_past_one_block_round_trip_at_each_boundary_and_raise_the_volume_to_24_only_then() {
        let mut v = checked();
        v.put("f", b"x").unwrap();
        // The longest one block holds: version 10's JAA8, as before.
        v.set_attribute("f", raw("x", ATTRIBUTE_VALUE_MAX8, 1)).unwrap();
        assert_eq!(v.superblock().version, VERSION_ATTRIBUTES);
        let blocks = list_blocks(&mut v, "f");
        assert_eq!(blocks.len(), 1);
        assert_eq!(magic_of(&mut v, blocks[0]), MAGIC_ATTRIBUTES);
        // A byte more: a big list, the volume 24.
        v.set_attribute("f", raw("x", ATTRIBUTE_VALUE_MAX8 + 1, 2)).unwrap();
        assert_eq!(v.superblock().version, VERSION_BIG_ATTRIBUTES);
        // (Counted from here: raising 10 to 24 gives the free map the
        // two levels of version 17, a block more.)
        v.set_attributes("f", Vec::new()).unwrap();
        let free = v.free_blocks();
        // On to the longest: a list of one more block and of two, either
        // side of the point where the first more block is full, and of
        // sixteen.
        let here = BLOCK_SIZE - BIG_ATTRIBUTES_FIRST;
        let full = here + BLOCK_SIZE - ATTRIBUTE_HEAD - 1;
        for (len, more) in [(ATTRIBUTE_VALUE_MAX8 + 1, 1), (full, 1), (full + 1, 2), (ATTRIBUTE_VALUE_MAX, ATTRIBUTE_MORE_MAX)] {
            assert_eq!(more_for(len), more, "{len}");
            v.set_attribute("f", raw("x", len, len as u32)).unwrap();
            assert_eq!(v.superblock().version, VERSION_BIG_ATTRIBUTES, "{len}");
            let blocks = list_blocks(&mut v, "f");
            assert_eq!(blocks.len(), 1 + more, "{len}");
            assert_eq!(magic_of(&mut v, blocks[0]), MAGIC_BIG_ATTRIBUTES);
            assert_eq!(v.attribute("f", "x").unwrap(), Some(raw("x", len, len as u32)), "{len}");
            assert_eq!(free - v.free_blocks(), 1 + more as u32, "{len}: the old list's blocks given back");
        }
        let mut v = clean(v);
        assert_eq!(v.attribute("f", "x").unwrap(), Some(raw("x", ATTRIBUTE_VALUE_MAX, ATTRIBUTE_VALUE_MAX as u32)));
        // Two values, all of the room a list has: 16 blocks after the first.
        let rest = ATTRIBUTES_ROOM_BIG - (ATTRIBUTE_HEAD + 1 + ATTRIBUTE_VALUE_MAX) - ATTRIBUTE_HEAD - 1;
        v.set_attribute("f", raw("y", rest, 7)).unwrap();
        assert_eq!(list_blocks(&mut v, "f").len(), 1 + ATTRIBUTE_MORE_MAX);
        assert_eq!(names_of(&mut v, "f"), ["x", "y"]);
        assert_eq!(v.attribute("f", "y").unwrap(), Some(raw("y", rest, 7)));
        // Past them: refused, nothing written.
        let generation = v.superblock().generation;
        assert!(matches!(v.set_attribute("f", raw("y", rest + 1, 7)), Err(Error::TooBig)));
        assert!(matches!(v.set_attribute("f", raw("x", ATTRIBUTE_VALUE_MAX + 1, 1)), Err(Error::BadSize)));
        assert_eq!(v.superblock().generation, generation);
        // Names (and heads) past one block's room: refused, however short
        // the values - what ATTRS answers stays one block's.
        v.put("g", b"").unwrap();
        let names: Vec<Attribute> = (0..16u8).map(|i| Attribute::new(&format!("{i:0>255}"), attribute_type::RAW, b"")).collect();
        let generation = v.superblock().generation;
        assert!(matches!(v.set_attributes("g", names), Err(Error::TooBig)));
        assert_eq!(v.superblock().generation, generation);
        v.delete("g").unwrap();
        // Taken away: every block back.
        v.set_attributes("f", Vec::new()).unwrap();
        assert_eq!(v.free_blocks(), free);
        v.set_attribute("f", raw("x", 30_000, 2)).unwrap();
        v.delete("f").unwrap();
        assert_eq!(v.free_blocks(), free + 2, "the list's blocks, the inode and its block");
        assert_eq!(clean(v).free_blocks(), free + 2);
    }

    #[test]
    fn a_directory_keeps_a_big_value_through_hashing_renames_and_snapshots() {
        let mut v = checked();
        v.make_directory("a").unwrap();
        v.set_attribute("a", raw("icon", 12_000, 1)).unwrap();
        v.set_attribute("", raw("wallpaper", 40_000, 2)).unwrap();
        assert_eq!(list_blocks(&mut v, "a").len(), 1 + more_for(12_000 + 3));
        for i in 0..300 {
            v.put(&format!("a/n{i}"), b"n").unwrap();
        }
        assert!(is_hashed(&mut v, "a"));
        v.snapshot("s").unwrap();
        v.set_attribute("a", raw("icon", 5_000, 3)).unwrap();
        v.rename("a", "b").unwrap();
        let mut v = clean(v);
        assert_eq!(v.attribute("b", "icon").unwrap(), Some(raw("icon", 5_000, 3)));
        assert_eq!(v.attribute("", "wallpaper").unwrap(), Some(raw("wallpaper", 40_000, 2)));
        v.clone_snapshot("s", "then").unwrap();
        assert_eq!(v.in_clone("then", |v| v.attribute("a", "icon")).unwrap(), Some(raw("icon", 12_000, 1)));
        v.delete_snapshot("s").unwrap();
        v.delete_clone("then").unwrap();
        for i in 0..300 {
            v.delete(&format!("b/n{i}")).unwrap();
        }
        v.delete("b").unwrap();
        clean(v);
    }

    #[test]
    fn a_volume_of_23_reads_and_stays_23_until_a_list_needs_more_than_a_block() {
        let mut v = checked();
        v.make_directory("d").unwrap();
        v.put("d/f", b"x").unwrap();
        v.set_attribute("d", text("a", "1")).unwrap();
        v.set_attribute("d/f", raw("b", ATTRIBUTE_VALUE_MAX8, 1)).unwrap();
        assert_eq!(v.superblock().version, VERSION_DIR_ATTRIBUTES);
        let mut v = clean(v);
        v.set_attribute("d/f", raw("b", 100, 2)).unwrap();
        v.rename("d", "e").unwrap();
        assert_eq!(v.superblock().version, VERSION_DIR_ATTRIBUTES, "nothing big: still 23");
        let mut v = clean(v);
        assert_eq!(v.attribute("e/f", "b").unwrap(), Some(raw("b", 100, 2)));
        v.set_attribute("e/f", raw("b", ATTRIBUTE_VALUE_MAX8 + 1, 3)).unwrap();
        assert_eq!(v.superblock().version, VERSION_BIG_ATTRIBUTES);
        let mut v = clean(v);
        assert_eq!(v.attribute("e/f", "b").unwrap(), Some(raw("b", ATTRIBUTE_VALUE_MAX8 + 1, 3)));
        assert_eq!(names_of(&mut v, "e"), ["a"]);
    }

    #[test]
    fn a_power_cut_while_a_big_value_is_set_leaves_the_old_list_or_the_new() {
        let mut v = checked();
        v.allow_records().unwrap();
        v.make_directory("d").unwrap();
        v.put("d/f", b"contents").unwrap();
        v.set_attribute("d/f", raw("a", 6_000, 1)).unwrap();
        v.set_attribute("d", text("small", "1")).unwrap();
        let base = v.into_device();
        let mut cuts = 0;
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let done = v.set_attribute("d/f", raw("a", 30_000, 2)).is_ok() && v.set_attribute("d", raw("big", 9_000, 3)).is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let mut v = Volume::mount(device).expect("volume must always mount");
            let at = format!("after {writes_allowed} writes");
            let file = v.attribute("d/f", "a").unwrap().unwrap();
            assert!(file == raw("a", 6_000, 1) || file == raw("a", 30_000, 2), "{at}");
            let dir = names_of(&mut v, "d");
            assert!(dir == ["small"] || dir == ["big", "small"], "{at}: {dir:?}");
            if dir.len() == 2 {
                assert_eq!(v.attribute("d", "big").unwrap(), Some(raw("big", 9_000, 3)), "{at}");
            }
            assert_eq!(contents(&mut v, "d/f"), b"contents", "{at}");
            v.check_against_walk("after a cut").unwrap();
            if done {
                assert_eq!(file, raw("a", 30_000, 2));
                assert_eq!(dir, ["big", "small"]);
                break;
            }
            cuts += 1;
        }
        assert!(cuts > 20, "only {cuts} cut points were tried");
    }

    #[test]
    fn a_damaged_block_of_a_big_list_is_found_and_repair_treats_it_as_the_first() {
        let mut v = checked();
        v.make_directory("d").unwrap();
        v.put("d/f", b"kept").unwrap();
        v.put("g", b"g").unwrap();
        v.set_attribute("d", raw("icon", 10_000, 1)).unwrap();
        v.set_attribute("g", raw("big", 10_000, 2)).unwrap();
        v.put("later", b"x").unwrap();
        // A block after the first: the list cannot be read, and says which.
        let dir_more = list_blocks(&mut v, "d")[2];
        let file_more = list_blocks(&mut v, "g")[1];
        flip(&mut v, dir_more);
        flip(&mut v, file_more);
        says_checksum(v.attributes("d"), dir_more);
        says_checksum(v.attributes("g"), file_more);
        assert_eq!(contents(&mut v, "d/f"), b"kept");
        let mut device = v.into_device();
        let report = check(&mut device).unwrap();
        let mut found: Vec<(String, Option<u32>)> = report.problems.iter().map(|p| (p.path.clone(), p.block)).collect();
        found.sort();
        assert_eq!(found, [("d".to_string(), Some(dir_more)), ("g".to_string(), Some(file_more))], "{:?}", report.problems);
        let (device, done, report) = repair(device).map_err(|(_, why)| why).unwrap();
        assert!(report.is_clean(), "{done:?} {:?}", report.problems);
        // As a damaged first block is: a directory's attributes dropped,
        // its names kept; the file put aside, as before.
        let mut v = Volume::mount(device).unwrap();
        assert_eq!(v.attributes("d").unwrap(), vec![]);
        assert_eq!(contents(&mut v, "d/f"), b"kept");
        clean(v);
    }

    #[test]
    fn a_big_lists_blocks_all_get_copies_and_are_scrubbed() {
        let mut v = checked();
        v.make_directory("d").unwrap();
        v.put("f", b"x").unwrap();
        v.set_attribute("d", raw("icon", 20_000, 1)).unwrap();
        v.set_attribute("f", raw("big", 20_000, 2)).unwrap();
        v.snapshot("s").unwrap();
        v.allow_copies().unwrap();
        let total = v.superblock().total_blocks;
        for path in ["d", "f"] {
            let blocks = list_blocks(&mut v, path);
            assert_eq!(blocks.len(), 5, "{path}: 20 KB past the first block's 3888 bytes is 4 more");
            for number in blocks {
                assert_eq!(v.read(number).unwrap(), v.read(copy_of(total, number)).unwrap(), "{path}: block {number}'s copy");
            }
        }
        // A block after the first bad, and a first: a scrub mends both.
        let file = list_blocks(&mut v, "f");
        flip(&mut v, file[3]);
        let dir = list_blocks(&mut v, "d");
        flip(&mut v, dir[0]);
        let mut scrub = v.scrub_start().unwrap();
        while !v.scrub_step(&mut scrub, 8).unwrap() {}
        assert_eq!((scrub.counts().mended, scrub.counts().lost), (2, 0), "{:?}", scrub.counts());
        // Bad again: read from the copies.
        flip(&mut v, file[2]);
        flip(&mut v, dir[4]);
        assert_eq!(v.attribute("f", "big").unwrap(), Some(raw("big", 20_000, 2)));
        assert_eq!(v.attribute("d", "icon").unwrap(), Some(raw("icon", 20_000, 1)));
        v.set_attribute("f", raw("big", 30_000, 3)).unwrap();
        let mut v = clean(v);
        assert_eq!(v.attribute("f", "big").unwrap(), Some(raw("big", 30_000, 3)));
        v.clone_snapshot("s", "then").unwrap();
        assert_eq!(v.in_clone("then", |v| v.attribute("f", "big")).unwrap(), Some(raw("big", 20_000, 2)));
        clean(v);
    }

    #[test]
    fn a_big_list_is_charged_every_block_and_the_check_agrees() {
        let mut v = checked();
        v.put("f", b"x").unwrap();
        v.set_quota(0, 100_000, 1_000).unwrap();
        let blocks = |v: &Volume<MemDevice>| v.quotas().unwrap()[&0].blocks;
        let before = blocks(&v);
        v.set_attribute("f", raw("a", 100, 1)).unwrap();
        assert_eq!(blocks(&v), before + 1);
        v.set_attribute("f", raw("a", ATTRIBUTE_VALUE_MAX, 1)).unwrap();
        assert_eq!(blocks(&v), before + 1 + ATTRIBUTE_MORE_MAX as u64);
        let mut v = clean(v);
        v.set_attribute("f", raw("a", 5_000, 1)).unwrap();
        assert_eq!(blocks(&v), before + 2);
        let mut v = clean(v);
        v.delete("f").unwrap();
        assert_eq!(blocks(&v), before - 2, "its inode and its block gone with it");
        clean(v);
    }

    // ---- indexes and queries (J112) ------------------------------------

    use crate::check::{check, repair, Kind};
    use crate::format::{VERSION_INDEXES, VERSION_INDEX_TREES, VERSION_NAME_TREES, INDEX_DIR as INDEXES};

    fn int(name: &str, value: i32) -> Attribute {
        Attribute::new(name, attribute_type::INT32, &value.to_le_bytes())
    }

    fn found(v: &mut Volume<MemDevice>, dir: &str, query: &str) -> Vec<String> {
        v.query(dir, query).unwrap_or_else(|e| panic!("{query}: {e}"))
    }

    /// Mail in two folders, indexed by sender and rating.
    fn mailbox() -> Volume<MemDevice> {
        let mut v = checked();
        v.make_directory("mail").unwrap();
        v.make_directory("mail/old").unwrap();
        for (path, from, rating) in [("mail/a", "alice", 5), ("mail/b", "bob", 2), ("mail/old/c", "alice", 1), ("d", "alice", 4)] {
            v.put(path, path.as_bytes()).unwrap();
            v.set_attribute(path, text("from", from)).unwrap();
            v.set_attribute(path, int("rating", rating)).unwrap();
        }
        v.put("mail/plain", b"no attributes").unwrap();
        v.make_index("from", attribute_type::STRING).unwrap();
        v.make_index("rating", attribute_type::INT32).unwrap();
        v
    }

    #[test]
    fn an_index_made_over_files_that_have_the_attribute_answers_queries() {
        let mut v = mailbox();
        assert_eq!(v.superblock().version, VERSION_NAME_TREES);
        assert_eq!(v.indexes().unwrap(), [("from".to_string(), attribute_type::STRING), ("rating".to_string(), attribute_type::INT32)]);
        assert_eq!(found(&mut v, "", r#"from == "alice""#), ["d", "mail/a", "mail/old/c"]);
        assert_eq!(found(&mut v, "", r#"from == "alice" && rating > 3"#), ["d", "mail/a"]);
        assert_eq!(found(&mut v, "", r#"rating < 2 || from == "b*""#), ["mail/b", "mail/old/c"]);
        assert_eq!(found(&mut v, "", r#"rating >= 2 && !(from == "alice")"#), ["mail/b"]);
        assert_eq!(found(&mut v, "", r#"rating > 0 && name == "?""#), ["d", "mail/a", "mail/b", "mail/old/c"]);
        assert_eq!(found(&mut v, "", r#"rating > 0 && name == "a""#), ["mail/a"]);
        assert_eq!(found(&mut v, "", r#"rating > 0 && size > 4"#), ["mail/a", "mail/b", "mail/old/c"]);
        // Only what the directory reaches, by paths from it.
        assert_eq!(found(&mut v, "mail", r#"from == "alice""#), ["a", "old/c"]);
        assert_eq!(found(&mut v, "/mail/old/", "rating > 0"), ["c"]);
        // The listing does not show the indexes; a path cannot reach them.
        assert!(!names(&mut v, "").iter().any(|n| n.starts_with('\x7f')));
        assert!(matches!(v.lookup(INDEXES), Err(Error::Name)));
        let mut v = clean(v);
        assert_eq!(found(&mut v, "mail", "rating == 5"), ["a"]);
        assert_eq!(contents(&mut v, "mail/a"), b"mail/a");
    }

    /// `query_file` (J113) says of each file, and of each of its names,
    /// what `query` says: by its keys in the plan's ranges, not by its
    /// attributes alone - an INT64 `rating` matches `rating > 3` but is
    /// in no INT32 index, so neither finds it.
    #[test]
    fn query_file_says_of_each_file_what_query_says() {
        let mut v = mailbox();
        v.make_index("name", attribute_type::STRING).unwrap();
        v.make_index("size", attribute_type::INT64).unwrap();
        v.link("mail/a", "mail/old/twin").unwrap();
        v.put("e", b"another type").unwrap();
        v.set_attribute("e", Attribute::new("rating", attribute_type::INT64, &9i64.to_le_bytes())).unwrap();
        v.symlink("ln", b"mail/a").unwrap();
        let files = ["mail/a", "mail/b", "mail/old/c", "d", "mail/plain", "mail/old/twin", "e", "ln"];
        let queries = [
            r#"from == "alice""#,
            "rating > 3",
            r#"rating > 3 || name == "b""#,
            r#"name == "t*" && size > 0"#,
            r#"from == "alice" && rating >= 5"#,
            "size >= 6",
            r#"name != "a" && rating < 9"#,
        ];
        for dir in ["", "mail", "mail/old"] {
            for text in queries {
                let found = v.query(dir, text).unwrap();
                let mut said_found = BTreeSet::new();
                for whole in files {
                    let Some(path) = (if dir.is_empty() { Some(whole) } else { whole.strip_prefix(dir).and_then(|p| p.strip_prefix('/')) }) else { continue };
                    let said = v.query_file(dir, path, text).unwrap().unwrap_or_else(|| panic!("{path}: no file"));
                    assert!(said.iter().any(|(name, _)| name == path), "{dir:?} {text}: {path} not among {said:?}");
                    for (name, finds) in said {
                        assert_eq!(finds, found.contains(&name), "{dir:?} {text}: {name}");
                        if finds {
                            said_found.insert(name);
                        }
                    }
                }
                assert_eq!(said_found.into_iter().collect::<Vec<_>>(), found, "{dir:?} {text}");
            }
        }
        assert_eq!(v.query_file("", "mail", "rating > 3").unwrap(), None, "a directory");
        assert_eq!(v.query_file("", "nothing", "rating > 3").unwrap(), None);
        assert_eq!(v.query_file("", "ln/x", "rating > 3").unwrap(), None, "past a link");
        assert!(matches!(v.query_file("", "d", "other > 1"), Err(Error::NotIndexed)));
        assert!(matches!(v.query_file("", "d", "rating >"), Err(Error::Query(_))));
    }

    /// A file's other names, for a live query (live-links-1): every
    /// other name, from the root, of a file with two or more; none of a
    /// file with one - numbered or not - a directory, nothing, a name
    /// past a symbolic link, or a volume with no indexes.
    #[test]
    fn other_names_are_a_files_names_but_the_one_asked() {
        let mut v = checked();
        v.put("f", b"x").unwrap();
        v.make_directory("dir").unwrap();
        v.link("f", "dir/g").unwrap();
        assert!(v.other_names("f").unwrap().is_empty(), "no indexes: no query to tell");
        let mut v = mailbox();
        v.link("mail/a", "mail/old/twin").unwrap();
        v.link("mail/a", "d2").unwrap();
        assert_eq!(v.other_names("mail/a").unwrap(), ["d2", "mail/old/twin"]);
        assert_eq!(v.other_names("mail/old/twin").unwrap(), ["d2", "mail/a"]);
        assert!(v.other_names("mail/b").unwrap().is_empty(), "numbered, one name");
        assert!(v.other_names("mail/plain").unwrap().is_empty(), "no number");
        v.symlink("ln", b"mail").unwrap();
        for none in ["mail", "", "nothing", "mail/nothing", "nothing/x", "ln/a", "ln"] {
            assert!(v.other_names(none).unwrap().is_empty(), "{none:?}");
        }
        // Names taken away and moved: what is left, where it is now.
        v.delete("d2").unwrap();
        v.rename("mail/old", "kept").unwrap();
        assert_eq!(v.other_names("mail/a").unwrap(), ["kept/twin"]);
        v.delete("mail/a").unwrap();
        assert!(v.other_names("kept/twin").unwrap().is_empty(), "one name again");
    }

    #[test]
    fn a_query_no_index_answers_or_that_is_not_one_is_refused() {
        let mut v = checked();
        v.put("f", b"x").unwrap();
        assert!(matches!(v.query("", "rating > 1"), Err(Error::NotIndexed)), "no indexes at all");
        let mut v = mailbox();
        assert!(matches!(v.query("", "other == 1"), Err(Error::NotIndexed)));
        assert!(matches!(v.query("", "rating > 1 || other == 1"), Err(Error::NotIndexed)));
        assert!(matches!(v.query("", r#"name == "a""#), Err(Error::NotIndexed)));
        assert!(matches!(v.query("", "rating >"), Err(Error::Query(_))));
        assert!(matches!(v.query("nothing", "rating > 1"), Err(Error::NotFound)));
        assert!(matches!(v.query("d", "rating > 1"), Err(Error::NotDirectory)));
        assert!(matches!(v.make_index("from", attribute_type::STRING), Err(Error::Exists)));
        assert!(matches!(v.make_index("from", attribute_type::INT64), Err(Error::Exists)));
        assert!(matches!(v.make_index("size", attribute_type::STRING), Err(Error::BadSize)), "a file's size is an int64");
        assert!(matches!(v.make_index("blob", attribute_type::RAW), Err(Error::BadSize)));
        assert!(matches!(v.make_index("", attribute_type::STRING), Err(Error::Name)));
        assert!(!v.remove_index("nothing").unwrap());
        assert!(v.remove_index("rating").unwrap());
        assert!(matches!(v.query("", "rating > 1"), Err(Error::NotIndexed)));
        assert_eq!(found(&mut v, "", r#"from == "bob""#), ["mail/b"]);
        // An attribute of another type than its index's is not in it.
        v.put("e", b"").unwrap();
        v.set_attribute("e", int("from", 7)).unwrap();
        assert!(matches!(v.query("", "from == 7"), Err(Error::NotIndexed)), "a number against a text index");
        clean(v);
    }

    #[test]
    fn the_indexes_follow_every_change_to_attributes_and_names() {
        let mut v = mailbox();
        // A new file, given an indexed attribute: numbered, and found.
        v.put("mail/new", b"new").unwrap();
        v.set_attribute("mail/new", int("rating", 9)).unwrap();
        assert_eq!(found(&mut v, "", "rating > 4"), ["mail/a", "mail/new"]);
        let mut v = clean(v);
        // A value changed; one removed; one not indexed changed.
        v.set_attribute("mail/a", int("rating", 1)).unwrap();
        v.remove_attribute("mail/b", "rating").unwrap();
        v.set_attribute("mail/old/c", text("note", "x")).unwrap();
        assert_eq!(found(&mut v, "", "rating < 3"), ["mail/a", "mail/old/c"]);
        assert_eq!(found(&mut v, "", r#"from == "bob""#), ["mail/b"]);
        let mut v = clean(v);
        // Renamed, moved, and a directory moved with what is in it.
        v.rename("mail/a", "mail/old/a2").unwrap();
        v.rename("mail/old", "archive").unwrap();
        assert_eq!(found(&mut v, "", r#"from == "alice""#), ["archive/a2", "archive/c", "d"]);
        assert_eq!(found(&mut v, "archive", "rating < 3"), ["a2", "c"]);
        let mut v = clean(v);
        // A second name: found by both; one removed, then the other.
        v.link("d", "mail/d2").unwrap();
        assert_eq!(found(&mut v, "", "rating == 4"), ["d", "mail/d2"]);
        let mut v = clean(v);
        v.delete("d").unwrap();
        assert_eq!(found(&mut v, "", "rating == 4"), ["mail/d2"]);
        let mut v = clean(v);
        v.delete("mail/d2").unwrap();
        assert!(found(&mut v, "", "rating == 4").is_empty());
        let mut v = clean(v);
        // Renamed over: what was there goes from the indexes.
        v.rename("mail/new", "archive/c").unwrap();
        assert_eq!(found(&mut v, "", "rating > 0"), ["archive/a2", "archive/c"]);
        assert_eq!(found(&mut v, "", "rating == 9"), ["archive/c"]);
        let mut v = clean(v);
        // Written, cut short, its mode changed: the attributes stay, and
        // the indexes with them.
        v.put("archive/c", b"rewritten").unwrap();
        v.write_at("archive/c", 2, b"XX").unwrap();
        v.truncate("archive/c", 3).unwrap();
        v.set_mode("archive/c", 0o600).unwrap();
        assert_eq!(found(&mut v, "", "rating == 9"), ["archive/c"]);
        // Every attribute gone at once (`set_attributes`, as cp does).
        v.set_attributes("archive/c", Vec::new()).unwrap();
        assert!(found(&mut v, "", "rating == 9").is_empty());
        let mut v = clean(v);
        // An index made later finds the files indexed already.
        v.set_attribute("mail/plain", text("note", "y")).unwrap();
        v.make_index("note", attribute_type::STRING).unwrap();
        // (mail/old/c, which had a note, was renamed over: gone.)
        assert_eq!(found(&mut v, "", r#"note == "?""#), ["mail/plain"]);
        clean(v);
    }

    /// Whether the index of `name` is a tree, not a list.
    fn is_tree(v: &mut Volume<MemDevice>, name: &str) -> bool {
        let root = v.root();
        let indexes = v.load_indexes(root).unwrap().unwrap();
        matches!(indexes.list.iter().find(|i| i.name == name).unwrap().body, IndexBody::Tree(_))
    }

    #[test]
    fn a_version_11_volume_keeps_its_lists_until_it_is_raised_and_then_they_become_trees() {
        let mut v = checked();
        v.make_directory("mail").unwrap();
        for (path, rating) in [("mail/a", 5), ("mail/b", 2), ("c", 7)] {
            v.put(path, b"").unwrap();
            v.set_attribute(path, int("rating", rating)).unwrap();
        }
        v.make_index_as("rating", attribute_type::INT32, VERSION_INDEXES).unwrap();
        assert_eq!(v.superblock().version, VERSION_INDEXES);
        assert!(!is_tree(&mut v, "rating"));
        // Changed on version 11: still a list, as version 11 wrote it.
        v.set_attribute("mail/b", int("rating", 9)).unwrap();
        v.delete("c").unwrap();
        assert!(!is_tree(&mut v, "rating"));
        assert_eq!(found(&mut v, "", "rating > 4"), ["mail/a", "mail/b"]);
        let mut v = clean(v);
        // Raised to version 12, its list is read as it is...
        v.raise_version(VERSION_INDEX_TREES).unwrap();
        assert!(!is_tree(&mut v, "rating"));
        assert_eq!(found(&mut v, "", "rating > 4"), ["mail/a", "mail/b"]);
        let mut v = clean(v);
        // ...until it changes: then it is written as a tree.
        v.put("mail/d", b"").unwrap();
        v.set_attribute("mail/d", int("rating", 6)).unwrap();
        assert!(is_tree(&mut v, "rating"));
        assert_eq!(found(&mut v, "", "rating > 4"), ["mail/a", "mail/b", "mail/d"]);
        // A new index makes every index again: trees, all of them.
        v.set_attribute("mail/d", text("from", "alice")).unwrap();
        v.make_index("from", attribute_type::STRING).unwrap();
        assert!(is_tree(&mut v, "from") && is_tree(&mut v, "rating"));
        assert_eq!(found(&mut v, "", r#"rating > 4 && from == "alice""#), ["mail/d"]);
        v.delete("mail/a").unwrap();
        assert_eq!(found(&mut v, "", "rating > 4"), ["mail/b", "mail/d"]);
        clean(v);
    }

    /// Whether the names map is a tree, not a list.
    fn names_are_tree(v: &mut Volume<MemDevice>) -> bool {
        let root = v.root();
        let mut indexes = v.load_indexes(root).unwrap().unwrap();
        v.load_names(&mut indexes).unwrap();
        matches!(indexes.names, Some(NameMap::Tree(_))) && indexes.names_inode.is_some()
    }

    #[test]
    fn a_version_12_names_list_becomes_a_tree_when_it_changes_on_13() {
        let mut v = checked();
        v.make_directory("mail").unwrap();
        v.put("mail/a", b"").unwrap();
        v.set_attribute("mail/a", int("rating", 5)).unwrap();
        v.make_index_as("rating", attribute_type::INT32, VERSION_INDEX_TREES).unwrap();
        assert_eq!(v.superblock().version, VERSION_INDEX_TREES);
        let root = v.root();
        let mut indexes = v.load_indexes(root).unwrap().unwrap();
        v.load_names(&mut indexes).unwrap();
        assert!(matches!(indexes.names, Some(NameMap::List(_))), "version 12 keeps a list");
        v.raise_version(VERSION_NAME_TREES).unwrap();
        // Read as a tree in memory, but on the disk a list until it changes.
        assert!(!names_are_tree(&mut v));
        assert_eq!(found(&mut v, "", "rating > 4"), ["mail/a"]);
        v.put("mail/b", b"").unwrap();
        v.set_attribute("mail/b", int("rating", 6)).unwrap();
        assert!(names_are_tree(&mut v));
        v.rename("mail", "post").unwrap();
        assert_eq!(found(&mut v, "", "rating > 4"), ["post/a", "post/b"]);
        clean(v);
    }

    #[test]
    fn directories_renamed_and_removed_leave_the_names_tree_true() {
        let mut v = mailbox();
        assert!(names_are_tree(&mut v));
        v.make_directory("mail/new").unwrap();
        v.rename("mail/old/c", "mail/new/c").unwrap();
        // old is empty now: removed, its records go with it.
        v.delete("mail/old").unwrap();
        // new renamed over an empty directory, which gives way.
        v.make_directory("empty").unwrap();
        v.rename("mail/new", "empty").unwrap();
        assert_eq!(found(&mut v, "", r#"from == "alice""#), ["d", "empty/c", "mail/a"]);
        assert_eq!(found(&mut v, "empty", "rating >= 1"), ["c"]);
        // A hard link: two names, both found.
        v.link("mail/a", "a-too").unwrap();
        assert_eq!(found(&mut v, "", "rating == 5"), ["a-too", "mail/a"]);
        let mut v = clean(v);
        v.rename("mail", "m").unwrap();
        assert_eq!(found(&mut v, "", "rating == 5"), ["a-too", "m/a"]);
        clean(v);
    }

    #[test]
    fn renaming_a_directory_writes_two_records_not_every_path_under_it() {
        // The blocks renaming a directory of 300 numbered files writes,
        // its names in a list (version 12) or a tree (13).
        let writes = |version: u32| -> usize {
            let mut device = MemDevice::new(16384);
            format(&mut device, 16384).unwrap();
            let mut v = Volume::mount(device).unwrap();
            v.allow_checksums().unwrap();
            // Three directories of long names: paths of about 250 bytes.
            let dirs = ["a", "b", "c"].map(|d| d.repeat(60));
            let under = format!("deep/{}", dirs.join("/"));
            v.make_directory("deep").unwrap();
            for at in 1..=3 {
                v.make_directory(&format!("deep/{}", dirs[..at].join("/"))).unwrap();
            }
            for i in 0..300 {
                let path = format!("{under}/{i}");
                v.put(&path, b"").unwrap();
                v.set_attribute(&path, int("rating", i)).unwrap();
            }
            v.make_index_as("rating", attribute_type::INT32, version).unwrap();
            let count = std::rc::Rc::new(core::cell::Cell::new(0));
            let mut v = Volume::mount(CountingWrites(v.into_device(), count.clone())).unwrap();
            v.rename("deep", "moved").unwrap();
            assert_eq!(v.query("", "rating == 7").unwrap(), [format!("moved/{}/7", dirs.join("/"))]);
            let written = count.get();
            clean(Volume::mount(v.into_device().0).unwrap());
            written
        };
        let (list, tree) = (writes(VERSION_INDEX_TREES), writes(VERSION_NAME_TREES));
        // The list holds 300 paths of about 250 bytes: 18 blocks, all
        // written again.
        assert!(list > tree + 5, "a list is written whole: {list} blocks, a tree {tree}");
        assert!(tree < 15, "a tree, a few nodes: {tree} blocks (the list: {list})");
    }

    /// A disk in memory that counts the blocks written to it.
    struct CountingWrites(MemDevice, std::rc::Rc<core::cell::Cell<usize>>);

    impl BlockDevice for CountingWrites {
        fn read_block(&mut self, number: u32, buffer: &mut Block) -> core::result::Result<(), DeviceError> {
            self.0.read_block(number, buffer)
        }
        fn write_block(&mut self, number: u32, buffer: &Block) -> core::result::Result<(), DeviceError> {
            self.1.set(self.1.get() + 1);
            self.0.write_block(number, buffer)
        }
        fn flush(&mut self) -> core::result::Result<(), DeviceError> {
            self.0.flush()
        }
    }

    #[test]
    fn a_change_to_a_big_index_writes_a_few_blocks_of_it_not_all() {
        // The blocks one attribute change writes, on a volume whose index
        // of 600 long values is a list (version 11), or a tree.
        let writes = |version: u32| -> usize {
            let mut device = MemDevice::new(16384);
            format(&mut device, 16384).unwrap();
            let mut v = Volume::mount(device).unwrap();
            v.allow_checksums().unwrap();
            v.make_directory("d").unwrap();
            for i in 0..600 {
                let path = format!("d/{i}");
                v.put(&path, b"").unwrap();
                v.set_attribute(&path, text("subject", &format!("{i:05}{}", "x".repeat(245)))).unwrap();
            }
            v.make_index_as("subject", attribute_type::STRING, version).unwrap();
            let count = std::rc::Rc::new(core::cell::Cell::new(0));
            let mut v = Volume::mount(CountingWrites(v.into_device(), count.clone())).unwrap();
            v.set_attribute("d/300", text("subject", "changed")).unwrap();
            assert_eq!(v.query("d", r#"subject == "changed""#).unwrap(), ["300"]);
            count.get()
        };
        let (list, tree) = (writes(VERSION_INDEXES), writes(VERSION_INDEX_TREES));
        // The list is about 155 KB: 38 blocks, every one written again.
        assert!(list > 38, "a list is written whole: {list} blocks");
        assert!(tree < 25, "a tree, a few nodes: {tree} blocks (the list: {list})");
    }

    #[test]
    fn a_files_own_name_size_and_time_are_indexed_and_kept_true_by_every_change() {
        let mut v = checked();
        v.make_directory("d").unwrap();
        v.put("d/small", b"12").unwrap();
        v.put("d/big", &[7u8; 5000]).unwrap();
        v.put("top", b"").unwrap();
        v.symlink("link", b"d/big").unwrap();
        assert!(matches!(v.make_index("modified", attribute_type::INT64), Err(Error::BadSize)));
        v.make_index("rating", attribute_type::INT32).unwrap();
        assert_eq!(v.superblock().version, VERSION_NAME_TREES, "an attribute's index alone: 13");
        assert!(v.remove_index("rating").unwrap());
        v.make_index("size", attribute_type::INT64).unwrap();
        assert_eq!(v.superblock().version, VERSION_OWN_INDEXES);
        v.make_index("name", attribute_type::STRING).unwrap();
        v.make_index("modified", attribute_type::TIME).unwrap();
        assert_eq!(found(&mut v, "", "size > 100"), ["d/big"]);
        // A symbolic link has no name, size or time an index keeps.
        assert_eq!(found(&mut v, "", r#"name == "*l*""#), ["d/small"]);
        let mut v = clean(v);
        // Written longer, cut short, made, given a time.
        v.write_at("d/small", 0, &[1u8; 300]).unwrap();
        assert_eq!(found(&mut v, "", "size > 100"), ["d/big", "d/small"]);
        v.truncate("d/big", 10).unwrap();
        assert_eq!(found(&mut v, "", "size > 100"), ["d/small"]);
        v.put("d/new", &[0u8; 200]).unwrap();
        v.create("empty").unwrap();
        assert_eq!(found(&mut v, "", "size > 100"), ["d/new", "d/small"]);
        assert_eq!(found(&mut v, "", "size == 0"), ["empty", "top"]);
        v.set_times("top", None, Some(7_000_000_000_000)).unwrap();
        assert_eq!(found(&mut v, "", "modified >= 7000"), ["top"]);
        let mut v = clean(v);
        // Named again, linked, unlinked: the name index follows.
        v.rename("d/new", "d/renamed").unwrap();
        assert_eq!(found(&mut v, "", r#"name == "re*""#), ["d/renamed"]);
        assert!(found(&mut v, "", r#"name == "new""#).is_empty());
        v.link("d/renamed", "other").unwrap();
        assert_eq!(found(&mut v, "", r#"name == "other""#), ["other"]);
        v.delete("d/renamed").unwrap();
        assert!(found(&mut v, "", r#"name == "renamed""#).is_empty());
        assert_eq!(found(&mut v, "", "size == 200"), ["other"]);
        v.delete("other").unwrap();
        assert!(found(&mut v, "", "size == 200").is_empty());
        // A rename over a file, and of a directory.
        v.rename("top", "empty").unwrap();
        v.rename("d", "e").unwrap();
        assert_eq!(found(&mut v, "", "size > 100"), ["e/small"]);
        assert_eq!(found(&mut v, "", r#"name == "empty""#), ["empty"]);
        let mut v = clean(v);
        // With an attribute's index beside them.
        v.set_attribute("e/small", int("rating", 4)).unwrap();
        v.make_index("rating", attribute_type::INT32).unwrap();
        assert_eq!(found(&mut v, "", r#"rating == 4 && size > 100 && name == "small""#), ["e/small"]);
        assert!(v.remove_index("size").unwrap() && v.remove_index("name").unwrap() && v.remove_index("modified").unwrap());
        v.put("after", b"no index of sizes now").unwrap();
        clean(v);
    }

    #[test]
    fn a_files_own_fields_not_in_their_index_are_found_by_the_check() {
        let mut v = checked();
        v.put("a", b"xyz").unwrap();
        v.make_index("size", attribute_type::INT64).unwrap();
        // A record dropped.
        let root = v.root();
        let mut indexes = v.load_indexes(root).unwrap().unwrap();
        let number = v.query("", "size == 3").unwrap().len() as u32;
        assert_eq!(number, 1);
        let index = &mut indexes.list[0];
        let records = match &mut index.body {
            IndexBody::Tree(tree) => tree.range(&mut FileNodes { volume: &mut v, inode: index.inode.as_ref(), cache: [None, None] }, None, None).unwrap(),
            IndexBody::List(_) => panic!("a tree on version 13"),
        };
        assert!(v.index_remove(&mut indexes.list[0], &records[0]).unwrap());
        let root = v.store_indexes(root, &mut indexes).unwrap();
        v.commit(root).unwrap();
        let mut device = v.into_device();
        let report = check(&mut device).unwrap();
        assert!(report.problems.iter().any(|p| p.what.contains("the index of size lacks file")), "{:?}", report.problems);
        // A file made as if no index of sizes were kept: no number.
        let (device, _, _) = repair(device).map_err(|(_, why)| why).unwrap();
        let mut v = Volume::mount(device).unwrap();
        let dir = v.find_in(v.root(), INDEXES).unwrap().unwrap();
        v.own_indexes = Some(((dir.inode, dir.check), false));
        v.put("loose", b"").unwrap();
        let mut device = v.into_device();
        let report = check(&mut device).unwrap();
        assert!(report.problems.iter().any(|p| p.what.contains("loose has size, and no number")), "{:?}", report.problems);
    }

    #[test]
    fn a_power_cut_while_a_file_whose_size_is_indexed_is_written_leaves_old_or_new() {
        let mut v = checked();
        v.put("a", b"x").unwrap();
        v.make_index("size", attribute_type::INT64).unwrap();
        let base = v.into_device();
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let done = v.write_at("a", 0, &[1u8; 5000]).is_ok() && v.put("b", b"new").is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            assert!(check(&mut device).unwrap().is_clean(), "after {writes_allowed} writes");
            let mut v = Volume::mount(device).unwrap();
            let (one, big) = (v.query("", "size == 1").unwrap(), v.query("", "size == 5000").unwrap());
            assert!((one == ["a"]) != (big == ["a"]), "after {writes_allowed} writes: {one:?} {big:?}");
            if done {
                assert_eq!(v.query("", "size == 3").unwrap(), ["b"]);
                break;
            }
        }
    }

    #[test]
    fn many_files_in_an_index_of_several_blocks_are_found_by_range() {
        let mut v = checked();
        v.make_index("n", attribute_type::INT64).unwrap();
        v.make_directory("d").unwrap();
        for i in 0..400i64 {
            let path = format!("d/{i:03}-with-a-longer-name-to-fill-the-names-map");
            v.put(&path, b"").unwrap();
            v.set_attribute(&path, Attribute::new("n", attribute_type::INT64, &(i - 200).to_le_bytes())).unwrap();
        }
        assert_eq!(v.query("", "n >= -10 && n < 10").unwrap().len(), 20);
        assert_eq!(v.query("d", "n > 198").unwrap(), ["399-with-a-longer-name-to-fill-the-names-map"]);
        assert_eq!(v.query("", "n == -200.5 || n == 0.0").unwrap().len(), 1);
        let mut v = clean(v);
        assert_eq!(v.query("", "n != 0").unwrap().len(), 399);
    }

    #[test]
    fn a_power_cut_while_an_index_is_made_or_kept_leaves_old_or_new_state() {
        let mut base = checked();
        for path in ["a", "b"] {
            base.put(path, b"x").unwrap();
            base.set_attribute(path, int("rating", 3)).unwrap();
        }
        base.allow_checksums().unwrap();
        let base = base.into_device();
        // Made: all of it, or none.
        let mut cuts = 0;
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let done = v.make_index("rating", attribute_type::INT32).is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            assert!(check(&mut device).unwrap().is_clean(), "after {writes_allowed} writes");
            let mut v = Volume::mount(device).expect("volume must always mount");
            match v.query("", "rating == 3") {
                Ok(found) => assert_eq!(found, ["a", "b"], "after {writes_allowed} writes"),
                Err(Error::NotIndexed) => assert!(!done, "after {writes_allowed} writes"),
                Err(e) => panic!("after {writes_allowed} writes: {e}"),
            }
            if done {
                break;
            }
            cuts += 1;
        }
        assert!(cuts > 3, "only {cuts} cut points were tried");
        // Kept: a value changed is in the index with the file, or not.
        let mut v = Volume::mount(MemDevice { blocks: base.blocks.clone(), writes_left: None }).unwrap();
        v.make_index("rating", attribute_type::INT32).unwrap();
        let base = v.into_device();
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let done = v.set_attribute("a", int("rating", 7)).is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            assert!(check(&mut device).unwrap().is_clean(), "after {writes_allowed} writes");
            let mut v = Volume::mount(device).unwrap();
            let seven = v.query("", "rating == 7").unwrap();
            let rating = v.attribute("a", "rating").unwrap().unwrap().value;
            assert_eq!(seven.is_empty(), rating == 3i32.to_le_bytes(), "after {writes_allowed} writes");
            if done {
                assert_eq!(seven, ["a"]);
                break;
            }
        }
    }

    #[test]
    fn indexes_that_do_not_say_what_the_tree_has_are_found_and_made_again() {
        let mut v = mailbox();
        // Damage only a check can see: a record dropped from an index,
        // and a name from the names map - files rewritten whole.
        let root = v.root();
        let mut indexes = v.load_indexes(root).unwrap().unwrap();
        let at = indexes.list.iter().position(|i| i.name == "rating").unwrap();
        let index = &mut indexes.list[at];
        let IndexBody::Tree(tree) = &mut index.body else { panic!("an index made on version 12 is a tree") };
        let first = tree.range(&mut FileNodes { volume: &mut v, inode: index.inode.as_ref(), cache: [None, None] }, None, None).unwrap()[0].clone();
        assert!(v.index_remove(index, &first).unwrap());
        let path = v.names_paths(&mut indexes, first.1).unwrap()[0].clone();
        assert!(v.names_remove(&mut indexes, first.1, &path).unwrap());
        let root = v.store_indexes(root, &mut indexes).unwrap();
        v.commit(root).unwrap();
        let mut device = v.into_device();
        let report = check(&mut device).unwrap();
        assert!(matches!(report.problems[..], [crate::check::Problem { kind: Kind::Indexes, .. }]), "{:?}", report.problems);
        assert!(report.problems[0].what.contains("lacks"), "{}", report.problems[0].what);
        let (device, done, report) = repair(device).map_err(|(_, why)| why).unwrap();
        assert!(report.is_clean(), "{:?}", report.problems);
        assert_eq!(done, ["made the indexes again from the tree"]);
        let mut v = Volume::mount(device).unwrap();
        assert_eq!(found(&mut v, "", "rating > 0"), ["d", "mail/a", "mail/b", "mail/old/c"]);
    }

    // ---- snapshots (J114) ----------------------------------------------

    fn snapshot_bytes(v: &mut Volume<MemDevice>, snapshot: &str, path: &str) -> Vec<u8> {
        let file = v.snapshot_lookup(snapshot, path).unwrap();
        let mut out = vec![0; file.size as usize];
        assert_eq!(v.snapshot_read_at(&file, 0, &mut out).unwrap(), out.len());
        out
    }

    fn sorted_names(list: Vec<FileInfo>) -> Vec<String> {
        let mut names: Vec<String> = list.into_iter().map(|f| f.name).collect();
        names.sort();
        names
    }

    fn bytes(len: usize, seed: u8) -> Vec<u8> {
        (0..len).map(|i| (i as u8).wrapping_mul(13).wrapping_add(seed)).collect()
    }

    #[test]
    fn a_snapshot_keeps_the_tree_as_it_was_while_the_live_one_changes() {
        let mut v = checked();
        v.make_directory("d").unwrap();
        v.put("d/small", b"before").unwrap();
        v.put("big", &bytes(5 * BLOCK_SIZE + 7, 1)).unwrap();
        v.link("d/small", "second").unwrap();
        v.set_attribute("big", int("rating", 4)).unwrap();
        v.make_index("rating", attribute_type::INT32).unwrap();
        v.make_index("size", attribute_type::INT64).unwrap();
        assert_eq!(v.superblock().version, VERSION_OWN_INDEXES);
        v.snapshot("one").unwrap();
        assert_eq!(v.superblock().version, VERSION_SNAPSHOTS);
        // Every kind of change to the live tree.
        v.put("d/small", b"after").unwrap();
        v.write_at("big", BLOCK_SIZE as u64, &bytes(BLOCK_SIZE, 9)).unwrap();
        v.set_attribute("big", int("rating", 1)).unwrap();
        v.delete("second").unwrap();
        v.rename("d", "e").unwrap();
        v.put("new", b"n").unwrap();
        v.truncate("big", 100).unwrap();
        assert_eq!(read(&mut v, "e/small"), b"after");
        assert!(matches!(v.lookup("d"), Err(Error::NotFound)));
        assert_eq!(v.query("", "rating == 1").unwrap(), ["big"]);
        // The snapshot: as it was, its second name too (its own inode
        // table), and nothing hidden listed.
        assert_eq!(snapshot_bytes(&mut v, "one", "d/small"), b"before");
        assert_eq!(snapshot_bytes(&mut v, "one", "second"), b"before");
        assert_eq!(snapshot_bytes(&mut v, "one", "big"), bytes(5 * BLOCK_SIZE + 7, 1));
        assert_eq!(sorted_names(v.snapshot_list("one", "").unwrap()), ["big", "d", "second"]);
        assert!(matches!(v.snapshot_lookup("one", "new"), Err(Error::NotFound)));
        assert!(matches!(v.snapshot_lookup("two", "big"), Err(Error::NotFound)));
        assert_eq!(sorted_names(v.list_in("").unwrap()), ["big", "e", "new"]);
        assert_eq!(v.snapshots().unwrap(), ["one"]);
        // Names: one each, of one path name, not hidden.
        assert!(matches!(v.snapshot("one"), Err(Error::Exists)));
        for bad in ["", "a/b", "..", "\x7fx", "/one"] {
            assert!(matches!(v.snapshot(bad), Err(Error::Name)), "{bad:?}");
        }
        // A second one, of the tree now: the first is not in it.
        v.snapshot("two").unwrap();
        assert_eq!(sorted_names(v.snapshot_list("two", "").unwrap()), ["big", "e", "new"]);
        let mut both = v.snapshots().unwrap();
        both.sort();
        assert_eq!(both, ["one", "two"]);
        // The check walks each, and finds the free map right; after a
        // mount everything reads the same.
        // Read through `read_at` with access times kept: the live file of
        // the same path is not touched.
        v.keep_access_times(true);
        let accessed = v.metadata("big").unwrap().accessed;
        fn later() -> u64 {
            9_000_000_000_000
        }
        v.set_clock(later);
        let file = v.snapshot_lookup("one", "big").unwrap();
        let mut buffer = [0u8; 16];
        assert_eq!(v.read_at(&file, 0, &mut buffer).unwrap(), 16);
        assert_eq!(v.metadata("big").unwrap().accessed, accessed);
        // (As a read of the live file would change it.)
        let live = v.lookup("big").unwrap();
        v.read_at(&live, 0, &mut buffer).unwrap();
        assert_ne!(v.metadata("big").unwrap().accessed, accessed);
        v.keep_access_times(false);
        let mut v = clean(v);
        assert_eq!(snapshot_bytes(&mut v, "one", "d/small"), b"before");
        assert_eq!(snapshot_bytes(&mut v, "two", "e/small"), b"after");
        assert_eq!(v.query("", "size == 5").unwrap(), ["e/small"]);
    }

    #[test]
    fn a_block_is_free_only_when_no_snapshot_reaches_it() {
        let mut v = checked();
        let blocks = 40;
        v.put("a", &bytes(blocks * BLOCK_SIZE, 3)).unwrap();
        v.snapshot("s").unwrap();
        let held = v.free_blocks();
        v.delete("a").unwrap();
        // The snapshot keeps a's blocks: a few directory blocks change,
        // nothing like 40 come back.
        assert!(v.free_blocks() < held + 4, "{} {held}", v.free_blocks());
        let before = v.free_blocks();
        v.delete_snapshot("s").unwrap();
        assert!(v.free_blocks() >= before + blocks as u32, "{} {before}", v.free_blocks());
        assert!(v.snapshots().unwrap().is_empty());
        let root = v.root();
        assert!(v.snapshots_dir(root).unwrap().is_none(), "the last one takes the directory with it");
        // Three generations of one file, the middle snapshot deleted:
        // the others read as they were.
        v.put("x", &bytes(3 * BLOCK_SIZE, 1)).unwrap();
        v.snapshot("s1").unwrap();
        v.put("x", &bytes(3 * BLOCK_SIZE, 2)).unwrap();
        v.snapshot("s2").unwrap();
        v.put("x", &bytes(3 * BLOCK_SIZE, 3)).unwrap();
        v.snapshot("s3").unwrap();
        v.put("x", &bytes(3 * BLOCK_SIZE, 4)).unwrap();
        v.delete_snapshot("s2").unwrap();
        assert!(matches!(v.delete_snapshot("s2"), Err(Error::NotFound)));
        assert_eq!(snapshot_bytes(&mut v, "s1", "x"), bytes(3 * BLOCK_SIZE, 1));
        assert_eq!(snapshot_bytes(&mut v, "s3", "x"), bytes(3 * BLOCK_SIZE, 3));
        assert_eq!(read(&mut v, "x"), bytes(3 * BLOCK_SIZE, 4));
        let mut v = clean(v);
        v.delete_snapshot("s1").unwrap();
        v.delete_snapshot("s3").unwrap();
        clean(v);
    }

    #[test]
    fn rolling_back_makes_the_live_tree_the_snapshot_again() {
        let mut v = checked();
        v.put("a", b"one").unwrap();
        v.make_index("size", attribute_type::INT64).unwrap();
        v.snapshot("before").unwrap();
        v.put("a", b"three").unwrap();
        v.put("b", &bytes(2 * BLOCK_SIZE, 5)).unwrap();
        v.make_directory("dir").unwrap();
        v.snapshot("after").unwrap();
        v.delete("a").unwrap();
        v.roll_back("before").unwrap();
        assert_eq!(read(&mut v, "a"), b"one");
        assert!(matches!(v.lookup("b"), Err(Error::NotFound)));
        assert_eq!(sorted_names(v.list_in("").unwrap()), ["a"]);
        // The indexes are the snapshot's too; the snapshots all stay.
        assert_eq!(v.query("", "size == 3").unwrap(), ["a"]);
        assert!(v.query("", "size == 5").unwrap().is_empty());
        let mut all = v.snapshots().unwrap();
        all.sort();
        assert_eq!(all, ["after", "before"]);
        // Forward again, to the other one; and on from there.
        v.roll_back("after").unwrap();
        assert_eq!(read(&mut v, "a"), b"three");
        assert_eq!(read(&mut v, "b"), bytes(2 * BLOCK_SIZE, 5));
        v.put("c", b"later").unwrap();
        assert!(matches!(v.roll_back("never"), Err(Error::NotFound)));
        let mut v = clean(v);
        assert_eq!(v.query("", "size == 5").unwrap(), ["a", "c"]);
    }

    #[test]
    fn snapshots_taken_and_deleted_while_changes_are_held() {
        let mut v = checked();
        v.put("a", b"zero").unwrap();
        v.snapshot("first").unwrap();
        v.hold();
        v.put("a", b"held 1").unwrap();
        v.snapshot("held").unwrap();
        v.put("a", b"held 2").unwrap();
        v.snapshot("gone").unwrap();
        v.put("b", &bytes(2 * BLOCK_SIZE, 1)).unwrap();
        v.delete_snapshot("gone").unwrap();
        v.commit_held().unwrap();
        assert_eq!(snapshot_bytes(&mut v, "held", "a"), b"held 1");
        assert_eq!(snapshot_bytes(&mut v, "first", "a"), b"zero");
        assert_eq!(read(&mut v, "a"), b"held 2");
        // A failed change while holding gives back what it took, with
        // the snapshots' blocks still used.
        v.hold();
        v.put("c", b"c").unwrap();
        assert!(v.snapshot("held").is_err());
        assert!(v.roll_back("nope").is_err());
        v.commit_held().unwrap();
        clean(v);
    }

    #[test]
    fn a_snapshot_of_a_volume_raised_from_version_7_is_upgraded_with_it() {
        let mut v = fresh_big();
        v.allow_free_map().unwrap();
        v.put("a", &bytes(3 * BLOCK_SIZE, 1)).unwrap();
        v.make_directory("d").unwrap();
        v.put("d/b", b"b").unwrap();
        v.snapshot("old").unwrap();
        v.put("a", b"new").unwrap();
        v.upgrade().unwrap();
        let mut device = v.into_device();
        let report = check(&mut device).unwrap();
        assert!(report.is_clean(), "{:?}", report.problems);
        let mut v = Volume::mount(device).unwrap();
        assert_eq!(snapshot_bytes(&mut v, "old", "a"), bytes(3 * BLOCK_SIZE, 1));
        assert_eq!(snapshot_bytes(&mut v, "old", "d/b"), b"b");
        assert_eq!(read(&mut v, "a"), b"new");
    }

    #[test]
    fn a_power_cut_while_snapshots_change_leaves_old_or_new() {
        let mut v = checked();
        v.put("a", &bytes(BLOCK_SIZE + 1, 1)).unwrap();
        v.snapshot("s").unwrap();
        v.put("a", b"changed").unwrap();
        let base = v.into_device();
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let done = v.snapshot("t").is_ok() && v.roll_back("s").is_ok() && v.put("b", b"b").is_ok() && v.delete_snapshot("t").is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let report = check(&mut device).unwrap();
            assert!(report.is_clean(), "after {writes_allowed} writes: {:?}", report.problems);
            let mut v = Volume::mount(device).unwrap();
            assert_eq!(snapshot_bytes(&mut v, "s", "a"), bytes(BLOCK_SIZE + 1, 1), "after {writes_allowed} writes");
            let a = read(&mut v, "a");
            assert!(a == b"changed" || a == bytes(BLOCK_SIZE + 1, 1), "after {writes_allowed} writes");
            if done {
                assert_eq!(v.snapshots().unwrap(), ["s"]);
                assert_eq!(read(&mut v, "b"), b"b");
                break;
            }
        }
    }

    #[test]
    fn a_damaged_snapshot_is_found_and_repair_deletes_it() {
        let mut v = checked();
        v.put("keep", b"kept").unwrap();
        v.put("a", &bytes(2 * BLOCK_SIZE, 1)).unwrap();
        v.snapshot("s").unwrap();
        v.snapshot("good").unwrap();
        v.put("a", b"new").unwrap();
        // The old a's inode: reached by the snapshots alone now.
        let old = v.snapshot_lookup("s", "a").unwrap().inode;
        v.delete_snapshot("good").unwrap();
        flip(&mut v, old);
        let mut device = v.into_device();
        let report = check(&mut device).unwrap();
        let found: Vec<(String, Kind)> = report.problems.iter().map(|p| (p.path.clone(), p.kind)).collect();
        assert_eq!(found, [(format!("{SNAPSHOTS_DIR}/s"), Kind::Damaged)], "{:?}", report.problems);
        assert!(report.problems[0].what.contains("the snapshot \"s\" is damaged: a:"), "{}", report.problems[0].what);
        let Ok((device, done, after)) = repair(device) else { panic!("not repaired") };
        assert!(after.is_clean(), "{:?}", after.problems);
        assert_eq!(done.len(), 1, "{done:?}");
        assert!(done[0].starts_with("deleted it: the snapshot \"s\" is damaged"), "{done:?}");
        let mut v = Volume::mount(device).unwrap();
        assert!(v.snapshots().unwrap().is_empty());
        assert_eq!(read(&mut v, "a"), b"new");
        assert_eq!(read(&mut v, "keep"), b"kept");
    }

    // ---- when a snapshot was taken (j114-rest-1) ---------------------------

    std::thread_local! {
        /// The clock `set_now` sets, this test's alone.
        static NOW: core::cell::Cell<u64> = const { core::cell::Cell::new(0) };
    }

    fn now() -> u64 {
        NOW.with(core::cell::Cell::get)
    }

    fn set_now(seconds: u64) {
        NOW.with(|now| now.set(seconds * 1_000_000_000));
    }

    fn sorted_times(mut times: Vec<(String, u64)>) -> Vec<(String, u64)> {
        times.sort();
        times
    }

    const S: u64 = 1_000_000_000;

    /// A snapshot keeps when it was taken, a clone when it was made, a roll
    /// back's kept tree when it was rolled back: through writes in the
    /// clone (held or not), other snapshots taken and deleted, a remount and
    /// the check - and older entries, or none with no clock, read 0.
    #[test]
    fn a_snapshot_keeps_when_it_was_taken() {
        let mut v = checked();
        v.set_clock(now);
        v.put("a", b"one").unwrap();
        set_now(1_765_000_000);
        v.snapshot("first").unwrap();
        set_now(1_765_000_100);
        v.put("a", b"two").unwrap();
        v.snapshot("second").unwrap();
        set_now(1_765_000_200);
        v.clone_snapshot("first", "c").unwrap();
        assert_eq!(sorted_times(v.snapshot_times().unwrap()), [(String::from("first"), 1_765_000_000 * S), (String::from("second"), 1_765_000_100 * S)]);
        assert_eq!(v.clone_times().unwrap(), [(String::from("c"), 1_765_000_200 * S)]);
        // Written in, later: the clone was still made when it was.
        set_now(1_765_000_300);
        v.in_clone("c", |v| v.put("new", b"in the clone")).unwrap();
        v.hold();
        v.in_clone("c", |v| v.put("held", b"held in the clone")).unwrap();
        v.put("live", b"live").unwrap();
        v.commit_held().unwrap();
        v.in_clone("c", |v| v.delete("new")).unwrap();
        assert_eq!(v.clone_times().unwrap(), [(String::from("c"), 1_765_000_200 * S)]);
        assert_eq!(clone_bytes(&mut v, "c", "held"), b"held in the clone");
        // Others taken and deleted: each keeps its own.
        set_now(1_765_000_400);
        v.snapshot("third").unwrap();
        v.delete_snapshot("second").unwrap();
        // A roll back's kept tree: when it was rolled back.
        set_now(1_765_000_500);
        v.roll_back_keeping("first", Some("undone")).unwrap();
        let want = [
            (String::from("first"), 1_765_000_000 * S),
            (String::from("third"), 1_765_000_400 * S),
            (String::from("undone"), 1_765_000_500 * S),
        ];
        assert_eq!(sorted_times(v.snapshot_times().unwrap()), want);
        assert_eq!(read(&mut v, "a"), b"one");
        // On the disk: a remount reads the same, and the check is clean.
        let mut v = remount(v);
        assert_eq!(sorted_times(v.snapshot_times().unwrap()), want);
        assert_eq!(v.clone_times().unwrap(), [(String::from("c"), 1_765_000_200 * S)]);
        assert_eq!(sorted_names_of(v.snapshots().unwrap()), ["first", "third", "undone"], "the names as before");
        let mut device = v.into_device();
        let report = check(&mut device).unwrap();
        assert!(report.is_clean(), "{:?}", report.problems);
        // No clock: not known, 0 - as an entry older code wrote.
        let mut v = Volume::mount(device).unwrap();
        v.snapshot("unclocked").unwrap();
        assert!(v.snapshot_times().unwrap().contains(&(String::from("unclocked"), 0)));
        // The clone deleted: gone from the list, nothing else.
        v.delete_clone("c").unwrap();
        assert!(v.clone_times().unwrap().is_empty());
        assert_eq!(v.snapshot_times().unwrap().len(), 4);
    }

    fn sorted_names_of(mut names: Vec<String>) -> Vec<String> {
        names.sort();
        names
    }

    // ---- writable clones and roll back (snap-2) ---------------------------

    /// What `path` holds in the clone `clone`.
    fn clone_bytes(v: &mut Volume<MemDevice>, clone: &str, path: &str) -> Vec<u8> {
        v.in_clone(clone, |v| {
            let file = v.lookup(path)?;
            v.read_all(&file)
        })
        .unwrap()
    }

    #[test]
    fn a_clone_is_a_tree_of_its_own_that_starts_as_the_snapshot() {
        let mut v = checked();
        v.make_directory("d").unwrap();
        v.put("d/small", b"before").unwrap();
        v.put("big", &bytes(6 * BLOCK_SIZE + 3, 1)).unwrap();
        v.link("d/small", "second").unwrap();
        v.make_index("size", attribute_type::INT64).unwrap();
        v.snapshot("s").unwrap();
        let free = v.free_blocks();
        v.clone_snapshot("s", "c").unwrap();
        // Nearly free: an entry, and the directories it is written into.
        assert!(free - v.free_blocks() < 4, "{} {free}", v.free_blocks());
        assert_eq!(v.clones().unwrap(), ["c"]);
        assert_eq!(v.snapshots().unwrap(), ["s"], "a clone is not listed as a snapshot");
        // Every kind of change, in the clone.
        v.in_clone("c", |v| {
            assert_eq!(read(v, "d/small"), b"before");
            v.put("d/small", b"in the clone")?;
            v.write_at("big", BLOCK_SIZE as u64, &bytes(BLOCK_SIZE, 9))?;
            v.put("new", b"only in the clone")?;
            v.rename("d/small", "moved")?;
            v.delete("second")?;
            v.make_directory("e")?;
            Ok(())
        })
        .unwrap();
        // The live tree and the snapshot are as they were.
        assert_eq!(read(&mut v, "d/small"), b"before");
        assert_eq!(read(&mut v, "second"), b"before");
        assert!(matches!(v.lookup("new"), Err(Error::NotFound)));
        assert_eq!(snapshot_bytes(&mut v, "s", "big"), bytes(6 * BLOCK_SIZE + 3, 1));
        assert_eq!(read(&mut v, "big"), bytes(6 * BLOCK_SIZE + 3, 1));
        // The clone is as it was left, its index its own.
        let mut want = bytes(6 * BLOCK_SIZE + 3, 1);
        want[BLOCK_SIZE..2 * BLOCK_SIZE].copy_from_slice(&bytes(BLOCK_SIZE, 9));
        assert_eq!(clone_bytes(&mut v, "c", "big"), want);
        assert_eq!(clone_bytes(&mut v, "c", "moved"), b"in the clone");
        let (listed, found) = v
            .in_clone("c", |v| Ok((sorted_names(v.list_in("")?), v.query("", "size == 17")?)))
            .unwrap();
        assert_eq!(listed, ["big", "d", "e", "moved", "new"]);
        assert_eq!(found, ["new"]);
        assert!(v.query("", "size == 17").unwrap().is_empty(), "the live tree's index is not the clone's");
        // The live tree changes on, alone.
        v.put("live", b"live").unwrap();
        assert!(matches!(v.in_clone("c", |v| v.lookup("live")), Err(Error::NotFound)));
        // Not inside a clone: snapshots, roll backs, clones.
        assert!(matches!(v.in_clone("c", |v| v.snapshot("t")), Err(Error::InClone(_))));
        assert!(matches!(v.in_clone("c", |v| v.roll_back("s")), Err(Error::InClone(_))));
        assert!(matches!(v.in_clone("c", |v| v.clone_snapshot("s", "d")), Err(Error::InClone(_))));
        assert!(matches!(v.in_clone("c", |v| v.in_clone("c", |_| Ok(()))), Err(Error::InClone(_))));
        assert!(matches!(v.in_clone("c", |v| v.delete_snapshot("s")), Err(Error::InClone(_))));
        // Names: no second clone by one name, none of a missing snapshot.
        assert!(matches!(v.clone_snapshot("s", "c"), Err(Error::Exists)));
        assert!(matches!(v.clone_snapshot("none", "x"), Err(Error::NotFound)));
        assert!(matches!(v.in_clone("none", |_| Ok(())), Err(Error::NotFound)));
        assert!(matches!(v.clone_snapshot("s", "a/b"), Err(Error::Name)));
        // A snapshot and a clone may share a name: different entries.
        v.clone_snapshot("s", "s").unwrap();
        let mut v = clean(v);
        assert_eq!(clone_bytes(&mut v, "c", "new"), b"only in the clone");
        // Deleted: the snapshot stays, and so does the other clone.
        v.delete_clone("c").unwrap();
        assert!(matches!(v.delete_clone("c"), Err(Error::NotFound)));
        assert_eq!(v.clones().unwrap(), ["s"]);
        assert_eq!(snapshot_bytes(&mut v, "s", "d/small"), b"before");
        clean(v);
    }

    #[test]
    fn a_damaged_clone_is_found_as_a_clone_and_repair_deletes_it_alone() {
        let mut v = checked();
        v.put("keep", b"kept").unwrap();
        v.snapshot("s").unwrap();
        v.clone_snapshot("s", "c").unwrap();
        v.in_clone("c", |v| v.put("mine", &bytes(2 * BLOCK_SIZE, 1))).unwrap();
        // The clone's own file's inode: reached by the clone alone.
        let own = v.in_clone("c", |v| v.lookup("mine")).unwrap().inode;
        flip(&mut v, own);
        let mut device = v.into_device();
        let report = check(&mut device).unwrap();
        let found: Vec<(String, Kind)> = report.problems.iter().map(|p| (p.path.clone(), p.kind)).collect();
        assert_eq!(found, [(format!("{SNAPSHOTS_DIR}/{CLONE_MARK}c"), Kind::Damaged)], "{:?}", report.problems);
        assert!(report.problems[0].what.contains("the clone \"c\" is damaged: mine:"), "{}", report.problems[0].what);
        let Ok((device, done, after)) = repair(device) else { panic!("not repaired") };
        assert!(after.is_clean(), "{:?}", after.problems);
        assert_eq!(done.len(), 1, "{done:?}");
        let mut v = Volume::mount(device).unwrap();
        assert!(v.clones().unwrap().is_empty());
        assert_eq!(v.snapshots().unwrap(), ["s"]);
        assert_eq!(read(&mut v, "keep"), b"kept");
    }

    #[test]
    fn changes_held_in_a_clone_go_to_the_disk_together() {
        let mut v = checked();
        v.put("a", b"zero").unwrap();
        v.snapshot("s").unwrap();
        v.clone_snapshot("s", "c").unwrap();
        v.hold();
        v.in_clone("c", |v| {
            v.put("a", b"held 1")?;
            v.put("b", &bytes(2 * BLOCK_SIZE, 1))?;
            assert_eq!(read(v, "a"), b"held 1");
            Ok(())
        })
        .unwrap();
        v.put("a", b"live, held").unwrap();
        v.commit_held().unwrap();
        assert_eq!(clone_bytes(&mut v, "c", "a"), b"held 1");
        assert_eq!(read(&mut v, "a"), b"live, held");
        assert_eq!(snapshot_bytes(&mut v, "s", "a"), b"zero");
        clean(v);
    }

    /// Every order of deleting three trees: blocks come back only when
    /// no tree reaches them, and at the end the free space is what the
    /// live tree alone leaves.
    #[test]
    fn free_space_after_snapshots_and_clones_are_deleted_in_every_order() {
        let mut v = checked();
        v.put("a", &bytes(20 * BLOCK_SIZE, 1)).unwrap();
        v.put("keep", &bytes(3 * BLOCK_SIZE, 2)).unwrap();
        let base = v.into_device();
        // The same live change with no snapshot or clone: what is left free.
        let alone = {
            let mut v = Volume::mount(MemDevice { blocks: base.blocks.clone(), writes_left: None }).unwrap();
            v.put("live", &bytes(5 * BLOCK_SIZE, 3)).unwrap();
            v.delete("a").unwrap();
            v.free_blocks()
        };
        let orders: [[&str; 3]; 6] = [["s", "c1", "c2"], ["s", "c2", "c1"], ["c1", "s", "c2"], ["c1", "c2", "s"], ["c2", "s", "c1"], ["c2", "c1", "s"]];
        for order in orders {
            let mut v = Volume::mount(MemDevice { blocks: base.blocks.clone(), writes_left: None }).unwrap();
            v.snapshot("s").unwrap();
            v.clone_snapshot("s", "c1").unwrap();
            v.clone_snapshot("s", "c2").unwrap();
            v.in_clone("c1", |v| {
                v.put("a", &bytes(20 * BLOCK_SIZE, 7))?;
                v.put("c1only", &bytes(10 * BLOCK_SIZE, 8))
            })
            .unwrap();
            v.in_clone("c2", |v| {
                v.delete("a")?;
                v.put("c2only", &bytes(4 * BLOCK_SIZE, 9))
            })
            .unwrap();
            v.put("live", &bytes(5 * BLOCK_SIZE, 3)).unwrap();
            v.delete("a").unwrap();
            for name in order {
                let before = v.free_blocks();
                let only = match name {
                    // What it alone reaches: c1's new a and c1only; c2's
                    // c2only; the snapshot's a once no clone has it.
                    "c1" => 30,
                    "c2" => 4,
                    _ => 0,
                };
                match name {
                    "s" => v.delete_snapshot("s").unwrap(),
                    clone => v.delete_clone(clone).unwrap(),
                }
                assert!(v.free_blocks() >= before + only, "{order:?}, {name}: {} {before}", v.free_blocks());
                v = clean(v);
            }
            assert_eq!(v.free_blocks(), alone, "{order:?}");
            assert_eq!(read(&mut v, "keep"), bytes(3 * BLOCK_SIZE, 2));
        }
    }

    #[test]
    fn a_power_cut_while_cloning_and_rolling_back_leaves_old_or_new() {
        let mut v = checked();
        v.put("a", &bytes(BLOCK_SIZE + 1, 1)).unwrap();
        v.snapshot("s").unwrap();
        v.put("a", b"changed").unwrap();
        let base = v.into_device();
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let done = v.clone_snapshot("s", "c").is_ok()
                && v.in_clone("c", |v| v.put("a", b"in the clone")).is_ok()
                && v.in_clone("c", |v| v.put("b", &bytes(2 * BLOCK_SIZE, 4))).is_ok()
                && v.roll_back_keeping("s", Some("kept")).is_ok()
                && v.delete_clone("c").is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let report = check(&mut device).unwrap();
            assert!(report.is_clean(), "after {writes_allowed} writes: {:?}", report.problems);
            let mut v = Volume::mount(device).unwrap();
            assert_eq!(snapshot_bytes(&mut v, "s", "a"), bytes(BLOCK_SIZE + 1, 1), "after {writes_allowed} writes");
            // The live tree: the changed one, or - rolled back, with the
            // changed one kept as "kept" in the same commit - the snapshot's.
            let a = read(&mut v, "a");
            let kept = v.snapshots().unwrap().contains(&"kept".to_string());
            match kept {
                true => {
                    assert_eq!(a, bytes(BLOCK_SIZE + 1, 1), "after {writes_allowed} writes");
                    assert_eq!(snapshot_bytes(&mut v, "kept", "a"), b"changed");
                }
                false => assert_eq!(a, b"changed", "after {writes_allowed} writes"),
            }
            // The clone, if there: the snapshot's a, or the clone's.
            if v.clones().unwrap() == ["c"] {
                let a = clone_bytes(&mut v, "c", "a");
                assert!(a == b"in the clone" || a == bytes(BLOCK_SIZE + 1, 1), "after {writes_allowed} writes");
            }
            if done {
                assert!(v.clones().unwrap().is_empty());
                break;
            }
        }
    }

    #[test]
    fn a_roll_back_keeps_the_live_tree_as_a_snapshot_named_by_time() {
        let mut v = checked();
        v.put("a", b"before").unwrap();
        v.snapshot("s").unwrap();
        v.put("a", b"after the update").unwrap();
        let name = v.rollback_name().unwrap();
        assert_eq!(name, "rolled-back-0", "the test clock is in the first second");
        v.roll_back_keeping("s", Some(&name)).unwrap();
        assert_eq!(read(&mut v, "a"), b"before");
        assert_eq!(snapshot_bytes(&mut v, &name, "a"), b"after the update");
        // A second one in the same second: a number after it.
        assert_eq!(v.rollback_name().unwrap(), "rolled-back-0-2");
        assert!(matches!(v.roll_back_keeping("s", Some(&name)), Err(Error::Exists)));
        assert!(matches!(v.roll_back_keeping("s", Some("a/b")), Err(Error::Name)));
        // Forward again, to what was kept.
        v.roll_back(&name).unwrap();
        assert_eq!(read(&mut v, "a"), b"after the update");
        let mut all = v.snapshots().unwrap();
        all.sort();
        assert_eq!(all, [name.as_str(), "s"]);
        clean(v);
    }

    #[test]
    fn the_scrub_reads_blocks_shared_by_trees_once_each_and_mends_them() {
        // (with_copies took the snapshot "s" already.)
        let mut v = with_copies();
        v.clone_snapshot("s", "c").unwrap();
        v.in_clone("c", |v| v.put("d/f3", b"the clone's")).unwrap();
        // A block every tree shares: d/f1's inode.
        let shared = v.lookup("d/f1").unwrap().inode;
        let mut device = v.into_device();
        device.blocks[shared as usize][300] ^= 0x04;
        let mut v = Volume::mount(device).unwrap();
        let mut scrub = v.scrub_start().unwrap();
        while !v.scrub_step(&mut scrub, 8).unwrap() {}
        assert_eq!(scrub.counts().mended, 1, "{:?}", scrub.counts());
        assert_eq!(scrub.counts().lost, 0);
        let mut scrub = v.scrub_start().unwrap();
        while !v.scrub_step(&mut scrub, 8).unwrap() {}
        assert_eq!(scrub.counts().mended, 0, "mended for good");
        assert_eq!(clone_bytes(&mut v, "c", "d/f3"), b"the clone's");
        assert_eq!(clone_bytes(&mut v, "c", "d/f1"), bytes(101, 1));
        clean(v);
    }

    // ---- copies of metadata (J116) ---------------------------------------

    /// A volume with a bit of everything, raised to keep copies.
    fn with_copies() -> Volume<MemDevice> {
        let mut v = checked();
        // (Few pointers in an inode: big's blocks need an index block.)
        v.depths = (8, 8 * INDEX8_POINTERS);
        v.make_directory("d").unwrap();
        for i in 0..40 {
            v.put(&format!("d/f{i}"), &bytes(100 + i, i as u8)).unwrap();
        }
        v.put("big", &bytes(30 * BLOCK_SIZE + 5, 7)).unwrap();
        v.link("d/f1", "second").unwrap();
        v.set_attribute("big", int("rating", 4)).unwrap();
        v.make_index("rating", attribute_type::INT32).unwrap();
        v.snapshot("s").unwrap();
        v.put("d/f2", b"after the snapshot").unwrap();
        v.allow_copies().unwrap();
        assert_eq!(v.superblock().version, VERSION_COPIES);
        v
    }

    #[test]
    fn a_volume_with_copies_checks_clean_and_keeps_them_through_changes() {
        let mut v = with_copies();
        // Every kind of change, each commit checked against a walk.
        v.put("d/f3", &bytes(3 * BLOCK_SIZE, 1)).unwrap();
        v.write_at("big", 7, b"x").unwrap();
        v.rename("d/f4", "moved").unwrap();
        v.delete("d/f5").unwrap();
        v.set_attribute("d/f6", int("rating", 1)).unwrap();
        v.truncate("big", 10).unwrap();
        v.make_directory("e").unwrap();
        v.snapshot("t").unwrap();
        v.delete("second").unwrap();
        v.delete_snapshot("s").unwrap();
        v.hold();
        v.put("held", b"h").unwrap();
        v.delete("d/f7").unwrap();
        v.commit_held().unwrap();
        let mut v = clean(v);
        assert_eq!(read(&mut v, "d/f3"), bytes(3 * BLOCK_SIZE, 1));
        assert_eq!(v.query("", "rating == 1").unwrap(), ["d/f6"]);
        // Everything gone again but the root: nothing leaked, copies and all.
        for name in v.list_in("").unwrap().iter().map(|f| f.name.clone()).collect::<Vec<_>>() {
            if name == "d" || name == "e" {
                for file in v.list_in(&name).unwrap() {
                    v.delete(&format!("{name}/{}", file.name)).unwrap();
                }
            }
            v.delete(&name).unwrap();
        }
        v.delete_snapshot("t").unwrap();
        v.remove_index("rating").unwrap();
        clean(v);
    }

    #[test]
    fn a_damaged_metadata_block_is_read_from_its_copy_and_mended() {
        let mut v = with_copies();
        let total = v.superblock().total_blocks;
        // A directory block, an inode, an index block, an attribute
        // block: each damaged in place.
        let dir = v.lookup("d").unwrap().inode;
        let inode_block = v.lookup("big").unwrap().inode;
        let inode = v.read_inode((inode_block, 0)).unwrap();
        let (index, _) = v.file_layout(&inode).unwrap();
        let attributes = inode.attributes.0;
        assert!(attributes != 0 && index.len() >= 2, "{index:?}");
        let index_block = *index.iter().find(|&&b| b != attributes).unwrap();
        let damaged = [dir, inode_block, index_block, attributes];
        for &number in &damaged {
            flip(&mut v, number);
        }
        // Read as if nothing happened - and each mended as it was read
        // (j116-mend-1): the block is its copy again.
        assert_eq!(read(&mut v, "big"), bytes(30 * BLOCK_SIZE + 5, 7));
        assert_eq!(read(&mut v, "d/f9"), bytes(109, 9));
        assert_eq!(v.attribute("big", "rating").unwrap(), Some(int("rating", 4)));
        for &number in &damaged {
            assert_eq!(v.device.blocks[number as usize], v.device.blocks[copy_of(total, number) as usize], "block {number} mended when read");
        }
        assert_eq!(v.mended_on_reads(), damaged.len() as u64);
        // Read again: nothing more to mend.
        assert_eq!(read(&mut v, "big"), bytes(30 * BLOCK_SIZE + 5, 7));
        assert_eq!(v.mended_on_reads(), damaged.len() as u64);
        // Damaged again, not read: the check says each, to mend; repair
        // writes each again.
        for &number in &damaged {
            flip(&mut v, number);
        }
        let mut device = v.into_device();
        let report = check(&mut device).unwrap();
        let mut mends: Vec<u32> = report.problems.iter().map(|p| match p.kind {
            Kind::Mend(number) => number,
            kind => panic!("{kind:?}: {:?}", report.problems),
        }).collect();
        mends.sort();
        let mut expected = damaged.to_vec();
        expected.sort();
        assert_eq!(mends, expected);
        let Ok((mut device, done, after)) = repair(device) else { panic!("not repaired") };
        assert!(after.is_clean(), "{:?}", after.problems);
        assert_eq!(done.len(), 4, "{done:?}");
        for &number in &damaged {
            assert_eq!(device.blocks[number as usize], device.blocks[copy_of(total, number) as usize]);
        }
        // A copy damaged: said, and written again from its block.
        let copy = copy_of(total, dir);
        device.blocks[copy as usize][100] ^= 0x40;
        let report = check(&mut device).unwrap();
        assert_eq!(report.problems.iter().map(|p| p.kind).collect::<Vec<_>>(), [Kind::Copy(dir)]);
        let Ok((mut device, _, after)) = repair(device) else { panic!("not repaired") };
        assert!(after.is_clean(), "{:?}", after.problems);
        // Both damaged: lost, as without copies.
        device.blocks[inode_block as usize][100] ^= 0x40;
        device.blocks[copy_of(total, inode_block) as usize][100] ^= 0x40;
        // (Not mounted: the test build's mount walks the tree, and stops
        // at the damage.)
        let report = check(&mut device).unwrap();
        assert!(report.problems.iter().any(|p| p.kind == Kind::Damaged && p.block == Some(inode_block) && p.what.contains("and so is its copy")), "{:?}", report.problems);
    }

    /// The pieces a file's data lies in: stretches of blocks one after
    /// another on the disk (holes left out).
    fn pieces(v: &mut Volume<MemDevice>, path: &str) -> usize {
        let inode = inode_of(v, path);
        let (_, data) = v.file_layout(&inode).unwrap();
        let numbers: Vec<u32> = data.iter().map(|p| p.0).filter(|&n| n != 0).collect();
        numbers.windows(2).filter(|w| w[1] != w[0] + 1).count() + usize::from(!numbers.is_empty())
    }

    /// A volume whose deletes left holes of three blocks everywhere low.
    fn holey() -> Volume<MemDevice> {
        let mut v = checked();
        for i in 0..160 {
            v.put(&format!("h{i}"), &bytes(3 * BLOCK_SIZE, i as u8)).unwrap();
        }
        for i in (0..160).step_by(2) {
            v.delete(&format!("h{i}")).unwrap();
        }
        v
    }

    #[test]
    fn a_file_written_whole_lands_in_one_piece_past_the_holes() {
        // alloc-runs-1 (MaK-WSL's 328): before, a 40-block file filled
        // the three-block holes and lay in 14 pieces.
        let mut v = holey();
        let program = bytes(40 * BLOCK_SIZE, 9);
        v.put("program", &program).unwrap();
        assert_eq!(pieces(&mut v, "program"), 1);
        // Metadata still goes low, into the holes: the tree stays packed.
        // Written again (a new copy, copy-on-write), still one piece.
        v.put("program", &bytes(40 * BLOCK_SIZE, 10)).unwrap();
        assert_eq!(pieces(&mut v, "program"), 1);
        // Bigger than one search asks for (RUN_MOST): a stretch at a time,
        // each found from where the last ended.
        v.put("big", &bytes(700 * BLOCK_SIZE + 5, 3)).unwrap();
        assert!(pieces(&mut v, "big") <= 3, "{} pieces", pieces(&mut v, "big"));
        // Past its start (`put_at`): the holes before it take nothing.
        v.put_at("sparse", 30 * BLOCK_SIZE as u64, &bytes(20 * BLOCK_SIZE, 4)).unwrap();
        assert_eq!(pieces(&mut v, "sparse"), 1);
        let mut device = v.into_device();
        assert!(check(&mut device).unwrap().is_clean());
        let mut v = Volume::mount(device).unwrap();
        assert_eq!(read(&mut v, "program"), bytes(40 * BLOCK_SIZE, 10));
        assert_eq!(read(&mut v, "big"), bytes(700 * BLOCK_SIZE + 5, 3));
        let mut sparse = vec![0u8; 30 * BLOCK_SIZE];
        sparse.extend(bytes(20 * BLOCK_SIZE, 4));
        assert_eq!(read(&mut v, "sparse"), sparse);
    }

    /// Blocks `from..to` marked used, as the allocator counts them (not
    /// committed: for the allocator's own rules only).
    fn mark(v: &mut Volume<MemDevice>, from: u32, to: u32) {
        for n in from..to {
            if v.used.set(n as usize, true) {
                v.used_count += 1;
            }
        }
    }

    #[test]
    fn the_data_allocators_rules_each_hold() {
        // Each rule of alloc-runs-1 on its own, on bits set by hand.
        let free = |v: &mut Volume<MemDevice>, from: u32, to: u32| {
            for n in from..to {
                if v.used.set(n as usize, false) {
                    v.used_count -= 1;
                }
            }
        };
        // Every block used, then (`pad`) as many free at the very top as
        // the reserve keeps and a few more, so that data may be given
        // out; the stretches each case needs are freed below them.
        let all_used = || {
            let mut v = checked();
            let total = v.superblock().total_blocks;
            let low = v.first_free().unwrap() as u32;
            mark(&mut v, low, total);
            assert_eq!(v.first_free(), None);
            v
        };
        let fresh = || {
            let mut v = all_used();
            let total = v.superblock().total_blocks;
            let pad = v.reserve(Spending::Change) + 4;
            free(&mut v, total - pad, total);
            (v, total - pad)
        };
        let (mut v, _) = fresh();
        // 1. The goal first: free blocks from the goal on are taken,
        //    however few, before a longer stretch elsewhere.
        free(&mut v, 2000, 2002);
        free(&mut v, 3000, 3100);
        let got = v.with_data_run(2000, 1, 8, |v| v.allocate_data()).unwrap();
        assert_eq!(got, 2000, "the goal, though only two are free there");
        // Without a free goal: a stretch as long as asked (8 ahead).
        let got = v.with_data_run(2500, 1, 8, |v| v.allocate_data()).unwrap();
        assert_eq!(got, 3000, "the stretch of 100, not the lone block at 2001");
        // 2. From the start when nothing past the goal will do (the pad
        //    kept out of reach by the ceiling).
        let (mut v, pad) = fresh();
        v.ceiling = pad;
        free(&mut v, 1000, 1010);
        let run = v.find_run(3500, 10, 0).unwrap();
        assert_eq!((run.next, run.end, run.left), (1000, 1010, 0), "found from the start");
        // 3. A block of the stretch taken meanwhile (metadata between
        //    data blocks) is never given out again: the rest as metadata.
        let (mut v, _) = fresh();
        free(&mut v, 1000, 1010);
        free(&mut v, 1500, 1501);
        let (first, second) = v.with_data_run(0, 10, 0, |v| {
            let first = v.allocate_data()?;
            mark(v, 1001, 1002);
            let second = v.allocate_data()?;
            Ok((first, second))
        }).unwrap();
        assert_eq!(first, 1000);
        assert_ne!(second, 1001, "a block already used");
        assert_eq!(v.used.get(second as usize), Some(true));
        assert_eq!(second, 1002, "the lowest free, as metadata");
        // 4. The reserve: never taken for data, stretch or not.
        let mut v = all_used();
        let reserve = v.reserve(Spending::Change);
        free(&mut v, 1000, 1000 + reserve);
        assert_eq!(v.free_blocks(), reserve);
        let result = v.with_data_run(1000, 1, 0, |v| v.allocate_data());
        assert!(matches!(result, Err(Error::Full)), "{result:?}");
        free(&mut v, 2000, 2001);
        assert_eq!(v.with_data_run(2000, 1, 0, |v| v.allocate_data()).unwrap(), 2000);
        // 5. Nothing at or past the ceiling (a grow under way).
        let (mut v, _) = fresh();
        free(&mut v, 3000, 3010);
        v.ceiling = 3005;
        let got: Vec<u32> = v.with_data_run(3000, 10, 0, |v| (0..5).map(|_| v.allocate_data()).collect()).unwrap();
        assert_eq!(got, [3000, 3001, 3002, 3003, 3004]);
        assert!(matches!(v.with_data_run(3000, 10, 0, |v| v.allocate_data()), Err(Error::Full)));
    }

    #[test]
    fn a_file_that_grows_a_write_at_a_time_stays_in_few_pieces() {
        let mut v = holey();
        v.put("log", b"").unwrap();
        let mut whole = Vec::new();
        for i in 0..40 {
            let piece = bytes(BLOCK_SIZE, i as u8);
            v.write_at("log", whole.len() as u64, &piece).unwrap();
            whole.extend(piece);
        }
        let count = pieces(&mut v, "log");
        // Before alloc-runs-1: 17 pieces. Metadata goes low, into the
        // holes, and leaves the file's room alone.
        assert!(count <= 2, "{count} pieces");
        assert_eq!(read(&mut v, "log"), whole);
        let mut device = v.into_device();
        assert!(check(&mut device).unwrap().is_clean());
    }

    #[test]
    fn appends_on_a_fresh_volume_stay_in_few_pieces() {
        // On a fresh volume metadata and the file want the same blocks:
        // each commit's new tree is written past the old, which is freed
        // behind it.
        // The most pieces each may take; before alloc-runs-1: 4, 197
        // and 26 (measured).
        for (size, most) in [(BLOCK_SIZE, 3), (4 * BLOCK_SIZE, 10), (BLOCK_SIZE + 100, 35)] {
            let mut v = checked();
            v.put("log", b"").unwrap();
            let mut whole = Vec::new();
            for i in 0..100 {
                let piece = bytes(size, i as u8);
                v.write_at("log", whole.len() as u64, &piece).unwrap();
                whole.extend(piece);
            }
            let count = pieces(&mut v, "log");
            assert!(count <= most, "writes of {size}: {count} pieces of {}", whole.len().div_ceil(BLOCK_SIZE));
            assert_eq!(read(&mut v, "log"), whole);
            let mut device = v.into_device();
            assert!(check(&mut device).unwrap().is_clean());
        }
    }

    #[test]
    fn with_no_stretch_long_enough_a_file_takes_what_there_is() {
        // Every free block a hole of three: the file is still written,
        // in the longest stretches there are, to the last block the
        // reserve allows.
        let mut v = holey();
        let mut n = 0;
        while v.put(&format!("fill{n}"), &bytes(64 * BLOCK_SIZE, 1)).is_ok() {
            n += 1;
        }
        let free = v.free_blocks();
        let len = (free.saturating_sub(v.reserve(Spending::Change)).saturating_sub(8)) as usize * BLOCK_SIZE;
        assert!(len > 3 * BLOCK_SIZE, "room for a test: {free} free");
        v.put("last", &bytes(len, 5)).unwrap();
        assert_eq!(read(&mut v, "last"), bytes(len, 5));
        // And full is still full, not a panic or a block past the end.
        assert!(matches!(v.put("more", &bytes(64 * BLOCK_SIZE, 6)), Err(Error::Full)));
        let mut device = v.into_device();
        assert!(check(&mut device).unwrap().is_clean());
    }

    /// A disk in memory that gives one block's bytes wrong at its next
    /// read: a read gone wrong once (a cable, a bus), the medium good.
    struct Garbles(MemDevice, std::rc::Rc<core::cell::Cell<Option<u32>>>);

    impl BlockDevice for Garbles {
        fn read_block(&mut self, number: u32, buffer: &mut Block) -> core::result::Result<(), DeviceError> {
            self.0.read_block(number, buffer)?;
            if self.1.get() == Some(number) {
                self.1.set(None);
                buffer[100] ^= 0x40;
            }
            Ok(())
        }
        fn write_block(&mut self, number: u32, buffer: &Block) -> core::result::Result<(), DeviceError> {
            self.0.write_block(number, buffer)
        }
        fn flush(&mut self) -> core::result::Result<(), DeviceError> {
            self.0.flush()
        }
    }

    #[test]
    fn a_block_read_wrong_once_is_read_again_from_the_medium_not_mended() {
        // read-retry-1: the cache keeps the bytes it read, wrong ones
        // too. Without the second read from the medium the check would
        // fail from memory at every read, and the copy would be written
        // over a block that was never bad.
        for with_copy in [true, false] {
            let mut v = if with_copy { with_copies() } else { checked() };
            if !with_copy {
                v.make_directory("d").unwrap();
                for i in 0..40 {
                    v.put(&format!("d/f{i}"), &bytes(100 + i, i as u8)).unwrap();
                }
            }
            let dir = v.lookup("d").unwrap().inode;
            let device = v.into_device();
            let before = device.blocks[dir as usize];
            // The directory's block, read through the cache: wrong at its
            // first read, wherever that is (the test build's mount walks
            // the tree).
            let garble = std::rc::Rc::new(core::cell::Cell::new(Some(dir)));
            let mut v = Volume::mount(crate::Cache::new(Garbles(device, garble.clone()), 64)).unwrap();
            assert_eq!(read(&mut v, "d/f9"), bytes(109, 9), "with a copy: {with_copy}");
            assert_eq!(garble.get(), None, "the wrong read happened");
            assert_eq!(v.mended_on_reads(), 0, "nothing to mend: the medium was good");
            // Read again: from the cache, right.
            assert_eq!(read(&mut v, "d/f3"), bytes(103, 3));
            let device = v.into_device().into_device().0;
            assert_eq!(device.blocks[dir as usize], before, "the block not written");
        }
    }

    /// A free block whose copy's place the tree does use: only the
    /// check that the block itself is the tree's keeps it from a mend.
    fn unused_with_used_copy(v: &Volume<MemDevice>) -> (u32, u32) {
        let total = v.superblock().total_blocks;
        (FIRST_DATA..total)
            .map(|n| (n, copy_of(total, n)))
            .find(|&(n, copy)| copy != n && v.used.get(n as usize) == Some(false) && v.used.get(copy as usize) == Some(true))
            .expect("a free block whose copy's place is used")
    }

    #[test]
    fn a_block_the_tree_does_not_use_is_read_from_its_copy_but_not_written() {
        let mut v = with_copies();
        let (number, copy) = unused_with_used_copy(&v);
        // A pointer to it, as one from before a commit could be, and a
        // copy that is what the pointer says.
        let mut old = empty_block();
        old[100] = 7;
        let check = block_check(&old);
        v.device.blocks[copy as usize] = old;
        let mut garbage = empty_block();
        garbage[100] = 9;
        v.device.blocks[number as usize] = garbage;
        assert_eq!(v.read_checked((number, check)).unwrap(), old);
        assert_eq!(v.device.blocks[number as usize], garbage, "not the tree's: left as it was");
        assert_eq!(v.mended_on_reads(), 0);
    }

    #[test]
    fn a_block_given_to_data_is_not_written_over_from_an_old_copy() {
        let mut v = with_copies();
        let total = v.superblock().total_blocks;
        // A block the tree uses whose copy's place it does not: a file's
        // data, given a block metadata had before a commit.
        let (number, copy) = (FIRST_DATA..total)
            .map(|n| (n, copy_of(total, n)))
            .find(|&(n, copy)| copy != n && v.used.get(n as usize) == Some(true) && v.used.get(copy as usize) == Some(false))
            .expect("a used block whose copy's place is free");
        let data = v.device.blocks[number as usize];
        // The old metadata still at its copy's place, and a pointer to it.
        let mut old = empty_block();
        old[200] = 3;
        let check = block_check(&old);
        v.device.blocks[copy as usize] = old;
        assert_ne!(block_check(&data), check);
        let _ = v.read_checked((number, check));
        assert_eq!(v.device.blocks[number as usize], data, "the data is not written over");
        assert_eq!(v.mended_on_reads(), 0);
        clean(v);
    }

    #[test]
    fn a_device_that_will_not_write_is_still_read_from_the_copy() {
        let mut v = with_copies();
        let total = v.superblock().total_blocks;
        let dir = v.lookup("d").unwrap().inode;
        let device = v.into_device();
        let mut v = Volume::mount(MemDevice { blocks: device.blocks, writes_left: Some(0) }).unwrap();
        flip(&mut v, dir);
        let bad = v.device.blocks[dir as usize];
        assert_eq!(read(&mut v, "d/f9"), bytes(109, 9));
        assert_eq!(v.device.blocks[dir as usize], bad, "not written: the device refused");
        assert_ne!(v.device.blocks[dir as usize], v.device.blocks[copy_of(total, dir) as usize]);
        assert_eq!(v.mended_on_reads(), 0);
    }

    #[test]
    fn a_power_cut_while_copies_are_made_leaves_old_or_new() {
        let mut v = checked();
        v.make_directory("d").unwrap();
        v.put("d/a", &bytes(2 * BLOCK_SIZE, 3)).unwrap();
        v.snapshot("s").unwrap();
        v.put("b", b"b").unwrap();
        let base = v.into_device();
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let done = v.allow_copies().is_ok() && v.put("c", b"c").is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let report = check(&mut device).unwrap();
            assert!(report.is_clean(), "after {writes_allowed} writes: {:?}", report.problems);
            let mut v = Volume::mount(device).unwrap();
            assert_eq!(read(&mut v, "d/a"), bytes(2 * BLOCK_SIZE, 3), "after {writes_allowed} writes");
            assert_eq!(snapshot_bytes(&mut v, "s", "d/a"), bytes(2 * BLOCK_SIZE, 3));
            if done {
                assert_eq!(v.superblock().version, VERSION_COPIES);
                break;
            }
        }
    }

    #[test]
    fn copies_that_do_not_fit_leave_the_volume_as_it_was() {
        let mut v = checked();
        // One big file, then small ones: their inodes and directory
        // blocks need more than the room left for their copies.
        let room = v.free_blocks() as usize - 200;
        v.put("big", &bytes(room * BLOCK_SIZE, 1)).unwrap();
        for i in 0..60 {
            v.put(&format!("f{i}"), b"x").unwrap();
        }
        let free = v.free_blocks();
        let version = v.superblock().version;
        assert!(matches!(v.allow_copies(), Err(Error::Full)));
        assert_eq!((v.free_blocks(), v.superblock().version), (free, version));
        v.put("after", b"still writable").unwrap();
        clean(v);
    }


    // ---- the scrub (J116, copies-2) ---------------------------------------

    /// The blocks `with_copies` damages for a scrub: a directory block,
    /// an inode, an index block, an attribute block, the free map's index
    /// - and the copy of another directory's block.
    fn scrub_damage(v: &mut Volume<MemDevice>) -> Vec<u32> {
        let total = v.superblock().total_blocks;
        let dir = v.lookup("d").unwrap().inode;
        let inode_block = v.lookup("big").unwrap().inode;
        let inode = v.read_inode((inode_block, 0)).unwrap();
        let (index, _) = v.file_layout(&inode).unwrap();
        let attributes = inode.attributes.0;
        let index_block = *index.iter().find(|&&b| b != attributes).unwrap();
        let map_index = v.map.as_ref().unwrap().index;
        let damaged = vec![dir, inode_block, index_block, attributes, map_index];
        for &number in &damaged {
            flip(v, number);
        }
        let other = v.lookup("").unwrap().inode;
        flip(v, copy_of(total, other));
        let mut all = damaged;
        all.push(other);
        all
    }

    fn scrub_all(v: &mut Volume<MemDevice>, budget: usize) -> ScrubCounts {
        let mut scrub = v.scrub_start().unwrap();
        while !v.scrub_step(&mut scrub, budget).unwrap() {}
        scrub.counts()
    }

    #[test]
    fn a_scrub_mends_each_bad_block_or_copy_from_the_other() {
        let mut v = with_copies();
        let total = v.superblock().total_blocks;
        let damaged = scrub_damage(&mut v);
        let counts = scrub_all(&mut v, usize::MAX);
        assert_eq!((counts.mended, counts.lost, counts.unknown), (6, 0, 0), "{counts:?}");
        assert!(counts.pairs > 20, "{counts:?}");
        for &number in &damaged {
            assert_eq!(v.device.blocks[number as usize], v.device.blocks[copy_of(total, number) as usize], "block {number}");
        }
        // Nothing left to mend, and nothing a check would say.
        let again = scrub_all(&mut v, usize::MAX);
        assert_eq!((again.pairs, again.mended), (counts.pairs, 0));
        let mut v = clean(v);
        assert_eq!(read(&mut v, "big"), bytes(30 * BLOCK_SIZE + 5, 7));
    }

    #[test]
    fn a_scrub_in_small_steps_does_what_one_step_does() {
        let mut one = with_copies();
        let mut small = with_copies();
        scrub_damage(&mut one);
        scrub_damage(&mut small);
        assert_eq!(one.device.blocks, small.device.blocks);
        let all = scrub_all(&mut one, usize::MAX);
        let mut steps = 0;
        let mut scrub = small.scrub_start().unwrap();
        while !small.scrub_step(&mut scrub, 3).unwrap() {
            steps += 1;
        }
        assert!(steps > 5, "{steps} steps");
        assert_eq!(scrub.counts(), all);
        assert_eq!(one.device.blocks, small.device.blocks);
    }

    #[test]
    fn a_scrub_goes_on_across_commits_and_never_writes_a_data_block() {
        let mut v = with_copies();
        let total = v.superblock().total_blocks;
        let mut scrub = v.scrub_start().unwrap();
        assert!(!v.scrub_step(&mut scrub, 2).unwrap());
        // Commits between steps: blocks freed, given out again (data and
        // metadata), a file grown and one gone.
        v.put("new", &bytes(5 * BLOCK_SIZE, 4)).unwrap();
        v.delete("d/f9").unwrap();
        v.put("big", &bytes(3 * BLOCK_SIZE, 8)).unwrap();
        // A block the commits left as it was, not reached yet: damaged
        // now, and found by the walk started again at the new root.
        let late = (10..20)
            .map(|i| v.lookup(&format!("d/f{i}")).unwrap().inode)
            .find(|&n| scrub.done.get(n as usize) != Some(true))
            .expect("an inode the steps have not reached");
        flip(&mut v, late);
        while !v.scrub_step(&mut scrub, 4).unwrap() {
            v.put("more", b"m").unwrap();
        }
        let counts = scrub.counts();
        assert_eq!((counts.mended, counts.lost, counts.unknown), (1, 0, 0), "{counts:?}");
        assert_eq!(v.device.blocks[late as usize], v.device.blocks[copy_of(total, late) as usize]);
        let mut v = clean(v);
        assert_eq!(read(&mut v, "new"), bytes(5 * BLOCK_SIZE, 4));
        assert_eq!(read(&mut v, "big"), bytes(3 * BLOCK_SIZE, 8));
        // Files no step should have touched: every data block as it was.
        for i in 10..20 {
            assert_eq!(read(&mut v, &format!("d/f{i}")), bytes(100 + i, i as u8));
        }
    }

    #[test]
    fn a_power_cut_while_a_scrub_mends_leaves_one_good_block_of_each_pair() {
        let mut v = with_copies();
        scrub_damage(&mut v);
        let base = v.into_device();
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let mut scrub = v.scrub_start().unwrap();
            let finished = loop {
                match v.scrub_step(&mut scrub, 2) {
                    Ok(true) => break true,
                    Ok(false) => {}
                    Err(_) => break false,
                }
            };
            let mut device = v.into_device();
            device.writes_left = None;
            // Read whole through the copies, and a later scrub finishes
            // the job: every pair mended, none lost.
            let mut v = Volume::mount(device).unwrap();
            assert_eq!(read(&mut v, "big"), bytes(30 * BLOCK_SIZE + 5, 7), "after {writes_allowed} writes");
            let rest = scrub_all(&mut v, usize::MAX);
            assert_eq!((rest.lost, rest.unknown), (0, 0), "after {writes_allowed} writes: {rest:?}");
            clean(v);
            if finished {
                break;
            }
        }
    }

    #[test]
    fn a_volume_without_copies_is_not_scrubbed() {
        let mut v = checked();
        assert!(matches!(v.scrub_start(), Err(Error::NoCopies)));
    }


    // ---- bigger limits and resizing (J118) -------------------------------

    /// The last part of each path `list_in` gives.
    fn names_in(v: &mut Volume<MemDevice>, path: &str) -> Vec<String> {
        let mut names: Vec<String> = v.list_in(path).unwrap().into_iter().map(|f| f.path.rsplit('/').next().unwrap().to_string()).collect();
        names.sort();
        names
    }

    #[test]
    fn names_of_255_bytes_raise_the_volume_to_17_and_read_back() {
        let mut v = checked();
        // 64 bytes: version 8's two slots, nothing raised.
        v.put(&long_name(0, OLD_LONG_NAME_MAX), b"64").unwrap();
        assert_eq!(v.superblock().version, VERSION_CHECKSUMS);
        let longest = long_name(1, LONG_NAME_MAX);
        let middle = long_name(2, 101);
        v.put(&longest, b"255").unwrap();
        assert_eq!((v.superblock().version, v.lowest), (VERSION_LIMITS, VERSION_LIMITS));
        assert!(!v.superblock().copies(), "no copies asked for");
        v.make_directory(&middle).unwrap();
        // Enough of them for more than one block (12 of five slots fit).
        for i in 0..30 {
            v.put(&format!("{middle}/{}", long_name(i, 200 + i)), &bytes(i, i as u8)).unwrap();
        }
        v.rename(&longest, &format!("{middle}/{}", long_name(99, LONG_NAME_MAX))).unwrap();
        v.symlink(&long_name(3, 250), longest.as_bytes()).unwrap();
        assert!(matches!(v.put(&"n".repeat(LONG_NAME_MAX + 1), b"x"), Err(Error::Name)));
        let mut v = clean(v);
        assert_eq!(read(&mut v, &format!("{middle}/{}", long_name(99, LONG_NAME_MAX))), b"255");
        assert_eq!(read(&mut v, &long_name(0, OLD_LONG_NAME_MAX)), b"64");
        for i in 0..30 {
            assert_eq!(read(&mut v, &format!("{middle}/{}", long_name(i, 200 + i))), bytes(i, i as u8));
        }
        let names = names_in(&mut v, &middle);
        assert_eq!(names.len(), 31);
        assert!(names.iter().all(|n| n.len() >= 200));
        assert!(matches!(v.lookup(&longest), Err(Error::NotFound)));
        for i in 0..30 {
            v.delete(&format!("{middle}/{}", long_name(i, 200 + i))).unwrap();
        }
        clean(v);
    }

    #[test]
    fn a_long_name_raises_a_volume_of_version_1_straight_to_17() {
        let mut v = fresh();
        v.put("old", b"version 1").unwrap();
        v.put(&long_name(1, 150), b"long").unwrap();
        assert_eq!(slot_versions(&v.device), [VERSION_LIMITS, VERSION_LIMITS]);
        let mut v = clean(v);
        assert_eq!(read(&mut v, &long_name(1, 150)), b"long");
        assert_eq!(read(&mut v, "old"), b"version 1");
    }

    #[test]
    fn a_hashed_directory_of_255_byte_names_with_its_names_indexed() {
        use crate::format::attribute_type;
        let mut v = checked();
        v.make_directory("h").unwrap();
        v.make_index("name", attribute_type::STRING).unwrap();
        let name = |n: usize| format!("{n:03}{}", "h".repeat(LONG_NAME_MAX - 3));
        // Twelve to a block: hashed after a few blocks.
        for n in 0..80 {
            v.put(&format!("h/{}", name(n)), &[n as u8]).unwrap();
        }
        assert!(is_hashed(&mut v, "h"));
        assert_eq!(v.superblock().version, VERSION_LIMITS);
        assert_eq!(v.query("h", &format!(r#"name == "{}""#, name(42))).unwrap(), [name(42)]);
        let mut v = clean(v);
        for n in 0..80 {
            assert_eq!(read(&mut v, &format!("h/{}", name(n))), [n as u8]);
        }
        v.rename("h", "renamed").unwrap();
        assert_eq!(v.query("renamed", &format!(r#"name == "{}""#, name(7))).unwrap(), [name(7)]);
        for n in 0..80 {
            v.delete(&format!("renamed/{}", name(n))).unwrap();
        }
        clean(v);
    }

    #[test]
    fn a_long_name_on_a_volume_with_copies_keeps_them() {
        let mut v = with_copies();
        assert_eq!(v.superblock().version, VERSION_COPIES);
        v.put(&long_name(1, 180), b"long").unwrap();
        assert_eq!(v.superblock().version, VERSION_LIMITS);
        assert!(v.superblock().copies(), "the features word says copies");
        let mut v = clean(v);
        assert!(v.copies);
        assert_eq!(read(&mut v, &long_name(1, 180)), b"long");
    }

    #[test]
    fn copies_dropped_and_made_again_on_a_volume_of_17() {
        let mut v = with_copies();
        let free = v.free_blocks();
        v.drop_copies().unwrap();
        assert_eq!(v.superblock().version, VERSION_LIMITS);
        assert!(!v.superblock().copies() && !v.copies);
        assert!(v.free_blocks() > free, "the copies are free again");
        let mut v = clean(v);
        assert!(!v.copies);
        v.put("more", b"without copies").unwrap();
        v.allow_copies().unwrap();
        assert_eq!(v.superblock().version, VERSION_LIMITS, "17 stays 17");
        assert!(v.superblock().copies());
        let mut v = clean(v);
        assert_eq!(read(&mut v, "more"), b"without copies");
        assert_eq!(read(&mut v, "big"), bytes(30 * BLOCK_SIZE + 5, 7));
    }

    #[test]
    fn a_superblock_with_a_feature_this_code_does_not_know_is_refused() {
        let mut v = checked();
        v.put(&long_name(1, 100), b"x").unwrap();
        let mut device = v.into_device();
        for slot in [SUPER_A, SUPER_B] {
            let mut sb = Superblock::parse(&device.blocks[slot as usize]);
            sb.reserved[1] |= 2;
            device.blocks[slot as usize] = sb.sealed().to_block();
        }
        assert!(matches!(Volume::mount(device), Err(Error::NoSuper)));
    }

    /// The device of `v`, `blocks` long: the end cut off, or zeros after.
    fn device_of(v: Volume<MemDevice>, blocks: u32) -> MemDevice {
        let mut device = v.into_device();
        device.blocks.resize(blocks as usize, empty_block());
        device
    }

    #[test]
    fn a_volume_grows_and_shrinks_over_free_blocks() {
        let mut v = checked();
        v.make_directory("d").unwrap();
        v.put("d/a", &bytes(3 * BLOCK_SIZE, 1)).unwrap();
        let total = v.superblock().total_blocks;
        let free = v.free_blocks();
        // Not past the device's end.
        assert!(matches!(v.resize(2 * total), Err(Error::Device(_))));
        assert_eq!((v.superblock().total_blocks, v.free_blocks()), (total, free));
        let mut v = Volume::mount(device_of(v, 2 * total)).unwrap();
        let map = v.map_blocks().len() as u32;
        v.resize(2 * total).unwrap();
        // (The map has a chunk more for the new blocks.)
        let more = v.map_blocks().len() as u32 - map;
        assert_eq!((v.superblock().total_blocks, v.free_blocks()), (2 * total, free + total - more));
        let mut v = clean(v);
        // The new room used: a file bigger than the old volume's free.
        let past = (free as usize + 100) * BLOCK_SIZE;
        v.put("huge", &bytes(past, 2)).unwrap();
        assert!(matches!(v.resize(total), Err(Error::InUse(n)) if n > 0));
        assert_eq!(v.superblock().total_blocks, 2 * total);
        v.delete("huge").unwrap();
        v.resize(total + 8).unwrap();
        v.resize(total).unwrap();
        assert_eq!((v.superblock().total_blocks, v.free_blocks()), (total, free));
        let mut v = Volume::mount(device_of(clean(v), total)).unwrap();
        assert_eq!(read(&mut v, "d/a"), bytes(3 * BLOCK_SIZE, 1));
        assert!(matches!(v.resize(7), Err(Error::BadSize)));
        clean(v);
    }

    #[test]
    fn a_volume_with_copies_and_snapshots_grows_with_its_copies_moved() {
        let mut v = with_copies();
        v.snapshot("s2").unwrap();
        v.put("after", b"after the snapshot").unwrap();
        let total = v.superblock().total_blocks;
        let mut v = Volume::mount(device_of(v, total + 1000)).unwrap();
        v.resize(total + 1000).unwrap();
        assert!(v.superblock().copies() && v.copies);
        assert_eq!(v.superblock().total_blocks, total + 1000);
        // The check reads every copy where copy_of says for the new size.
        let mut v = clean(v);
        assert_eq!(read(&mut v, "big"), bytes(30 * BLOCK_SIZE + 5, 7));
        assert_eq!(snapshot_bytes(&mut v, "s2", "big"), bytes(30 * BLOCK_SIZE + 5, 7));
        v.resize(total).unwrap();
        clean(v);
    }

    #[test]
    fn a_volume_too_small_for_its_copies_is_not_shrunk() {
        let mut v = with_copies();
        let (total, free) = (v.superblock().total_blocks, v.free_blocks());
        // Every block past the end free, but too few left for the copies.
        let used = total - free;
        assert!(matches!(v.resize(used + 4), Err(Error::Full)));
        assert_eq!((v.superblock().total_blocks, v.free_blocks()), (total, free));
        assert!(v.copies && v.superblock().copies());
        clean(v);
    }

    #[test]
    fn a_power_cut_while_a_volume_grows_or_shrinks_leaves_old_or_new() {
        let mut v = with_copies();
        v.snapshot("s2").unwrap();
        let total = v.superblock().total_blocks;
        let base = device_of(v, total + 600);
        // Under coverage, a cut at every third write: each kind of write
        // is still cut, and `cargo test` cuts at every one.
        let stride = if crate::covering() { 3 } else { 1 };
        for (target, name) in [(total + 600, "grown"), (total - 64, "shrunk")] {
            for writes_allowed in (0..).step_by(stride) {
                let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
                let mut v = Volume::mount(device).unwrap();
                let done = v.resize(target).is_ok();
                let mut device = v.into_device();
                device.writes_left = None;
                let report = check(&mut device).unwrap();
                assert!(report.is_clean(), "{name}, after {writes_allowed} writes: {:?}", report.problems);
                let mut v = Volume::mount(device).unwrap();
                assert!([total, target].contains(&v.superblock().total_blocks), "{name}");
                assert_eq!(read(&mut v, "big"), bytes(30 * BLOCK_SIZE + 5, 7), "{name}, after {writes_allowed} writes");
                if done {
                    assert_eq!(v.superblock().total_blocks, target);
                    assert!(v.copies, "{name}: copies made again");
                    break;
                }
            }
        }
    }

    #[test]
    fn a_power_cut_while_a_long_name_raises_the_volume_leaves_old_or_new() {
        let mut v = checked();
        v.put("a", b"a").unwrap();
        let base = v.into_device();
        let name = long_name(1, 200);
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let done = v.put(&name, b"long").is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let report = check(&mut device).unwrap();
            assert!(report.is_clean(), "after {writes_allowed} writes: {:?}", report.problems);
            let mut v = Volume::mount(device).unwrap();
            assert_eq!(read(&mut v, "a"), b"a");
            if done {
                assert_eq!(read(&mut v, &name), b"long");
                break;
            }
        }
    }

    /// fs-cache-2 (stickinstall64): the free map's chunks read at mount
    /// are read once - not kept by a cache under the volume, which holds
    /// the map itself (8192 blocks, a page of the cache's each, for a
    /// disk of 1 TiB). Every other read is kept, as before.
    #[test]
    fn a_free_map_read_at_mount_is_not_kept_by_the_cache_under_it() {
        use crate::format::{INLINE8_BITS, MAP_BITS};
        let total = (INLINE8_BITS + 8 * MAP_BITS) as u32;
        let mut device = Sparse { blocks: Default::default(), total };
        format8(&mut device, total).unwrap();
        // A commit writes the map.
        let mut v = Volume::mount(device).unwrap();
        v.put("a", &bytes(5 * BLOCK_SIZE, 1)).unwrap();
        let v = Volume::mount(crate::cache::Cache::new(v.into_device(), 1024)).unwrap();
        let chunks = v.map.as_ref().map_or(0, |map| map.chunks.len());
        assert!(chunks >= 8, "the map was not read ({chunks} chunks)");
        let cache = v.device();
        assert_eq!(cache.data_held(), 0, "the free map's chunks were kept in the data share");
        let (_, misses) = cache.stats();
        assert!(misses >= (chunks + cache.len()) as u64, "{misses} reads, {} kept, {chunks} chunks", cache.len());
    }

    #[test]
    fn a_volume_past_32_gib_keeps_a_free_map_of_two_levels() {
        use crate::format::{INLINE8_BITS, MAP8_CHUNKS_MAX, MAP_BITS};
        // A sparse disk: 8 GiB, grown past what one level of map reaches
        // - to two groups of chunks, about 43 GiB.
        let small = 2 << 20;
        let total = (INLINE8_BITS + (MAP9_GROUP + 4) * MAP_BITS) as u32;
        let mut device = Sparse { blocks: Default::default(), total };
        format8(&mut device, small).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.put("a", &bytes(5 * BLOCK_SIZE, 1)).unwrap();
        let free = v.free_blocks();
        let map = v.map_blocks().len() as u32;
        v.resize(total).unwrap();
        let more = v.map_blocks().len() as u32 - map;
        assert_eq!((v.superblock().version, v.free_blocks()), (VERSION_LIMITS, free + (total - small) - more));
        let map = v.map.as_ref().unwrap();
        assert_eq!((map.chunks.len(), map.groups.len()), (MAP9_GROUP + 4, 2));
        let index = map.index;
        assert_eq!(magic_of_sparse(&mut v, index), MAP_MAGIC9);
        // Blocks past the index's own bits: chunk 1 moves, and the first
        // group with it; the second stays.
        let groups = v.map.as_ref().unwrap().groups.clone();
        let far: u64 = 5 << 30;
        v.create("far").unwrap();
        v.write_at("far", far, b"far in").unwrap();
        v.put("b", &bytes(INLINE8_BITS * BLOCK_SIZE, 2)).unwrap();
        let now = &v.map.as_ref().unwrap().groups;
        assert_ne!(now[0], groups[0], "the group of a chunk that moved");
        assert_eq!(now[1], groups[1], "a group none of whose chunks moved is kept");
        let mut v = remount_sparse(v);
        assert!(v.map.as_ref().is_some_and(|m| m.groups.len() == 2), "the map read, not walked");
        let a = v.lookup("a").unwrap();
        assert_eq!(v.read_all(&a).unwrap(), bytes(5 * BLOCK_SIZE, 1));
        let mut device = v.into_device();
        let report = check(&mut device).unwrap();
        assert!(report.is_clean(), "{:?}", report.problems);
        // Back under 32 GiB: one level again.
        let mut v = Volume::mount(device).unwrap();
        v.delete("far").unwrap();
        v.delete("b").unwrap();
        v.resize(MAX_BLOCKS8).unwrap();
        assert!(v.map.as_ref().is_some_and(|m| m.groups.is_empty() && m.chunks.len() == MAP8_CHUNKS_MAX));
        let mut device = remount_sparse(v).into_device();
        assert!(check(&mut device).unwrap().is_clean());
    }

    #[test]
    fn a_shrink_writes_again_a_chunk_of_the_map_left_past_the_new_end() {
        use crate::format::{INLINE8_BITS, MAP_BITS};
        // Two chunks, as many before the shrink as after it.
        let (total, end) = (70_000u32, 50_000u32);
        assert_eq!((map8_chunks(total), map8_chunks(end)), (2, 2));
        let mut device = Sparse { blocks: Default::default(), total };
        format8(&mut device, total).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.put("keep", &bytes(3 * BLOCK_SIZE, 1)).unwrap();
        // A file in the first chunk's blocks, then gone while blocks are
        // given out past the new end: the first chunk moves there.
        v.low_mark = INLINE8_BITS + 1000;
        v.put("low", &bytes(4 * BLOCK_SIZE, 2)).unwrap();
        v.low_mark = end as usize + 100;
        v.delete("low").unwrap();
        // The tree back low: the second chunk moves down with it, and
        // the first - its bits the same - stays past the end.
        v.low_mark = 0;
        v.put("x", b"x").unwrap();
        let first = v.map.as_ref().unwrap().chunks[0].0;
        assert!(first >= end, "the first chunk is at {first}, not past the end");
        assert!(first as usize >= INLINE8_BITS + MAP_BITS, "in the second chunk's blocks");
        v.resize(end).unwrap();
        let map = v.map.as_ref().unwrap();
        assert!(map.chunks.iter().all(|c| c.0 < end) && map.index < end, "the map's blocks inside the volume");
        let mut v = remount_sparse(v);
        assert!(v.map.is_some(), "the map read, not walked");
        let keep = v.lookup("keep").unwrap();
        assert_eq!(v.read_all(&keep).unwrap(), bytes(3 * BLOCK_SIZE, 1));
        let mut device = v.into_device();
        let report = check(&mut device).unwrap();
        assert!(report.is_clean(), "{:?}", report.problems);
    }

    // ---- shrinking over blocks in use (J118, shrink-1) ---------------------

    /// Every kind of block a tree reaches, given out at or past block
    /// 3000 of 4096: directories (one deep, one hashed), files of no,
    /// one and two levels of index, a hole, a compressed file, inline
    /// files, a symbolic link, a second name, an attribute and an index,
    /// quotas, a snapshot sharing most of it, and a clone with a change.
    fn everything_high() -> Volume<MemDevice> {
        let mut v = checked();
        v.depths = (4, 12);
        v.allow_inline().unwrap();
        v.low_mark = 3000;
        v.make_directory("d").unwrap();
        v.make_directory("d/e").unwrap();
        v.make_directory("d/e/f").unwrap();
        v.put("d/e/f/deep", b"deep down").unwrap();
        v.make_directory("many").unwrap();
        for i in 0..300 {
            v.put(&format!("many/n{i}"), &bytes(10 + i * 20, i as u8)).unwrap();
        }
        v.put("one", &bytes(3 * BLOCK_SIZE + 1, 1)).unwrap();
        v.put("two", &bytes(10 * BLOCK_SIZE, 2)).unwrap();
        v.put("three", &bytes(40 * BLOCK_SIZE + 7, 3)).unwrap();
        v.create("holey").unwrap();
        v.write_at("holey", 30 * BLOCK_SIZE as u64, b"after a hole").unwrap();
        v.put("packed", &[b'a'; 20 * BLOCK_SIZE]).unwrap();
        v.compress_file("packed").unwrap();
        v.symlink("link", b"d/e/f/deep").unwrap();
        v.link("one", "d/second").unwrap();
        v.set_attribute("three", int("rating", 4)).unwrap();
        // Directories' attributes (version 23): a hashed one's, a plain
        // one's, the root's.
        v.set_attribute("many", text("window", "many")).unwrap();
        v.set_attribute("d/e", text("window", "deep")).unwrap();
        v.set_attribute("", text("window", "root")).unwrap();
        // Big lists (version 24): a file's and a directory's, past one
        // block - each of their blocks moved, and the first naming them.
        v.set_attribute("three", raw("big", 20_000, 3)).unwrap();
        v.set_attribute("d/e", raw("icon", 9_000, 4)).unwrap();
        v.make_index("rating", attribute_type::INT32).unwrap();
        v.set_quota(0, 100_000, 10_000).unwrap();
        v.snapshot("s").unwrap();
        v.set_attribute("many", text("window", "many, after")).unwrap();
        v.put("two", &bytes(10 * BLOCK_SIZE, 22)).unwrap();
        v.delete("many/n7").unwrap();
        v.clone_snapshot("s", "c").unwrap();
        v.in_clone("c", |v| v.put("in-clone", b"the clone's own")).unwrap();
        v.low_mark = 0;
        v
    }

    /// What `everything_high` wrote, every tree of it.
    fn holds_everything(v: &mut Volume<MemDevice>) {
        assert_eq!(read(v, "d/e/f/deep"), b"deep down");
        for (path, window) in [("many", "many, after"), ("d/e", "deep"), ("", "root")] {
            assert_eq!(v.attribute(path, "window").unwrap(), Some(text("window", window)), "{path:?}");
        }
        assert_eq!(v.in_clone("c", |v| v.attribute("many", "window")).unwrap(), Some(text("window", "many")));
        assert_eq!(v.attribute("three", "big").unwrap(), Some(raw("big", 20_000, 3)));
        assert_eq!(v.attribute("d/e", "icon").unwrap(), Some(raw("icon", 9_000, 4)));
        assert_eq!(v.in_clone("c", |v| v.attribute("three", "big")).unwrap(), Some(raw("big", 20_000, 3)));
        for i in (0..300).filter(|&i| i != 7) {
            assert_eq!(read(v, &format!("many/n{i}")), bytes(10 + i * 20, i as u8), "many/n{i}");
        }
        assert!(matches!(v.lookup("many/n7"), Err(Error::NotFound)));
        assert_eq!(read(v, "one"), bytes(3 * BLOCK_SIZE + 1, 1));
        assert_eq!(read(v, "d/second"), bytes(3 * BLOCK_SIZE + 1, 1));
        assert_eq!(read(v, "two"), bytes(10 * BLOCK_SIZE, 22));
        assert_eq!(read(v, "three"), bytes(40 * BLOCK_SIZE + 7, 3));
        let holey = read(v, "holey");
        assert_eq!(&holey[30 * BLOCK_SIZE..], b"after a hole");
        assert!(holey[..30 * BLOCK_SIZE].iter().all(|&b| b == 0));
        assert_eq!(read(v, "packed"), [b'a'; 20 * BLOCK_SIZE]);
        assert_eq!(v.read_link("link").unwrap(), b"d/e/f/deep");
        assert_eq!(v.query("", "rating == 4").unwrap(), ["three"]);
        assert!(v.quotas().is_some_and(|q| q.contains_key(&0)));
        assert_eq!(snapshot_bytes(v, "s", "two"), bytes(10 * BLOCK_SIZE, 2));
        assert_eq!(snapshot_bytes(v, "s", "many/n7"), bytes(150, 7));
        assert_eq!(snapshot_bytes(v, "s", "three"), bytes(40 * BLOCK_SIZE + 7, 3));
        assert_eq!(clone_bytes(v, "c", "in-clone"), b"the clone's own");
        assert_eq!(clone_bytes(v, "c", "two"), bytes(10 * BLOCK_SIZE, 2));
        assert_eq!(clone_bytes(v, "c", "d/e/f/deep"), b"deep down");
    }

    /// The highest block in use.
    fn highest_used(v: &Volume<MemDevice>) -> u32 {
        (0..v.superblock().total_blocks).rev().find(|&n| v.used.get(n as usize) == Some(true)).unwrap()
    }

    #[test]
    fn a_shrink_moves_every_tree_past_the_new_end_below_it() {
        let mut v = everything_high();
        let many = v.find_in(v.root(), "many").unwrap().unwrap();
        assert!(v.hashed_index((many.inode, many.check)).unwrap().is_some(), "many is hashed");
        assert!(highest_used(&v) >= 3000);
        let total = v.superblock().total_blocks;
        let used = total - v.free_blocks();
        let end = 2400;
        v.resize(end).unwrap();
        assert_eq!(v.superblock().total_blocks, end);
        assert!(highest_used(&v) < end);
        // What moved still shared: no more used than before.
        let now = end - v.free_blocks();
        assert!(now <= used, "{now} used after, {used} before");
        holds_everything(&mut v);
        let mut v = clean(v);
        holds_everything(&mut v);
        // Still a volume that changes: in each tree.
        v.put("after", &bytes(5 * BLOCK_SIZE, 9)).unwrap();
        v.in_clone("c", |v| v.delete("in-clone")).unwrap();
        v.delete_snapshot("s").unwrap();
        let mut v = clean(Volume::mount(device_of(v, end)).unwrap());
        assert_eq!(read(&mut v, "after"), bytes(5 * BLOCK_SIZE, 9));
        assert_eq!(read(&mut v, "three"), bytes(40 * BLOCK_SIZE + 7, 3));
    }

    #[test]
    fn a_shrink_that_does_not_fit_changes_nothing() {
        let mut v = everything_high();
        let total = v.superblock().total_blocks;
        let (free, generation) = (v.free_blocks(), v.superblock().generation);
        let used = total - free;
        let past = (used..total).filter(|&n| v.used.get(n as usize) == Some(true)).count() as u32;
        assert!(matches!(v.resize(used - 10), Err(Error::InUse(n)) if n > 0 && n <= past));
        // Room for the data, but not for what any change leaves free.
        assert!(matches!(v.resize(used + 1), Err(Error::InUse(_))));
        // (What a change leaves grows with the volume: at `used` blocks, no
        // more than at the end tried.)
        let spare = v.reserve_at(used, Spending::Change);
        assert!(matches!(v.resize(used + spare - 1), Err(Error::InUse(_))));
        assert_eq!((v.superblock().total_blocks, v.free_blocks(), v.superblock().generation), (total, free, generation));
        assert_eq!(v.ceiling, u32::MAX);
        holds_everything(&mut v);
        let mut v = clean(v);
        // And then one that fits.
        v.resize(used + 400).unwrap();
        holds_everything(&mut v);
        clean(v);
    }

    #[test]
    fn a_shrink_with_copies_moves_them_too() {
        let mut v = everything_high();
        v.allow_copies().unwrap();
        let total = v.superblock().total_blocks;
        // (A metadata block's copy is half the volume from it: room for
        // the pairs, as well as for the blocks, is what a volume with
        // copies needs.)
        let end = 3400;
        assert!(highest_used(&v) >= end);
        // Too small for the copies: the old size, with them (names255-1),
        // though what was past the end has moved.
        assert!(matches!(v.resize(total - v.free_blocks() + 20), Err(Error::Full | Error::InUse(_))));
        assert_eq!(v.superblock().total_blocks, total);
        assert!(v.copies && v.superblock().copies());
        v.resize(end).unwrap();
        assert!(v.copies && v.superblock().copies(), "copies made again at their new places");
        assert!(highest_used(&v) < end);
        holds_everything(&mut v);
        let mut v = clean(v);
        holds_everything(&mut v);
        let mut scrub = v.scrub_start().unwrap();
        while !v.scrub_step(&mut scrub, 64).unwrap() {}
        assert_eq!((scrub.counts().mended, scrub.counts().lost), (0, 0), "{:?}", scrub.counts());
    }

    #[test]
    fn a_power_cut_at_every_write_of_a_shrink_that_moves_leaves_old_or_new() {
        let v = everything_high();
        let total = v.superblock().total_blocks;
        let end = 2400;
        let base = v.into_device();
        // Under coverage, a cut at every fifth write: each kind of write
        // (a moved block, a pointer to it, the map, a superblock) is
        // still cut, and `cargo test` cuts at every one.
        let stride = if crate::covering() { 5 } else { 1 };
        for writes_allowed in (0..).step_by(stride) {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let done = v.resize(end).is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let report = check(&mut device).unwrap();
            assert!(report.is_clean(), "after {writes_allowed} writes: {:?}", report.problems);
            let mut v = Volume::mount(device).unwrap();
            assert!([total, end].contains(&v.superblock().total_blocks), "after {writes_allowed} writes");
            holds_everything(&mut v);
            if done {
                assert_eq!(v.superblock().total_blocks, end);
                break;
            }
        }
    }

    #[test]
    fn an_old_layout_volume_is_shrunk_over_its_blocks_too() {
        // Version 1's layouts: no checks, an inode's blocks and index
        // blocks of numbers alone.
        let mut v = fresh_big();
        assert!(v.superblock().version < VERSION_CHECKSUMS);
        v.low_mark = 3000;
        v.make_directory("d").unwrap();
        v.put("d/small", &bytes(2 * BLOCK_SIZE, 1)).unwrap();
        // More blocks than its inode names: index blocks of numbers.
        v.put("big", &bytes(1100 * BLOCK_SIZE, 2)).unwrap();
        v.low_mark = 0;
        assert!(inode_of(&mut v, "big").is_big());
        assert!(highest_used(&v) >= 3000);
        v.resize(2000).unwrap();
        assert!(highest_used(&v) < 2000);
        let mut v = clean(Volume::mount(device_of(v, 2000)).unwrap());
        assert_eq!(read(&mut v, "d/small"), bytes(2 * BLOCK_SIZE, 1));
        assert_eq!(read(&mut v, "big"), bytes(1100 * BLOCK_SIZE, 2));
        // Version 7's hashed directory: its index's bucket pointers are
        // numbers alone.
        let mut v = fresh_big();
        v.allow_free_map().unwrap();
        v.low_mark = 3000;
        v.make_directory("h").unwrap();
        for i in 0..600 {
            v.create(&format!("h/n{i}")).unwrap();
        }
        v.put("h/n7", b"one with bytes").unwrap();
        v.low_mark = 0;
        let h = v.find_in(v.root(), "h").unwrap().unwrap();
        assert_eq!(get_u32(&v.read(h.inode).unwrap(), 0), HASH_MAGIC, "hashed, version 7's way");
        v.resize(2500).unwrap();
        assert!(highest_used(&v) < 2500);
        let mut v = clean(Volume::mount(device_of(v, 2500)).unwrap());
        assert_eq!(v.list_in("h").unwrap().len(), 600);
        assert_eq!(read(&mut v, "h/n7"), b"one with bytes");
        assert_eq!(read(&mut v, "h/n599"), b"");
    }

    fn magic_of_sparse(v: &mut Volume<Sparse>, number: u32) -> u32 {
        get_u32(&v.read(number).unwrap(), 0)
    }


    // ---- discards (J117) ---------------------------------------------------

    use crate::device::DISCARDED;

    fn discarded(device: &MemDevice, number: u32) -> bool {
        device.blocks[number as usize].iter().all(|&b| b == DISCARDED)
    }

    /// The data blocks of the file at `path`.
    fn data_of(v: &mut Volume<MemDevice>, path: &str) -> Vec<u32> {
        let file = v.lookup(path).unwrap();
        let inode = v.read_inode((file.inode, file.check)).unwrap();
        v.file_blocks(&inode).unwrap().into_iter().map(|p| p.0).collect()
    }

    #[test]
    fn blocks_a_commit_frees_are_discarded_at_the_next_commit_if_still_free() {
        let mut v = checked();
        v.set_discard(true);
        v.set_discard_batch(1); // each commit tells what may be told
        v.put("keep", &bytes(3 * BLOCK_SIZE, 1)).unwrap();
        v.put("a", &bytes(40 * BLOCK_SIZE, 2)).unwrap();
        let blocks = data_of(&mut v, "a");
        v.delete("a").unwrap();
        // Not yet: the other slot still names the tree that has "a".
        assert!(blocks.iter().all(|&n| !discarded(&v.device, n)), "discarded with the commit that freed them");
        let other = if v.slot == SUPER_A { SUPER_B } else { SUPER_A };
        let device = MemDevice { blocks: v.device.blocks.clone(), writes_left: None };
        let Ok(mut older) = Volume::open(device, Some(other)) else { panic!("the other slot") };
        assert_eq!(read(&mut older, "a"), bytes(40 * BLOCK_SIZE, 2), "the tree before, whole");
        // The next commit: a's blocks told, but for those it uses again.
        v.put("b", &bytes(5 * BLOCK_SIZE, 3)).unwrap();
        let used: Vec<u32> = blocks.iter().copied().filter(|&n| v.used.get(n as usize) == Some(true)).collect();
        assert!(used.len() < blocks.len());
        for &n in &blocks {
            assert_eq!(discarded(&v.device, n), !used.contains(&n), "block {n}");
        }
        let mut v = clean(v);
        assert_eq!(read(&mut v, "keep"), bytes(3 * BLOCK_SIZE, 1));
        assert_eq!(read(&mut v, "b"), bytes(5 * BLOCK_SIZE, 3));
    }

    #[test]
    fn a_snapshot_keeps_its_blocks_from_discards_and_from_trim() {
        let mut v = checked();
        v.set_discard(true);
        v.put("a", &bytes(20 * BLOCK_SIZE, 4)).unwrap();
        v.snapshot("s").unwrap();
        v.delete("a").unwrap();
        v.put("b", b"b").unwrap();
        v.put("c", b"c").unwrap();
        assert!(v.trim().unwrap() > 0);
        let mut v = clean(v);
        assert_eq!(snapshot_bytes(&mut v, "s", "a"), bytes(20 * BLOCK_SIZE, 4));
        v.delete_snapshot("s").unwrap();
        v.put("d", b"d").unwrap();
        v.trim().unwrap();
        clean(v);
    }

    #[test]
    fn trim_tells_every_free_block_but_the_older_slots_tree() {
        let mut v = checked();
        v.put("keep", &bytes(3 * BLOCK_SIZE, 1)).unwrap();
        v.put("gone", &bytes(30 * BLOCK_SIZE, 2)).unwrap();
        let gone = data_of(&mut v, "gone");
        v.delete("gone").unwrap();
        // The other slot's tree still has "gone": kept.
        let free = v.free_blocks();
        let told = v.trim().unwrap();
        assert!(told < free && told > free - 40, "{told} of {free}");
        assert!(gone.iter().all(|&n| !discarded(&v.device, n)));
        // One commit more: now they go.
        v.put("y", b"y").unwrap();
        v.trim().unwrap();
        assert!(gone.iter().all(|&n| discarded(&v.device, n) || v.used.get(n as usize) == Some(true)));
        let older = v.older_tree().unwrap();
        let total = v.superblock().total_blocks;
        for n in FIRST_DATA..total {
            let free = v.used.get(n as usize) == Some(false);
            assert_eq!(discarded(&v.device, n), free && older.get(n as usize) != Some(true), "block {n}");
        }
        let mut v = clean(v);
        assert_eq!(read(&mut v, "keep"), bytes(3 * BLOCK_SIZE, 1));
        assert_eq!(read(&mut v, "y"), b"y");
    }

    // ---- the free space wiped (k184-rest-1) --------------------------------

    /// Whether any block of the device holds `needle`.
    fn device_holds(device: &MemDevice, needle: &[u8]) -> bool {
        let whole: Vec<u8> = device.blocks.iter().flat_map(|block| block.iter().copied()).collect();
        whole.windows(needle.len()).any(|window| window == needle)
    }

    /// 32 bytes no other file has: a key.
    const KEY: [u8; 32] = *b"k184-rest-1 wipes this key 0123!";

    #[test]
    fn a_wipe_leaves_nothing_of_a_removed_file_nor_of_its_older_copies() {
        let mut v = checked();
        v.put("keep", &bytes(3 * BLOCK_SIZE, 1)).unwrap();
        // A key file, written as a person would - made, then written
        // again - so older copies are in blocks freed since; and a bigger
        // file beside it.
        v.put("disk.key", &KEY).unwrap();
        v.put("note", b"between").unwrap();
        v.put("disk.key", &KEY).unwrap();
        // Not `bytes`: its sequence repeats inside "keep"'s.
        let big = b"a big file, removed too. ".repeat(9 * BLOCK_SIZE / 25);
        v.put("big", &big).unwrap();
        v.delete("big").unwrap();
        // The key's removal last: the commits after a removal give its
        // blocks out again, so a removal just made is what is left.
        v.delete("disk.key").unwrap();
        assert!(device_holds(&v.device, &KEY), "a removal alone leaves the bytes");
        assert!(device_holds(&v.device, &big[..64]), "and the big file's");
        let wiped = v.wipe().unwrap();
        assert!(wiped > 0);
        assert!(!device_holds(&v.device, &KEY), "the key's bytes are gone, every copy");
        assert!(!device_holds(&v.device, &big[..64]), "the big file's too");
        let mut v = clean(v);
        assert_eq!(read(&mut v, "keep"), bytes(3 * BLOCK_SIZE, 1));
        assert_eq!(read(&mut v, "note"), b"between");
    }

    #[test]
    fn a_wipe_with_the_removal_held_commits_it_and_the_tree_again_first() {
        let mut v = checked();
        v.put("disk.key", &KEY).unwrap();
        v.hold();
        v.delete("disk.key").unwrap();
        v.wipe().unwrap();
        assert!(!device_holds(&v.device, &KEY), "neither slot's tree reaches it: wiped");
        // Both slots name a tree without it.
        let other = if v.slot == SUPER_A { SUPER_B } else { SUPER_A };
        let device = MemDevice { blocks: v.device.blocks.clone(), writes_left: None };
        let Ok(mut older) = Volume::open(device, Some(other)) else { panic!("the other slot") };
        assert!(older.lookup("disk.key").is_err());
        clean(v);
    }

    #[test]
    fn a_wipe_keeps_what_a_snapshot_reaches() {
        let mut v = checked();
        v.put("disk.key", &KEY).unwrap();
        v.snapshot("before").unwrap();
        v.delete("disk.key").unwrap();
        v.wipe().unwrap();
        assert!(device_holds(&v.device, &KEY), "the snapshot still has it");
        let mut v = clean(v);
        assert_eq!(snapshot_bytes(&mut v, "before", "disk.key"), KEY);
        v.delete_snapshot("before").unwrap();
        v.wipe().unwrap();
        assert!(!device_holds(&v.device, &KEY), "gone with the snapshot, and wiped");
        clean(v);
    }

    #[test]
    fn a_wipe_in_steps_with_commits_between_writes_over_no_block_a_tree_needs() {
        let mut v = checked();
        v.put("keep", &bytes(5 * BLOCK_SIZE, 1)).unwrap();
        v.put("disk.key", &KEY).unwrap();
        v.delete("disk.key").unwrap();
        let mut wipe = v.wipe_start().unwrap();
        assert!(wipe.wipes());
        let mut round = 0u8;
        while !v.trim_step(&mut wipe, 7).unwrap() {
            round = round.wrapping_add(1);
            // Changes between the steps: blocks given out, others freed.
            v.put(&format!("f{}", round % 5), &bytes(usize::from(round % 3 + 1) * BLOCK_SIZE, round)).unwrap();
        }
        assert!(!device_holds(&v.device, &KEY));
        let mut v = clean(v);
        assert_eq!(read(&mut v, "keep"), bytes(5 * BLOCK_SIZE, 1));
        // Each name as last written: whole.
        for n in 1..=round {
            let name = format!("f{}", n % 5);
            let last = (n..=round).rev().find(|&m| m % 5 == n % 5).unwrap();
            assert_eq!(read(&mut v, &name), bytes(usize::from(last % 3 + 1) * BLOCK_SIZE, last), "{name}");
        }
    }

    #[test]
    fn a_power_cut_while_wiping_leaves_the_volume_whole() {
        let mut v = checked();
        v.put("keep", &bytes(3 * BLOCK_SIZE, 1)).unwrap();
        v.put("disk.key", &KEY).unwrap();
        v.delete("disk.key").unwrap();
        let base = v.into_device();
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let done = v.wipe().is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let report = check(&mut device).unwrap();
            assert!(report.is_clean(), "after {writes_allowed} writes: {:?}", report.problems);
            let mut v = Volume::mount(device).unwrap();
            assert_eq!(read(&mut v, "keep"), bytes(3 * BLOCK_SIZE, 1), "after {writes_allowed} writes");
            assert!(v.lookup("disk.key").is_err());
            if done {
                assert!(!device_holds(&v.into_device(), &KEY));
                break;
            }
        }
    }

    // ---- a key file removed and wiped (k184-rest-4) --------------------

    #[test]
    fn a_wiped_removal_leaves_no_copy_of_the_key_and_no_record() {
        let mut v = checked();
        v.put("keep", &bytes(3 * BLOCK_SIZE, 1)).unwrap();
        // Written twice, a note between: older copies in freed blocks.
        v.put("disk.key", &KEY).unwrap();
        v.put("note", b"between").unwrap();
        v.put("disk.key", &KEY).unwrap();
        // Sealed key material bigger than a block: data blocks of its own.
        let sealed = KEY.repeat(3 * BLOCK_SIZE / KEY.len());
        v.put("user.sealed", &sealed).unwrap();
        assert!(device_holds(&v.device, &KEY));
        // A plain removal of the same leaves the bytes (on a copy).
        let mut plain = mounted(&v.device);
        plain.delete("user.sealed").unwrap();
        plain.delete("disk.key").unwrap();
        assert!(device_holds(&plain.device, &KEY), "a removal alone leaves the bytes");
        assert!(matches!(v.delete_wiped("user.sealed").unwrap(), Wiped::Blocks(n) if n > 0));
        assert!(matches!(v.delete_wiped("disk.key").unwrap(), Wiped::Blocks(n) if n > 0));
        assert!(!device_holds(&v.device, &KEY), "no copy of the key on the raw device");
        assert!(v.lookup("disk.key").is_err());
        assert!(v.find_in(v.root(), WIPE_OWED_FILE).unwrap().is_none(), "the record is gone");
        assert_eq!(v.wipe_owed().unwrap(), None, "nothing owed");
        let mut v = clean(v);
        assert_eq!(read(&mut v, "keep"), bytes(3 * BLOCK_SIZE, 1));
        assert_eq!(read(&mut v, "note"), b"between");
        assert!(matches!(v.delete_wiped("disk.key"), Err(Error::NotFound)));
    }

    #[test]
    fn a_power_cut_in_a_wiped_removal_leaves_the_key_file_or_a_wipe_owed() {
        let mut v = checked();
        v.put("keep", &bytes(3 * BLOCK_SIZE, 1)).unwrap();
        v.put("disk.key", &KEY).unwrap();
        v.put("disk.key", &KEY).unwrap();
        let base = v.into_device();
        let mut owed_seen = false;
        // Every cut up to the removal's commit and well past it, then one
        // in 29: each wipe writes the whole free space, so every cut of it
        // would take minutes.
        let mut writes_allowed = 0;
        loop {
            writes_allowed += if writes_allowed < 96 { 1 } else { 29 };
            let writes_allowed = writes_allowed - 1;
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let done = v.delete_wiped("disk.key").is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let report = check(&mut device).unwrap();
            assert!(report.is_clean(), "after {writes_allowed} writes: {:?}", report.problems);
            let mut v = Volume::mount(device).unwrap();
            assert_eq!(read(&mut v, "keep"), bytes(3 * BLOCK_SIZE, 1), "after {writes_allowed} writes");
            // What the next mount's user does first.
            owed_seen |= v.wipe_owed().unwrap().is_some();
            if v.lookup("disk.key").is_ok() {
                assert!(!done, "after {writes_allowed} writes");
                assert_eq!(read(&mut v, "disk.key"), KEY, "the key file whole, to be removed again");
            } else {
                assert!(!device_holds(&v.device, &KEY), "removed, so wiped: after {writes_allowed} writes");
            }
            assert!(v.find_in(v.root(), WIPE_OWED_FILE).unwrap().is_none());
            let _ = clean(v);
            if done {
                break;
            }
        }
        assert!(owed_seen, "some cut fell between the removal and the end of its wipe");
    }

    /// The volume filled until a change is refused as full: at what it
    /// keeps for removals.
    fn at_the_reserve() -> Volume<MemDevice> {
        let mut v = checked();
        v.put("disk.key", &KEY).unwrap();
        v.put("disk.key", &KEY).unwrap();
        v.put("keep", b"kept").unwrap();
        for (size, step) in [(64 * BLOCK_SIZE, "big"), (BLOCK_SIZE, "small")] {
            for n in 0.. {
                match v.put(&format!("{step}{n}"), &bytes(size, 5)) {
                    Ok(()) => {}
                    Err(Error::Full) => break,
                    Err(error) => panic!("{error:?}"),
                }
            }
        }
        assert!(matches!(v.put("one-more", &bytes(BLOCK_SIZE, 6)), Err(Error::Full)));
        v
    }

    #[test]
    fn a_wiped_removal_at_the_reserve_removes_records_and_wipes() {
        let mut v = at_the_reserve();
        assert!(matches!(v.delete_wiped("disk.key").unwrap(), Wiped::Blocks(_)));
        assert!(v.lookup("disk.key").is_err());
        assert!(v.find_in(v.root(), WIPE_OWED_FILE).unwrap().is_none(), "the record removed, at the reserve too");
        assert!(!device_holds(&v.device, &KEY));
        let mut v = clean(v);
        assert_eq!(read(&mut v, "keep"), b"kept");
    }

    #[test]
    fn a_wiped_removal_that_fails_commits_neither_the_record_nor_the_removal() {
        let mut v = checked();
        v.put("disk.key", &KEY).unwrap();
        v.make_directory("d").unwrap();
        v.put("d/inside", b"x").unwrap();
        let generation = v.superblock().generation;
        // The record is made first; the removal then fails (not empty).
        assert!(matches!(v.delete_wiped("d"), Err(Error::NotEmpty)));
        assert_eq!(v.superblock().generation, generation, "nothing committed");
        assert!(v.find_in(v.root(), WIPE_OWED_FILE).unwrap().is_none());
        let mut v = clean(v);
        assert!(v.find_in(v.root(), WIPE_OWED_FILE).unwrap().is_none(), "no record on the disk");
        assert_eq!(read(&mut v, "d/inside"), b"x");
        assert_eq!(read(&mut v, "disk.key"), KEY);
    }

    #[test]
    fn a_wiped_removal_says_what_still_reaches_the_bytes() {
        // Another name of the file.
        let mut v = checked();
        v.put("disk.key", &KEY).unwrap();
        v.link("disk.key", "again.key").unwrap();
        assert!(matches!(v.delete_wiped("disk.key").unwrap(), Wiped::StillReached(_)));
        assert_eq!(read(&mut v, "again.key"), KEY);
        assert!(matches!(v.delete_wiped("again.key").unwrap(), Wiped::Blocks(_)));
        assert!(!device_holds(&v.device, &KEY));
        // A snapshot.
        let mut v = checked();
        v.put("disk.key", &KEY).unwrap();
        v.snapshot("s").unwrap();
        assert!(matches!(v.delete_wiped("disk.key").unwrap(), Wiped::StillReached(_)));
        assert!(device_holds(&v.device, &KEY), "the snapshot keeps it");
        clean(v);
    }

    #[test]
    fn a_wiped_removal_begun_leaves_the_wipe_owed_for_its_steps() {
        // k184-wipe-1: the removal and the record now, the wipe stepped by
        // the caller (the file service, between requests).
        let mut v = checked();
        v.put("keep", &bytes(3 * BLOCK_SIZE, 1)).unwrap();
        v.put("disk.key", &KEY).unwrap();
        v.put("disk.key", &KEY).unwrap();
        v.hold();
        v.put("held", b"h").unwrap();
        assert_eq!(v.delete_wiped_begin("disk.key").unwrap(), WipeBegun::Owed { still_reached: false });
        assert!(v.lookup("disk.key").is_err());
        assert!(v.find_in(v.root(), WIPE_OWED_FILE).unwrap().is_some(), "the record, with the removal");
        assert!(device_holds(&v.device, &KEY), "not wiped yet");
        let generation = v.superblock().generation;
        v.put("after", b"a").unwrap();
        assert_eq!(v.superblock().generation, generation, "the caller still holds");
        v.commit_held().unwrap();
        // A crash now: the record is on the disk, so a mount owes the wipe.
        let mut again = mounted(&v.device);
        assert!(again.wipe_owed_start().unwrap().is_some());
        // Stepped to its end, then the record removed.
        let mut wipe = v.wipe_owed_start().unwrap().expect("owed");
        let mut steps = 0;
        while !v.trim_step(&mut wipe, 16).unwrap() {
            steps += 1;
        }
        assert!(steps > 2);
        v.wipe_owed_end().unwrap();
        assert!(!device_holds(&v.device, &KEY), "no copy of the key on the raw device");
        assert!(v.find_in(v.root(), WIPE_OWED_FILE).unwrap().is_none());
        let mut v = clean(v);
        assert_eq!(read(&mut v, "held"), b"h");
        assert_eq!(read(&mut v, "after"), b"a");
        // Still reached: another name.
        v.put("k2", &KEY).unwrap();
        v.link("k2", "k3").unwrap();
        assert_eq!(v.delete_wiped_begin("k2").unwrap(), WipeBegun::Owed { still_reached: true });
        // The refusals: what is not there, a clone.
        assert!(matches!(v.delete_wiped_begin("none"), Err(Error::NotFound)));
        v.snapshot("s").unwrap();
        v.clone_snapshot("s", "c").unwrap();
        assert!(matches!(v.in_clone("c", |v| v.delete_wiped_begin("k3")), Err(Error::InClone(_))));
    }

    #[test]
    fn a_wiped_removal_is_refused_inside_a_clone() {
        let mut v = checked();
        v.put("disk.key", &KEY).unwrap();
        v.snapshot("s").unwrap();
        v.clone_snapshot("s", "c").unwrap();
        let refused = v.in_clone("c", |v| v.delete_wiped("disk.key"));
        assert!(matches!(refused, Err(Error::InClone(_))), "{refused:?}");
        assert!(v.find_in(v.root(), WIPE_OWED_FILE).unwrap().is_none());
        assert_eq!(v.in_clone("c", |v| Ok(read(v, "disk.key"))).unwrap(), KEY);
        clean(v);
    }

    #[test]
    fn a_wiped_removal_leaves_the_callers_changes_held() {
        let mut v = checked();
        v.put("disk.key", &KEY).unwrap();
        v.hold();
        v.put("before", b"1").unwrap();
        assert!(matches!(v.delete_wiped("disk.key").unwrap(), Wiped::Blocks(_)));
        let generation = v.superblock().generation;
        v.put("after", b"2").unwrap();
        assert_eq!(v.superblock().generation, generation, "still held after it");
        v.commit_held().unwrap();
        let mut v = clean(v);
        assert_eq!(read(&mut v, "before"), b"1");
        assert_eq!(read(&mut v, "after"), b"2");
    }

    #[test]
    fn an_owed_wipe_cut_short_starts_again_where_its_record_says() {
        let mut v = checked();
        v.put("keep", &bytes(40 * BLOCK_SIZE, 1)).unwrap();
        v.put("disk.key", &KEY).unwrap();
        v.put("disk.key", &KEY).unwrap();
        // The removal and its record, committed: as a crash right after.
        v.hold();
        v.spending(Spending::Removal, |v| v.change(|v| v.write_wipe_record(0))).unwrap();
        v.delete("disk.key").unwrap();
        v.commit_held().unwrap();
        let mut wipe = v.wipe_owed_start().unwrap().unwrap();
        for _ in 0..3 {
            assert!(!v.trim_step(&mut wipe, 16).unwrap());
        }
        v.wipe_owed_save(&wipe).unwrap();
        let reached = wipe.next;
        // Reset: begun again from where it reached, not the start.
        let mut v = mounted(&v.into_device());
        let mut wipe = v.wipe_owed_start().unwrap().unwrap();
        assert_eq!(wipe.next, reached);
        while !v.trim_step(&mut wipe, 16).unwrap() {}
        v.wipe_owed_end().unwrap();
        assert!(!device_holds(&v.device, &KEY), "the first part's zeroes and the rest's");
        assert_eq!(v.wipe_owed().unwrap(), None);
        let mut v = clean(v);
        assert_eq!(read(&mut v, "keep"), bytes(40 * BLOCK_SIZE, 1));
    }

    #[test]
    fn an_owed_wipe_at_the_reserve_still_removes_its_record() {
        let mut v = at_the_reserve();
        v.hold();
        v.spending(Spending::Removal, |v| v.change(|v| v.write_wipe_record(0))).unwrap();
        v.delete("disk.key").unwrap();
        v.commit_held().unwrap();
        let mut wipe = v.wipe_owed_start().unwrap().unwrap();
        while !v.trim_step(&mut wipe, u32::MAX).unwrap() {}
        // What the removal and the wipe's commit gave back, taken again
        // (handed out and not written): exactly at what a change leaves.
        while v.allocate().is_ok() {}
        assert_eq!(v.free_blocks(), v.reserve(Spending::Change));
        v.wipe_owed_end().unwrap();
        assert!(v.find_in(v.root(), WIPE_OWED_FILE).unwrap().is_none(), "not wiped again at every mount");
        assert!(!device_holds(&v.device, &KEY));
        clean(v);
    }

    #[test]
    fn an_owed_wipes_end_with_its_record_gone_already_changes_nothing() {
        let mut v = checked();
        v.put("keep", b"kept").unwrap();
        let generation = v.superblock().generation;
        v.wipe_owed_end().unwrap();
        assert_eq!(v.superblock().generation, generation);
        clean(v);
    }

    #[test]
    fn the_wipe_record_is_hidden_from_a_listing() {
        let mut v = checked();
        v.put("disk.key", &KEY).unwrap();
        v.hold();
        v.delete("disk.key").unwrap();
        v.change(|v| v.write_wipe_record(0)).unwrap();
        v.commit_held().unwrap();
        assert!(v.list().unwrap().is_empty(), "nothing a user made is left");
        let mut v = clean(v);
        assert!(device_holds(&v.device, &KEY), "a removal alone leaves the bytes");
        assert!(v.wipe_owed().unwrap().unwrap() > 0);
        assert!(!device_holds(&v.device, &KEY));
        assert!(v.find_in(v.root(), WIPE_OWED_FILE).unwrap().is_none());
        clean(v);
    }

    #[test]
    fn a_power_cut_while_discarding_leaves_old_or_new() {
        let mut v = checked();
        v.put("keep", &bytes(3 * BLOCK_SIZE, 1)).unwrap();
        v.put("a", &bytes(12 * BLOCK_SIZE, 2)).unwrap();
        let base = v.into_device();
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            v.set_discard(true);
            let done = v.delete("a").is_ok() && v.put("b", &bytes(2 * BLOCK_SIZE, 3)).is_ok() && v.put("c", b"c").is_ok() && v.trim().is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let report = check(&mut device).unwrap();
            assert!(report.is_clean(), "after {writes_allowed} writes: {:?}", report.problems);
            let mut v = Volume::mount(device).unwrap();
            assert_eq!(read(&mut v, "keep"), bytes(3 * BLOCK_SIZE, 1), "after {writes_allowed} writes");
            if done {
                break;
            }
        }
    }

    // ---- quotas (J117) -----------------------------------------------------

    /// What `owner` uses, as the volume keeps it: blocks and files.
    fn use_of(v: &Volume<MemDevice>, owner: u32) -> (u64, u64) {
        v.quotas().and_then(|q| q.get(&owner)).map_or((0, 0), |q| (q.blocks, q.files))
    }

    /// A file of `len` bytes at `path`, owned by `owner`.
    fn owned(v: &mut Volume<MemDevice>, path: &str, len: usize, owner: u32) -> Result<()> {
        v.put(path, &bytes(len, owner as u8))?;
        v.set_owner(path, owner, owner)
    }

    #[test]
    fn a_quota_counts_what_its_owner_has_and_refuses_more() {
        let mut v = checked();
        owned(&mut v, "before", 3 * BLOCK_SIZE, 7).unwrap();
        // The first quota counts what is there; nobody else is limited.
        v.set_quota(7, 20, 4).unwrap();
        assert_eq!(v.superblock().version, VERSION_QUOTAS);
        assert_ne!(v.superblock().features() & FEATURE_QUOTAS, 0);
        assert_eq!(use_of(&v, 7), (1 + 3, 1), "its inode and three blocks");
        assert!(!names(&mut v, "").iter().any(|n| n.starts_with('\x7f')), "the quotas' file is hidden");
        // Growing: within the limit, then past it - refused, nothing
        // changed.
        v.write_at("before", 3 * BLOCK_SIZE as u64, &bytes(10 * BLOCK_SIZE, 1)).unwrap();
        assert_eq!(use_of(&v, 7), (14, 1));
        let generation = v.superblock().generation;
        assert!(matches!(v.write_at("before", 13 * BLOCK_SIZE as u64, &bytes(7 * BLOCK_SIZE, 2)), Err(Error::Quota(7))));
        assert_eq!(v.superblock().generation, generation, "nothing committed");
        assert_eq!(v.metadata("before").unwrap().size, 13 * BLOCK_SIZE as u64);
        assert_eq!(use_of(&v, 7), (14, 1));
        // Others are not held to it.
        owned(&mut v, "other", 30 * BLOCK_SIZE, 8).unwrap();
        assert_eq!(use_of(&v, 8), (31, 1));
        // Giving a file to 7 is growing 7: refused past the limit.
        assert!(matches!(v.set_owner("other", 7, 7), Err(Error::Quota(7))));
        assert_eq!(v.metadata("other").unwrap().owner, 8);
        // Files: four at most.
        for name in ["f1", "f2", "f3"] {
            owned(&mut v, name, 1, 7).unwrap();
        }
        assert_eq!(use_of(&v, 7), (14 + 3 * 2, 4));
        assert!(matches!(owned(&mut v, "f4", 1, 7), Err(Error::Quota(7))));
        assert_eq!(v.metadata("f4").unwrap().owner, 0, "made, as 0's, and not given");
        v.delete("f4").unwrap();
        // Shrinking and deleting always may: past a limit set lower, too.
        v.set_quota(7, 10, 4).unwrap();
        v.truncate("before", BLOCK_SIZE as u64).unwrap();
        assert_eq!(use_of(&v, 7), (2 + 3 * 2, 4));
        v.delete("f1").unwrap();
        assert_eq!(use_of(&v, 7), (2 + 2 * 2, 3));
        // Kept on the disk.
        let mut v = clean(v);
        assert_eq!(use_of(&v, 7), (6, 3));
        assert_eq!(v.quotas().unwrap()[&7].block_limit, 10);
        assert!(matches!(owned(&mut v, "big", 5 * BLOCK_SIZE, 7), Err(Error::Quota(7))));
        // A limit taken away: 0 is none.
        v.set_quota(7, 0, 0).unwrap();
        owned(&mut v, "big", 5 * BLOCK_SIZE, 7).unwrap();
        clean(v);
    }

    #[test]
    fn directories_links_and_snapshots_are_counted_once() {
        let mut v = checked();
        v.set_quota(5, 0, 0).unwrap();
        v.make_directory("d").unwrap();
        v.make_directory("d/e").unwrap();
        owned(&mut v, "d/e/a", 2 * BLOCK_SIZE, 5).unwrap();
        owned(&mut v, "d/b", 1, 5).unwrap();
        v.symlink("d/s", b"b").unwrap();
        v.set_owner("d/s", 5, 5).unwrap();
        assert_eq!(use_of(&v, 5), (3 + 2 + 1, 3), "a symbolic link: its inode");
        // A directory moved whole changes no one's use.
        v.rename("d", "moved").unwrap();
        assert_eq!(use_of(&v, 5), (6, 3));
        // A second name is no second file.
        v.link("moved/b", "again").unwrap();
        assert_eq!(use_of(&v, 5), (6, 3));
        v.delete("moved/b").unwrap();
        assert_eq!(use_of(&v, 5), (6, 3), "the other name keeps it");
        // What a snapshot keeps is no one's: deleting frees the quota.
        v.snapshot("s").unwrap();
        v.delete("moved/e/a").unwrap();
        v.delete("moved/e").unwrap();
        assert_eq!(use_of(&v, 5), (3, 2));
        // A roll back is never refused, and counted.
        v.set_quota(5, 3, 0).unwrap();
        v.roll_back("s").unwrap();
        assert_eq!(use_of(&v, 5), (6, 3));
        assert_eq!(v.quotas().unwrap()[&5].block_limit, 3, "today's limits");
        assert!(matches!(owned(&mut v, "more", 1, 5), Err(Error::Quota(5))));
        // A whole directory gone.
        v.delete("moved/e/a").unwrap();
        v.delete("moved/e").unwrap();
        v.delete("again").unwrap();
        v.delete("moved/s").unwrap();
        assert_eq!(use_of(&v, 5), (0, 0));
        clean(v);
    }

    #[test]
    fn held_changes_are_counted_together_and_a_failed_commit_forgets_them() {
        let mut v = checked();
        v.set_quota(3, 6, 0).unwrap();
        v.hold();
        owned(&mut v, "a", 2 * BLOCK_SIZE, 3).unwrap();
        owned(&mut v, "b", 2 * BLOCK_SIZE, 3).unwrap();
        assert_eq!(use_of(&v, 3), (6, 2));
        assert!(matches!(owned(&mut v, "c", 1, 3), Err(Error::Quota(3))), "each held change alone");
        v.commit_held().unwrap();
        assert_eq!(use_of(&v, 3), (6, 2));
        let mut v = clean(v);
        v.hold();
        v.delete("a").unwrap();
        assert_eq!(use_of(&v, 3), (3, 1));
        v.device.writes_left = Some(0);
        assert!(v.commit_held().is_err());
        v.device.writes_left = None;
        assert_eq!(use_of(&v, 3), (6, 2), "as the tree on the disk");
        clean(v);
    }

    #[test]
    fn check_finds_a_wrong_count_and_repair_counts_again() {
        let mut v = checked();
        owned(&mut v, "a", 4 * BLOCK_SIZE, 9).unwrap();
        v.set_quota(9, 100, 0).unwrap();
        // The file says 9 uses 1 block and 7 files, and 2 has some.
        let mut wrong = v.quotas().unwrap().clone();
        wrong.get_mut(&9).unwrap().blocks = 1;
        wrong.insert(2, Quota { blocks: 3, ..Quota::default() });
        let root = v.store_quotas(v.root(), &wrong).unwrap();
        v.commit_as(root, v.sb.version).unwrap();
        let mut device = v.into_device();
        let report = crate::check::check(&mut device).unwrap();
        assert_eq!(report.problems.len(), 1, "{:?}", report.problems);
        assert_eq!(report.problems[0].kind, crate::check::Kind::Quotas);
        assert!(report.problems[0].what.contains("owner 9 uses 5 blocks and 1 files, the file says 1 and 1"), "{}", report.problems[0].what);
        let (device, done, report) = crate::check::repair(device).map_err(|(_, why)| why).unwrap();
        assert!(report.is_clean(), "{:?}", report.problems);
        assert!(done.iter().any(|d| d.contains("counted again")), "{done:?}");
        let v = Volume::mount(device).unwrap();
        assert_eq!(use_of(&v, 9), (5, 1));
        assert_eq!(v.quotas().unwrap()[&9].block_limit, 100, "the limits kept");
        assert_eq!(use_of(&v, 2), (0, 0));
        // A file that is not one: found, and written again.
        let mut v = v;
        let entry = v.write_whole(QUOTAS_FILE, b"nonsense").unwrap();
        let root = v.rewrite_path_from(v.root(), &[], QUOTAS_FILE, Some(entry)).unwrap();
        v.commit_as(root, v.sb.version).unwrap();
        let mut device = v.into_device();
        let report = crate::check::check(&mut device).unwrap();
        assert!(report.problems.iter().any(|p| p.kind == crate::check::Kind::Quotas && p.what.contains("not one")), "{:?}", report.problems);
        let mut v = Volume::mount(device).unwrap();
        assert_eq!(use_of(&v, 9), (5, 1), "counted at the mount instead");
        owned(&mut v, "b", 1, 9).unwrap();
        clean(v);
    }

    #[test]
    fn a_version_17_volume_saying_quotas_is_not_valid() {
        let mut v = checked();
        v.set_quota(1, 1, 1).unwrap();
        use crate::format::features_of;
        let mut sb = *v.superblock();
        assert!(sb.is_valid());
        sb.version = VERSION_LIMITS;
        assert!(!sb.is_valid(), "17 knows only copies");
        assert_eq!(features_of(VERSION_LIMITS) & FEATURE_QUOTAS, 0);
        assert_eq!(features_of(VERSION_QUOTAS) & FEATURE_QUOTAS, FEATURE_QUOTAS);
    }

    #[test]
    fn a_power_cut_with_quotas_leaves_old_or_new_counted_right() {
        let mut v = checked();
        owned(&mut v, "keep", 3 * BLOCK_SIZE, 4).unwrap();
        owned(&mut v, "a", 12 * BLOCK_SIZE, 4).unwrap();
        let base = v.into_device();
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let done = v.set_quota(4, 40, 10).is_ok()
                && v.delete("a").is_ok()
                && owned(&mut v, "b", 2 * BLOCK_SIZE, 4).is_ok()
                && v.set_quota(4, 14, 10).is_ok()
                && v.write_at("b", 0, &bytes(8 * BLOCK_SIZE, 5)).is_ok();
            assert!(writes_allowed < 100_000, "never done");
            let mut device = v.into_device();
            device.writes_left = None;
            let report = crate::check::check(&mut device).unwrap();
            assert!(report.is_clean(), "after {writes_allowed} writes: {:?}", report.problems);
            let mut v = Volume::mount(device).unwrap();
            assert_eq!(read(&mut v, "keep"), bytes(3 * BLOCK_SIZE, 4), "after {writes_allowed} writes");
            if v.quotas().is_some() {
                v.quotas_against_walk().unwrap();
            }
            if done {
                break;
            }
        }
    }

    // ---- compression (J117) ------------------------------------------------

    use crate::format::COMPRESSED_MARK;

    /// Text much like a log's: LZ4 makes it far smaller.
    fn compressible(len: usize, seed: u8) -> Vec<u8> {
        let mut out = Vec::with_capacity(len + 64);
        let mut line = 0u32;
        while out.len() < len {
            out.extend_from_slice(format!("{seed} line {line}: the service answered in {} ms\n", line % 97).as_bytes());
            line += 1;
        }
        out.truncate(len);
        out
    }

    /// Bytes LZ4 cannot make smaller.
    fn noise(len: usize, seed: u64) -> Vec<u8> {
        let mut x = seed | 1;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }

    fn compressed(v: &mut Volume<MemDevice>, path: &str) {
        v.set_attribute(path, Attribute::new(COMPRESS_ATTRIBUTE, attribute_type::RAW, b"")).unwrap();
    }

    /// The data blocks the file at `path` takes, and its slots.
    fn taken(v: &mut Volume<MemDevice>, path: &str) -> (usize, usize) {
        let file = v.lookup(path).unwrap();
        let inode = v.read_inode((file.inode, file.check)).unwrap();
        let blocks = v.file_blocks(&inode).unwrap();
        (blocks.iter().filter(|p| p.0 != 0).count(), blocks.len())
    }

    /// The file at `path` is `model`, read whole and in pieces.
    fn same(v: &mut Volume<MemDevice>, path: &str, model: &[u8], what: &str) {
        assert_eq!(v.metadata(path).unwrap().size, model.len() as u64, "{what}: its size");
        assert!(read(v, path) == model, "{what}: its contents");
        let file = v.lookup(path).unwrap();
        for (offset, len) in [(0, 10), (BLOCK_SIZE - 3, 9), (CLUSTER_BLOCKS * BLOCK_SIZE - 5, 2 * BLOCK_SIZE), (model.len().saturating_sub(7), 50)] {
            if offset >= model.len() {
                continue;
            }
            let mut buffer = vec![0xEE; len];
            let got = v.read_at(&file, offset as u64, &mut buffer).unwrap();
            let want = &model[offset..(offset + len).min(model.len())];
            assert!(&buffer[..got] == want, "{what}: {len} bytes at {offset}");
        }
    }

    #[test]
    fn a_compressed_file_reads_back_and_takes_fewer_blocks() {
        let mut v = checked();
        v.create("c").unwrap();
        compressed(&mut v, "c");
        assert_eq!(v.superblock().version, VERSION_QUOTAS);
        assert_ne!(v.superblock().features() & FEATURE_COMPRESSION, 0);
        // 25 blocks: three clusters and one block.
        let mut model = compressible(25 * BLOCK_SIZE - 100, 1);
        v.write_at("c", 0, &model).unwrap();
        same(&mut v, "c", &model, "written");
        let (blocks, slots) = taken(&mut v, "c");
        assert_eq!(slots, 25);
        assert!(blocks <= 7, "{blocks} blocks for 25 of text");
        // Across a cluster's edge, in the middle.
        let hello = b"HELLO ".repeat(1000);
        v.write_at("c", 30000, &hello).unwrap();
        model[30000..30000 + hello.len()].copy_from_slice(&hello);
        same(&mut v, "c", &model, "overwritten");
        // Grown: the last cluster, compressed, written again with its new
        // blocks; then a gap far past the end.
        let more = compressible(3 * BLOCK_SIZE, 2);
        v.write_at("c", model.len() as u64, &more).unwrap();
        model.extend_from_slice(&more);
        same(&mut v, "c", &model, "appended");
        let far = model.len() + 50000;
        v.write_at("c", far as u64, b"tail").unwrap();
        model.resize(far, 0);
        model.extend_from_slice(b"tail");
        same(&mut v, "c", &model, "past a gap");
        // Noise stays as it is: no block saved.
        let rough = noise(CLUSTER_BLOCKS * BLOCK_SIZE, 3);
        v.write_at("c", 0, &rough).unwrap();
        model[..rough.len()].copy_from_slice(&rough);
        same(&mut v, "c", &model, "noise");
        // Cut inside a compressed cluster, then grown: zeros after the cut.
        v.truncate("c", 70001).unwrap();
        model.truncate(70001);
        same(&mut v, "c", &model, "cut");
        v.truncate("c", 90000).unwrap();
        model.resize(90000, 0);
        same(&mut v, "c", &model, "grown");
        v.truncate("c", 5).unwrap();
        model.truncate(5);
        same(&mut v, "c", &model, "cut short");
        let mut v = clean(v);
        same(&mut v, "c", &model, "remounted");
    }

    #[test]
    fn random_writes_and_cuts_read_as_a_plain_copy_would() {
        let mut v = checked();
        v.create("c").unwrap();
        compressed(&mut v, "c");
        let mut model = Vec::new();
        let mut x = 0x1234_5678_9abc_def1u64;
        let mut next = |n: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % n as u64) as usize
        };
        for step in 0..120 {
            match next(6) {
                0 => {
                    let length = next(30 * BLOCK_SIZE);
                    v.truncate("c", length as u64).unwrap();
                    model.resize(length, 0);
                }
                kind => {
                    let offset = next(model.len() + 3 * BLOCK_SIZE);
                    let len = 1 + next(12 * BLOCK_SIZE);
                    let data = if kind == 1 { noise(len, step) } else { compressible(len, step as u8) };
                    v.write_at("c", offset as u64, &data).unwrap();
                    if model.len() < offset + len {
                        model.resize(offset + len, 0);
                    }
                    model[offset..offset + len].copy_from_slice(&data);
                }
            }
            same(&mut v, "c", &model, &format!("step {step}"));
        }
        clean(v);
    }

    #[test]
    fn put_snapshots_copies_and_the_attribute_taken_away() {
        let mut v = checked();
        v.put("c", b"").unwrap();
        compressed(&mut v, "c");
        // A whole file replaced keeps its attributes, and is compressed.
        let first = compressible(20 * BLOCK_SIZE, 1);
        v.put("c", &first).unwrap();
        assert!(taken(&mut v, "c").0 < 10);
        same(&mut v, "c", &first, "put");
        v.snapshot("before").unwrap();
        let mut model = first.clone();
        v.write_at("c", 9000, b"changed").unwrap();
        model[9000..9007].copy_from_slice(b"changed");
        same(&mut v, "c", &model, "after the snapshot");
        let old = v.snapshot_lookup("before", "c").unwrap();
        let mut buffer = vec![0; first.len()];
        assert_eq!(v.snapshot_read_at(&old, 0, &mut buffer).unwrap(), first.len());
        assert!(buffer == first, "the snapshot's");
        // A file written before it asked: compressed by writing it again.
        v.put("late", &first).unwrap();
        let saved = v.compress_file("late").unwrap();
        assert!(saved >= 10, "{saved}");
        same(&mut v, "late", &first, "compressed late");
        // Copies of the metadata, with compressed data.
        v.allow_copies().unwrap();
        same(&mut v, "c", &model, "with copies");
        // The attribute gone: what is written is plain - a compressed
        // cluster written into is written plain, whole; the rest stays.
        assert!(v.remove_attribute("c", COMPRESS_ATTRIBUTE).unwrap());
        v.write_at("c", 1, b"x").unwrap();
        model[1] = b'x';
        same(&mut v, "c", &model, "plain again");
        let (blocks, _) = taken(&mut v, "c");
        assert!(blocks > CLUSTER_BLOCKS && blocks < 20, "{blocks}");
        let mut v = clean(v);
        v.roll_back("before").unwrap();
        same(&mut v, "c", &first, "rolled back");
        clean(v);
    }

    /// The file `path`'s data pointers made `slots`, its size kept: one
    /// commit.
    fn with_slots(v: &mut Volume<MemDevice>, path: &str, slots: Vec<Ptr>) {
        let file = v.lookup(path).unwrap();
        let inode = v.read_inode((file.inode, file.check)).unwrap();
        let new = v.write_inode(file.size, TYPE_FILE, slots, Some(&inode)).unwrap();
        let entry = DirEntry::new(path, new.0, file.size, TYPE_FILE).checked(new.1);
        let root = v.rewrite_path(&[], path, Some(entry)).unwrap();
        v.commit(root).unwrap();
    }

    fn problems(v: Volume<MemDevice>) -> Vec<String> {
        let mut device = v.into_device();
        crate::check::check(&mut device).unwrap().problems.into_iter().map(|p| p.what).collect()
    }

    #[test]
    fn check_finds_a_cluster_that_is_not_one() {
        let make = || {
            let mut v = checked();
            v.create("c").unwrap();
            compressed(&mut v, "c");
            v.write_at("c", 0, &compressible(CLUSTER_BLOCKS * BLOCK_SIZE, 1)).unwrap();
            v
        };
        let mut v = make();
        let file = v.lookup("c").unwrap();
        let inode = v.read_inode((file.inode, file.check)).unwrap();
        let slots = v.file_blocks(&inode).unwrap();
        let m = marker_of(slots[CLUSTER_BLOCKS - 1]).unwrap();
        assert!(m < 3);
        assert!(problems(v).is_empty());
        // A stream that is not LZ4, its block whole.
        let mut v = make();
        let mut raw = empty_block();
        put_u32(&mut raw, 0, crate::format::MAGIC_COMPRESSED);
        put_u32(&mut raw, 4, 3);
        put_u32(&mut raw, 8, 100);
        raw[12..15].copy_from_slice(&[0xF0, 0xFF, 0xFF]);
        let bad = v.write_new(&raw).unwrap();
        let mut broken = vec![bad];
        broken.resize(CLUSTER_BLOCKS, marker(1));
        with_slots(&mut v, "c", broken);
        let file = v.lookup("c").unwrap();
        assert!(matches!(v.read_all(&file), Err(Error::Corrupt(_))));
        let found = problems(v);
        assert!(found.iter().any(|p| p.contains("not LZ4")), "{found:?}");
        // Markers out of place: in a plain cluster, and saying another m.
        for wrong in [
            vec![(0, 0), marker(1), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0)],
            {
                let mut s = slots.clone();
                s[CLUSTER_BLOCKS - 2] = marker(m + 1);
                s
            },
        ] {
            let mut v = make();
            with_slots(&mut v, "c", wrong);
            let found = problems(v);
            assert!(found.iter().any(|p| p.contains("compressed cluster")), "{found:?}");
        }
        // A hole with a check, where the volume keeps no compression.
        let mut v = checked();
        v.put("p", &[1; 3 * BLOCK_SIZE]).unwrap();
        with_slots(&mut v, "p", vec![(0, COMPRESSED_MARK | 1), (0, 0), (0, 0)]);
        let found = problems(v);
        assert!(found.iter().any(|p| p.contains("a hole with a check")), "{found:?}");
    }

    #[test]
    fn a_power_cut_while_compressing_leaves_old_or_new() {
        let mut v = checked();
        v.create("c").unwrap();
        compressed(&mut v, "c");
        let first = compressible(12 * BLOCK_SIZE, 1);
        v.write_at("c", 0, &first).unwrap();
        let base = v.into_device();
        let mut second = first.clone();
        second[20000..20010].copy_from_slice(b"0123456789");
        second.truncate(30001);
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            let done = v.write_at("c", 20000, b"0123456789").is_ok() && v.truncate("c", 30001).is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let report = crate::check::check(&mut device).unwrap();
            assert!(report.is_clean(), "after {writes_allowed} writes: {:?}", report.problems);
            let mut v = Volume::mount(device).unwrap();
            let now = read(&mut v, "c");
            let mut between = first.clone();
            between[20000..20010].copy_from_slice(b"0123456789");
            assert!(now == first || now == between || now == second, "after {writes_allowed} writes");
            if done {
                assert!(now == second);
                break;
            }
            assert!(writes_allowed < 10_000, "never done");
        }
    }

    // ---- the order of discards (J117, trim-2) ------------------------------

    /// A disk that checks each discard as a real one would need it to be
    /// safe: nothing written since the last flush - no write in flight to
    /// what is thrown away, and the commit before it durable - and no
    /// block of it reached by either slot's tree, their free maps, or a
    /// snapshot, as the walk of `check` finds them on the disk then.
    struct Watched {
        inner: MemDevice,
        unflushed: usize,
        discarded: u64,
        /// Discard requests (each run one).
        requests: u64,
    }

    fn watched(blocks: u32) -> Watched {
        Watched { inner: MemDevice::new(blocks), unflushed: 0, discarded: 0, requests: 0 }
    }

    impl BlockDevice for Watched {
        fn read_block(&mut self, number: u32, buffer: &mut Block) -> core::result::Result<(), DeviceError> {
            self.inner.read_block(number, buffer)
        }
        fn write_block(&mut self, number: u32, buffer: &Block) -> core::result::Result<(), DeviceError> {
            self.unflushed += 1;
            self.inner.write_block(number, buffer)
        }
        fn flush(&mut self) -> core::result::Result<(), DeviceError> {
            self.unflushed = 0;
            self.inner.flush()
        }
        fn discard(&mut self, first: u32, count: u32) -> core::result::Result<(), DeviceError> {
            assert_eq!(self.unflushed, 0, "a discard of {first}+{count} with writes not yet flushed");
            let mut copy = MemDevice { blocks: self.inner.blocks.clone(), writes_left: None };
            let (slots, _) = crate::check::slots(&mut copy).unwrap();
            for sb in slots.iter().filter_map(|slot| slot.sb) {
                let map = crate::check::read_map(&mut copy, &sb).map(|m| m.blocks).unwrap_or_default();
                let mut walker = crate::check::Walker::new(&mut copy, sb);
                walker.walk((sb.root_dir, sb.root_check), &mut |_| {});
                for n in first..first + count {
                    assert!(!walker.is_reached(n), "block {n} discarded, and the tree of generation {} reaches it", sb.generation);
                    assert!(!map.contains(&n), "block {n} discarded, and is the free map of generation {}", sb.generation);
                }
            }
            self.discarded += u64::from(count);
            self.requests += 1;
            self.inner.discard(first, count)
        }
        fn discards(&mut self) -> bool {
            true
        }
        fn blocks(&mut self) -> Option<u32> {
            self.inner.blocks()
        }
    }

    #[test]
    fn a_discard_comes_after_both_trees_let_go_and_every_write_is_durable() {
        // Each commit's discards (batch 1, with whole-volume trims among
        // them), and batched (j117-batch-1): blocks that waited several
        // commits, told with no trim to tell them first. Small batches:
        // these few files free the same blocks over and over, and a set
        // of DISCARD_BATCH different ones is never reached here (the test
        // of small removes reaches it, through Watched too).
        for batch in [1, 4, 16] {
            discards_are_safe_with_batches_of(batch);
        }
    }

    fn discards_are_safe_with_batches_of(batch: usize) {
        let mut device = watched(4096);
        format(&mut device, 4096).unwrap();
        // Through the block cache, as the file service has it: held
        // writes are what could be in flight.
        let mut v = Volume::mount(crate::Cache::new(device, 64)).unwrap();
        v.allow_checksums().unwrap();
        v.set_discard(true);
        v.set_discard_batch(batch);
        let trims = batch == 1;
        let mut x = 99u64;
        let mut next = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        for step in 0..150 {
            let name = format!("f{}", next(12));
            match next(8) {
                0 => {
                    let _ = v.delete(&name);
                }
                1 => {
                    let _ = v.truncate(&name, next(20) * BLOCK_SIZE as u64);
                }
                2 if step % 30 == 2 => {
                    let _ = v.snapshot(&format!("s{step}"));
                }
                3 if step % 40 == 3 => {
                    if let Some(old) = v.snapshots().unwrap().first().cloned() {
                        v.delete_snapshot(&old).unwrap();
                    }
                }
                4 if trims && step % 25 == 4 => {
                    v.trim().unwrap();
                }
                5 => {
                    v.hold();
                    let _ = v.put(&name, &bytes(next(9) as usize * BLOCK_SIZE, step as u8));
                    let _ = v.delete(&format!("f{}", next(12)));
                    v.commit_held().unwrap();
                }
                _ => {
                    let at = next(6) * BLOCK_SIZE as u64;
                    let _ = v.put(&name, b"");
                    v.write_at(&name, at, &bytes(1 + next(10) as usize * BLOCK_SIZE, step as u8)).unwrap();
                }
            }
        }
        let by_commits = v.device.device().discarded;
        if !trims {
            assert!(by_commits > 100, "batches of {batch}: only {by_commits} blocks discarded by commits");
        }
        v.trim().unwrap();
        let cache = v.into_device();
        let mut device = cache.into_device();
        assert!(device.discarded > 500, "batches of {batch}: only {} blocks discarded", device.discarded);
        let report = crate::check::check(&mut device.inner).unwrap();
        assert!(report.is_clean(), "batches of {batch}: {:?}", report.problems);
    }

    #[test]
    fn small_removes_wait_and_are_told_together_in_fewer_requests() {
        // The same removes, each its own commit, told at each commit and
        // in batches: the batches send far fewer requests, nothing until
        // DISCARD_BATCH blocks wait, and in the end the same blocks.
        let run = |batch: usize| {
            let mut device = watched(4096);
            format(&mut device, 4096).unwrap();
            let mut v = Volume::mount(device).unwrap();
            v.allow_checksums().unwrap();
            v.set_discard(true);
            v.set_discard_batch(batch);
            for n in 0..120 {
                v.put(&format!("f{n}"), &bytes(2 * BLOCK_SIZE, n as u8)).unwrap();
            }
            let start = v.device.requests;
            let mut quiet = 0;
            for n in 0..120 {
                v.delete(&format!("f{n}")).unwrap();
                if v.device.requests == start {
                    quiet = n + 1;
                }
            }
            // The rest told: batches of one from here.
            v.set_discard_batch(1);
            v.put("y", b"y").unwrap();
            v.put("z", b"z").unwrap();
            let requests = v.device.requests - start;
            let free = |v: &Volume<Watched>, n: u32| v.used.get(n as usize) == Some(false);
            let told: Vec<u32> = (FIRST_DATA..4096).filter(|&n| free(&v, n) && discarded(&v.device.inner, n)).collect();
            let mut device = v.into_device();
            let report = crate::check::check(&mut device.inner).unwrap();
            assert!(report.is_clean(), "{:?}", report.problems);
            (requests, quiet, told)
        };
        let (each, each_quiet, each_told) = run(1);
        let (batched, batched_quiet, batched_told) = run(DISCARD_BATCH);
        assert!(each >= 100, "{each} requests, one a commit");
        assert!(each_quiet <= 2, "told from the second commit on, not after {each_quiet}");
        assert!(batched * 10 <= each, "{batched} requests batched, {each} one a commit");
        assert!(batched_quiet >= 20, "batched, the first request after {batched_quiet} removes");
        assert!(each_told.len() > 240, "{} free blocks told", each_told.len());
        assert_eq!(batched_told, each_told, "the same free blocks told in the end");
    }

    // ---- discards told while idle (j115-commit-2) ------------------------------

    #[test]
    fn discards_told_while_idle_never_reach_a_tree_either_slot_names() {
        // The same random changes as the batches' test, through the block
        // cache, with what waits told at random points between them, a
        // few runs at a time - as the file service does when no request
        // comes. `Watched` checks every discard against both slots'
        // trees and maps on the disk, and that nothing waits unflushed.
        for seed in [99u64, 7, 12345] {
            let mut device = watched(4096);
            format(&mut device, 4096).unwrap();
            let mut v = Volume::mount(crate::Cache::new(device, 64)).unwrap();
            v.allow_checksums().unwrap();
            v.set_discard(true);
            v.set_discard_later(true);
            let mut x = seed;
            let mut next = |n: u64| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x % n
            };
            let mut told = 0;
            for step in 0..200 {
                let name = format!("f{}", next(12));
                match next(8) {
                    0 => {
                        let _ = v.delete(&name);
                    }
                    1 => {
                        let _ = v.truncate(&name, next(20) * BLOCK_SIZE as u64);
                    }
                    2 if step % 30 == 2 => {
                        let _ = v.snapshot(&format!("s{step}"));
                    }
                    3 if step % 40 == 3 => {
                        if let Some(old) = v.snapshots().unwrap().first().cloned() {
                            v.delete_snapshot(&old).unwrap();
                        }
                    }
                    5 => {
                        v.hold();
                        let _ = v.put(&name, &bytes(next(9) as usize * BLOCK_SIZE, step as u8));
                        // Held: nothing is told, whatever is asked.
                        assert_eq!(v.discard_waiting(usize::MAX), 0, "told while changes are held");
                        let _ = v.delete(&format!("f{}", next(12)));
                        v.commit_held().unwrap();
                    }
                    _ => {
                        let at = next(6) * BLOCK_SIZE as u64;
                        let _ = v.put(&name, b"");
                        v.write_at(&name, at, &bytes(1 + next(10) as usize * BLOCK_SIZE, step as u8)).unwrap();
                    }
                }
                if next(3) == 0 {
                    told += v.discard_waiting(1 + next(4) as usize);
                }
            }
            told += v.discard_waiting(usize::MAX);
            assert!(!v.discards_waiting(), "seed {seed}: all told");
            assert!(told > 100, "seed {seed}: only {told} blocks told while idle");
            assert_eq!(u64::from(told), v.device.device().discarded, "seed {seed}: only idle steps told blocks");
            let cache = v.into_device();
            let mut device = cache.into_device();
            let report = crate::check::check(&mut device.inner).unwrap();
            assert!(report.is_clean(), "seed {seed}: {:?}", report.problems);
        }
    }

    #[test]
    fn idle_discards_wait_for_the_owner_then_go_in_fewer_requests() {
        // The removes of the batches' test, each its own commit: with
        // discards told later, no commit sends one; told when asked, the
        // same free blocks go - in fewer requests than one a commit, as
        // the holes of commits side by side are one run.
        let run = |later: bool| {
            let mut device = watched(4096);
            format(&mut device, 4096).unwrap();
            let mut v = Volume::mount(device).unwrap();
            v.allow_checksums().unwrap();
            v.set_discard(true);
            v.set_discard_batch(1);
            v.set_discard_later(later);
            for n in 0..120 {
                v.put(&format!("f{n}"), &bytes(2 * BLOCK_SIZE, n as u8)).unwrap();
                v.put(&format!("g{n}"), b"").unwrap();
            }
            let start = v.device.requests;
            for n in 0..120 {
                v.delete(&format!("f{n}")).unwrap();
                v.delete(&format!("g{n}")).unwrap();
            }
            let by_commits = v.device.requests - start;
            v.put("y", b"y").unwrap();
            v.put("z", b"z").unwrap();
            if later {
                assert!(v.discards_waiting());
                v.discard_waiting(usize::MAX);
            }
            let requests = v.device.requests - start;
            let free = |v: &Volume<Watched>, n: u32| v.used.get(n as usize) == Some(false);
            let told: Vec<u32> = (FIRST_DATA..4096).filter(|&n| free(&v, n) && discarded(&v.device.inner, n)).collect();
            let mut device = v.into_device();
            let report = crate::check::check(&mut device.inner).unwrap();
            assert!(report.is_clean(), "{:?}", report.problems);
            (by_commits, requests, told)
        };
        let (each_by_commits, each, each_told) = run(false);
        let (later_by_commits, later, later_told) = run(true);
        assert!(each_by_commits >= 200, "{each_by_commits} requests by commits, one a commit");
        assert_eq!(later_by_commits, 0, "told later: no commit sends a discard");
        assert!(later * 4 <= each, "{later} requests told later, {each} one a commit");
        assert_eq!(later_told, each_told, "the same free blocks told in the end");
    }

    #[test]
    fn past_the_most_a_commit_tells_what_waits_itself() {
        let mut device = watched(4096);
        format(&mut device, 4096).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.allow_checksums().unwrap();
        v.set_discard(true);
        v.set_discard_later(true);
        // The most, made small for the test.
        v.discard_most = 100;
        for n in 0..40 {
            v.put(&format!("f{n}"), &bytes(30 * BLOCK_SIZE, n as u8)).unwrap();
        }
        let before = v.device.requests;
        for n in 0..40 {
            v.delete(&format!("f{n}")).unwrap();
            assert!(v.waiting.len() <= 100, "{} wait after a commit", v.waiting.len());
        }
        v.put("y", b"y").unwrap();
        assert!(v.waiting.len() <= 100);
        assert!(v.device.requests > before, "the commits told nothing");
        assert!(v.device.discarded > 800, "only {} told", v.device.discarded);
        let mut device = v.into_device();
        let report = crate::check::check(&mut device.inner).unwrap();
        assert!(report.is_clean(), "{:?}", report.problems);
    }

    #[test]
    fn a_commit_that_fails_forgets_the_blocks_that_wait() {
        let mut v = checked();
        v.set_discard(true);
        v.set_discard_later(true);
        for n in 0..6 {
            v.put(&format!("f{n}"), &bytes(4 * BLOCK_SIZE, n as u8)).unwrap();
        }
        for n in 0..6 {
            v.delete(&format!("f{n}")).unwrap();
        }
        assert!(v.discards_waiting());
        // The disk fails in the next commit: its superblock may be there
        // or not, and its tree may use blocks that waited.
        // (The file's 20 blocks are written first, then the commit's.)
        v.device.writes_left = Some(22);
        assert!(v.put("big", &bytes(20 * BLOCK_SIZE, 9)).is_err());
        assert!(!v.discards_waiting(), "blocks still wait after a commit that failed");
        assert_eq!(v.discard_waiting(usize::MAX), 0);
    }

    #[test]
    fn a_power_cut_with_discards_told_while_idle_leaves_old_or_new() {
        let mut v = checked();
        v.put("keep", &bytes(3 * BLOCK_SIZE, 1)).unwrap();
        for n in 0..4 {
            v.put(&format!("a{n}"), &bytes(5 * BLOCK_SIZE, 2 + n as u8)).unwrap();
        }
        let base = v.into_device();
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            v.set_discard(true);
            v.set_discard_later(true);
            let mut done = true;
            for n in 0..4 {
                done = done && v.delete(&format!("a{n}")).is_ok() && v.put(&format!("b{n}"), &bytes(2 * BLOCK_SIZE, 7)).is_ok();
                v.discard_waiting(2);
            }
            done = done && v.put("c", b"c").is_ok();
            v.discard_waiting(usize::MAX);
            let mut device = v.into_device();
            device.writes_left = None;
            let report = check(&mut device).unwrap();
            assert!(report.is_clean(), "after {writes_allowed} writes: {:?}", report.problems);
            let mut v = Volume::mount(device).unwrap();
            assert_eq!(read(&mut v, "keep"), bytes(3 * BLOCK_SIZE, 1), "after {writes_allowed} writes");
            if done {
                assert_eq!(read(&mut v, "c"), b"c");
                break;
            }
            assert!(writes_allowed < 10_000, "never done");
        }
    }

    // ---- the whole-volume trim in steps (fstools-1) -------------------------

    #[test]
    fn a_trim_in_steps_with_commits_between_tells_no_block_a_tree_needs() {
        let mut device = watched(4096);
        format(&mut device, 4096).unwrap();
        let mut v = Volume::mount(crate::Cache::new(device, 64)).unwrap();
        v.allow_checksums().unwrap();
        assert!(v.takes_discards());
        assert_eq!(v.device_blocks(), Some(4096));
        for n in 0..12 {
            v.put(&format!("f{n}"), &bytes((n + 1) * BLOCK_SIZE, n as u8)).unwrap();
        }
        for n in 0..6 {
            v.delete(&format!("f{n}")).unwrap();
        }
        // Steps of 200 blocks, a change between each: the fallback tree
        // moves under the trim (Watched checks every discard against both
        // slots' trees).
        let mut trim = v.trim_start().unwrap();
        let mut steps = 0;
        while !v.trim_step(&mut trim, 200).unwrap() {
            steps += 1;
            match steps % 3 {
                0 => v.put(&format!("g{steps}"), &bytes(5 * BLOCK_SIZE, steps as u8)).unwrap(),
                1 => {
                    let _ = v.delete(&format!("g{}", steps - 1));
                }
                _ => v.delete(&format!("f{}", 6 + steps % 6)).or(Ok::<(), Error>(())).unwrap(),
            }
        }
        assert!(steps >= 19, "{steps} steps");
        assert!(trim.told() > 3000, "{} told", trim.told());
        // The rest of the files, whole.
        for n in 6..12 {
            if let Ok(file) = v.lookup(&format!("f{n}")) {
                assert_eq!(v.read_all(&file).unwrap(), bytes((n + 1) * BLOCK_SIZE, n as u8));
            }
        }
        let mut device = v.into_device().into_device();
        let report = crate::check::check(&mut device.inner).unwrap();
        assert!(report.is_clean(), "{:?}", report.problems);
        // A device that takes no discards says so.
        let mut no = Volume::mount(NoDiscards(mounted_blocks())).unwrap();
        assert!(!no.takes_discards());
        assert_eq!(no.device_blocks(), None);
    }

    /// A device that takes no discards and cannot say its size: the
    /// trait's defaults.
    struct NoDiscards(MemDevice);

    impl BlockDevice for NoDiscards {
        fn read_block(&mut self, number: u32, buffer: &mut Block) -> core::result::Result<(), DeviceError> {
            self.0.read_block(number, buffer)
        }
        fn write_block(&mut self, number: u32, buffer: &Block) -> core::result::Result<(), DeviceError> {
            self.0.write_block(number, buffer)
        }
        fn flush(&mut self) -> core::result::Result<(), DeviceError> {
            self.0.flush()
        }
    }

    fn mounted_blocks() -> MemDevice {
        let mut device = MemDevice::new(256);
        format(&mut device, 256).unwrap();
        device
    }

    // ---- files in their inodes (version 19, inline-1) ----------------------

    use crate::format::{FEATURE_INLINE, INLINE_MAX};

    /// Whether the file at `path` is kept in its inode, and its data
    /// blocks.
    fn inline_of(v: &mut Volume<MemDevice>, path: &str) -> (bool, usize) {
        let file = v.lookup(path).unwrap();
        let inode = v.read_inode((file.inode, file.check)).unwrap();
        (inode.inline.is_some(), v.file_blocks(&inode).unwrap().iter().filter(|p| p.0 != 0).count())
    }

    fn inlined() -> Volume<MemDevice> {
        let mut v = checked();
        v.allow_inline().unwrap();
        assert_eq!(v.superblock().version, VERSION_INLINE);
        assert_ne!(v.superblock().features() & FEATURE_INLINE, 0);
        v
    }

    #[test]
    fn a_small_file_lives_in_its_inode_and_moves_out_and_back() {
        assert_eq!(INLINE_MAX, 4016, "what the inode's header leaves");
        let mut v = inlined();
        let free = v.free_blocks();
        v.put("a", &bytes(100, 1)).unwrap();
        assert_eq!(inline_of(&mut v, "a"), (true, 0));
        // Its inode alone, beside the root's new block: no data block.
        assert_eq!(free - v.free_blocks(), 1);
        assert_eq!(read(&mut v, "a"), bytes(100, 1));
        // Written into, past its end, appended: still in its inode.
        let mut model = bytes(100, 1);
        v.write_at("a", 50, b"middle").unwrap();
        model[50..56].copy_from_slice(b"middle");
        v.write_at("a", 300, b"gap").unwrap();
        model.resize(300, 0);
        model.extend_from_slice(b"gap");
        assert_eq!(read(&mut v, "a"), model);
        assert_eq!(inline_of(&mut v, "a"), (true, 0));
        // Exactly INLINE_MAX: in. One more: out, to blocks.
        v.truncate("a", INLINE_MAX as u64).unwrap();
        model.resize(INLINE_MAX, 0);
        assert_eq!(inline_of(&mut v, "a"), (true, 0));
        v.write_at("a", INLINE_MAX as u64, b"!").unwrap();
        model.push(b'!');
        assert_eq!(inline_of(&mut v, "a"), (false, 1));
        assert_eq!(read(&mut v, "a"), model);
        // Big, then cut small: back in, its blocks free.
        v.write_at("a", 20_000, b"far").unwrap();
        model.resize(20_000, 0);
        model.extend_from_slice(b"far");
        assert_eq!(read(&mut v, "a"), model);
        v.truncate("a", 10).unwrap();
        model.truncate(10);
        assert_eq!(inline_of(&mut v, "a"), (true, 0));
        assert_eq!(read(&mut v, "a"), model);
        // Grown by truncate past the room: zeros, in blocks (holes).
        v.truncate("a", 9000).unwrap();
        model.resize(9000, 0);
        assert_eq!(read(&mut v, "a"), model);
        assert!(!inline_of(&mut v, "a").0);
        // touch, metadata and attributes keep the bytes.
        v.put("b", b"keep me").unwrap();
        v.touch("b").unwrap();
        v.set_mode("b", 0o600).unwrap();
        v.set_attribute("b", Attribute::new("x", crate::format::attribute_type::RAW, b"1")).unwrap();
        assert_eq!(read(&mut v, "b"), b"keep me");
        assert_eq!(inline_of(&mut v, "b"), (true, 0));
        // A hard link's name reads the same bytes.
        v.link("b", "b2").unwrap();
        assert_eq!(read(&mut v, "b2"), b"keep me");
        v.write_at("b2", 0, b"KEEP").unwrap();
        assert_eq!(read(&mut v, "b"), b"KEEP me");
        let mut v = clean(v);
        assert_eq!(read(&mut v, "a"), model);
        assert_eq!(read(&mut v, "b"), b"KEEP me");
    }

    #[test]
    fn snapshots_copies_the_scrub_quotas_and_compression_with_inline_files() {
        let mut v = inlined();
        v.put("s", b"before").unwrap();
        v.snapshot("one").unwrap();
        v.write_at("s", 0, b"AFTER!").unwrap();
        let old = v.snapshot_lookup("one", "s").unwrap();
        let mut buffer = [0u8; 6];
        v.snapshot_read_at(&old, 0, &mut buffer).unwrap();
        assert_eq!(&buffer, b"before", "the snapshot's inode, its bytes");
        assert_eq!(read(&mut v, "s"), b"AFTER!");
        // Copies: the inode's copy holds the bytes too.
        v.allow_copies().unwrap();
        v.put("c", b"copied with its inode").unwrap();
        let file = v.lookup("c").unwrap();
        let copy = crate::format::copy_of(v.superblock().total_blocks, file.inode);
        let mut device = v.into_device();
        device.blocks[file.inode as usize][200] ^= 0x10;
        assert_eq!(&device.blocks[copy as usize][80..101], b"copied with its inode");
        let mut v = Volume::mount(device).unwrap();
        assert_eq!(read(&mut v, "c"), b"copied with its inode", "read from the copy");
        // Mended as it was read (j116-mend-1): the scrub finds it whole.
        assert_eq!(v.mended_on_reads(), 1);
        let mut scrub = v.scrub_start().unwrap();
        while !v.scrub_step(&mut scrub, 8).unwrap() {}
        assert_eq!(scrub.counts().mended, 0);
        // Quotas: an inline file is its inode alone.
        v.set_quota(0, 0, 0).unwrap();
        let before = use_of(&v, 0);
        v.put("q", &bytes(3000, 2)).unwrap();
        assert_eq!(use_of(&v, 0), (before.0 + 1, before.1 + 1));
        v.put("q", &bytes(5000, 2)).unwrap();
        assert_eq!(use_of(&v, 0), (before.0 + 3, before.1 + 1), "out: its inode and two blocks");
        // Compression: a small file is inline, not compressed; big, it is.
        v.put("z", b"").unwrap();
        compressed(&mut v, "z");
        v.write_at("z", 0, &compressible(2000, 1)).unwrap();
        assert_eq!(inline_of(&mut v, "z"), (true, 0));
        let text = compressible(8 * BLOCK_SIZE, 1);
        v.write_at("z", 0, &text).unwrap();
        assert!(inline_of(&mut v, "z").1 < 8, "compressed once out");
        assert_eq!(read(&mut v, "z"), text);
        v.truncate("z", 100).unwrap();
        assert_eq!(inline_of(&mut v, "z"), (true, 0));
        assert_eq!(read(&mut v, "z"), &text[..100]);
        // TRIM and the free map: no block of an inline file is told.
        v.set_discard(true);
        v.put("t", b"never discarded").unwrap();
        v.put("u", b"x").unwrap();
        v.trim().unwrap();
        let mut v = clean(v);
        assert_eq!(read(&mut v, "t"), b"never discarded");
    }

    #[test]
    fn random_changes_to_small_files_read_as_a_plain_copy_would() {
        let mut v = inlined();
        let mut models: Vec<Vec<u8>> = vec![Vec::new(); 4];
        for (n, _) in models.iter().enumerate() {
            v.put(&format!("r{n}"), b"").unwrap();
        }
        let mut x = 0x5eed_5eedu64;
        let mut next = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        for step in 0..300 {
            let n = next(4) as usize;
            let name = format!("r{n}");
            match next(5) {
                0 => {
                    let length = next(9000) as usize;
                    v.truncate(&name, length as u64).unwrap();
                    models[n].resize(length, 0);
                }
                1 => {
                    let data = bytes(next(6000) as usize, step as u8);
                    v.put(&name, &data).unwrap();
                    models[n] = data;
                }
                _ => {
                    let offset = next(models[n].len() as u64 + 500) as usize;
                    let data = bytes(1 + next(1500) as usize, step as u8);
                    v.write_at(&name, offset as u64, &data).unwrap();
                    if models[n].len() < offset + data.len() {
                        models[n].resize(offset + data.len(), 0);
                    }
                    models[n][offset..offset + data.len()].copy_from_slice(&data);
                }
            }
            assert!(read(&mut v, &name) == models[n], "step {step}");
            assert_eq!(inline_of(&mut v, &name).0, models[n].len() <= INLINE_MAX, "step {step}: in its inode if it fits");
        }
        let mut v = clean(v);
        for (n, model) in models.iter().enumerate() {
            assert!(read(&mut v, &format!("r{n}")) == *model);
        }
    }

    #[test]
    fn a_power_cut_while_files_move_in_and_out_leaves_old_or_new() {
        let mut v = checked();
        v.put("keep", &bytes(200, 9)).unwrap();
        v.put("f", &bytes(6000, 1)).unwrap();
        let base = v.into_device();
        let small = bytes(100, 2);
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            // Raised by the first small write, as the file service's.
            v.set_inline_raise(true);
            let done = v.truncate("f", 100).is_ok()
                && v.put("g", &small).is_ok()
                && v.write_at("g", 5000, b"out").is_ok()
                && v.truncate("g", 50).is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let report = crate::check::check(&mut device).unwrap();
            assert!(report.is_clean(), "after {writes_allowed} writes: {:?}", report.problems);
            let mut v = Volume::mount(device).unwrap();
            assert_eq!(read(&mut v, "keep"), bytes(200, 9), "after {writes_allowed} writes");
            let f = read(&mut v, "f");
            assert!(f == bytes(6000, 1) || f == bytes(6000, 1)[..100], "after {writes_allowed} writes");
            if done {
                assert_eq!(read(&mut v, "g"), &small[..50]);
                assert_eq!(v.superblock().version, VERSION_INLINE);
                break;
            }
            assert!(writes_allowed < 10_000, "never done");
        }
    }

    #[test]
    fn check_finds_an_inline_length_past_the_inode_and_repair_cuts_it() {
        let mut v = inlined();
        v.put("ok", b"fine").unwrap();
        // An inline inode that says 5000 bytes: more than it can hold.
        let file = v.lookup("ok").unwrap();
        let inode = v.read_inode((file.inode, file.check)).unwrap();
        let bad = Inode { size: 5000, ..inode };
        let new = v.write_meta(&bad.to_block()).unwrap();
        let entry = DirEntry::new("bad", new.0, 5000, TYPE_FILE).checked(new.1);
        let root = v.rewrite_path(&[], "bad", Some(entry)).unwrap();
        v.commit(root).unwrap();
        let mut device = v.into_device();
        let report = crate::check::check(&mut device).unwrap();
        assert_eq!(report.problems.len(), 1, "{:?}", report.problems);
        assert_eq!(report.problems[0].kind, crate::check::Kind::Inline);
        let (device, done, report) = crate::check::repair(device).map_err(|(_, why)| why).unwrap();
        assert!(report.is_clean(), "{:?}", report.problems);
        assert!(done.iter().any(|d| d.contains("cut to the 4016 bytes")), "{done:?}");
        let mut v = Volume::mount(device).unwrap();
        let mut want = b"fine".to_vec();
        want.resize(INLINE_MAX, 0);
        assert_eq!(read(&mut v, "bad"), want);
        assert_eq!(read(&mut v, "ok"), b"fine");
        // On a volume of 18, an inline file is damage: no code of 18 could
        // read it, and none is let to.
        let mut sb = *v.superblock();
        sb.version = VERSION_QUOTAS;
        assert!(!sb.is_valid(), "18 knows no inline files");
    }

    #[test]
    fn the_raise_to_19_waits_for_the_first_small_file_and_only_where_allowed() {
        let mut v = checked();
        v.put("big", &bytes(9000, 1)).unwrap();
        v.put("small", &bytes(100, 2)).unwrap();
        let version = v.superblock().version;
        let device = v.into_device();
        // Mounted and read, raise allowed: nothing written.
        let before = device.blocks.clone();
        let mut v = Volume::mount(device).unwrap();
        v.set_inline_raise(true);
        assert_eq!(read(&mut v, "small"), bytes(100, 2));
        assert_eq!(read(&mut v, "big"), bytes(9000, 1));
        names(&mut v, "");
        v.metadata("small").unwrap();
        assert!(v.device.blocks == before, "a mount and reads wrote nothing");
        // A big write: to blocks, as before; the version as it was.
        v.put("big2", &bytes(6000, 3)).unwrap();
        assert_eq!(v.superblock().version, version);
        assert_eq!(inline_of(&mut v, "big2"), (false, 2));
        // The first small one raises it, and is kept in its inode.
        v.put("tiny", b"first small file").unwrap();
        assert_eq!(v.superblock().version, VERSION_INLINE);
        assert_eq!(inline_of(&mut v, "tiny"), (true, 0));
        // The file small before the raise is left in its block until it
        // is written again.
        assert_eq!(inline_of(&mut v, "small"), (false, 1));
        v.write_at("small", 0, b"x").unwrap();
        assert_eq!(inline_of(&mut v, "small"), (true, 0));
        clean(v);
        // Not allowed (the host's tool): small files go to blocks, and the
        // volume keeps its version.
        let mut v = checked();
        let version = v.superblock().version;
        v.put("tiny", b"in a block").unwrap();
        v.truncate("tiny", 5).unwrap();
        assert_eq!(v.superblock().version, version);
        assert_eq!(inline_of(&mut v, "tiny"), (false, 1));
    }

    // ---- the volume id (version 20, volid-1) --------------------------------

    use crate::format::{FEATURE_VOLUME_ID, VERSION_VOLUME_ID, VOLUME_ID_AT};

    const ID: [u8; 16] = *b"a volume's id!!!";

    fn some_id() -> [u8; 16] {
        *b"given at a write"
    }

    /// The id the other slot says, read from the disk.
    fn other_slot_id(v: &Volume<MemDevice>) -> Option<[u8; 16]> {
        let other = if v.slot == SUPER_A { SUPER_B } else { SUPER_A };
        let block = &v.device.blocks[other as usize];
        Superblock::block_is_valid(block).then(|| Superblock::parse(block).volume_id()).flatten()
    }

    #[test]
    fn a_volume_keeps_its_id_through_everything_it_goes_through() {
        let mut device = MemDevice::new(8192);
        format(&mut device, 4096).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.put("a", &bytes(5000, 1)).unwrap();
        assert_eq!(v.volume_id(), None);
        v.set_volume_id(ID).unwrap();
        assert_eq!(v.superblock().version, VERSION_VOLUME_ID);
        assert_ne!(v.superblock().features() & FEATURE_VOLUME_ID, 0);
        assert_eq!((v.volume_id(), other_slot_id(&v)), (Some(ID), Some(ID)), "in both slots");
        assert_eq!(&v.device.blocks[v.slot as usize][VOLUME_ID_AT..VOLUME_ID_AT + 16], &ID);
        assert!(matches!(v.set_volume_id([0; 16]), Err(Error::BadSize)));
        // Changes, a resize, copies, a snapshot and a roll back.
        v.put("b", b"after the id").unwrap();
        v.resize(6000).unwrap();
        v.allow_copies().unwrap();
        v.snapshot("s").unwrap();
        v.delete("a").unwrap();
        v.roll_back("s").unwrap();
        v.allow_inline().unwrap();
        v.set_quota(0, 0, 0).unwrap();
        assert_eq!(v.volume_id(), Some(ID));
        let mut v = clean(v);
        assert_eq!((v.volume_id(), other_slot_id(&v)), (Some(ID), Some(ID)));
        // A repair (a damaged file removed): the id kept.
        let file = v.lookup("b").unwrap();
        let mut device = v.into_device();
        device.blocks[file.inode as usize][300] ^= 1;
        let copy = crate::format::copy_of(6000, file.inode);
        device.blocks[copy as usize][300] ^= 1;
        let (device, done, report) = crate::check::repair(device).map_err(|(_, why)| why).unwrap();
        assert!(!done.is_empty() && report.is_clean(), "{done:?} {:?}", report.problems);
        let v = Volume::mount(device).unwrap();
        assert_eq!((v.volume_id(), other_slot_id(&v)), (Some(ID), Some(ID)), "after repair");
        // Given anew on purpose (clone-id): both slots say the new one.
        let mut v = v;
        v.set_volume_id(some_id()).unwrap();
        assert_eq!((v.volume_id(), other_slot_id(&v)), (Some(some_id()), Some(some_id())));
        // An id not what was written: that slot is not trusted.
        let live = v.slot;
        let mut device = v.into_device();
        device.blocks[live as usize][VOLUME_ID_AT + 3] ^= 0x20;
        assert!(!Superblock::block_is_valid(&device.blocks[live as usize]));
        let v = Volume::mount(device).unwrap();
        assert_ne!(v.slot, live, "the other slot, whole");
        assert_eq!(v.volume_id(), Some(some_id()));
    }

    #[test]
    fn a_volume_without_an_id_gets_one_at_its_first_change_and_not_before() {
        let mut v = checked();
        v.put("f", &bytes(300, 1)).unwrap();
        let version = v.superblock().version;
        let device = v.into_device();
        let before = device.blocks.clone();
        let mut v = Volume::mount(device).unwrap();
        v.set_volume_id_source(some_id);
        assert_eq!(read(&mut v, "f"), bytes(300, 1));
        names(&mut v, "");
        v.metadata("f").unwrap();
        assert!(v.device.blocks == before, "mounted and read: nothing written");
        assert_eq!(v.superblock().version, version);
        v.put("g", b"the first change").unwrap();
        assert_eq!(v.volume_id(), Some(some_id()));
        assert_eq!(other_slot_id(&v), Some(some_id()));
        assert_eq!(v.superblock().version, VERSION_VOLUME_ID);
        clean(v);
        // No source (the host's tool): no id.
        let mut v = checked();
        v.put("g", b"x").unwrap();
        assert_eq!(v.volume_id(), None);
    }

    #[test]
    fn a_power_cut_while_a_volume_is_given_its_id_leaves_none_or_the_id() {
        let mut v = checked();
        v.put("keep", &bytes(300, 9)).unwrap();
        let base = v.into_device();
        for writes_allowed in 0.. {
            let device = MemDevice { blocks: base.blocks.clone(), writes_left: Some(writes_allowed) };
            let mut v = Volume::mount(device).unwrap();
            v.set_volume_id_source(some_id);
            let done = v.put("new", b"after the id").is_ok();
            let mut device = v.into_device();
            device.writes_left = None;
            let report = crate::check::check(&mut device).unwrap();
            assert!(report.is_clean(), "after {writes_allowed} writes: {:?}", report.problems);
            let mut v = Volume::mount(device).unwrap();
            assert_eq!(read(&mut v, "keep"), bytes(300, 9));
            match v.volume_id() {
                None => assert!(v.lookup("new").is_err(), "the change before its id, after {writes_allowed} writes"),
                Some(id) => assert_eq!(id, some_id()),
            }
            if done {
                assert_eq!(read(&mut v, "new"), b"after the id");
                assert_eq!(other_slot_id(&v), Some(some_id()));
                break;
            }
            assert!(writes_allowed < 10_000, "never done");
        }
    }

    // ---- the scrub's walk in steps (scrub-steps-1) ---------------------------

    /// Damage only commits elsewhere leave as it is: d's first block, big's
    /// inode, its index block and its attribute block, each one of a pair.
    fn damage_kept(v: &mut Volume<MemDevice>) -> Vec<u32> {
        let total = v.superblock().total_blocks;
        let dir = v.lookup("d").unwrap().inode;
        let inode_block = v.lookup("big").unwrap().inode;
        let inode = v.read_inode((inode_block, 0)).unwrap();
        let (index, _) = v.file_layout(&inode).unwrap();
        let attributes = inode.attributes.0;
        let index_block = *index.iter().find(|&&b| b != attributes).unwrap();
        let damaged = vec![dir, inode_block, index_block, attributes];
        flip(v, dir);
        flip(v, copy_of(total, inode_block));
        flip(v, index_block);
        flip(v, copy_of(total, attributes));
        damaged
    }

    #[test]
    fn a_scrub_with_a_commit_between_every_step_mends_what_one_pass_does() {
        let mut one = with_copies();
        let mut stepped = with_copies();
        let damaged = damage_kept(&mut one);
        assert_eq!(damage_kept(&mut stepped), damaged);
        let total = one.superblock().total_blocks;
        let all = scrub_all(&mut one, usize::MAX);
        assert_eq!(all.mended, 4);
        let mut scrub = stepped.scrub_start().unwrap();
        let mut steps = 0;
        stepped.make_directory("other").unwrap();
        loop {
            // Each step: every block it changed one the tree reaches now
            // (a mend, of a block or its copy) - never one outside it.
            let before = stepped.device.blocks.clone();
            let done = stepped.scrub_step(&mut scrub, 2).unwrap();
            for (n, (now, was)) in stepped.device.blocks.iter().zip(&before).enumerate() {
                if now != was {
                    assert_eq!(stepped.used.get(n), Some(true), "step {steps} wrote block {n}, which no tree reaches");
                }
            }
            assert!(scrub.last_reads() <= 2 * SCRUB_READS_PER_PAIR + 2, "step {steps}: {} reads", scrub.last_reads());
            if done {
                break;
            }
            // A commit between every step, elsewhere in the tree.
            stepped.put(&format!("other/f{}", steps % 7), &bytes(50 + steps, steps as u8)).unwrap();
            steps += 1;
            assert!(steps < 5000, "never done");
        }
        assert!(steps > 20, "{steps} steps");
        let counts = scrub.counts();
        assert_eq!((counts.mended, counts.lost, counts.unknown), (all.mended, 0, 0), "{counts:?} against {all:?}");
        for &number in &damaged {
            assert_eq!(one.device.blocks[number as usize], one.device.blocks[copy_of(total, number) as usize]);
            assert_eq!(stepped.device.blocks[number as usize], stepped.device.blocks[copy_of(total, number) as usize], "block {number}");
        }
        let mut v = clean(stepped);
        assert_eq!(read(&mut v, "big"), bytes(30 * BLOCK_SIZE + 5, 7));
    }

    #[test]
    fn a_scrub_of_50000_files_keeps_a_short_stack_and_short_steps() {
        let mut device = MemDevice::new(131_072);
        format8(&mut device, 131_072).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.allow_copies().unwrap();
        // Under coverage, 10,000 files: the same walk, its stack and its
        // steps checked the same way, a fifth of the volume.
        let directories: u64 = if crate::covering() { 10 } else { 50 };
        for d in 0..directories {
            v.make_directory(&format!("d{d}")).unwrap();
            v.hold();
            for n in 0..1000 {
                v.put(&format!("d{d}/f{n}"), b"").unwrap();
            }
            v.commit_held().unwrap();
        }
        let mut scrub = v.scrub_start().unwrap();
        let mut steps = 0;
        let mut most = 0;
        while !v.scrub_step(&mut scrub, 32).unwrap() {
            most = most.max(scrub.last_reads());
            steps += 1;
        }
        let counts = scrub.counts();
        assert!(counts.pairs > directories * 1000, "{counts:?}");
        assert_eq!((counts.mended, counts.lost, counts.unknown), (0, 0, 0));
        // The walk's memory: a stack of a few hundred things to visit (a
        // hashed directory's buckets, a block's entries, at each level),
        // where the list it replaces held every pair - and two bits a
        // block, as the free map.
        assert!(scrub.deepest() < 600, "{} frames", scrub.deepest());
        assert!(most <= 32 * SCRUB_READS_PER_PAIR + 2, "a step read {most} blocks");
        assert!(steps > directories * 1000 / 32, "{steps} steps");
    }

    #[test]
    fn a_block_freed_and_given_out_again_is_never_mended_with_what_it_held() {
        let mut v = with_copies();
        let mut scrub = v.scrub_start().unwrap();
        // One step: the root's entries are on the walk's stack, big's
        // inode among them, not visited yet.
        assert!(!v.scrub_step(&mut scrub, 1).unwrap());
        let gone = v.lookup("big").unwrap().inode;
        assert_ne!(scrub.done.get(gone as usize), Some(true));
        // big deleted (its inode's block and its copy freed, the copy's
        // bytes still the inode's), and new files' data given those
        // blocks.
        v.delete("big").unwrap();
        v.delete_snapshot("s").unwrap();
        for i in 0..40 {
            v.put(&format!("n{i}"), &bytes(2 * BLOCK_SIZE, 100 + i as u8)).unwrap();
        }
        while !v.scrub_step(&mut scrub, 1).unwrap() {}
        assert_eq!((scrub.counts().mended, scrub.counts().lost), (0, 0), "{:?}", scrub.counts());
        let mut v = clean(v);
        for i in 0..40 {
            assert_eq!(read(&mut v, &format!("n{i}")), bytes(2 * BLOCK_SIZE, 100 + i as u8), "n{i}");
        }
    }

    #[test]
    fn finished_blocks_freed_and_given_out_again_are_walked_again() {
        // A volume with a free map (every one from version 7): its commits
        // say what they freed through the map they write.
        let mut device = MemDevice::new(16384);
        format8(&mut device, 16384).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.allow_copies().unwrap();
        for d in 0..8 {
            v.make_directory(&format!("d{d}")).unwrap();
            for n in 0..30 {
                v.put(&format!("d{d}/f{n}"), &bytes(10 + n, n as u8)).unwrap();
            }
        }
        let mut scrub = v.scrub_start().unwrap();
        // Until a directory is finished.
        let finished_dir = loop {
            assert!(!v.scrub_step(&mut scrub, 8).unwrap(), "finished before any directory was");
            if let Some(d) = (0..8).find(|d| {
                let first = v.lookup(&format!("d{d}")).unwrap().inode;
                scrub.finished.get(first as usize) == Some(true)
            }) {
                break d;
            }
        };
        // It goes, and new files take its blocks, the root's among them.
        for n in 0..30 {
            v.delete(&format!("d{finished_dir}/f{n}")).unwrap();
        }
        v.delete(&format!("d{finished_dir}")).unwrap();
        for n in 0..60 {
            v.put(&format!("new{n}"), b"x").unwrap();
            if n % 10 == 0 {
                assert!(!v.scrub_step(&mut scrub, 8).unwrap() || n > 0);
            }
        }
        while !v.scrub_step(&mut scrub, 8).unwrap() {}
        // Every file there from the start was read with its copy.
        for d in (0..8).filter(|&d| d != finished_dir) {
            for n in 0..30 {
                let inode = v.lookup(&format!("d{d}/f{n}")).unwrap().inode;
                assert_eq!(scrub.done.get(inode as usize), Some(true), "d{d}/f{n}'s inode never read");
            }
        }
        clean(v);
    }

    // ---- flushes per commit (write-whole-1) -----------------------------------

    #[test]
    fn a_commit_flushes_twice_and_every_change_is_one_commit() {
        let mut device = CachingDisk::new(vec![empty_block(); 4096], None);
        format8(&mut device, 4096).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.allow_inline().unwrap();
        v.make_directory("d").unwrap();
        // (flushes, commits) for each change: two flushes a commit - the
        // tree durable before the superblock, the superblock after - and
        // one commit a change.
        let each = |v: &mut Volume<CachingDisk>, op: &mut dyn FnMut(&mut Volume<CachingDisk>)| {
            let (flushes, generation) = (v.device.flushes, v.sb.generation);
            op(v);
            (v.device.flushes - flushes, v.sb.generation - generation)
        };
        assert_eq!(each(&mut v, &mut |v| v.put("d/a", b"tiny").unwrap()), (2, 1), "put, small");
        assert_eq!(each(&mut v, &mut |v| v.put("d/b", &[7; 3 * BLOCK_SIZE]).unwrap()), (2, 1), "put, 3 blocks");
        assert_eq!(each(&mut v, &mut |v| { v.write_at("d/a", 0, b"x").unwrap(); }), (2, 1), "write_at");
        assert_eq!(each(&mut v, &mut |v| v.truncate("d/b", 10).unwrap()), (2, 1), "truncate");
        assert_eq!(each(&mut v, &mut |v| v.delete("d/a").unwrap()), (2, 1), "delete");
        assert_eq!(each(&mut v, &mut |v| v.make_directory("e").unwrap()), (2, 1), "make_directory");
        assert_eq!(each(&mut v, &mut |v| v.rename("d/b", "e/b").unwrap()), (2, 1), "rename");
        assert_eq!(
            each(&mut v, &mut |v| {
                v.hold();
                for i in 0..10 {
                    v.put(&format!("e/h{i}"), b"x").unwrap();
                }
                v.commit_held().unwrap();
            }),
            (2, 1),
            "ten held, one group"
        );
        // A whole file's contents replaced: two requests before (TRUNCATE,
        // WRITE), one now (WRITE_WHOLE, `put`).
        assert_eq!(each(&mut v, &mut |v| { v.truncate("e/b", 0).unwrap(); v.write_at("e/b", 0, b"hello").unwrap(); }), (4, 2));
        assert_eq!(each(&mut v, &mut |v| v.put("e/b", b"hello").unwrap()), (2, 1));
        // A raise: two commits, once in a volume's life.
        assert_eq!(each(&mut v, &mut |v| v.allow_copies().unwrap()), (4, 2), "allow_copies");
    }

    // ---- the name cache (J115) ---------------------------------------

    /// A volume raised as the file service raises every disk it mounts
    /// (`DiskStore::mount`): times, the free map, checked pointers -
    /// what the name cache needs to keep anything.
    /// A volume of version 22 (j115-3) on a disk that caches writes:
    /// with its free map, checksums, commit records, and "old" in it.
    fn recording_base(total: u32) -> Vec<Block> {
        recording_base_with(total, false)
    }

    fn recording_base_with(total: u32, copies: bool) -> Vec<Block> {
        let mut base = MemDevice::new(total);
        format(&mut base, total).unwrap();
        let mut v = Volume::mount(base).unwrap();
        v.allow_free_map().unwrap();
        v.allow_checksums().unwrap();
        if copies {
            v.allow_copies().unwrap();
        }
        v.allow_records().unwrap();
        v.put("old", b"before").unwrap();
        assert_eq!(v.superblock().version, VERSION_RECORD);
        assert_eq!(v.superblock().record().is_some(), !copies);
        v.into_device().blocks
    }

    fn fsck_clean<D: BlockDevice>(device: &mut D, said: &str) {
        let report = crate::check::check(device).unwrap();
        assert!(report.is_clean(), "{said}: {:?}", report.problems.iter().map(|p| p.what.clone()).collect::<Vec<_>>());
    }

    #[test]
    fn a_commit_with_a_record_flushes_once() {
        let mut base = MemDevice::new(TOTAL);
        format(&mut base, TOTAL).unwrap();
        let mut v = Volume::mount(CachingDisk::new(base.blocks, None)).unwrap();
        v.allow_free_map().unwrap();
        v.allow_checksums().unwrap();
        let before = v.device.flushes;
        v.put("a", b"one").unwrap();
        assert_eq!(v.device.flushes - before, 2, "below version 22: the tree, then the superblock");
        v.allow_records().unwrap();
        let before = v.device.flushes;
        v.put("b", b"two").unwrap();
        assert_eq!(v.device.flushes - before, 1, "at version 22: one flush a commit");
        let record = v.superblock().record().unwrap();
        let mut device = v.into_device();
        let mut block = empty_block();
        device.read_block(record.0, &mut block).unwrap();
        let listed = CommitRecord::parse(&block).unwrap();
        assert!(!listed.blocks.is_empty() && listed.blocks.len() < 20, "{listed:?}");
        let mut v = Volume::mount(device).unwrap();
        assert_eq!((contents(&mut v, "a"), contents(&mut v, "b")), (b"one".to_vec(), b"two".to_vec()));
        fsck_clean(&mut v.into_device(), "after commits with records");
    }

    /// The power cut at every request of two commits with records, on a
    /// disk that writes its cache out in any order - and each time a
    /// different part of the cache reached the medium: the superblocks
    /// only, nothing, all, or (seeded) any half - in half the tries with
    /// the superblocks always among it, the case a record is for: a
    /// superblock on the medium, its tree maybe not. The volume mounts, with
    /// the old state or the new, a change that returned Ok is there, and
    /// fsck finds nothing wrong.
    #[test]
    fn a_commit_with_a_record_cut_anywhere_leaves_old_or_new_state() {
        record_cuts(false);
    }

    /// A volume of 22 that keeps copies commits as below 22 (no record,
    /// two flushes): cut anywhere, it too is old or new.
    #[test]
    fn a_volume_with_copies_commits_without_records_and_cut_anywhere_is_old_or_new() {
        record_cuts(true);
    }

    /// The same with a commit's blocks side by side (J115,
    /// `set_meta_runs`, as the file service mounts): which blocks change,
    /// not what is written or the record that lists it.
    #[test]
    fn a_commit_in_one_run_with_a_record_cut_anywhere_leaves_old_or_new_state() {
        record_cuts_with(false, true);
    }

    /// Many commits with their blocks side by side (J115): files made,
    /// half removed, more made, so stretches are looked for among the
    /// holes copy-on-write leaves - every file as written after a
    /// remount, fsck clean, and the free map the walked one.
    #[test]
    fn commits_in_runs_reuse_the_holes_and_keep_every_file() {
        let base = recording_base(TOTAL);
        let mut v = Volume::mount(MemDevice { blocks: base, writes_left: None }).unwrap();
        v.set_meta_runs(true);
        let body = |n: u32| pattern((n as usize % 3) * 1000 + 100, n as u8);
        for n in 0..120u32 {
            v.put(&format!("f{n}"), &body(n)).unwrap();
        }
        for n in (0..120u32).step_by(2) {
            v.delete(&format!("f{n}")).unwrap();
        }
        for n in 120..200u32 {
            v.put(&format!("f{n}"), &body(n)).unwrap();
        }
        let mut device = v.into_device();
        fsck_clean(&mut device, "after the runs");
        let mut v = Volume::mount(device).unwrap();
        for n in 0..200u32 {
            let there = v.lookup(&format!("f{n}")).is_ok();
            assert_eq!(there, n >= 120 || n % 2 == 1, "f{n}");
            if there {
                assert_eq!(contents(&mut v, &format!("f{n}")), body(n), "f{n}");
            }
        }
    }

    fn record_cuts(copies: bool) {
        record_cuts_with(copies, false);
    }

    fn record_cuts_with(copies: bool, runs: bool) {
        let base = recording_base_with(if copies { BIG_TOTAL } else { TOTAL }, copies);
        let new_data = pattern(3 * BLOCK_SIZE + 7, 9);
        let mut tried = 0;
        for landing in 0..200u32 {
            let mut seed = 0x9e37_79b9u32 ^ landing.wrapping_mul(0x85eb_ca6b);
            for requests_allowed in 0.. {
                let device = CachingDisk::new(base.clone(), Some(requests_allowed));
                let mut v = Volume::mount(device).unwrap();
                v.set_meta_runs(runs);
                let finished = v.put("old", &new_data).is_ok() && v.put("new", b"also").is_ok();
                let mut device = v.into_device();
                device.lose_power(|n| match landing {
                    0 => n == SUPER_A || n == SUPER_B,
                    1 => false,
                    2 => true,
                    _ if landing % 2 == 1 && (n == SUPER_A || n == SUPER_B) => true,
                    _ => {
                        seed ^= seed << 13;
                        seed ^= seed >> 17;
                        seed ^= seed << 5;
                        seed & 1 == 0
                    }
                });
                let said = format!("landing {landing}, after {requests_allowed} requests");
                let mut v = Volume::mount(device).unwrap_or_else(|e| panic!("{said}: no mount: {e}"));
                let old = contents(&mut v, "old");
                let new = v.lookup("new").is_ok();
                if finished {
                    assert_eq!((&old, new), (&new_data, true), "{said}: changes that returned Ok were lost");
                } else {
                    assert!(old == b"before" || old == new_data, "{said}: neither state");
                    assert!(!new || old == new_data, "{said}: the second change without the first");
                }
                if new {
                    assert_eq!(contents(&mut v, "new"), b"also", "{said}");
                }
                fsck_clean(&mut v.into_device(), &said);
                tried += 1;
                if finished {
                    break;
                }
            }
        }
        assert!(tried > 1000, "only {tried} cuts were tried");
    }

    /// The same through the block cache that holds writes until a flush
    /// (J78), a small one, so that blocks also go out to make room.
    #[test]
    fn a_commit_with_a_record_through_a_small_cache_leaves_old_or_new_state() {
        use crate::cache::Cache;
        let base = recording_base(TOTAL);
        let new_data = pattern(20 * BLOCK_SIZE + 7, 9);
        for landing in 0..6u32 {
            let mut seed = 0x2545_f491u32 ^ landing;
            let mut cuts = 0;
            for requests_allowed in 0.. {
                let device = CachingDisk::new(base.clone(), Some(requests_allowed));
                let mut v = Volume::mount(Cache::new(device, 8)).unwrap();
                let finished = v.put("old", &new_data).is_ok() && v.put("new", b"also").is_ok();
                let mut device = v.into_device().into_device();
                device.lose_power(|n| match landing {
                    0 => n == SUPER_A || n == SUPER_B,
                    1 => false,
                    _ => {
                        seed ^= seed << 13;
                        seed ^= seed >> 17;
                        seed ^= seed << 5;
                        seed & 1 == 0
                    }
                });
                let said = format!("landing {landing}, after {requests_allowed} requests");
                let mut v = Volume::mount(device).unwrap_or_else(|e| panic!("{said}: no mount: {e}"));
                let old = contents(&mut v, "old");
                if finished {
                    assert_eq!((old, contents(&mut v, "new")), (new_data.clone(), b"also".to_vec()), "{said}: lost");
                    break;
                }
                assert!(old == b"before" || old == new_data, "{said}: neither state");
                fsck_clean(&mut v.into_device(), &said);
                cuts += 1;
            }
            assert!(cuts > 10, "only {cuts} cut points were tried");
        }
    }

    /// A commit that writes more than a record lists: an empty record,
    /// and the superblock after a flush, as below version 22.
    #[test]
    fn a_commit_too_big_for_its_record_flushes_first() {
        let base = recording_base(BIG_TOTAL);
        let mut v = Volume::mount(CachingDisk::new(base, None)).unwrap();
        let big = pattern((RECORD_MAX + 40) * BLOCK_SIZE, 3);
        let before = v.device.flushes;
        v.put("big", &big).unwrap();
        assert_eq!(v.device.flushes - before, 2);
        let record = v.superblock().record().unwrap();
        let mut block = empty_block();
        v.device.read_block(record.0, &mut block).unwrap();
        assert_eq!(CommitRecord::parse(&block).unwrap().blocks, []);
        let before = v.device.flushes;
        v.put("small", b"after").unwrap();
        assert_eq!(v.device.flushes - before, 1);
        let mut v = Volume::mount(v.into_device()).unwrap();
        assert_eq!(contents(&mut v, "big"), big);
        fsck_clean(&mut v.into_device(), "after a big commit");
    }

    /// A newest slot whose record does not hold is passed over for the
    /// slot before it; if neither holds - damage, not a cut - the newest
    /// is taken after all.
    #[test]
    fn a_slot_whose_record_does_not_hold_is_passed_over() {
        let base = recording_base(TOTAL);
        let mut v = Volume::mount(MemDevice { blocks: base, writes_left: None }).unwrap();
        v.put("second", b"2").unwrap();
        let older = v.superblock().record().unwrap().0;
        v.put("third", b"3").unwrap();
        let newest = v.superblock().record().unwrap().0;
        let mut device = v.into_device();
        let listed = CommitRecord::parse(&device.blocks[newest as usize]).unwrap();
        let (victim, _) = listed.blocks[0];
        let kept = device.blocks[victim as usize];
        device.blocks[victim as usize][100] ^= 1;
        let report = crate::check::check(&mut device).unwrap();
        assert!(report.is_clean());
        assert_eq!(report.passed_over, Some(1 - report.live), "fsck says the newer slot was passed over");
        let mut v = Volume::mount(device).unwrap();
        assert!(v.lookup("third").is_err(), "the newest slot taken though its record does not hold");
        assert_eq!(contents(&mut v, "second"), b"2");
        let mut device = v.into_device();
        device.blocks[victim as usize] = kept;
        device.blocks[newest as usize][0] ^= 1;
        device.blocks[older as usize][0] ^= 1;
        let mut v = Volume::mount(device).unwrap();
        assert_eq!(contents(&mut v, "third"), b"3", "neither record holds: the newest slot");
    }

    /// The newest slot's record, or a block it lists, not given by the
    /// device (taajfs-fallback-1). An error that clears on a read again
    /// (`check::RECORD_TRIES`): the newest slot, nothing said. One that
    /// stays - a medium error - or a user's key not loaded: the slot
    /// before, as for wrong bytes there (a seal that does not hold,
    /// passed over at once), said as a fallback naming the block and the
    /// error; fsck says the same and its repair commits that slot. The
    /// key kept's mount (`mount_newest`) refuses: no older state without
    /// a password.
    #[test]
    fn a_record_the_device_does_not_give_is_tried_again_then_passed_over_and_said() {
        use alloc::rc::Rc;
        use core::cell::Cell;
        use crate::check::RECORD_TRIES;
        // Fails block `.1` for its first `.2` reads, with `.3`.
        struct Failing(MemDevice, u32, Rc<Cell<u32>>, &'static str);
        impl BlockDevice for Failing {
            fn read_block(&mut self, number: u32, buffer: &mut Block) -> core::result::Result<(), DeviceError> {
                if number == self.1 && self.2.get() > 0 {
                    self.2.set(self.2.get() - 1);
                    return Err(DeviceError::new(self.3));
                }
                self.0.read_block(number, buffer)
            }
            fn write_block(&mut self, number: u32, buffer: &Block) -> core::result::Result<(), DeviceError> {
                self.0.write_block(number, buffer)
            }
            fn flush(&mut self) -> core::result::Result<(), DeviceError> {
                self.0.flush()
            }
        }
        let base = recording_base(TOTAL);
        let mut v = Volume::mount(MemDevice { blocks: base, writes_left: None }).unwrap();
        v.put("second", b"2").unwrap();
        v.put("third", b"3").unwrap();
        let (newer, generation) = (v.slot, v.sb.generation);
        let newest = v.superblock().record().unwrap().0;
        let device = v.into_device();
        let (listed, _) = CommitRecord::parse(&device.blocks[newest as usize]).unwrap().blocks[0];
        let failing = |block: u32, fails: u32, words: &'static str, writes: Option<usize>| Failing(MemDevice { blocks: device.blocks.clone(), writes_left: writes }, block, Rc::new(Cell::new(fails)), words);
        for (block, what) in [(newest, "the record"), (listed, "a block the record lists")] {
            // Clears on a read again - three failed reads, then one that
            // answers: the newest, nothing said - fsck too.
            let mut v = Volume::mount(failing(block, 3, "the disk did not answer", Some(0))).unwrap();
            assert_eq!((v.slot, v.fallen_back()), (newer, None), "{what}: a passing error");
            assert_eq!(contents(&mut v, "third"), b"3");
            let (slots, live, said) = crate::check::slots_why(&mut failing(block, 3, "the disk did not answer", None)).unwrap();
            assert_eq!((slots[live].number, said), (newer, None), "{what}: fsck, a passing error");
            for words in ["the disk did not answer", crate::seal::KEY_ABSENT] {
                // Stays: the slot before, said; nothing written.
                let mut v = Volume::mount(failing(block, u32::MAX, words, Some(0))).unwrap();
                assert!(v.slot != newer && v.lookup("third").is_err(), "{what}, {words}: the newer slot taken");
                assert_eq!(contents(&mut v, "second"), b"2");
                let said = v.fallen_back().expect("said").to_string();
                assert!(said.contains(&alloc::format!("not slot {} (generation {generation}): block {block} of its commit record cannot be read ({words}", if newer == SUPER_A { 'A' } else { 'B' })), "{what}: {said}");
                assert!(said.contains(&alloc::format!("{RECORD_TRIES} tries")), "{said}");
                // fsck: the same slot, the same words.
                let mut f = failing(block, u32::MAX, words, None);
                let (slots, live, fsck_said) = crate::check::slots_why(&mut f).unwrap();
                assert_eq!((slots[live].number, fsck_said.as_deref()), (v.slot, Some(said.as_str())), "{what}, {words}: fsck and the mount");
                let report = crate::check::check(&mut f).unwrap();
                assert_eq!(report.fallen_back.as_deref(), Some(said.as_str()));
                assert_eq!(report.passed_over, Some(1 - report.live));
                // The key kept: refused.
                assert!(Volume::mount_newest(failing(block, u32::MAX, words, Some(0))).is_err(), "{what}, {words}: an older state without a password");
            }
            // Its repair commits the slot taken, the block kept out of
            // use: the next mount, the block still not read, says nothing.
            let (back, done, after) = crate::check::repair(failing(block, u32::MAX, "the disk did not answer", None)).ok().expect("repaired");
            assert!(done.iter().any(|line| line.contains("is the volume's now")), "{what}: {done:?}");
            assert!(after.is_clean() && after.fallen_back.is_none(), "{what}: {:?}", after.fallen_back);
            assert_eq!(after.kept_out, [block], "{what}");
            let mut v = Volume::mount(Failing(back.0, block, Rc::new(Cell::new(u32::MAX)), "the disk did not answer")).unwrap();
            assert_eq!(v.fallen_back(), None, "{what}: after the repair");
            assert_eq!(contents(&mut v, "second"), b"2");
            assert!(v.lookup("third").is_err());
            // A seal that does not hold: the wrong bytes - passed over at
            // once, as a bad record always was, with no words.
            let counter = Rc::new(Cell::new(u32::MAX));
            let v = Volume::mount(Failing(MemDevice { blocks: device.blocks.clone(), writes_left: None }, block, counter.clone(), crate::seal::SEAL_FAILED)).unwrap();
            assert!(v.slot != newer && v.fallen_back().is_none(), "{what}: a seal that does not hold");
        }
        let mut v = Volume::mount(device).unwrap();
        assert_eq!(contents(&mut v, "third"), b"3");
    }

    /// A record block that never reads, on a disk that never remaps it
    /// (taajfs-fallback-1): the mount passes the slot over and keeps the
    /// block out of use, so the commit over that slot, and every one
    /// after, leaves it alone - each next mount takes the newest slot,
    /// never falling back again. fsck says it is kept out because it
    /// would not read, the check is clean, and a repair keeps it so.
    #[test]
    fn a_record_block_that_never_reads_is_kept_out_of_use_and_never_falls_back_again() {
        struct Bad(MemDevice, u32);
        impl BlockDevice for Bad {
            fn read_block(&mut self, number: u32, buffer: &mut Block) -> core::result::Result<(), DeviceError> {
                if number == self.1 {
                    return Err(DeviceError::new("a bad sector"));
                }
                self.0.read_block(number, buffer)
            }
            fn write_block(&mut self, number: u32, buffer: &Block) -> core::result::Result<(), DeviceError> {
                self.0.write_block(number, buffer)
            }
            fn flush(&mut self) -> core::result::Result<(), DeviceError> {
                self.0.flush()
            }
        }
        let base = recording_base(TOTAL);
        let mut v = Volume::mount(MemDevice { blocks: base, writes_left: None }).unwrap();
        v.put("second", b"2").unwrap();
        v.put("third", b"3").unwrap();
        let newer = v.slot;
        let newest = v.superblock().record().unwrap().0;
        let device = v.into_device();
        let (listed, _) = CommitRecord::parse(&device.blocks[newest as usize]).unwrap().blocks[0];
        for (bad, what) in [(newest, "the record"), (listed, "a block the record lists")] {
            let mut v = Volume::mount(Bad(MemDevice { blocks: device.blocks.clone(), writes_left: None }, bad)).unwrap();
            assert!(v.slot != newer && v.fallen_back().is_some_and(|why| why.contains("kept out of use")), "{what}: {:?}", v.fallen_back());
            assert_eq!(v.used.get(bad as usize), Some(true), "{what}: not kept out");
            // Commits and mounts, round after round: the newest slot each
            // time, the bad block in no record and never handed out.
            for round in 0..6u8 {
                let name = alloc::format!("round-{round}");
                v.put(&name, &pattern(BLOCK_SIZE * 3 + usize::from(round), round)).unwrap();
                let (slot, generation) = (v.slot, v.sb.generation);
                let device = v.into_device();
                let mut v2 = Volume::mount(device).unwrap();
                assert_eq!(v2.fallen_back(), None, "{what}, round {round}: fell back again");
                assert_eq!((v2.slot, v2.sb.generation), (slot, generation), "{what}, round {round}");
                assert_eq!(contents(&mut v2, &name), pattern(BLOCK_SIZE * 3 + usize::from(round), round));
                assert_eq!(v2.used.get(bad as usize), Some(true), "{what}, round {round}: the bad block free again");
                if let Some((record, _)) = v2.superblock().record() {
                    assert!(record != bad, "{what}, round {round}: the bad block is the record");
                    let listed = CommitRecord::parse(&v2.device().0.blocks[record as usize]).unwrap();
                    assert!(listed.blocks.iter().all(|&(n, _)| n != bad), "{what}, round {round}: listed");
                }
                v = v2;
            }
            assert_eq!(contents(&mut v, "second"), b"2");
            // A map made again from the tree (a failed held change does
            // that) keeps it out too; so does a commit whose map is walked
            // (a snapshot taken), the next mount knowing it from the map.
            v.rebuild_free_map().unwrap();
            assert_eq!(v.used.get(bad as usize), Some(true), "{what}: a rebuild freed the bad block");
            v.snapshot("kept").unwrap();
            let mut v = Volume::mount(v.into_device()).unwrap();
            assert_eq!(v.used.get(bad as usize), Some(true), "{what}: a walked commit's map freed the bad block");
            v.delete_snapshot("kept").unwrap();
            let mut v = Volume::mount(v.into_device()).unwrap();
            assert_eq!(v.used.get(bad as usize), Some(true), "{what}: a snapshot deleted freed the bad block");
            let damaged = v.lookup("round-0").unwrap().inode;
            // fsck: clean, the block said kept out; a repair keeps it so.
            let mut device = v.into_device();
            let report = crate::check::check(&mut device).unwrap();
            assert!(report.is_clean() && report.fallen_back.is_none(), "{what}: {:?}", report.problems.iter().map(|p| &p.what).collect::<Vec<_>>());
            assert_eq!(report.kept_out, [bad]);
            let words = report.kept_out_words().unwrap();
            assert!(words.contains("kept out of use because they would not read (bad sectors)") && words.contains(&bad.to_string()), "{words}");
            // A repair with something to do (an inode not what was
            // written: its name removed, the map written from the tree):
            // the block still kept out.
            device.0.blocks[damaged as usize][40] ^= 1;
            let (mut device, done, after) = crate::check::repair(device).ok().expect("repaired");
            assert!(done.iter().any(|line| line.contains("round-0")), "{what}: {done:?}");
            assert!(after.is_clean(), "{what}");
            assert_eq!(after.kept_out, [bad], "{what}: the repair freed the bad block");
            let mut v = Volume::mount(Bad(MemDevice { blocks: core::mem::take(&mut device.0.blocks), writes_left: None }, bad)).unwrap();
            assert_eq!(v.used.get(bad as usize), Some(true));
            v.put("after-repair", b"x").unwrap();
        }
    }

    /// A change whose commit fails, every block it wrote then not
    /// read (the disk going): the map made again from the tree reads
    /// none of them - they are not in the map on the disk - and keeps
    /// nothing out (taajfs-fallback-1). The disk back: the volume goes on.
    #[test]
    fn a_failed_commit_on_a_disk_going_keeps_nothing_out() {
        use alloc::rc::Rc;
        use core::cell::Cell;
        // Blocks written are noted (`.2`); `.1`: going - the superblock
        // refused; once it was (`.4`, the commit failed), those blocks do
        // not read.
        struct Going(MemDevice, Rc<Cell<bool>>, BTreeSet<u32>, Rc<Cell<u32>>, bool, u32);
        impl BlockDevice for Going {
            fn read_block(&mut self, number: u32, buffer: &mut Block) -> core::result::Result<(), DeviceError> {
                if self.4 {
                    self.5 += 1;
                }
                if self.1.get() && self.4 && self.2.contains(&number) {
                    self.3.set(self.3.get() + 1);
                    return Err(DeviceError::new("the disk is going"));
                }
                self.0.read_block(number, buffer)
            }
            fn write_block(&mut self, number: u32, buffer: &Block) -> core::result::Result<(), DeviceError> {
                if self.1.get() && (number == SUPER_A || number == SUPER_B) {
                    self.4 = true;
                    return Err(DeviceError::new("the disk is going"));
                }
                self.2.insert(number);
                self.0.write_block(number, buffer)
            }
            fn flush(&mut self) -> core::result::Result<(), DeviceError> {
                self.0.flush()
            }
        }
        let (going, reads) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0)));
        let mut v = Volume::mount(Going(MemDevice { blocks: recording_base(TOTAL), writes_left: None }, going.clone(), BTreeSet::new(), reads.clone(), false, 0)).unwrap();
        v.put("before", b"b").unwrap();
        // A big file in the map read at the next mount, then removed:
        // the map on the disk is the removal's, not the mount's - its
        // blocks are not read when the map is made again.
        v.put("big", &pattern(BLOCK_SIZE * 300, 3)).unwrap();
        let mut v = Volume::mount(v.into_device()).unwrap();
        v.delete("big").unwrap();
        // Held changes, then their commit fails: the map made again from
        // the tree (`commit_held`).
        v.device_mut().2.clear();
        v.hold();
        v.put("lost", &pattern(BLOCK_SIZE * 40, 1)).unwrap();
        v.put("lost-too", &pattern(BLOCK_SIZE * 20, 2)).unwrap();
        going.set(true);
        assert!(v.commit_held().is_err());
        assert!(v.device().4 && v.device().2.len() >= 40, "the change wrote its blocks, then its commit failed");
        assert!(v.kept_out.is_empty(), "kept out: {:?}", v.kept_out);
        assert_eq!(reads.get(), 0, "blocks the failed change wrote were read");
        assert!(v.device().5 < 100, "{} reads after the failed commit", v.device().5);
        going.set(false);
        v.device_mut().4 = false;
        v.put("after", b"a").unwrap();
        let mut v = Volume::mount(v.into_device()).unwrap();
        assert_eq!(contents(&mut v, "after"), b"a");
        assert!(v.lookup("lost").is_err() && v.lookup("lost-too").is_err());
    }

    /// A commit whose map is walked (a snapshot deleted) frees what the
    /// old tree alone reached: the bad sectors it carries are looked for
    /// among the rest of the map, never among those - a snapshot of a
    /// big file deleted reads none of its blocks (taajfs-fallback-1).
    #[test]
    fn a_snapshot_deleted_reads_none_of_the_blocks_it_frees() {
        use alloc::rc::Rc;
        use core::cell::Cell;
        struct Counting(MemDevice, Rc<Cell<u32>>);
        impl BlockDevice for Counting {
            fn read_block(&mut self, number: u32, buffer: &mut Block) -> core::result::Result<(), DeviceError> {
                self.1.set(self.1.get() + 1);
                self.0.read_block(number, buffer)
            }
            fn write_block(&mut self, number: u32, buffer: &Block) -> core::result::Result<(), DeviceError> {
                self.0.write_block(number, buffer)
            }
            fn flush(&mut self) -> core::result::Result<(), DeviceError> {
                self.0.flush()
            }
        }
        let reads = Rc::new(Cell::new(0));
        let mut v = Volume::mount(Counting(MemDevice { blocks: recording_base(TOTAL), writes_left: None }, reads.clone())).unwrap();
        v.put("big", &pattern(BLOCK_SIZE * 400, 5)).unwrap();
        v.snapshot("old").unwrap();
        v.delete("big").unwrap();
        let mut v = Volume::mount(v.into_device()).unwrap();
        let free = v.free_blocks();
        reads.set(0);
        v.delete_snapshot("old").unwrap();
        assert!(v.free_blocks() >= free + 400, "the snapshot's blocks not freed");
        assert!(reads.get() < 200, "{} reads to delete the snapshot", reads.get());
    }

    /// The sweep on a disk that is gone: `SWEEP_ERRORS` reads that fail,
    /// the superblock from the medium too, then no more - nothing kept
    /// out. Bad sectors side by side on a disk that answers: all kept.
    #[test]
    fn a_sweep_stops_on_a_disk_gone_and_keeps_bad_sectors_side_by_side() {
        use alloc::rc::Rc;
        use core::cell::Cell;
        struct Gone(MemDevice, Rc<Cell<bool>>, Rc<Cell<u32>>, BTreeSet<u32>);
        impl BlockDevice for Gone {
            fn read_block(&mut self, number: u32, buffer: &mut Block) -> core::result::Result<(), DeviceError> {
                // Gone: nothing answers. Else the bad sectors `.3`.
                if self.1.get() || self.3.contains(&number) {
                    self.2.set(self.2.get() + 1);
                    return Err(DeviceError::new("no answer"));
                }
                self.0.read_block(number, buffer)
            }
            fn write_block(&mut self, number: u32, buffer: &Block) -> core::result::Result<(), DeviceError> {
                self.0.write_block(number, buffer)
            }
            fn flush(&mut self) -> core::result::Result<(), DeviceError> {
                self.0.flush()
            }
        }
        let (gone, reads) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0)));
        let mut v = Volume::mount(Gone(MemDevice { blocks: recording_base(TOTAL), writes_left: None }, gone.clone(), reads.clone(), BTreeSet::new())).unwrap();
        let now = v.used.clone();
        let free: BTreeSet<u32> = (0..TOTAL).filter(|&n| now.get(n as usize) == Some(false)).take(10).collect();
        let mut on_disk = now.clone();
        for &n in &free {
            on_disk.set(n as usize, true);
        }
        // Gone: three reads and the superblock's, nothing kept.
        gone.set(true);
        v.sweep_bad(&on_disk, &now, None);
        assert_eq!(reads.get(), Volume::<Gone>::SWEEP_ERRORS + 1);
        assert!(v.kept_out.is_empty());
        // Answering, ten bad sectors side by side: all ten kept.
        gone.set(false);
        v.device_mut().3 = free;
        v.sweep_bad(&on_disk, &now, None);
        assert_eq!(v.kept_out.len(), 10, "{:?}", v.kept_out);
    }

    // ---- taajfs-fallback-1: the older slot when the newer's root or map
    // does not read ---------------------------------------------------

    /// What the newer commit of `two_slots` writes: more blocks than a
    /// record lists, so its record is empty and holds whatever else did
    /// not land - seed 60's case (a commit whose record lists its root
    /// and map is passed over for them already, `live_slot`).
    fn third() -> Vec<u8> {
        pattern((RECORD_MAX + 40) * BLOCK_SIZE + 5, 4)
    }

    /// Two commits over `recording_base`: "second" in the older slot's
    /// tree, "third" (`third()`) added by the newer, under an empty
    /// record. The device, the newer slot's number and its superblock.
    fn two_slots(copies: bool) -> (MemDevice, u32, Superblock) {
        two_slots_of(BIG_TOTAL, copies)
    }

    /// `two_slots` on a volume of `total` blocks.
    fn two_slots_of(total: u32, copies: bool) -> (MemDevice, u32, Superblock) {
        let base = recording_base_with(total, copies);
        let mut v = Volume::mount(MemDevice { blocks: base, writes_left: None }).unwrap();
        v.put("second", b"2").unwrap();
        v.put("third", &third()).unwrap();
        let (slot, sb) = (v.slot, v.sb);
        if let Some((record, _)) = sb.record() {
            assert_eq!(CommitRecord::parse(&v.device.blocks[record as usize]).unwrap().blocks, [], "an empty record");
        }
        (v.into_device(), slot, sb)
    }

    /// What fsck and a mount say of `device`: the slot fsck says is live
    /// (its number) and why it fell back, if it did; the mount's slot and
    /// why, or its error. The two must name one slot.
    fn fsck_and_mount(device: MemDevice) -> (Result<Volume<MemDevice>>, Option<String>) {
        let mut device = device;
        let (slots, live, said) = crate::check::slots_why(&mut device).unwrap();
        let mounted = Volume::mount(device);
        if let Ok(v) = &mounted {
            assert_eq!(v.slot, slots[live].number, "fsck and the mount take one slot: fsck {said:?}, mount {:?}", v.fallen_back());
            assert_eq!(v.fallen_back().is_some(), said.is_some(), "fsck and the mount both fell back, or neither: {said:?} / {:?}", v.fallen_back());
        }
        (mounted, said)
    }

    /// The older tree, read back as it was: "second", and nothing the
    /// newer commit made.
    fn older_tree_read(v: &mut Volume<MemDevice>, said: &str) {
        assert_eq!(contents(v, "second"), b"2", "{said}");
        assert_eq!(contents(v, "old"), b"before", "{said}");
        assert!(matches!(v.lookup("third"), Err(Error::NotFound)), "{said}: the newer commit's file read");
    }

    /// The newer slot's root's first block not what was written (K214's
    /// `lies`, seed 60: block 7185): a mount and fsck take the older slot,
    /// say why, and read its tree as it was; fsck finds it clean.
    #[test]
    fn a_newer_slot_whose_root_does_not_read_falls_back_to_the_older() {
        let (mut device, newer, sb) = two_slots(false);
        device.blocks[sb.root_dir as usize][64] ^= 0x20;
        let (mounted, said) = fsck_and_mount(device);
        let mut v = mounted.expect("the older slot mounts");
        assert_ne!(v.slot, newer);
        assert_eq!(v.sb.generation + 1, sb.generation);
        let why = v.fallen_back().unwrap().to_string();
        let letter = if newer == SUPER_A { 'A' } else { 'B' };
        assert!(why.contains(&format!("not slot {letter} (generation {})", sb.generation)), "{why}");
        assert!(why.contains(&format!("its root's first block: block {} is not what was written", sb.root_dir)), "{why}");
        assert!(said.unwrap().contains(&format!("block {}", sb.root_dir)));
        older_tree_read(&mut v, "root");
        let mut device = v.into_device();
        let report = crate::check::check(&mut device).unwrap();
        assert!(report.is_clean(), "{:?}", report.problems.iter().map(|p| &p.what).collect::<Vec<_>>());
        assert_eq!(report.passed_over, Some(1 - report.live));
        assert!(report.fallen_back.is_some());
    }

    /// Each block of the newer slot's free map, and with it a block of
    /// the tree the newer commit wrote (the map is made again from the
    /// tree, so a map alone is no reason): the older slot. The same map
    /// block alone: the newer tree, whole, its map made again - no
    /// fallback, nothing lost.
    #[test]
    fn a_newer_slot_whose_map_and_tree_do_not_read_falls_back() {
        // Big enough for a chunk after the index.
        let (mut base, _, sb) = two_slots_of((crate::format::INLINE8_BITS + 200) as u32, false);
        let map = crate::check::read_map(&mut base, &sb).unwrap();
        let older = {
            let (slots, live, _) = crate::check::slots_why(&mut base).unwrap();
            slots[1 - live].sb.unwrap()
        };
        let older_map = crate::check::read_map(&mut base, &older).unwrap();
        // A tree block only the newer commit wrote: "third"'s inode.
        let deep = {
            let mut v = Volume::mount(MemDevice { blocks: base.blocks.clone(), writes_left: None }).unwrap();
            v.lookup("third").unwrap().inode
        };
        let mut tried = 0;
        // Each block of the map, its own and those it shares with the
        // older slot's (a chunk no commit since changed): a shared one
        // makes the older slot walk its tree for its map, and still mount.
        let mut shared = 0;
        for &block in &map.blocks {
            shared += usize::from(older_map.blocks.contains(&block));
            tried += 1;
            // The map alone.
            let mut device = MemDevice { blocks: base.blocks.clone(), writes_left: None };
            device.blocks[block as usize][300] ^= 1;
            let (mounted, said) = fsck_and_mount(device);
            let mut v = mounted.unwrap_or_else(|e| panic!("map block {block} alone: {e}"));
            assert!(said.is_none() && v.fallen_back().is_none(), "map block {block} alone: fell back");
            assert_eq!(contents(&mut v, "third"), third());
            // The map and the tree.
            let mut device = MemDevice { blocks: base.blocks.clone(), writes_left: None };
            device.blocks[block as usize][300] ^= 1;
            device.blocks[deep as usize][300] ^= 1;
            let (mounted, said) = fsck_and_mount(device);
            let mut v = mounted.unwrap_or_else(|e| panic!("map block {block} and the tree: {e}"));
            let why = v.fallen_back().unwrap_or_else(|| panic!("map block {block} and the tree: no fallback")).to_string();
            assert!(why.contains(&format!("block {deep} is not what was written")), "{why}");
            assert!(said.unwrap().contains("its free map does not read"));
            older_tree_read(&mut v, &format!("map block {block}"));
        }
        assert!(tried >= 2 && shared < tried, "{tried} map blocks, {shared} shared");
    }

    /// The newer tree damaged under a map that reads (a file's inode, an
    /// index block, its data): the mount never reads it and takes the
    /// newer slot - the damage is that file's error, and fsck's to report.
    #[test]
    fn a_newer_slot_whose_map_reads_is_kept_for_damage_deeper_in() {
        let (base, newer, _) = two_slots(false);
        let (inode, index, data) = {
            let mut v = Volume::mount(MemDevice { blocks: base.blocks.clone(), writes_left: None }).unwrap();
            let third = v.lookup("third").unwrap();
            let inode = v.read_inode((third.inode, third.check)).unwrap();
            let data = v.file_blocks(&inode).unwrap()[0].0;
            assert!(inode.is_big());
            (third.inode, inode.blocks[0], data)
        };
        for (what, block) in [("an inode", inode), ("an index block", index), ("a data block", data)] {
            let mut device = MemDevice { blocks: base.blocks.clone(), writes_left: None };
            device.blocks[block as usize][10] ^= 1;
            let (mounted, said) = fsck_and_mount(device);
            let mut v = mounted.unwrap();
            assert!(said.is_none() && v.fallen_back().is_none(), "{what}: fell back");
            assert_eq!(v.slot, newer, "{what}");
            let read = v.lookup("third").and_then(|file| v.read_all(&file));
            assert!(read.is_err(), "{what}: read without an error");
            assert_eq!(contents(&mut v, "second"), b"2");
        }
    }

    /// The newer slot passed over for its record (a block it wrote did
    /// not land: a data block of "third") and the older one's root not
    /// what was written, under its empty record (a big commit): the newer
    /// is taken after all, said so - its tree with that one block an
    /// error, never wrong bytes. (With the older root in its record,
    /// neither record holds and `live_slot` takes the newer itself.)
    #[test]
    fn an_older_slot_that_does_not_read_falls_forward_to_the_newer() {
        let base = recording_base(BIG_TOTAL);
        let mut v = Volume::mount(MemDevice { blocks: base, writes_left: None }).unwrap();
        v.put("second", &third()).unwrap();
        let older_root = v.sb.root_dir;
        v.put("third", &pattern(2 * BLOCK_SIZE, 6)).unwrap();
        let (newer, sb) = (v.slot, v.sb);
        let file = v.lookup("third").unwrap();
        let data = v.read_inode((file.inode, file.check)).unwrap().blocks[0];
        let mut device = v.into_device();
        device.blocks[data as usize][7] ^= 1;
        assert!(!crate::check::record_holds(&mut device, &sb), "the newer record does not hold");
        device.blocks[older_root as usize][64] ^= 0x20;
        let (mounted, said) = fsck_and_mount(MemDevice { blocks: device.blocks.clone(), writes_left: None });
        let mut v = mounted.unwrap();
        assert_eq!(v.slot, newer);
        let why = v.fallen_back().unwrap().to_string();
        assert!(why.contains(&format!("its root's first block: block {older_root}")) && !why.contains("is lost"), "{why}");
        assert!(said.is_some());
        assert_eq!(contents(&mut v, "second"), third());
        let file = v.lookup("third").unwrap();
        assert!(matches!(v.read_all(&file), Err(Error::Checksum(n)) if n == data));
        let report = crate::check::check(&mut device).unwrap();
        assert_eq!(report.passed_over, Some(1 - report.live), "the older slot said passed over");
        assert_eq!(report.slots[report.live].number, newer);
    }

    /// `mount_newest` (a key kept, k109key-1): the newest slot or
    /// nothing - not the older one, whether the newer's root does not
    /// read or its record does not hold (which `live_slot` alone would
    /// pass over); the device back, nothing written. The newest whole:
    /// taken.
    #[test]
    fn mount_newest_takes_the_newest_or_nothing() {
        let (device, newer, sb) = two_slots(false);
        let mut root_bad = MemDevice { blocks: device.blocks.clone(), writes_left: Some(0) };
        root_bad.blocks[sb.root_dir as usize][64] ^= 0x20;
        let Err((back, Error::Checksum(n))) = Volume::mount_newest(root_bad) else { panic!("the root bad: mounted, or another error") };
        assert_eq!(n, sb.root_dir);
        assert!(Volume::mount(MemDevice { blocks: back.blocks, writes_left: None }).unwrap().fallen_back().is_some(), "mount falls back where mount_newest refuses");
        // A record that does not hold.
        let base = recording_base(TOTAL);
        let mut v = Volume::mount(MemDevice { blocks: base, writes_left: None }).unwrap();
        v.put("second", b"2").unwrap();
        v.put("third", b"3").unwrap();
        let record = v.superblock().record().unwrap().0;
        let mut cut = v.into_device();
        let (victim, _) = CommitRecord::parse(&cut.blocks[record as usize]).unwrap().blocks[0];
        cut.blocks[victim as usize][100] ^= 1;
        cut.writes_left = Some(0);
        let Err((_, error)) = Volume::mount_newest(cut) else { panic!("an older state taken without a password") };
        assert!(error.to_string().contains("an older state"), "{error}");
        // Whole: the newest.
        let v = Volume::mount_newest(device).ok().expect("the newest whole");
        assert_eq!((v.slot, v.fallen_back()), (newer, None));
    }

    /// Both slots' roots not what was written: a clean refusal - the
    /// newer slot's error, as before - and nothing written.
    #[test]
    fn both_slots_unreadable_is_a_clean_refusal() {
        let (mut device, _, sb) = two_slots(false);
        let older = {
            let (slots, live, _) = crate::check::slots_why(&mut device).unwrap();
            slots[1 - live].sb.unwrap()
        };
        device.blocks[sb.root_dir as usize][64] ^= 0x20;
        device.blocks[older.root_dir as usize][64] ^= 0x20;
        let before = device.blocks.clone();
        let (slots, live, said) = crate::check::slots_why(&mut device).unwrap();
        assert_eq!((slots[live].sb.unwrap().generation, said), (sb.generation, None));
        device.writes_left = Some(0);
        match Volume::mount(device) {
            Err(Error::Checksum(block)) => assert_eq!(block, sb.root_dir),
            Err(other) => panic!("another error: {other}"),
            Ok(_) => panic!("mounted with both roots damaged"),
        }
        let mut device = MemDevice { blocks: before, writes_left: None };
        let report = crate::check::check(&mut device).unwrap();
        assert!(!report.is_clean() && report.fallen_back.is_none());
    }

    /// The newer slot whole: no fallback, and a mount writes nothing.
    #[test]
    fn a_whole_newer_slot_is_taken_with_no_fallback() {
        let (device, newer, _) = two_slots(false);
        let before = device.blocks.clone();
        let (mounted, said) = fsck_and_mount(device);
        let mut v = mounted.unwrap();
        assert_eq!((v.slot, said, v.fallen_back()), (newer, None, None));
        assert_eq!(contents(&mut v, "third"), third());
        assert!(v.into_device().blocks == before, "a mount wrote");
    }

    /// A device error reading the newer root is not a checksum: no
    /// fallback (a disk gone for a moment must not roll the volume back,
    /// as the next commit would make for good) - from the mount, fsck or
    /// its repair. Nor a user's key not loaded (`Locked`). A seal that
    /// does not hold is damage, as a checksum is: the older slot.
    #[test]
    fn a_device_error_or_a_locked_block_does_not_fall_back() {
        struct Failing(MemDevice, u32, &'static str);
        impl BlockDevice for Failing {
            fn read_block(&mut self, number: u32, buffer: &mut Block) -> core::result::Result<(), DeviceError> {
                if number == self.1 {
                    return Err(DeviceError::new(self.2));
                }
                self.0.read_block(number, buffer)
            }
            fn write_block(&mut self, number: u32, buffer: &Block) -> core::result::Result<(), DeviceError> {
                self.0.write_block(number, buffer)
            }
            fn flush(&mut self) -> core::result::Result<(), DeviceError> {
                self.0.flush()
            }
        }
        let (device, newer, sb) = two_slots(false);
        for (what, words) in [("a device error", "the disk did not answer"), ("a key not loaded", crate::seal::KEY_ABSENT)] {
            let failing = || Failing(MemDevice { blocks: device.blocks.clone(), writes_left: None }, sb.root_dir, words);
            match Volume::mount(failing()) {
                Err(Error::Device(_)) if what == "a device error" => {}
                Err(Error::Locked) if what == "a key not loaded" => {}
                Err(other) => panic!("{what}: another error: {other}"),
                Ok(v) => panic!("{what}: mounted slot {} ({:?})", v.slot, v.fallen_back()),
            }
            // fsck agrees: the newer slot is live, no fallback said.
            let mut f = failing();
            let (slots, live, said) = crate::check::slots_why(&mut f).unwrap();
            assert_eq!((slots[live].number, said), (newer, None), "{what}");
            assert!(matches!(crate::check::mount_needs(&mut f, &sb), Err(crate::check::Need::Unread(_))), "{what}");
            let report = crate::check::check(&mut f).unwrap();
            assert!(report.fallen_back.is_none() && report.fallback.is_none(), "{what}");
            // Its repair takes nothing from the older slot: the newer
            // superblock is still there, the device back, the newer file
            // read once the device answers again.
            let back = match crate::check::repair(failing()) {
                Ok((back, done, _)) => {
                    assert!(done.iter().all(|line| !line.contains("is the volume's now")), "{what}: {done:?}");
                    back
                }
                Err((back, _)) => back,
            };
            let mut v = Volume::mount(back.0).unwrap();
            assert_eq!((v.slot, v.sb.generation), (newer, sb.generation), "{what}: the repair took the older slot");
            assert_eq!(contents(&mut v, "third"), third());
        }
        // A seal that does not hold: damage - the older slot, both ways.
        let failing = || Failing(MemDevice { blocks: device.blocks.clone(), writes_left: None }, sb.root_dir, crate::seal::SEAL_FAILED);
        let v = Volume::mount(failing()).unwrap();
        assert!(v.slot != newer && v.fallen_back().is_some());
        let (slots, live, said) = crate::check::slots_why(&mut failing()).unwrap();
        assert!(slots[live].number != newer && said.is_some());
    }

    /// The newer root read with wrong bytes, then not read at all when
    /// read again from the medium (a cache's copy bad, the disk gone): the
    /// device's error, not a checksum - no fallback for it.
    #[test]
    fn a_reread_the_device_refuses_is_its_error_not_a_checksum() {
        struct Flaky(MemDevice, u32, u32);
        impl BlockDevice for Flaky {
            fn read_block(&mut self, number: u32, buffer: &mut Block) -> core::result::Result<(), DeviceError> {
                if number == self.1 {
                    self.2 += 1;
                    if self.2 > 1 {
                        return Err(DeviceError::new("the disk went away"));
                    }
                    self.0.read_block(number, buffer)?;
                    buffer[64] ^= 0x20;
                    return Ok(());
                }
                self.0.read_block(number, buffer)
            }
            fn write_block(&mut self, number: u32, buffer: &Block) -> core::result::Result<(), DeviceError> {
                self.0.write_block(number, buffer)
            }
            fn flush(&mut self) -> core::result::Result<(), DeviceError> {
                self.0.flush()
            }
        }
        let (device, _, sb) = two_slots(false);
        match Volume::mount(Flaky(device, sb.root_dir, 0)) {
            Err(Error::Device(error)) => assert!(error.to_string().contains("went away"), "{error}"),
            Err(other) => panic!("another error: {other}"),
            Ok(v) => panic!("mounted slot {} ({:?})", v.slot, v.fallen_back()),
        }
    }

    /// On a volume that keeps copies (J116), a newer root whose copy
    /// reads is no reason to fall back: it is read from its copy.
    #[test]
    fn a_newer_root_with_a_good_copy_does_not_fall_back() {
        let (device, newer, sb) = two_slots(true);
        let mut device = device;
        device.blocks[sb.root_dir as usize][64] ^= 0x20;
        let (mounted, said) = fsck_and_mount(device);
        let mut v = mounted.unwrap();
        assert_eq!((v.slot, said.is_none(), v.fallen_back().is_none()), (newer, true, true));
        assert_eq!(contents(&mut v, "third"), third());
    }

    /// K214's seed 60 as it happened: a commit too big for its record (an
    /// empty record, which holds) whose tree a lying cache lost - every
    /// block it wrote but the record and the superblock back as it was.
    /// The older slot is taken; the next commit goes over the abandoned
    /// slot, and a power cut at any write of it leaves a volume that
    /// mounts - the older tree again, or the new commit - never anything
    /// read wrong.
    #[test]
    fn a_big_commit_whose_tree_a_lying_cache_lost_falls_back_and_the_next_commit_is_safe() {
        let base = recording_base(BIG_TOTAL);
        let mut v = Volume::mount(MemDevice { blocks: base, writes_left: None }).unwrap();
        v.put("second", b"2").unwrap();
        let before = v.device.blocks.clone();
        v.put("third", &third()).unwrap();
        let (newer, sb) = (v.slot, v.sb);
        let (record, _) = sb.record().unwrap();
        let mut device = v.into_device();
        let mut empty = empty_block();
        device.read_block(record, &mut empty).unwrap();
        assert_eq!(CommitRecord::parse(&empty).unwrap().blocks, [], "an empty record");
        for n in 0..BIG_TOTAL as usize {
            if n != newer as usize && n != record as usize {
                device.blocks[n] = before[n];
            }
        }
        assert!(crate::check::record_holds(&mut device, &sb), "the empty record holds");
        let (mounted, said) = fsck_and_mount(device);
        let mut v = mounted.unwrap();
        assert!(said.is_some());
        assert_ne!(v.slot, newer);
        older_tree_read(&mut v, "lost commit");
        let fallen = v.into_device();
        // The next commit after the fallback, cut at each write.
        let mut cuts = 0;
        for writes in 0.. {
            let mut device = MemDevice { blocks: fallen.blocks.clone(), writes_left: None };
            let mut v = Volume::mount(device).unwrap();
            v.device.writes_left = Some(writes);
            let finished = v.put("fourth", b"4").is_ok();
            device = v.into_device();
            device.writes_left = None;
            let said = format!("cut after {writes} writes");
            let mut v = Volume::mount(device).unwrap_or_else(|e| panic!("{said}: no mount: {e}"));
            older_tree_read(&mut v, &said);
            match v.lookup("fourth") {
                Ok(_) => assert_eq!(contents(&mut v, "fourth"), b"4", "{said}"),
                Err(Error::NotFound) => assert!(!finished, "{said}: the commit finished and was lost"),
                Err(other) => panic!("{said}: {other}"),
            }
            if finished {
                assert!(v.fallen_back().is_none(), "{said}: the abandoned slot still taken after the commit");
                assert_eq!(v.slot, newer, "the commit went over the abandoned slot");
                fsck_clean(&mut v.into_device(), &said);
                break;
            }
            cuts += 1;
        }
        assert!(cuts > 3, "only {cuts} cut points");
    }

    /// On a volume that keeps copies, one bad block of the newest commit
    /// is what its copy is for: no record passes the commit over for it,
    /// and the block is read from its copy.
    #[test]
    fn a_bad_block_with_a_good_copy_does_not_pass_its_commit_over() {
        let base = recording_base_with(BIG_TOTAL, true);
        let mut v = Volume::mount(MemDevice { blocks: base, writes_left: None }).unwrap();
        v.put("c", b"copied with its inode").unwrap();
        assert_eq!(v.superblock().version, VERSION_RECORD);
        assert_eq!(v.superblock().record(), None, "a volume with copies keeps no records");
        let file = v.lookup("c").unwrap();
        let mut device = v.into_device();
        device.blocks[file.inode as usize][200] ^= 0x10;
        let mut v = Volume::mount(device).unwrap();
        assert_eq!(contents(&mut v, "c"), b"copied with its inode");
        // Mended as it was read (j116-mend-1): the scrub finds it whole.
        assert_eq!(v.mended_on_reads(), 1);
        let mut scrub = v.scrub_start().unwrap();
        while !v.scrub_step(&mut scrub, 8).unwrap() {}
        assert_eq!(scrub.counts().mended, 0);
        fsck_clean(&mut v.into_device(), "after the scrub");
    }

    /// The record's pointer is checked with the slot: bound to its
    /// generation, and not allowed below version 22.
    #[test]
    fn a_record_pointer_is_checked_with_its_slot() {
        let sb = Superblock { version: VERSION_RECORD, reserved: [0, FEATURE_RECORD], record: (77, 0x1234), ..Superblock::new(4096, 5, 2) }.sealed();
        let block = sb.to_block();
        assert!(Superblock::block_is_valid(&block));
        assert_eq!(Superblock::parse(&block).record(), Some((77, 0x1234)));
        let mut torn = block;
        torn[crate::format::RECORD_AT + 3] ^= 1;
        assert!(!Superblock::block_is_valid(&torn));
        let old = Superblock { version: VERSION_RECORD - 1, ..sb }.sealed();
        assert!(!Superblock::block_is_valid(&old.to_block()), "a record below version 22");
        let none = Superblock { record: (0, 0), ..sb }.sealed();
        assert!(!Superblock::block_is_valid(&none.to_block()), "a record at block 0");
        let record = CommitRecord { generation: 5, blocks: vec![(9, 1), (10, 2)] };
        assert_eq!(CommitRecord::parse(&record.to_block()), Some(record.clone()));
        let mut bad = record.to_block();
        bad[13] ^= 1;
        assert_eq!(CommitRecord::parse(&bad), None);
    }

    /// A record pointer to no record, or a record listing a block no
    /// commit writes (a superblock, a block past the volume's end): the
    /// record does not hold (`check::record_read`), the device never
    /// asked past its end.
    #[test]
    fn a_record_that_is_not_one_does_not_hold() {
        let mut device = MemDevice::new(64);
        let with = |record: (u32, u32)| Superblock { version: VERSION_RECORD, reserved: [0, FEATURE_RECORD], record, ..Superblock::new(64, 5, 2) }.sealed();
        let holds = |device: &mut MemDevice, record: (u32, u32)| crate::check::record_read(device, &with(record));
        assert!(matches!(holds(&mut device, (64, 1)), Ok(false)), "a record past the volume's end");
        // Its check right, its bytes no record's.
        let mut junk = empty_block();
        junk[0] = 0x5a;
        device.blocks[9] = junk;
        assert!(matches!(holds(&mut device, (9, block_check(&junk))), Ok(false)), "a block that is no record");
        for listed in [SUPER_A, SUPER_B, 64] {
            // Its check what the block holds: refused for where it is.
            let check = device.blocks.get(listed as usize).map_or(0, |block| block_check(block));
            let record = CommitRecord { generation: 5, blocks: vec![(listed, check)] }.to_block();
            device.blocks[10] = record;
            assert!(matches!(holds(&mut device, (10, block_check(&record))), Ok(false)), "a record listing block {listed}");
        }
        // The same record listing a block that holds what it says: holds.
        device.blocks[11][3] = 7;
        let record = CommitRecord { generation: 5, blocks: vec![(11, block_check(&device.blocks[11]))] }.to_block();
        device.blocks[10] = record;
        assert!(matches!(holds(&mut device, (10, block_check(&record))), Ok(true)));
    }

    /// The live slot's root a block that never reads - a bad sector, not
    /// damage (taajfs-fallback-1): neither the mount nor fsck passes the
    /// slot over for it (a device error says nothing of what was written,
    /// and the next commit would make an older tree the volume's for
    /// good). fsck says the live tree cannot be read from its root and
    /// offers no fallback; a repair refuses, saying the device did not
    /// give the root (not that the other slot is unsound: it was not
    /// tried), and writes nothing.
    #[test]
    fn a_live_root_that_never_reads_is_not_rolled_back() {
        struct Bad(MemDevice, u32);
        impl BlockDevice for Bad {
            fn read_block(&mut self, number: u32, buffer: &mut Block) -> core::result::Result<(), DeviceError> {
                if number == self.1 {
                    return Err(DeviceError::new("a bad sector"));
                }
                self.0.read_block(number, buffer)
            }
            fn write_block(&mut self, number: u32, buffer: &Block) -> core::result::Result<(), DeviceError> {
                self.0.write_block(number, buffer)
            }
            fn flush(&mut self) -> core::result::Result<(), DeviceError> {
                self.0.flush()
            }
        }
        let (device, newer, sb) = two_slots(false);
        let bad = || Bad(MemDevice { blocks: device.blocks.clone(), writes_left: None }, sb.root_dir);
        assert!(Volume::mount(bad()).is_err(), "a device error passed the slot over");
        let mut checked = bad();
        let (slots, live, said) = crate::check::slots_why(&mut checked).unwrap();
        assert_eq!((slots[live].number, said), (newer, None));
        let report = crate::check::check(&mut checked).unwrap();
        assert_eq!(report.slots[report.live].number, newer);
        assert_eq!((report.fallen_back, report.fallback), (None, None));
        assert!(report.problems.iter().any(|p| p.kind == crate::check::Kind::Root), "{:?}", report.problems.iter().map(|p| &p.what).collect::<Vec<_>>());
        let Err((back, why)) = crate::check::repair(bad()) else { panic!("repaired") };
        assert!(why.starts_with("the device did not give the live root ("), "{why}");
        assert!(why.ends_with("): not repaired") && !why.contains("not sound"), "{why}");
        assert!(back.0.blocks == device.blocks, "a refused repair wrote");
    }

    fn served() -> Volume<MemDevice> {
        let mut v = fresh_big();
        v.allow_times().unwrap();
        v.allow_free_map().unwrap();
        v.allow_checksums().unwrap();
        v
    }

    #[test]
    fn an_unchecked_volume_keeps_nothing() {
        let mut v = fresh();
        v.put("a", b"one").unwrap();
        v.lookup("a").unwrap();
        v.lookup("a").unwrap();
        assert_eq!(v.names.lock().count, 0, "a pointer with no check names a block, not its bytes");
    }

    #[test]
    fn a_name_looked_up_twice_is_found_from_the_cache_the_second_time() {
        let mut v = served();
        v.make_directory("d").unwrap();
        v.put("d/a", b"one").unwrap();
        v.lookup("d/a").unwrap();
        let (hits, misses) = v.name_cache_counts();
        let found = v.lookup("d/a").unwrap();
        assert_eq!(found.size, 3);
        let (hits2, misses2) = v.name_cache_counts();
        assert_eq!(misses2, misses, "the second lookup read a directory");
        assert!(hits2 >= hits + 2, "both names, d and a, from the cache ({hits} -> {hits2})");
    }

    #[test]
    fn the_cache_never_answers_for_a_directory_as_it_was() {
        let mut v = served();
        v.make_directory("d").unwrap();
        v.put("d/a", b"one").unwrap();
        assert!(matches!(v.lookup("d/b"), Err(Error::NotFound)));
        assert_eq!(v.lookup("d/a").unwrap().size, 3);
        // Each change makes the directory new blocks; each answer after
        // it is the new one, absent names that now exist included.
        v.put("d/b", b"twotwo").unwrap();
        assert_eq!(v.lookup("d/b").unwrap().size, 6, "a name cached as absent, made since");
        v.put("d/a", b"longer one").unwrap();
        assert_eq!(v.lookup("d/a").unwrap().size, 10, "a file rewritten");
        v.rename("d/a", "d/c").unwrap();
        assert!(matches!(v.lookup("d/a"), Err(Error::NotFound)), "a name moved away");
        assert_eq!(v.lookup("d/c").unwrap().size, 10);
        v.delete("d/b").unwrap();
        assert!(matches!(v.lookup("d/b"), Err(Error::NotFound)), "a name removed");
        // And what reached the disk agrees.
        let mut v = remount(v);
        assert_eq!(v.lookup("d/c").unwrap().size, 10);
        assert!(matches!(v.lookup("d/a"), Err(Error::NotFound)));
        assert!(matches!(v.lookup("d/b"), Err(Error::NotFound)));
    }

    #[test]
    fn held_changes_are_seen_and_a_lost_group_leaves_no_answer_behind() {
        let mut v = served();
        v.put("a", b"one").unwrap();
        assert_eq!(v.lookup("a").unwrap().size, 3);
        v.hold();
        v.put("a", b"held change").unwrap();
        v.put("b", b"new").unwrap();
        assert_eq!(v.lookup("a").unwrap().size, 11, "a held change seen before its commit");
        assert_eq!(v.lookup("b").unwrap().size, 3);
        v.commit_held().unwrap();
        assert_eq!(v.lookup("a").unwrap().size, 11);
        let mut v = remount(v);
        assert_eq!(v.lookup("b").unwrap().size, 3);
    }

    #[test]
    fn a_block_freed_forgets_every_answer() {
        let mut v = served();
        v.make_directory("d").unwrap();
        for n in 0..20 {
            v.put(&format!("d/f{n}"), b"x").unwrap();
        }
        for n in 0..20 {
            v.lookup(&format!("d/f{n}")).unwrap();
        }
        let before: Vec<Ptr> = v.names.lock().dirs.keys().copied().collect();
        assert!(!before.is_empty());
        // A removal frees blocks: nothing kept by pointer before it may
        // outlive it (what the removal looked up after is the new tree's).
        v.delete("d/f0").unwrap();
        for first in &before {
            assert!(!v.names.lock().dirs.contains_key(first), "an answer kept under {first:?} across a block freed");
        }
        assert!(matches!(v.lookup("d/f0"), Err(Error::NotFound)));
        assert_eq!(v.lookup("d/f1").unwrap().size, 1);
    }

    #[test]
    fn a_roll_back_is_answered_from_the_tree_rolled_back_to() {
        let mut v = served();
        v.put("a", b"before").unwrap();
        v.snapshot("s").unwrap();
        v.put("a", b"after, longer").unwrap();
        v.put("b", b"only after").unwrap();
        assert_eq!(v.lookup("a").unwrap().size, 13);
        assert_eq!(v.lookup("b").unwrap().size, 10);
        v.roll_back("s").unwrap();
        assert_eq!(v.lookup("a").unwrap().size, 6);
        assert!(matches!(v.lookup("b"), Err(Error::NotFound)));
    }

    /// The second read of one version of a directory keeps all its
    /// names if the name looked for is there - a reader's look - and only
    /// its own answer if not: most misses are a create's look, and the
    /// directory changes next, dropping them all (j115-6: each 0 B file
    /// made paid a parse of the whole chain).
    #[test]
    fn a_second_read_keeps_every_name_only_when_it_finds_its_name() {
        let mut v = served();
        v.make_directory("d").unwrap();
        for n in 0..5 {
            v.put(&format!("d/f{n}"), b"x").unwrap();
        }
        let d = v.lookup("d").unwrap();
        assert!(v.hashed_index((d.inode, d.check)).unwrap().is_none(), "one chain, not buckets");
        v.lookup("d/f0").unwrap();
        let kept = v.names.lock().count;
        assert!(matches!(v.lookup("d/absent"), Err(Error::NotFound)));
        assert_eq!(v.names.lock().count, kept + 1, "a miss keeps its own answer, nothing more");
        v.lookup("d/f1").unwrap();
        assert!(v.names.lock().count >= kept + 5, "a second read that finds its name keeps the chain's");
        let (_, misses) = v.name_cache_counts();
        assert_eq!(v.lookup("d/f4").unwrap().size, 1);
        assert_eq!(v.name_cache_counts().1, misses, "answered from the names kept");
    }

    #[test]
    fn the_cache_is_bounded() {
        let mut v = served();
        v.make_directory("d").unwrap();
        v.put("d/a", b"x").unwrap();
        for n in 0..(NAME_CACHE_MAX + 10) {
            let _ = v.lookup(&format!("d/absent{n}"));
            assert!(v.names.lock().count <= NAME_CACHE_MAX);
        }
        assert_eq!(v.lookup("d/a").unwrap().size, 1);
    }


    #[test]
    fn metadata_kept_is_never_older_than_the_file() {
        let mut v = served();
        v.make_directory("d").unwrap();
        v.put("d/a", b"one").unwrap();
        assert_eq!(v.metadata("d/a").unwrap().size, 3);
        let (_, misses) = v.name_cache_counts();
        assert_eq!(v.metadata("d/a").unwrap().size, 3);
        assert_eq!(v.name_cache_counts().1, misses, "the second metadata read a block");
        v.set_mode("d/a", 0o600).unwrap();
        assert_eq!(v.metadata("d/a").unwrap().mode, 0o600, "a mode changed");
        v.set_owner("d/a", 7, 8).unwrap();
        let meta = v.metadata("d/a").unwrap();
        assert_eq!((meta.owner, meta.group), (7, 8), "an owner changed");
        v.put("d/a", b"longer one").unwrap();
        assert_eq!(v.metadata("d/a").unwrap().size, 10, "a file rewritten");
        v.set_mode("d", 0o700).unwrap();
        assert_eq!(v.metadata("d").unwrap().mode, 0o700, "a directory's mode changed");
        let mut v = remount(v);
        let meta = v.metadata("d/a").unwrap();
        assert_eq!((meta.size, meta.mode, meta.owner), (10, 0o600, 7));
    }


    #[test]
    fn a_commit_elsewhere_keeps_what_an_unchanged_directory_answered() {
        let mut v = served();
        v.make_directory("one").unwrap();
        v.make_directory("two").unwrap();
        for n in 0..10 {
            v.put(&format!("one/f{n}"), b"x").unwrap();
        }
        // The second miss in a directory keeps every name of its chain.
        v.lookup("one/f0").unwrap();
        v.lookup("one/f1").unwrap();
        let (_, misses) = v.name_cache_counts();
        for n in 2..10 {
            v.lookup(&format!("one/f{n}")).unwrap();
        }
        assert_eq!(v.name_cache_counts().1, misses, "the chain's other names were read again");
        // A change in `two` rewrites the root, not `one`.
        v.put("two/g", b"y").unwrap();
        let (_, misses) = v.name_cache_counts();
        for n in 0..10 {
            assert_eq!(v.lookup(&format!("one/f{n}")).unwrap().size, 1);
        }
        assert!(v.name_cache_counts().1 <= misses + 1, "`one` is unchanged: at most the new root is read");
    }


    /// Random changes and lookups against a plain map of what should be
    /// there: every answer, cached or read, the map's (J115's cache).
    #[test]
    fn random_changes_never_see_a_stale_answer() {
        let mut v = served();
        let mut model: BTreeMap<String, usize> = BTreeMap::new();
        let mut seed: u64 = 0x5eed_1157;
        let mut next = |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        for dir in ["a", "b", "c"] {
            v.make_directory(dir).unwrap();
        }
        let name = |d: u64, f: u64| format!("{}/f{f}", ["a", "b", "c"][d as usize]);
        let mut held = false;
        for step in 0..3000 {
            let path = name(next(3), next(40));
            match next(10) {
                0..=2 => {
                    let size = next(300) as usize;
                    v.put(&path, &vec![7u8; size]).unwrap();
                    model.insert(path, size);
                }
                3 => {
                    let removed = v.delete(&path);
                    assert_eq!(removed.is_ok(), model.remove(&path).is_some(), "step {step}: delete {path}");
                }
                4 => {
                    let to = name(next(3), next(40));
                    if model.contains_key(&path) && !model.contains_key(&to) && to != path {
                        v.rename(&path, &to).unwrap();
                        let size = model.remove(&path).unwrap();
                        model.insert(to, size);
                    }
                }
                5 if !held => {
                    v.hold();
                    held = true;
                }
                6 if held => {
                    v.commit_held().unwrap();
                    held = false;
                }
                7 if !held && next(20) == 0 => v = remount(v),
                _ => {}
            }
            // Look at a few names each step: cached and not.
            for _ in 0..3 {
                let look = name(next(3), next(40));
                match (v.lookup(&look), model.get(&look)) {
                    (Ok(found), Some(&size)) => assert_eq!(found.size as usize, size, "step {step}: {look}'s size"),
                    (Err(Error::NotFound), None) => {}
                    (got, want) => panic!("step {step}: {look}: {got:?}, the model says {want:?}"),
                }
                if let Some(&size) = model.get(&look) {
                    assert_eq!(v.metadata(&look).unwrap().size as usize, size, "step {step}: {look}'s metadata");
                }
            }
        }
        let (hits, misses) = v.name_cache_counts();
        assert!(hits > misses, "the cache was hardly used: {hits} hits, {misses} misses");
    }

    // ---- J115: sums made once ---------------------------------------------

    /// Every block written kept, the latest of each number; and every
    /// superblock written, with the sum of its free map's index as it
    /// was when that superblock was written.
    struct Recording {
        inner: MemDevice,
        latest: BTreeMap<u32, Block>,
        supers: Vec<(Superblock, Option<u32>)>,
    }

    impl BlockDevice for Recording {
        fn read_block(&mut self, number: u32, buffer: &mut Block) -> core::result::Result<(), DeviceError> {
            self.inner.read_block(number, buffer)
        }
        fn write_block(&mut self, number: u32, buffer: &Block) -> core::result::Result<(), DeviceError> {
            if number == SUPER_A || number == SUPER_B {
                let sb = Superblock::parse(&buffer[..]);
                let index = self.latest.get(&sb.free_map()).map(|block| block_check(block));
                self.supers.push((sb, index));
            }
            self.latest.insert(number, *buffer);
            self.inner.write_block(number, buffer)
        }
        fn flush(&mut self) -> core::result::Result<(), DeviceError> {
            self.inner.flush()
        }
    }

    #[test]
    fn every_superblock_of_version_8_checks_its_free_map_even_in_the_commit_that_raises_it() {
        // The first commit raising a volume to version 8 writes its free
        // map while the superblock it replaces still says 7, so `write`
        // sums nothing; the map's check must be summed anyway (J115:
        // `written_check`), or that superblock leaves its map unchecked.
        let mut device = MemDevice::new(4096);
        format(&mut device, 4096).unwrap();
        let mut v = Volume::mount(Recording { inner: device, latest: BTreeMap::new(), supers: Vec::new() }).unwrap();
        v.allow_free_map().unwrap();
        v.put("before", &bytes(3 * BLOCK_SIZE, 1)).unwrap();
        v.allow_checksums().unwrap();
        v.put("after", &bytes(2 * BLOCK_SIZE, 2)).unwrap();
        let recording = v.into_device();
        let eights: Vec<&(Superblock, Option<u32>)> = recording.supers.iter().filter(|(sb, _)| sb.version >= VERSION_CHECKSUMS).collect();
        assert!(eights.len() >= 3, "{} superblocks of version 8", eights.len());
        for (sb, index) in eights {
            assert_ne!(sb.map_check, 0, "a superblock of version {} with its free map unchecked", sb.version);
            assert_eq!(Some(sb.map_check), *index, "its check is its index's, as written before it");
        }
    }

    // ---- held files (J29 part 2) ------------------------------------------

    /// Fills the volume with files until it is full, then removes them:
    /// every free block written over once.
    fn churn(v: &mut Volume<MemDevice>, seed: u8) {
        let mut made = 0;
        while v.put(&format!("churn{made}"), &pattern(4 * BLOCK_SIZE, seed)).is_ok() {
            made += 1;
        }
        assert!(made > 0, "the volume full already");
        for n in 0..made {
            v.delete(&format!("churn{n}")).unwrap();
        }
    }

    fn held(v: &mut Volume<MemDevice>, id: u64, len: usize) -> Vec<u8> {
        let mut out = vec![0; len];
        assert_eq!(v.read_held(id, 0, &mut out).unwrap(), len);
        out
    }

    #[test]
    fn a_held_file_reads_as_it_was_whatever_happens_to_it() {
        for make in [fresh_big as fn() -> Volume<MemDevice>, mapped, checked] {
            let mut v = make();
            let len = 40 * BLOCK_SIZE + 123;
            v.put("prog", &pattern(len, 1)).unwrap();
            let id = v.hold_file("prog").unwrap();
            assert_eq!(v.held_size(id), Some(len as u64));
            // Written over: the hold still reads the old bytes, the file
            // the new, though every free block was written since.
            v.write_at("prog", 0, &pattern(len, 2)).unwrap();
            churn(&mut v, 3);
            assert_eq!(held(&mut v, id, len), pattern(len, 1));
            assert_eq!(read(&mut v, "prog"), pattern(len, 2));
            assert!(v.holds().1 > 40, "the old blocks kept for the hold alone: {:?}", v.holds());
            // Cut, removed, replaced by a rename: the same.
            v.truncate("prog", 10).unwrap();
            v.delete("prog").unwrap();
            v.put("new", &pattern(len, 4)).unwrap();
            v.rename("new", "prog").unwrap();
            churn(&mut v, 5);
            assert_eq!(held(&mut v, id, len), pattern(len, 1));
            // A second hold of the new file, and the first let go: its
            // blocks are free again, and given out; the second's are not.
            let second = v.hold_file("prog").unwrap();
            let free = v.free_blocks();
            v.release_hold(id);
            assert!(v.free_blocks() > free + 40, "the first hold's blocks free again");
            assert!(v.read_held(id, 0, &mut [0; 1]).is_err(), "no such hold");
            v.write_at("prog", 0, &pattern(len, 6)).unwrap();
            churn(&mut v, 7);
            assert_eq!(held(&mut v, second, len), pattern(len, 4));
            v.release_hold(second);
            assert_eq!(v.holds(), (0, 0));
            churn(&mut v, 8);
            assert_eq!(read(&mut v, "prog"), pattern(len, 6));
            let mut device = v.into_device();
            assert!(crate::check::check(&mut device).unwrap().is_clean());
        }
    }

    #[test]
    fn a_hold_made_in_a_group_keeps_what_the_group_had_written() {
        for make in [fresh_big as fn() -> Volume<MemDevice>, checked] {
            let mut v = make();
            let len = 9 * BLOCK_SIZE;
            v.put("p", &pattern(len, 1)).unwrap();
            // Held while changes are held, not committed: the version
            // held is the group's - blocks never committed - and the next
            // change in the group replaces them.
            v.hold();
            v.write_at("p", 0, &pattern(len, 2)).unwrap();
            let id = v.hold_file("p").unwrap();
            v.write_at("p", 0, &pattern(len, 3)).unwrap();
            v.commit_held().unwrap();
            churn(&mut v, 4);
            assert_eq!(held(&mut v, id, len), pattern(len, 2));
            assert_eq!(read(&mut v, "p"), pattern(len, 3));
            v.release_hold(id);
            churn(&mut v, 5);
            let mut device = v.into_device();
            assert!(crate::check::check(&mut device).unwrap().is_clean());
        }
    }

    #[test]
    fn blocks_kept_for_a_hold_are_free_on_the_disk() {
        let mut v = checked();
        let len = 20 * BLOCK_SIZE;
        v.put("prog", &pattern(len, 1)).unwrap();
        let id = v.hold_file("prog").unwrap();
        v.write_at("prog", 0, &pattern(len, 2)).unwrap();
        v.put("other", b"a commit after the one that freed them").unwrap();
        let kept = v.holds().1 as u32;
        assert!(kept >= 20);
        let free = v.free_blocks();
        // The machine stops with the hold still there: nothing of it is
        // on the disk - its blocks are free, and the volume is clean.
        let mut device = v.into_device();
        assert!(crate::check::check(&mut device).unwrap().is_clean());
        let mut v = Volume::mount(device).unwrap();
        assert_eq!(v.free_blocks(), free + kept);
        assert_eq!(v.holds(), (0, 0));
        assert!(v.read_held(id, 0, &mut [0; 1]).is_err());
        assert_eq!(read(&mut v, "prog"), pattern(len, 2));
    }

    /// k88-restart-1: the file service started again holds a file again
    /// for the paged objects its last process made - only if the tree
    /// still has that version. One written over or removed meanwhile is
    /// not held, whatever its blocks hold now.
    #[test]
    fn a_version_is_held_again_after_a_restart_only_while_the_tree_has_it() {
        let mut v = checked();
        let len = 10 * BLOCK_SIZE;
        for name in ["same", "changed", "gone", "cut"] {
            v.put(name, &pattern(len, 1)).unwrap();
        }
        let ids = ["same", "changed", "gone", "cut"].map(|name| v.hold_file(name).unwrap());
        let versions = ids.map(|id| v.held_version(id).unwrap());
        assert_eq!(versions[0].size, len as u64);
        assert_ne!(versions[0], versions[1], "two files, two versions");
        assert_eq!(v.held_version(999), None);
        // Held again unchanged: the same version.
        let again = v.hold_file("same").unwrap();
        assert_eq!(v.held_version(again), Some(versions[0]));
        v.release_hold(again);
        // Its metadata alone changed - its inode written anew, its bytes
        // where they were: the same version.
        let inode = v.lookup("same").unwrap().inode;
        v.set_mode("same", 0o700).unwrap();
        v.set_times("same", Some(1234), Some(5678)).unwrap();
        assert_ne!(v.lookup("same").unwrap().inode, inode, "the inode written anew");
        v.write_at("changed", 3, b"x").unwrap();
        v.delete("gone").unwrap();
        v.truncate("cut", len as u64 - 1).unwrap();
        v.put("other", b"a commit after them").unwrap();
        // The service ends with its holds: a new one mounts the volume.
        let device = v.into_device();
        let mut v = Volume::mount(device).unwrap();
        assert_eq!(v.holds(), (0, 0));
        let same = v.hold_version("same", versions[0]).unwrap().expect("still that version: held again");
        assert_eq!(held(&mut v, same, len), pattern(len, 1));
        assert_eq!(v.hold_version("changed", versions[1]).unwrap(), None, "written over: another version");
        assert!(v.hold_version("gone", versions[2]).is_err(), "removed: not there");
        assert_eq!(v.hold_version("cut", versions[3]).unwrap(), None, "cut: another version");
        assert_eq!(v.hold_version("changed", versions[0]).unwrap(), None, "another file's version");
        assert_eq!(v.holds().0, 1, "only the one held again: a version that does not agree is let go");
        // Held again, its blocks are kept as any hold's.
        v.write_at("same", 0, &pattern(len, 3)).unwrap();
        churn(&mut v, 4);
        assert_eq!(held(&mut v, same, len), pattern(len, 1));
        v.release_hold(same);
        assert_eq!(v.holds(), (0, 0));
        let mut device = v.into_device();
        assert!(crate::check::check(&mut device).unwrap().is_clean());
        // Its bytes, as the file service keeps them.
        assert_eq!(HeldVersion::from_bytes(&versions[1].to_bytes()), Some(versions[1]));
        assert_eq!(HeldVersion::from_bytes(&[0; 15]), None);
        assert_eq!(HeldVersion::from_bytes(&[0; 17]), None);
    }

    #[test]
    fn two_holds_of_one_version_keep_it_until_both_go() {
        let mut v = checked();
        let len = 12 * BLOCK_SIZE;
        v.put("prog", &pattern(len, 1)).unwrap();
        let (one, two) = (v.hold_file("prog").unwrap(), v.hold_file("prog").unwrap());
        v.write_at("prog", 0, &pattern(len, 2)).unwrap();
        churn(&mut v, 3);
        // The first let go: the blocks the second reaches stay kept.
        v.release_hold(one);
        assert!(v.holds().1 >= 12, "the second hold's blocks let go with the first: {:?}", v.holds());
        churn(&mut v, 4);
        assert_eq!(held(&mut v, two, len), pattern(len, 1));
        v.release_hold(two);
        assert_eq!(v.holds(), (0, 0));
        let mut device = v.into_device();
        assert!(crate::check::check(&mut device).unwrap().is_clean());
    }

    #[test]
    fn nothing_is_made_smaller_while_a_file_is_held() {
        let mut v = checked();
        v.put("prog", &pattern(3 * BLOCK_SIZE, 1)).unwrap();
        let total = v.superblock().total_blocks;
        let id = v.hold_file("prog").unwrap();
        assert!(matches!(v.resize(total - 64), Err(Error::Held)));
        v.release_hold(id);
        v.resize(total - 64).unwrap();
        assert!(v.hold_file("").is_err(), "the root is no file");
    }

    // ---- j78-cache-1: View, reads through &self ------------------------

    /// The volume on `v`'s disk again, through a block cache: the device a
    /// `View` reads through (`BlockDevice::SHARED`).
    fn cached(v: Volume<MemDevice>, shards: usize) -> Volume<Cache<MemDevice>> {
        let depths = v.depths;
        let mut v = Volume::mount(Cache::with_shards(v.into_device(), 256, 128, shards)).unwrap();
        v.depths = depths;
        v
    }

    /// Every path under `dir`, directories first.
    fn every_path<D: BlockDevice>(v: &mut Volume<D>, dir: &str, out: &mut Vec<String>) {
        for file in v.list_in(dir).unwrap() {
            out.push(file.path.clone());
            if file.kind == TYPE_DIR {
                every_path(v, &file.path, out);
            }
        }
    }

    /// What one path reads as, through the volume: its entry, metadata,
    /// listing or bytes - as text, to compare.
    fn read_through_volume<D: BlockDevice>(v: &mut Volume<D>, path: &str) -> String {
        let file = v.lookup(path);
        let bytes = match &file {
            Ok(file) if file.kind == TYPE_DIR => format!("{:?}", v.list_in(path)),
            Ok(file) => format!("{:?}", v.read_all(file)),
            Err(_) => String::new(),
        };
        format!("{file:?} {:?} {bytes}", v.metadata(path))
    }

    /// The same, through a view.
    fn read_through_view<D: BlockDevice>(view: &View<'_, D>, path: &str) -> String {
        let file = view.lookup(path);
        let bytes = match &file {
            Ok(file) if file.kind == TYPE_DIR => format!("{:?}", view.list_in(path)),
            Ok(_) => format!("{:?}", view.read_all(path)),
            Err(_) => String::new(),
        };
        format!("{file:?} {:?} {bytes}", view.metadata(path))
    }

    /// The design's step 1 test: every read through a `View` of the tree
    /// the volume reads as gives what the volume gives - files, an index
    /// block's big file, a hard link, a symbolic link, the snapshots' and
    /// the indexes' directories, names that are not there.
    #[test]
    fn a_view_reads_what_the_volume_reads() {
        for shards in [1, 4] {
            let mut v = cached(with_copies(), shards);
            v.symlink("d/ln", b"../big").unwrap();
            let mut paths = vec![String::new(), String::from("nothing"), String::from("d/nothing"), String::from("big/under")];
            every_path(&mut v, "", &mut paths);
            assert!(paths.len() > 40, "{paths:?}");
            let seen: Vec<String> = {
                let view = v.view();
                paths.iter().map(|path| read_through_view(&view, path)).collect()
            };
            for (path, seen) in paths.iter().zip(&seen) {
                assert_eq!(*seen, read_through_volume(&mut v, path), "{shards} shards: {path:?} reads otherwise through a view");
            }
            // A file through the view piece by piece, as a reader serves
            // READ_AT.
            let view = v.view();
            let big = view.lookup("big").unwrap();
            let mut piece = vec![0u8; 5000];
            assert_eq!(view.read_at(&big, 3 * BLOCK_SIZE as u64 + 7, &mut piece).unwrap(), 5000);
            assert_eq!(piece, bytes(30 * BLOCK_SIZE + 5, 7)[3 * BLOCK_SIZE + 7..3 * BLOCK_SIZE + 5007]);
        }
    }

    /// While changes are held, the committed tree's blocks are not given
    /// out again: a view of it and a view of the held tree read at once,
    /// each its own tree. And a held file (`hold_file`) reads as it was
    /// through a view after the file is written over and removed.
    #[test]
    fn a_view_of_a_tree_reads_that_tree_through_later_changes() {
        let mut v = cached(with_copies(), 4);
        let committed = v.view().root();
        let id = v.hold_file("d/f5").unwrap();
        v.hold();
        v.put("d/f3", b"held, not committed").unwrap();
        v.delete("d/f4").unwrap();
        v.put("new", &bytes(9000, 3)).unwrap();
        {
            let (old, held) = (v.view_at(committed), v.view());
            assert_ne!(old.root(), held.root());
            assert_eq!(old.read_all("d/f3").unwrap(), bytes(103, 3));
            assert_eq!((old.metadata("d/f3").unwrap().size, held.metadata("d/f3").unwrap().size), (103, 19));
            assert_eq!((old.list_in("d").unwrap().len(), held.list_in("d").unwrap().len()), (40, 39));
            assert_eq!(held.read_all("d/f3").unwrap(), b"held, not committed");
            assert_eq!(old.read_all("d/f4").unwrap(), bytes(104, 4));
            assert!(matches!(held.lookup("d/f4"), Err(Error::NotFound)));
            assert!(matches!(old.lookup("new"), Err(Error::NotFound)));
            assert_eq!(held.read_all("new").unwrap(), bytes(9000, 3));
        }
        v.commit_held().unwrap();
        for round in 0..20u8 {
            v.put("d/f5", &bytes(3000 + usize::from(round), round)).unwrap();
        }
        v.delete("d/f5").unwrap();
        let mut held = vec![0u8; 105];
        assert_eq!(v.view().read_held(id, 0, &mut held).unwrap(), 105);
        assert_eq!(held, bytes(105, 5));
        v.release_hold(id);
        assert!(v.view().read_held(id, 0, &mut held).is_err());
    }

    /// A metadata block found bad by a view's read is read from its copy
    /// and mended, as the volume's reads mend (j116-mend-1): held in the
    /// cache, and on the disk at the next flush.
    #[test]
    fn a_views_read_mends_a_bad_block_from_its_copy() {
        let mut v = with_copies();
        let total = v.superblock().total_blocks;
        let inode = v.lookup("d/f9").unwrap().inode;
        flip(&mut v, inode);
        let mut v = cached(v, 4);
        assert_eq!(v.view().read_all("d/f9").unwrap(), bytes(109, 9));
        assert_eq!(v.mended_on_reads(), 1);
        v.flush().unwrap();
        let device = v.into_device().into_device();
        assert_eq!(device.blocks[inode as usize], device.blocks[copy_of(total, inode) as usize], "mended on the disk");
    }

    /// j78-cache-2: a view - how readers come - before the locks' yield
    /// hook is set is refused (sync.rs's rule): readers waiting without
    /// it spin out whole time slices.
    #[test]
    #[should_panic(expected = "a View before taajfs::sync::set_yield")]
    fn a_view_before_the_yield_hook_is_refused() {
        let v = cached(fresh(), 1);
        crate::sync::NO_HOOK.with(|none| none.set(true));
        let _ = v.view();
    }

    /// j78-cache-2: a device without shared reads, taken as `&mut` for
    /// one read, is given back however the read ends - a panic too: else
    /// every read after one caught would find it taken and panic.
    #[test]
    fn a_device_taken_for_a_read_that_panics_is_given_back() {
        let cell = DevCell::new(MemDevice::new(4));
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cell.with_mut(|_| panic!("the read failed"))));
        assert!(caught.is_err());
        let mut block = empty_block();
        cell.read_block(1, &mut block).expect("the device given back");
        // Still one taking at a time.
        let inside = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cell.with_mut(|_| cell.with_mut(|_| ()))));
        assert!(inside.is_err(), "a read inside a read let in");
        cell.read_block(2, &mut block).expect("given back after that panic too");
    }

    /// Readers on four threads, each through its own views, beside a
    /// writer that changes the files over and over through the write
    /// lock (`&mut`): every file read whole as one of its versions, never
    /// a mix, and each reader sees the versions in order.
    #[test]
    fn readers_through_views_beside_a_writer() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, RwLock};
        const FILES: usize = 12;
        // Version `round` of file `n`: its length and every byte say both.
        let version = |n: usize, round: usize| -> Vec<u8> {
            let len = 50 + (n * 977 + round * 1301) % 9000;
            let mut bytes = bytes(len, (n * 7 + round) as u8);
            bytes[..8].copy_from_slice(&(round as u64).to_le_bytes());
            bytes
        };
        let mut v = cached(fresh(), 1);
        v.make_directory("d").unwrap();
        for n in 0..FILES {
            v.put(&format!("d/f{n}"), &version(n, 0)).unwrap();
        }
        let volume = Arc::new(RwLock::new(v));
        let done = Arc::new(AtomicBool::new(false));
        let mut readers = Vec::new();
        for t in 0..4usize {
            let (volume, done) = (volume.clone(), done.clone());
            readers.push(std::thread::spawn(move || {
                let mut last = [0u64; FILES];
                let mut reads = 0;
                while !done.load(Ordering::Relaxed) {
                    let v = volume.read().unwrap();
                    let view = v.view();
                    assert_eq!(view.list_in("d").unwrap().len(), FILES);
                    for k in 0..FILES {
                        let n = (k + t) % FILES;
                        let data = view.read_all(&format!("d/f{n}")).unwrap();
                        let round = u64::from_le_bytes(data[..8].try_into().unwrap());
                        assert_eq!(data, version(n, round as usize), "file {n}: not one of its versions");
                        assert!(round >= last[n], "file {n} went back from version {} to {round}", last[n]);
                        last[n] = round;
                        reads += 1;
                    }
                }
                reads
            }));
        }
        let rounds = if crate::covering() { 10 } else { 60 };
        for round in 1..=rounds {
            let mut v = volume.write().unwrap();
            // Some rounds held and committed as one, as the service's
            // groups are.
            if round % 3 == 0 {
                v.hold();
            }
            for n in (0..FILES).filter(|n| (n + round) % 2 == 0) {
                v.put(&format!("d/f{n}"), &version(n, round)).unwrap();
            }
            if round % 3 == 0 {
                v.commit_held().unwrap();
            }
            drop(v);
            std::thread::yield_now();
        }
        done.store(true, Ordering::Relaxed);
        let reads: usize = readers.into_iter().map(|r| r.join().unwrap()).sum();
        assert!(reads > 0);
        let mut v = Arc::try_unwrap(volume).ok().expect("the readers are done").into_inner().unwrap();
        v.check_against_walk("readers beside a writer").unwrap();
    }
}

