//! Checking a volume whole, and repairing it (E1: fsck).
//!
//! The check reads the blocks itself, as `tfstool dump` always did, and
//! believes nothing it has not checked: both superblock slots; every
//! block of the live tree - its magic, that it is inside the volume and
//! reached once, the CRC32 its pointer carries (version 8), counts and
//! sizes that hold together, depths, loops; and the free map on the disk
//! against what the tree reaches. Each problem comes with the path it is
//! under. A `Volume` stops at the first damage it reads; this goes on
//! past it, so that one run says everything that is wrong.
//!
//! The walk (`Walker`) is the one `tfstool dump` prints from: it says
//! what it meets, in order, to whoever asks (`Event`).
//!
//! Repairing (`repair`) is ordinary copy-on-write commits through the
//! volume, nothing written over: a directory with damage under it is
//! written again without the entries that lead to the damage (their data
//! is lost - it could not be read anyway) and with what of it can still
//! be read; the free map is written again from the tree, so blocks that
//! nothing reaches - left by removing a damaged file, whose blocks could
//! not be read to be freed - are free again; and if the live tree cannot
//! be read from its root but the other slot's tree can, that one is
//! made the volume's.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use crate::device::BlockDevice;
use crate::query::Indexed;
use crate::format::{
    CommitRecord, block_check, dir_meta, DirMeta, VERSION_DIR_ATTRIBUTES, empty_block, get_pointer, get_u32, map8_chunks, map8_range, map_chunks, map_range,
    valid_buckets, Block, DirBlock, DirEntry, Inode, Superblock, BLOCK_SIZE, FIRST_DATA, HASH8_BUCKETS_MAX,
    HASH8_HEADER, HASH_HEADER, HASH_MAGIC, INDEX_BLOCKS, MAGIC,
    MAGIC_DIR8, MAP8_HEADER, MAP_HEADER, MAP_MAGIC, MAP_MAGIC8, POINTER, SUPER_A, SUPER_B, SYMLINK_MAX, TYPE_DIR,
    TYPE_FILE, TYPE_SYMLINK, TYPE_SOCKET, VERSION_SOCKETS, VERSION_CHECKSUMS, VERSION_FREE_MAP, TABLE_NAME, TYPE_LINKED, VERSION_LINKS, VERSION_ATTRIBUTES, parse_attributes, VERSION_BIG_ATTRIBUTES, big_attributes_more, parse_big_attributes,
    Attribute, INLINE_MAX, FEATURE_INLINE, VERSION_INLINE, QUOTAS_FILE, FEATURE_QUOTAS, quotas_from_bytes, FEATURE_COMPRESSION, CLUSTER_BLOCKS, marker_of, cluster_stream, INDEX_DIR, NAMES_FILE, VERSION_INDEXES, SNAPSHOTS_DIR, VERSION_SNAPSHOTS, copy_of, MAP_MAGIC9, MAP9_GROUP, map9_groups,
};
use crate::format::{is_hash8, max_blocks, max_depth, IndexWalk, Piece, MAP_CHUNKS_MAX, MAX_BLOCKS17, VERSION_BIG};
use crate::bitmap::Bitmap;
use crate::jama;
use crate::volume::{Volume, MAX_DEPTH};

/// A block's number and the CRC32 its pointer carries (0: none).
pub type Ptr = (u64, u32);

/// The most blocks one chain of directory blocks has (the volume's
/// MAX_DIR_BLOCKS): more is a loop.
const MAX_CHAIN: usize = 64;

/// What is wrong, and what repair does about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// What the entry at the path leads to cannot be read whole - a file
    /// with a damaged block, a directory whose first block is: repair
    /// removes the entry, and with it what could not be read.
    Damaged,
    /// Part of the directory at the path cannot be read - a block of its
    /// chain, a bucket: repair writes it again with the names that can.
    Directory,
    /// The directory says one size, the inode (which is right: it is the
    /// file's own) another: repair writes the inode's into the entry.
    Size(u64),
    /// Blocks the free map marks used that nothing reaches - lost, not
    /// dangerous: repair frees them.
    Leaked,
    /// A block the tree reaches that the free map says is free: the next
    /// change could be given it, and write over live data. Repair writes
    /// the map again.
    Unmarked,
    /// The free map on the disk cannot be read (a mount then walks the
    /// tree instead): repair writes one.
    Map,
    /// The live tree cannot be read from its root.
    Root,
    /// A file in the inode table (J109) whose inode says another number
    /// of names than it has: `names`. Repair writes the count.
    Links { number: u32, names: u16 },
    /// The indexes (J112) do not say what the tree has: a file missing
    /// from one, a record of a value the file has not, a name the
    /// names map lacks. Repair makes them again from the tree.
    Indexes,
    /// The copy (version 16, J116) of metadata block `0` is not what was
    /// written; the block is. Repair writes the copy again from it.
    Copy(u64),
    /// Metadata block `0` is not what was written, and its copy is: the
    /// walk read the copy. Repair writes the block again from it.
    Mend(u64),
    /// The quotas' file (version 18, J117) does not say what the tree
    /// has each owner use, or cannot be read: repair counts again.
    Quotas,
    /// An inline file (version 19) says more bytes than its inode can
    /// hold: repair cuts it to the bytes the inode has (INLINE_MAX).
    Inline,
}

/// Where a problem with the indexes is said to be: they are no path.
pub const INDEXES_PATH: &str = "(indexes)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// Where: the path of the entry or directory ("" is the root; "-"
    /// for the free map, which is no path).
    pub path: String,
    pub block: Option<u64>,
    pub what: String,
    pub kind: Kind,
}

/// What a walk meets, in order, for whoever prints it.
pub enum Event<'a> {
    /// A hashed directory's index: its block, buckets used and in all.
    HashIndex { depth: usize, block: u64, used: usize, buckets: usize, meta: Option<DirMeta> },
    /// A block of a directory (`first`: the directory's first, which on
    /// version 8 holds its metadata).
    DirBlock { depth: usize, block: u64, dir: &'a DirBlock, first: bool },
    /// An entry that is a directory, before what is in it.
    Directory { depth: usize, entry: &'a DirEntry },
    /// A file or a symbolic link, its inode as read, and how many of its
    /// blocks are holes.
    File { depth: usize, entry: &'a DirEntry, inode: &'a Inode, holes: u64 },
    /// One of the names of a file in the inode table (J109): its number.
    Linked { depth: usize, entry: &'a DirEntry },
    /// Something wrong, at the place in the walk it was met.
    Problem { depth: usize, problem: &'a Problem },
}

/// A walk of one tree, block by block, keeping count.
pub struct Walker<'d, D: BlockDevice> {
    device: &'d mut D,
    sb: Superblock,
    /// Whether data blocks are read to have their checks verified
    /// (version 8) - the whole volume read; else only the tree's own.
    pub verify_data: bool,
    reached: Bitmap,
    pub problems: Vec<Problem>,
    pub files: u64,
    pub directories: u64,
    pub links: u64,
    /// Blocks whose check was verified, and found as written.
    pub checked: u64,
    /// Pointers that carry no check (a block an older version wrote), data
    /// ones included: what a volume made a pool may not hold (fs-pool-1).
    pub unchecked: u64,
    /// The newest time an inode holds.
    pub newest: u64,
    /// Blocks whose owner is wanted (`owners`), and who it is.
    wanted: BTreeSet<u64>,
    owners: BTreeMap<u64, String>,
    /// Hard links (J109): each number named, and the paths of its names;
    /// each file in the inode table, its link count and path; the
    /// number of the table's file being walked.
    named: BTreeMap<u32, Vec<String>>,
    table: BTreeMap<u32, (u16, String)>,
    in_table: Option<u32>,
    /// Indexes (J112): the attributes of each file in the inode table,
    /// and of each file outside it that has any (by path); the files of
    /// INDEX_DIR, read whole, while one is walked (`keeping`); whether
    /// the tree has INDEX_DIR. `attributes` is the last file's.
    /// (With a regular file's size and time: what an index of a file's
    /// own fields holds it by. Its names are `named`.)
    numbered: BTreeMap<u32, (Vec<Attribute>, Option<(u64, u64)>)>,
    loose: Vec<(String, Vec<Attribute>, Option<(u64, u64)>)>,
    index_files: Vec<(String, Vec<u8>)>,
    keeping: Option<Vec<u8>>,
    has_indexes: bool,
    attributes: Vec<Attribute>,
    /// How many blocks the last file's attribute list took (`layout`):
    /// what its quota is charged for them.
    attribute_blocks: u64,
    /// Snapshots (J114): the trees in the snapshots' directory, found
    /// while the live tree is walked, to walk after it; and, while one
    /// is walked, the blocks it reached - a block it shares with the
    /// live tree is no fault, one it reaches twice itself is.
    snapshots: Vec<(String, Ptr)>,
    tree: Option<Bitmap>,
    /// Quotas (version 18, J117): what each owner's files in the live
    /// tree use, blocks and files, as `Inode::charge` says; and the
    /// quotas' file's bytes, read as an index's are.
    usage: BTreeMap<u32, (u64, u64)>,
    quota_file: Option<Vec<u8>>,
    /// Whether metadata blocks have copies (version 16): each read
    /// through `read_meta`, its copy read too, and reached.
    copies: bool,
}

/// A path under `directory`.
fn join(directory: &str, name: &str) -> String {
    if directory.is_empty() { name.to_string() } else { format!("{directory}/{name}") }
}

impl<'d, D: BlockDevice> Walker<'d, D> {
    pub fn new(device: &'d mut D, sb: Superblock) -> Walker<'d, D> {
        Walker {
            device,
            reached: Bitmap::new(sb.total_blocks),
            sb,
            verify_data: true,
            problems: Vec::new(),
            files: 0,
            directories: 0,
            links: 0,
            checked: 0,
            unchecked: 0,
            newest: 0,
            wanted: BTreeSet::new(),
            owners: BTreeMap::new(),
            named: BTreeMap::new(),
            table: BTreeMap::new(),
            in_table: None,
            numbered: BTreeMap::new(),
            loose: Vec::new(),
            index_files: Vec::new(),
            keeping: None,
            has_indexes: false,
            attributes: Vec::new(),
            attribute_blocks: 0,
            snapshots: Vec::new(),
            tree: None,
            usage: BTreeMap::new(),
            quota_file: None,
            copies: sb.copies(),
        }
    }

    /// How many blocks the tree reaches.
    pub fn reached_count(&self) -> u64 {
        self.reached.count()
    }

    /// The device the walk reads.
    pub fn device(&mut self) -> &mut D {
        self.device
    }

    /// Whether the walk so far reached block `number`.
    pub fn is_reached(&self, number: u64) -> bool {
        self.reached.get(number) == Some(true)
    }

    /// Whether the volume may hold sockets' nodes (version 25).
    fn sockets(&self) -> bool {
        self.sb.version >= VERSION_SOCKETS
    }

    fn eight(&self) -> bool {
        self.sb.version >= VERSION_CHECKSUMS
    }

    fn problem(&mut self, depth: usize, path: &str, block: Option<u64>, what: String, kind: Kind, visit: &mut dyn FnMut(Event)) {
        let problem = Problem { path: path.to_string(), block, what, kind };
        visit(Event::Problem { depth, problem: &problem });
        self.problems.push(problem);
    }

    /// A block read through its pointer: inside the volume, readable,
    /// and - with a check - what was written.
    fn read(&mut self, (number, check): Ptr) -> core::result::Result<Block, String> {
        if number < FIRST_DATA || number >= self.sb.total_blocks {
            return Err(format!("block {number} is outside the volume"));
        }
        let mut block = empty_block();
        if check == 0 {
            self.unchecked += 1;
            self.device.read_block(number, &mut block).map_err(|e| format!("block {number} cannot be read: {e}"))?;
            return Ok(block);
        }
        // Through the device's check (fs-pool-1): a pool reads another side
        // when one does not match; a plain device sums the block as this
        // did.
        let good = self.device.read_checked_block(number, &mut block, check).map_err(|e| format!("block {number} cannot be read: {e}"))?;
        if !good {
            return Err(format!("block {number} is not what was written (its checksum does not match)"));
        }
        self.checked += 1;
        Ok(block)
    }

    /// A metadata block read through its pointer (`read`) - and, on a
    /// volume of version 16, its copy too: reached, and compared with
    /// the check. One of the two not what was written, the other whole,
    /// is a problem repair mends (`Kind::Copy`, `Kind::Mend`), and the
    /// walk goes on with the whole one. Each copy is read once, though
    /// the snapshots share blocks.
    fn read_meta(&mut self, (number, check): Ptr, path: &str) -> core::result::Result<Block, String> {
        let primary = self.read((number, check));
        let total = self.sb.total_blocks;
        if !self.copies || check == 0 || !(FIRST_DATA..total).contains(&number) {
            return primary;
        }
        let copy = copy_of(total, number);
        let seen = self.is_reached(copy);
        self.reached.set(copy, true);
        if let Some(tree) = &mut self.tree {
            tree.set(copy, true);
        }
        if seen && primary.is_ok() {
            return primary;
        }
        let mut block = empty_block();
        let copy_good = self.device.read_block(copy, &mut block).is_ok() && block_check(&block) == check;
        match primary {
            Ok(primary) => {
                if !copy_good {
                    self.problems.push(Problem { path: path.to_string(), block: Some(copy), what: format!("the copy of block {number}, block {copy}, is not what was written"), kind: Kind::Copy(number) });
                }
                Ok(primary)
            }
            Err(why) if copy_good => {
                if !seen {
                    self.problems.push(Problem { path: path.to_string(), block: Some(number), what: format!("{why}; its copy, block {copy}, is - read from it"), kind: Kind::Mend(number) });
                }
                self.checked += 1;
                Ok(block)
            }
            Err(why) => Err(format!("{why}, and so is its copy, block {copy}")),
        }
    }

    /// Marks block `number` reached by `path`; false if it was already -
    /// by another file, or another directory.
    fn mark(&mut self, number: u64, path: &str) -> bool {
        if self.wanted.contains(&number) {
            self.owners.entry(number).or_insert_with(|| path.to_string());
        }
        let first = self.reached.set(number, true);
        match &mut self.tree {
            Some(tree) => tree.set(number, true),
            None => first,
        }
    }

    /// Walks the tree whose root directory starts at `root`. False if
    /// its root cannot be read at all (a `Kind::Root` problem).
    pub fn walk(&mut self, root: Ptr, visit: &mut dyn FnMut(Event)) -> bool {
        let before = self.problems.len();
        if self.directory(root, "", 0, visit) {
            self.check_indexes(visit);
            self.check_links(visit);
            self.walk_snapshots();
            return true;
        }
        // The root's own damage is the root's: no entry to remove.
        for problem in &mut self.problems[before..] {
            if problem.path.is_empty() && problem.kind == Kind::Damaged {
                problem.kind = Kind::Root;
            }
        }
        false
    }

    /// Each snapshot (J114), as a tree of its own: its blocks reached, and
    /// checked as the live tree's are - but not counted as the volume's
    /// files, and not walked for `visit` (a listing is of the live tree).
    /// What is wrong in one is one problem, the snapshot's: a snapshot is
    /// read only, so repair cannot mend it, and deletes it.
    fn walk_snapshots(&mut self) {
        let snapshots = core::mem::take(&mut self.snapshots);
        let counts = (self.files, self.directories, self.links);
        for (name, root) in snapshots {
            self.tree = Some(Bitmap::new(self.sb.total_blocks));
            (self.has_indexes, self.attributes) = (false, Vec::new());
            let before = self.problems.len();
            if self.directory(root, "", 0, &mut |_| {}) {
                self.check_indexes(&mut |_| {});
                self.check_links(&mut |_| {});
            }
            // (A root that could not be read leaves what it had begun.)
            (self.named, self.table, self.numbered, self.loose, self.index_files) = Default::default();
            // (A copy to mend is mended in place, snapshot or not.)
            let (mendable, found): (Vec<Problem>, Vec<Problem>) = self.problems.drain(before..).partition(|p| matches!(p.kind, Kind::Copy(_) | Kind::Mend(_)));
            self.problems.extend(mendable);
            if let Some(first) = found.first() {
                let more = if found.len() > 1 { format!(", and {} more", found.len() - 1) } else { String::new() };
                self.problems.push(Problem {
                    path: format!("{SNAPSHOTS_DIR}/{name}"),
                    block: first.block,
                    // (A writable clone, snap-2, has its entry here too,
                    // under its name with the DEL byte first.)
                    what: match name.strip_prefix('\x7f') {
                        Some(clone) => format!("the clone {clone:?} is damaged: {}: {}{more}", display(&first.path), first.what),
                        None => format!("the snapshot {name:?} is damaged: {}: {}{more}", display(&first.path), first.what),
                    },
                    kind: Kind::Damaged,
                });
            }
        }
        self.tree = None;
        (self.files, self.directories, self.links) = counts;
    }

    /// The directory at `first`, `path`, and all under it. False if it
    /// cannot be read at all - a Damaged problem, for its entry to go.
    fn directory(&mut self, first: Ptr, path: &str, depth: usize, visit: &mut dyn FnMut(Event)) -> bool {
        if depth > MAX_DEPTH {
            self.problem(depth, path, None, format!("directories nest deeper than {MAX_DEPTH}"), Kind::Damaged, visit);
            return false;
        }
        let block = match self.read_meta(first, path) {
            Ok(block) => block,
            Err(why) => {
                self.problem(depth, path, Some(first.0), format!("its first block: {why}"), Kind::Damaged, visit);
                return false;
            }
        };
        self.dir_attributes(&block, path, depth, visit);
        let magic = get_u32(&block, 0);
        // (A JAH9 index, version 26, is a JAH8 one but for where it
        // names the directory's attribute block.)
        let eight = is_hash8(magic, self.sb.version);
        if magic != HASH_MAGIC && !eight {
            return self.chain(first, Some(block), path, depth, true, visit);
        }
        let count = get_u32(&block, 4) as usize;
        let fits = if eight {
            self.eight() && count <= HASH8_BUCKETS_MAX
        } else {
            self.sb.version >= VERSION_FREE_MAP
        };
        if !fits || !valid_buckets(count) {
            self.problem(depth, path, Some(first.0), format!("block {} is a hashed index of {count} buckets, which this volume cannot hold", first.0), Kind::Damaged, visit);
            return false;
        }
        if !self.mark(first.0, path) {
            self.problem(depth, path, Some(first.0), format!("directory block {} is reached twice: a loop, or two names for one directory", first.0), Kind::Damaged, visit);
            return false;
        }
        let buckets: Vec<Ptr> = (0..count)
            .map(|b| match eight {
                true => get_pointer(&block, HASH8_HEADER + POINTER * b, self.sb.version).unwrap_or((u64::from(u32::MAX), 0)),
                false => (u64::from(get_u32(&block, HASH_HEADER + 4 * b)), 0),
            })
            .collect();
        let used = buckets.iter().filter(|b| b.0 != 0).count();
        visit(Event::HashIndex { depth, block: first.0, used, buckets: count, meta: dir_meta(&block, self.sb.version) });
        for bucket in buckets.into_iter().filter(|b| b.0 != 0) {
            self.chain(bucket, None, path, depth, false, visit);
        }
        true
    }

    /// A directory's attribute block (version 23), named by its first
    /// block `first`: read through its check, of its kind, and its own.
    /// What is wrong is the directory's (Kind::Directory): repair writes
    /// it again without the attributes that cannot be read, its names
    /// kept - not the directory removed, as a file whose attribute block
    /// is damaged is, which would lose all under it.
    fn dir_attributes(&mut self, first: &Block, path: &str, depth: usize, visit: &mut dyn FnMut(Event)) {
        let Some(DirMeta { attributes: (number, check), .. }) = dir_meta(first, self.sb.version) else { return };
        if number == 0 {
            return;
        }
        let (at, why) = if self.sb.version < VERSION_DIR_ATTRIBUTES {
            (number, format!("it names attribute block {number}, which a directory on a volume of version {} cannot have", self.sb.version))
        } else {
            match self.attribute_list((number, check), path) {
                Ok(_) => return,
                Err((at, why)) => (at.unwrap_or(number), why),
            }
        };
        self.problem(depth, path, Some(at), why, Kind::Directory, visit);
    }

    /// An attribute list from its first block (a file's, version 10; a
    /// directory's, 23): each of its blocks in the volume, read through
    /// its check, of its kind and its own (marked) - the first, and from
    /// version 24 those a big one names, bytes of the list. Its
    /// attributes and how many blocks they take; or the block that is
    /// wrong, and why.
    fn attribute_list(&mut self, (number, check): Ptr, path: &str) -> core::result::Result<(Vec<Attribute>, u64), (Option<u64>, String)> {
        let block = self.attribute_block((number, check), path)?;
        let Some(more) = big_attributes_more(&block, self.sb.version) else {
            let list = parse_attributes(&block).map_err(|why| (Some(number), format!("its attribute block: {why}")))?;
            return Ok((list, 1));
        };
        if self.sb.version < VERSION_BIG_ATTRIBUTES {
            return Err((Some(number), format!("its attribute block {number} is a big list, which a volume of version {} cannot have", self.sb.version)));
        }
        let more = more.map_err(|why| (Some(number), format!("its attribute block: {why}")))?;
        let mut blocks = Vec::with_capacity(more.len());
        for &pointer in &more {
            blocks.push(self.attribute_block(pointer, path)?);
        }
        let list = parse_big_attributes(&block, &blocks, self.sb.version).map_err(|why| (Some(number), format!("its attribute block: {why}")))?;
        Ok((list, 1 + more.len() as u64))
    }

    /// One block of an attribute list: in the volume, read through its
    /// check, and no other's.
    fn attribute_block(&mut self, (number, check): Ptr, path: &str) -> core::result::Result<Block, (Option<u64>, String)> {
        if number < FIRST_DATA || number >= self.sb.total_blocks {
            return Err((Some(number), format!("its attribute block, {number}, is outside the volume")));
        }
        let block = self.read_meta((number, check), path).map_err(|why| (Some(number), format!("its attribute block: {why}")))?;
        if !self.mark(number, path) {
            return Err((Some(number), format!("its attribute block {number} is another's too")));
        }
        Ok(block)
    }

    /// One chain of directory blocks from `start` - a plain directory
    /// (`whole`: then its first block failing is the directory's), or a
    /// bucket - and the entries in it. False if not even its first block
    /// can be read.
    fn chain(&mut self, start: Ptr, read: Option<Block>, path: &str, depth: usize, whole: bool, visit: &mut dyn FnMut(Event)) -> bool {
        let mut read = read;
        let mut next = start;
        let mut blocks = 0;
        while next.0 != 0 {
            let first = blocks == 0;
            blocks += 1;
            // A failure at the directory's own first block: it is gone
            // whole. Anywhere after: the names from there on.
            let kind = if first && whole { Kind::Damaged } else { Kind::Directory };
            let lost = if kind == Kind::Damaged { "" } else { "; the names in it and after it are lost" };
            if blocks > MAX_CHAIN {
                self.problem(depth, path, Some(next.0), format!("directory chain loops: more than {MAX_CHAIN} blocks{lost}"), kind, visit);
                return !first;
            }
            let block = match read.take() {
                Some(block) => block,
                None => match self.read_meta(next, path) {
                    Ok(block) => block,
                    Err(why) => {
                        self.problem(depth, path, Some(next.0), format!("{why}{lost}"), kind, visit);
                        return !(first && whole);
                    }
                },
            };
            let dir = DirBlock::parse(&block, self.sb.version);
            if dir.magic != MAGIC && !(dir.magic == MAGIC_DIR8 && self.eight()) {
                self.problem(depth, path, Some(next.0), format!("block {} is not a directory block{lost}", next.0), kind, visit);
                return !(first && whole);
            }
            if !self.mark(next.0, path) {
                self.problem(depth, path, Some(next.0), format!("directory block {} is reached twice: a loop, or two names for one directory{lost}", next.0), kind, visit);
                return !(first && whole);
            }
            visit(Event::DirBlock { depth, block: next.0, dir: &dir, first: first && whole });
            for entry in dir.entries.iter().filter(|e| e.inode != 0) {
                self.entry(entry, path, depth, visit);
            }
            next = (dir.next, dir.next_check);
        }
        true
    }

    fn entry(&mut self, entry: &DirEntry, directory: &str, depth: usize, visit: &mut dyn FnMut(Event)) {
        let path = join(directory, &entry.name_lossy());
        let at = depth + 1;
        let links = self.sb.version >= VERSION_LINKS;
        let indexes = self.sb.version >= VERSION_INDEXES;
        let snapshots = self.sb.version >= VERSION_SNAPSHOTS && self.tree.is_none();
        // A snapshot (J114): walked once the live tree has been.
        if snapshots && directory == SNAPSHOTS_DIR {
            if entry.kind != TYPE_DIR {
                self.problem(at, &path, Some(entry.inode), "the snapshots' directory holds what is not a tree".into(), Kind::Damaged, visit);
                return;
            }
            visit(Event::Directory { depth, entry });
            self.snapshots.push((entry.name_lossy(), (entry.inode, entry.check)));
            return;
        }
        // A file of the indexes (J112): read whole, to be checked once
        // the tree has been.
        if indexes && directory == INDEX_DIR {
            if entry.kind != TYPE_FILE {
                self.problem(at, &path, Some(entry.inode), "the indexes' directory holds what is not a file".into(), Kind::Damaged, visit);
                return;
            }
            self.keeping = Some(Vec::new());
            let before = self.problems.len();
            self.file(entry, &path, at, visit);
            let kept = self.keeping.take().unwrap_or_default();
            if self.problems.len() == before {
                self.index_files.push((entry.name_lossy(), kept));
            }
            return;
        }
        // The quotas' file (J117): read whole, to compare with the
        // walk's count once the tree has been.
        if directory.is_empty() && entry.is_named(QUOTAS_FILE) && self.sb.features() & FEATURE_QUOTAS != 0 && self.tree.is_none() {
            if entry.kind == TYPE_FILE {
                self.keeping = Some(Vec::new());
                let before = self.problems.len();
                self.file(entry, &path, at, visit);
                let kept = self.keeping.take().unwrap_or_default();
                if self.problems.len() == before {
                    self.quota_file = Some(kept);
                }
            }
            return;
        }
        // A file of the inode table (J109): named by its number.
        if links && directory == TABLE_NAME {
            let number = u32::from_str_radix(&entry.name_lossy(), 16).ok().filter(|&n| n != 0);
            let Some(number) = number.filter(|_| entry.kind == TYPE_FILE || entry.kind == TYPE_SYMLINK || (entry.kind == TYPE_SOCKET && self.sockets())) else {
                self.problem(at, &path, Some(entry.inode), "the inode table holds what is not a numbered file".into(), Kind::Damaged, visit);
                return;
            };
            self.in_table = Some(number);
            self.file(entry, &path, at, visit);
            self.in_table = None;
            return;
        }
        match entry.kind {
            TYPE_DIR => {
                // (The inode table is no directory of the user's, nor
                // the indexes' one.)
                let hidden = (links && path == TABLE_NAME) || (indexes && path == INDEX_DIR) || (snapshots && path == SNAPSHOTS_DIR);
                if !hidden {
                    self.directories += 1;
                }
                if indexes && path == INDEX_DIR {
                    self.has_indexes = true;
                }
                visit(Event::Directory { depth, entry });
                self.directory((entry.inode, entry.check), &path, depth + 1, visit);
            }
            TYPE_FILE => self.file(entry, &path, at, visit),
            TYPE_SYMLINK if self.eight() => self.file(entry, &path, at, visit),
            // A socket's node (version 25): an inode as a file's, empty.
            TYPE_SOCKET if self.sockets() => self.file(entry, &path, at, visit),
            TYPE_LINKED if links => {
                visit(Event::Linked { depth, entry });
                // (A number past u32 is none the inode table holds: its
                // names are hex u32s. No version-8 pointer reads as one.)
                match u32::try_from(entry.inode) {
                    Ok(number) => self.named.entry(number).or_default().push(path),
                    Err(_) => self.problem(at, &path, Some(entry.inode), "a name for a file number past what the inode table holds".into(), Kind::Damaged, visit),
                }
            }
            kind => self.problem(at, &path, Some(entry.inode), format!("an entry of a kind this volume does not hold ({kind})"), Kind::Damaged, visit),
        }
    }

    /// The indexes (J112), once the whole tree is walked: the names map
    /// says every name of every numbered file, and no other; each index
    /// holds a record for each file with its attribute, of its type, and
    /// none else. What the indexes have wrong is said once, with the
    /// first few cases: repair makes them all again.
    fn check_indexes(&mut self, visit: &mut dyn FnMut(Event)) {
        let files = core::mem::take(&mut self.index_files);
        let numbered = core::mem::take(&mut self.numbered);
        let loose = core::mem::take(&mut self.loose);
        if !self.has_indexes {
            return;
        }
        let mut wrong: Vec<String> = Vec::new();
        let mut names = None;
        let mut indexes = Vec::new();
        for (file, bytes) in &files {
            if file == NAMES_FILE {
                match crate::names::read_names(bytes) {
                    Ok(map) => names = Some(map),
                    Err(why) => wrong.push(format!("the names map: {why}")),
                }
            } else {
                // A list (version 11) or a tree (version 12), its
                // records read and checked either way.
                match crate::btree::read_index(bytes) {
                    Ok(index) => indexes.push(index),
                    Err(why) => wrong.push(format!("index {file}: {why}")),
                }
            }
        }
        match names {
            None if wrong.is_empty() => wrong.push("there is no names map".into()),
            None => {}
            Some(map) => {
                let mut have: BTreeSet<(u32, String)> = map.entries.into_iter().collect();
                for (&number, paths) in &self.named {
                    for path in paths {
                        if !have.remove(&(number, path.clone())) {
                            wrong.push(format!("the names map lacks {path}, file {number}"));
                        }
                    }
                }
                for (number, path) in have {
                    wrong.push(format!("the names map says {path} is file {number}, which it is not"));
                }
            }
        }
        for index in &indexes {
            let mut want: BTreeSet<(Vec<u8>, u32)> = BTreeSet::new();
            for (&number, (attributes, own)) in &numbered {
                let paths = self.named.get(&number).map(Vec::as_slice).unwrap_or(&[]);
                let leaves: Vec<&str> = paths.iter().map(|p| p.rsplit('/').next().unwrap_or(p)).collect();
                let file = Indexed { attributes, own: own.map(|(size, time)| (size, time, &leaves[..])) };
                for key in file.keys(&index.name, index.kind) {
                    want.insert((key, number));
                }
            }
            for (key, number) in &index.records {
                if !want.remove(&(key.clone(), *number)) {
                    wrong.push(format!("the index of {} holds file {number} by a value it has not", index.name));
                }
            }
            for (_, number) in want {
                wrong.push(format!("the index of {} lacks file {number}", index.name));
            }
            for (path, attributes, own) in &loose {
                let leaf = [path.rsplit('/').next().unwrap_or(path)];
                let file = Indexed { attributes, own: own.map(|(size, time)| (size, time, &leaf[..])) };
                if !file.keys(&index.name, index.kind).is_empty() {
                    wrong.push(format!("{path} has {}, and no number for the index of it to hold", index.name));
                }
            }
        }
        if !wrong.is_empty() {
            let more = if wrong.len() > 3 { format!("; and {} more", wrong.len() - 3) } else { String::new() };
            wrong.truncate(3);
            self.problem(0, INDEXES_PATH, None, format!("{}{more}", wrong.join("; ")), Kind::Indexes, visit);
        }
    }

    /// Hard links (J109), once the whole tree is walked: every number a
    /// name has is a file in the inode table, every file there has a
    /// name, and its inode says how many.
    fn check_links(&mut self, visit: &mut dyn FnMut(Event)) {
        let named = core::mem::take(&mut self.named);
        let table = core::mem::take(&mut self.table);
        for (number, paths) in &named {
            if !table.contains_key(number) {
                for path in paths {
                    self.problem(0, path, None, format!("a name for file {number}, which the inode table has not"), Kind::Damaged, visit);
                }
            }
        }
        for (number, (links, path)) in &table {
            match named.get(number) {
                None => self.problem(0, path, None, format!("file {number} of the inode table has no name"), Kind::Damaged, visit),
                Some(paths) if usize::from(*links) != paths.len() => {
                    let names = u16::try_from(paths.len()).unwrap_or(u16::MAX);
                    self.problem(0, path, None, format!("file {number} has {names} names, and its inode says {links}"), Kind::Links { number: *number, names }, visit);
                }
                Some(_) => {}
            }
        }
    }

    fn file(&mut self, entry: &DirEntry, path: &str, depth: usize, visit: &mut dyn FnMut(Event)) {
        let raw = match self.read_meta((entry.inode, entry.check), path) {
            Ok(raw) => raw,
            Err(why) => {
                self.problem(depth, path, Some(entry.inode), format!("its inode: {why}"), Kind::Damaged, visit);
                return;
            }
        };
        if !self.mark(entry.inode, path) {
            self.problem(depth, path, Some(entry.inode), format!("its inode, block {}, is another name's too", entry.inode), Kind::Damaged, visit);
            return;
        }
        let inode = Inode::parse(&raw, self.sb.version);
        let valid = inode.is_valid() && (!inode.is_v8() || self.eight());
        if !valid {
            visit(Event::File { depth: depth - 1, entry, inode: &inode, holes: 0 });
            self.problem(depth, path, Some(entry.inode), format!("block {} is not an inode", entry.inode), Kind::Damaged, visit);
            return;
        }
        if self.keeping.is_some() {
            // (An index is no file of the user's.)
        } else if inode.kind == TYPE_SYMLINK {
            self.links += 1;
        } else {
            self.files += 1;
        }
        self.newest = self.newest.max(inode.time);
        if let Some(number) = self.in_table {
            self.table.insert(number, (inode.links, path.to_string()));
        }
        self.attributes.clear();
        // (One block, if its list cannot be read: what the volume charges
        // for one it cannot read - `attribute_blocks`.)
        self.attribute_blocks = 1;
        let layout = self.layout(&inode, path);
        if self.keeping.is_none() && self.tree.is_none() {
            let (owner, blocks) = inode.charge(self.attribute_blocks);
            let use_ = self.usage.entry(owner).or_default();
            (use_.0, use_.1) = (use_.0 + blocks, use_.1 + 1);
        }
        if layout.is_ok() && self.sb.version >= VERSION_INDEXES {
            let attributes = core::mem::take(&mut self.attributes);
            let own = (inode.kind == TYPE_FILE).then_some((inode.size, inode.time));
            match self.in_table {
                Some(number) => {
                    self.numbered.insert(number, (attributes, own));
                }
                // (A regular file is kept by path too: an index of a
                // file's own fields must hold every one.)
                None if (!attributes.is_empty() || own.is_some()) && self.keeping.is_none() => self.loose.push((path.to_string(), attributes, own)),
                None => {}
            }
        }
        if let Some(kept) = &mut self.keeping {
            kept.truncate(inode.size as usize);
        }
        visit(Event::File { depth: depth - 1, entry, inode: &inode, holes: layout.as_ref().map_or(0, |h| *h) });
        if let Err((block, why)) = layout {
            self.problem(depth, path, block, why, Kind::Damaged, visit);
            return;
        }
        if inode.kind != entry.kind {
            let says = |kind| match kind {
                TYPE_SYMLINK => "symbolic link",
                TYPE_SOCKET => "socket",
                _ => "file",
            };
            self.problem(depth, path, Some(entry.inode), format!("the directory says a {}, its inode a {}", says(entry.kind), says(inode.kind)), Kind::Damaged, visit);
            return;
        }
        // (What its inode holds of a target or an inline file: JAI9's 4012
        // bytes where its attribute block is past u32, else JAI8's 4016.)
        let room = Inode::room8(inode.attributes.0);
        if inode.kind == TYPE_SYMLINK {
            if inode.size == 0 || inode.size > room.min(SYMLINK_MAX) as u64 || inode.block_count != 0 {
                self.problem(depth, path, Some(entry.inode), format!("a symbolic link of {} bytes and {} blocks", inode.size, inode.block_count), Kind::Damaged, visit);
                return;
            }
        } else if inode.kind == TYPE_SOCKET {
            if inode.size != 0 || inode.block_count != 0 || inode.inline.is_some() {
                self.problem(depth, path, Some(entry.inode), format!("a socket of {} bytes and {} blocks", inode.size, inode.block_count), Kind::Damaged, visit);
                return;
            }
        } else if inode.inline.is_some() {
            if inode.size > room.min(INLINE_MAX) as u64 {
                self.problem(depth, path, Some(entry.inode), format!("an inline file of {} bytes, more than its inode holds ({})", inode.size, room.min(INLINE_MAX)), Kind::Inline, visit);
                return;
            }
        } else if inode.size > inode.block_count.saturating_mul(BLOCK_SIZE as u64) {
            self.problem(depth, path, Some(entry.inode), format!("its size, {}, is past its {} blocks", inode.size, inode.block_count), Kind::Damaged, visit);
            return;
        }
        if inode.size != entry.size {
            self.problem(depth, path, Some(entry.inode), format!("inode says {}, directory says {}", inode.size, entry.size), Kind::Size(inode.size), visit);
        }
    }

    /// The index and data blocks of a file, each marked reached, checked
    /// and - `verify_data` - its data read through its check. How many
    /// holes; or the block that is wrong, and why.
    fn layout(&mut self, inode: &Inode, path: &str) -> core::result::Result<u64, (Option<u64>, String)> {
        // Its attribute block (version 10): read through its check, of
        // its kind, and its own.
        let (number, check) = inode.attributes;
        if number != 0 {
            if self.sb.version < VERSION_ATTRIBUTES {
                return Err((Some(number), format!("it names attribute block {number}, which a volume of version {} cannot have", self.sb.version)));
            }
            (self.attributes, self.attribute_blocks) = self.attribute_list((number, check), path)?;
        }
        if inode.kind == TYPE_SYMLINK {
            return Ok(0);
        }
        // An inline file (version 19): its bytes are the inode's, read
        // with it - on a volume that keeps them.
        if let Some(data) = &inode.inline {
            if self.sb.version < VERSION_INLINE || self.sb.features() & FEATURE_INLINE == 0 {
                return Err((None, format!("its bytes are in its inode, which a volume of version {} without inline files cannot have", self.sb.version)));
            }
            if let Some(kept) = &mut self.keeping {
                kept.extend_from_slice(data);
            }
            return Ok(0);
        }
        let count = inode.block_count;
        let mut data = DataWalk { compression: self.sb.features() & FEATURE_COMPRESSION != 0, ..DataWalk::default() };
        if !inode.is_v8() {
            if !inode.is_big() {
                let pointers: Vec<Ptr> = inode.blocks.iter().map(|&b| (b, 0)).collect();
                self.data_run(&mut data, &pointers, path)?;
            } else {
                if count > (inode.slots() * INDEX_BLOCKS) as u64 || inode.blocks.len() as u64 != count.div_ceil(INDEX_BLOCKS as u64) {
                    return Err((None, format!("it says it has {count} blocks, which its index cannot")));
                }
                for (i, &index) in inode.blocks.iter().enumerate() {
                    let block = self.read((index, 0)).map_err(|why| (Some(index), format!("an index block: {why}")))?;
                    if !self.mark(index, path) {
                        return Err((Some(index), format!("its index block {index} is another file's too")));
                    }
                    let here = (count - i as u64 * INDEX_BLOCKS as u64).min(INDEX_BLOCKS as u64) as usize;
                    let pointers: Vec<Ptr> = (0..here).map(|i| (u64::from(get_u32(&block, i * 4)), 0)).collect();
                    self.data_run(&mut data, &pointers, path)?;
                }
            }
        } else {
            let depth = u32::from(inode.depth);
            if inode.depth > max_depth(self.sb.version) || count > Inode::reach8(inode.depth) || inode.blocks.len() != Inode::pointers8(count, inode.depth) {
                return Err((None, format!("it says it has {count} blocks under {depth} levels of index, which its pointers cannot")));
            }
            // Down the index a block at a time (fs-pool-1): memory for
            // its depth, not for the file's pointers.
            let mut walk = IndexWalk::new(inode);
            while let Some(piece) = walk.next() {
                match piece {
                    Piece::Index { pointer, entries } => {
                        let block = self.read_meta(pointer, path).map_err(|why| (Some(pointer.0), format!("an index block: {why}")))?;
                        if !self.mark(pointer.0, path) {
                            return Err((Some(pointer.0), format!("its index block {} is another file's too", pointer.0)));
                        }
                        let pointers = (0..entries)
                            .map(|i| get_pointer(&block, i * POINTER, self.sb.version).ok_or((Some(pointer.0), format!("index block {} names a block past the volume", pointer.0))))
                            .collect::<core::result::Result<Vec<Ptr>, _>>()?;
                        walk.enter(pointers);
                    }
                    Piece::Data { pointers, .. } => self.data_run(&mut data, &pointers, path)?,
                    Piece::Hole { count, .. } => self.data_hole(&mut data, count)?,
                }
            }
        }
        // The last compressed cluster, perhaps of fewer slots.
        if !data.cluster.is_empty() {
            let cluster = core::mem::take(&mut data.cluster);
            self.cluster(data.at, &cluster)?;
        }
        Ok(data.holes)
    }

    /// A run of a file's data pointers, the next in order: each marked
    /// reached, checked and - `verify_data` - read through its check;
    /// each, compressed, a slot of its cluster.
    fn data_run(&mut self, data: &mut DataWalk, pointers: &[Ptr], path: &str) -> core::result::Result<(), (Option<u64>, String)> {
        if data.compression {
            for &pointer in pointers {
                self.data_run_cluster(data, pointer)?;
            }
        }
        for &(number, check) in pointers {
            if number == 0 && check != 0 {
                if data.compression && marker_of((number, check)).is_some() {
                    continue;
                }
                return Err((None, format!("a hole with a check, {check:#x}")));
            }
            if number == 0 {
                data.holes += 1;
                if self.keeping.is_some() {
                    self.keep_zeros(1)?;
                }
                continue;
            }
            if number < FIRST_DATA || number >= self.sb.total_blocks {
                return Err((Some(number), format!("a data block, {number}, is outside the volume")));
            }
            // (A block a snapshot shares with a tree walked before it was
            // read through its check there.)
            let read_before = self.is_reached(number);
            if !self.mark(number, path) {
                return Err((Some(number), format!("a data block, {number}, is another file's too")));
            }
            if check == 0 && self.keeping.is_none() {
                self.unchecked += 1;
            }
            if self.keeping.is_some() {
                let block = self.read((number, check)).map_err(|why| (Some(number), format!("a data block: {why}")))?;
                self.keeping.as_mut().expect("keeping").extend_from_slice(&block);
            } else if self.verify_data && check != 0 && !read_before {
                self.read((number, check)).map_err(|why| (Some(number), format!("a data block: {why}")))?;
            }
        }
        Ok(())
    }

    /// A hole of `count` blocks in a file read whole (`keeping`): damage.
    /// The files read whole - the indexes (`write_tree`, which refuses a
    /// node never written) and the quotas (`write_whole`, every block
    /// written) - are written without holes, so a hole in one is not
    /// something TaajFS wrote, and keeping its zeros would let a damaged
    /// inode that says 2^40 blocks of holes take 4 PiB of memory: what a
    /// file read whole holds is then each a block the walk reached.
    fn keep_zeros(&mut self, count: u64) -> core::result::Result<(), (Option<u64>, String)> {
        Err((None, format!("a hole of {count} blocks in a file read whole, which is written without holes")))
    }

    /// `count` data blocks under a hole of the index: holes, and - the
    /// file compressed - slots of no cluster, the whole clusters among
    /// them passed over without a slot each.
    fn data_hole(&mut self, data: &mut DataWalk, count: u64) -> core::result::Result<(), (Option<u64>, String)> {
        data.holes += count;
        if self.keeping.is_some() {
            self.keep_zeros(count)?;
        }
        if !data.compression {
            return Ok(());
        }
        let mut left = count;
        while left > 0 && !data.cluster.is_empty() {
            self.data_run_cluster(data, (0, 0))?;
            left -= 1;
        }
        let whole = left / CLUSTER_BLOCKS as u64 * CLUSTER_BLOCKS as u64;
        data.at += whole;
        for _ in whole..left {
            self.data_run_cluster(data, (0, 0))?;
        }
        Ok(())
    }

    /// One more slot of the cluster under way.
    fn data_run_cluster(&mut self, data: &mut DataWalk, pointer: Ptr) -> core::result::Result<(), (Option<u64>, String)> {
        data.cluster.push(pointer);
        if data.cluster.len() == CLUSTER_BLOCKS {
            let cluster = core::mem::take(&mut data.cluster);
            self.cluster(data.at, &cluster)?;
            data.at += CLUSTER_BLOCKS as u64;
        }
        Ok(())
    }
}

/// A walk of a file's data pointers, so far (`Walker::layout`): the
/// holes, and - the volume compressing - the slots of the cluster under
/// way and where it starts.
#[derive(Default)]
struct DataWalk {
    compression: bool,
    holes: u64,
    cluster: Vec<Ptr>,
    at: u64,
}

impl<D: BlockDevice> Walker<'_, D> {
    /// A compressed cluster (J117) among a file's data pointers, at data
    /// block `at`: CLUSTER_BLOCKS slots (the last perhaps fewer), a
    /// marker only last, after the stream's m blocks, and as many markers
    /// as the rest, each saying m; the stream decompressing, when data is
    /// verified.
    fn cluster(&mut self, at: u64, slots: &[Ptr]) -> core::result::Result<(), (Option<u64>, String)> {
        let Some(m) = slots.last().copied().and_then(marker_of) else {
            if let Some(i) = slots.iter().position(|&p| marker_of(p).is_some()) {
                return Err((None, format!("data block {} is a compressed cluster's marker, in a cluster that is not one", at + i as u64)));
            }
            return Ok(());
        };
        if m >= slots.len() || slots[..m].iter().any(|p| p.0 == 0) || slots[m..].iter().any(|&p| marker_of(p) != Some(m)) {
            return Err((None, format!("the compressed cluster at data block {at} is not of a compressed cluster's shape")));
        }
        if self.verify_data {
            let mut raw = Vec::with_capacity(m * BLOCK_SIZE);
            for &pointer in &slots[..m] {
                if pointer.0 < FIRST_DATA || pointer.0 >= self.sb.total_blocks {
                    return Err((Some(pointer.0), format!("a data block, {}, is outside the volume", pointer.0)));
                }
                let block = self.read(pointer).map_err(|why| (Some(pointer.0), format!("a compressed block: {why}")))?;
                raw.extend_from_slice(&block);
            }
            cluster_stream(&raw, slots.len()).map_err(|why| (Some(slots[0].0), why))?;
        }
        Ok(())
    }
}

/// One superblock slot, as the check found it.
#[derive(Debug, Clone, Copy)]
pub struct Slot {
    pub letter: char,
    pub number: u64,
    pub sb: Option<Superblock>,
}

/// The free map on the disk, read: the blocks it marks, its own blocks.
pub struct Map {
    pub(crate) marked: Bitmap,
    pub blocks: Vec<u64>,
    pub eight: bool,
    /// A JAMA map (version 26, `jama`): its shape.
    pub radix: Option<Radix>,
}

/// A JAMA map's shape, as `tfstool dump` tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Radix {
    /// Its root's level.
    pub height: u16,
    /// Its nodes below the root.
    pub nodes: u64,
    /// Its leaves that are not holes, and how many a volume this size has.
    pub leaves: u64,
    pub of: u64,
}

impl Map {
    /// Whether the map marks block `number` in use.
    pub fn is_marked(&self, number: u64) -> bool {
        self.marked.get(number) == Some(true)
    }

    /// The map against what `walker` reached, the superblocks and the
    /// map's own blocks: those in use that the map says are free, in
    /// order, and how many it marks that nothing reaches (lost). Page by
    /// page, so in memory and time as the used part of the volume, not
    /// its size.
    pub fn against<D: BlockDevice>(&self, walker: &Walker<'_, D>) -> (Vec<u64>, u64) {
        let mut expected = walker.reached.clone();
        for number in [SUPER_A, SUPER_B].into_iter().chain(self.blocks.iter().copied()) {
            expected.set(number, true);
        }
        let unmarked = self.marked.freed_since(&expected);
        let lost = expected.freed_since(&self.marked).len() as u64;
        (unmarked, lost)
    }
}

/// Reads the free map the superblock `sb` names (version 7 or 8),
/// through its checks.
pub fn read_map<D: BlockDevice>(device: &mut D, sb: &Superblock) -> core::result::Result<Map, String> {
    let total = sb.total_blocks;
    let read = |device: &mut D, number: u64, check: u32| -> core::result::Result<Block, String> {
        if !(FIRST_DATA..total).contains(&number) {
            return Err(format!("block {number} is outside the volume"));
        }
        let mut block = empty_block();
        // Through the device's check (fs-pool-1): a pool reads another
        // side when one does not match; a plain device sums the block.
        let good = if check == 0 {
            device.read_block(number, &mut block).map(|()| true)
        } else {
            device.read_checked_block(number, &mut block, check)
        };
        if !good.map_err(|e| format!("block {number} cannot be read: {e}"))? {
            return Err(format!("block {number} is not what was written (its checksum does not match)"));
        }
        Ok(block)
    };
    let index_number = sb.free_map();
    let index = read(device, index_number, sb.map_check)?;
    let magic = get_u32(&index, 0);
    // Version 26's radix map: every rule of its one form (`jama::read`).
    if magic == jama::MAP_MAGICA {
        if sb.version < VERSION_BIG {
            return Err(format!("block {index_number} is a radix map's root, below version 26"));
        }
        let mut marked = Bitmap::new(total);
        let mut read_all = |pointers: &[(u64, u32)]| pointers.iter().map(|&(number, check)| read(device, number, check)).collect();
        let tree = jama::read((index_number, sb.map_check), &index, total, &mut marked, &mut read_all, &|why: &'static str| why.to_string())?;
        let mut blocks: Vec<u64> = core::iter::once(index_number).chain(tree.blocks().map(|(number, _)| number)).collect();
        if sb.copies() {
            let copies: Vec<u64> = blocks.iter().map(|&number| copy_of(total, number)).collect();
            blocks.extend(copies);
        }
        let radix = Radix { height: tree.height, nodes: tree.nodes.len() as u64, leaves: tree.leaves.len() as u64, of: jama::leaves(total) };
        return Ok(Map { marked, blocks, eight: true, radix: Some(radix) });
    }
    // JAM9 reaches MAX_BLOCKS17: a bigger volume's map is JAMA.
    if total > MAX_BLOCKS17 {
        return Err(format!("block {index_number} is not a radix map's root, which a volume this size has"));
    }
    let eight = (magic == MAP_MAGIC8 || magic == MAP_MAGIC9) && sb.version >= VERSION_CHECKSUMS;
    if !eight && magic != MAP_MAGIC {
        return Err(format!("block {index_number} is not a free map's index"));
    }
    let chunks = if eight { map8_chunks(total) } else { map_chunks(total) };
    // Two levels (version 17) for a map of more chunks than an index
    // names, one otherwise.
    let two = eight && map9_groups(chunks) > 0;
    if eight && two != (magic == MAP_MAGIC9) {
        return Err(format!("block {index_number} is a free map's index of the wrong layout for a volume this size"));
    }
    // (The layout before version 8 names at most MAP_CHUNKS_MAX: a
    // volume bigger than that has none of it.)
    if !eight && chunks > MAP_CHUNKS_MAX {
        return Err(format!("block {index_number} is a free map's index of a layout too small for a volume this size"));
    }
    if get_u32(&index, 4) as usize != chunks {
        return Err(format!("its index says {} chunks; a volume this size has {chunks}", get_u32(&index, 4)));
    }
    let range = |chunk| if eight { map8_range(chunk) } else { map_range(chunk) };
    let mut marked = Bitmap::new(total);
    let header = if eight { MAP8_HEADER } else { MAP_HEADER };
    marked.read_bits(range(0), &index[header..]).map_err(|()| "it marks a block past the end".to_string())?;
    let mut blocks = vec![index_number];
    let mut groups = Vec::new();
    for group in 0..if two { map9_groups(chunks) } else { 0 } {
        let (number, check) = get_pointer(&index, 16 + POINTER * group, sb.version).unwrap_or((u64::from(u32::MAX), 0));
        groups.push(read(device, number, check)?);
        blocks.push(number);
    }
    for chunk in 1..=chunks {
        let (number, check) = if two {
            get_pointer(&groups[(chunk - 1) / MAP9_GROUP], POINTER * ((chunk - 1) % MAP9_GROUP), sb.version).unwrap_or((u64::from(u32::MAX), 0))
        } else if eight {
            get_pointer(&index, 16 + POINTER * (chunk - 1), sb.version).unwrap_or((u64::from(u32::MAX), 0))
        } else {
            (u64::from(get_u32(&index, 16 + 4 * (chunk - 1))), 0)
        };
        let block = read(device, number, check)?;
        marked.read_bits(range(chunk as u64), &block).map_err(|()| "it marks a block past the end".to_string())?;
        blocks.push(number);
    }
    // (Version 16: each with its copy.)
    if sb.copies() {
        let copies: Vec<u64> = blocks.iter().map(|&number| copy_of(total, number)).collect();
        blocks.extend(copies);
    }
    Ok(Map { marked, blocks, eight, radix: None })
}

/// What a check found.
pub struct Report {
    pub slots: [Slot; 2],
    /// Which of `slots` is live: the newest valid one.
    pub live: usize,
    pub version: u32,
    pub total: u64,
    pub problems: Vec<Problem>,
    pub files: u64,
    pub directories: u64,
    pub links: u64,
    pub checked: u64,
    /// Pointers of the live tree that carry no check, data ones included
    /// (blocks an older version wrote, `fsck --upgrade` gives them one):
    /// a volume is made a pool only with none (fs-pool-1).
    pub unchecked: u64,
    /// Blocks in use: the tree's, the superblocks, the map's own.
    pub in_use: u64,
    pub newest: u64,
    /// The blocks the live tree reaches (with the superblocks).
    pub(crate) reached: Bitmap,
    /// Whether the other slot's tree reads whole, and its root - for a
    /// live tree that cannot be read from its root.
    pub fallback: Option<usize>,
    /// Whether the volume keeps quotas (J117).
    pub quotas: bool,
    /// The newer slot, if it was passed over because its commit's record
    /// does not hold (version 22, `live_slot`): a commit cut short by a
    /// power cut - or a block it wrote damaged since, which this cannot
    /// tell apart. Not a problem: the live slot is whole; but said.
    pub passed_over: Option<usize>,
    /// Why the live slot is not `live_slot`'s pick (taajfs-fallback-1):
    /// a mount cannot read that one's root or free map (`mount_needs`),
    /// and takes this one - `fallback_words`. With it, `passed_over`
    /// (if set) was passed over for this, not for its record.
    pub fallen_back: Option<String>,
    /// Blocks the map marks used that nothing reaches and that do not
    /// read (a device error): kept out of use, as a mount keeps a bad
    /// block of a record it passed over (taajfs-fallback-1). Not a
    /// problem - the map is safe - and a repair keeps them marked; said,
    /// so an admin knows of the bad sectors.
    pub kept_out: Vec<u64>,
}

impl Report {
    pub fn is_clean(&self) -> bool {
        self.problems.is_empty()
    }

    /// `kept_out` in words, for fsck's line: leaked blocks kept out of
    /// use because they would not read - bad sectors.
    pub fn kept_out_words(&self) -> Option<String> {
        (!self.kept_out.is_empty()).then(|| format!("{} blocks marked used that nothing reaches, kept out of use because they would not read (bad sectors): {}", self.kept_out.len(), ranges(&self.kept_out)))
    }
}

/// Whether a slot's commit landed whole (version 22, j115-3): its record
/// (`CommitRecord`) is what its pointer says, was written for its
/// generation, and every block it lists holds what it says. A slot with
/// no record has nothing to show: true. (A commit of a volume that keeps
/// copies has none: see `Volume::commit_now`.) A block that cannot be
/// read, after `RECORD_TRIES` reads, counts as not holding, as a block
/// with the wrong bytes does; `record_read` says which.
pub fn record_holds<D: BlockDevice>(device: &mut D, sb: &Superblock) -> bool {
    record_read(device, sb).unwrap_or(false)
}

/// How many times `record_read` reads a block the device does not give
/// before it counts as not holding: once and three tries again. TaajFS
/// has no clock to pause between them; the disk driver's own retries and
/// timeouts (under every read) are the pause.
pub const RECORD_TRIES: u32 = 4;

/// `record_holds`, saying why a record does not: Ok(false) for a block
/// that does not hold (a checksum, a mismatch, a seal that does not
/// hold); Err (the block and the device's error) for one the device did
/// not give in `RECORD_TRIES` reads - a medium error that stays. Both
/// pass the slot over (`live_slot`): a block that never reads is no
/// better than one with the wrong bytes, and taking the slot before
/// loses one commit at most, where refusing would leave the volume - the
/// system's own - unmountable at every boot (taajfs-fallback-1). The Err
/// is for the words the mount and fsck say.
pub fn record_read<D: BlockDevice>(device: &mut D, sb: &Superblock) -> core::result::Result<bool, (u64, crate::device::DeviceError)> {
    let Some((number, check)) = sb.record() else {
        return Ok(true);
    };
    if number >= sb.total_blocks {
        return Ok(false);
    }
    let mut block = empty_block();
    let read = |device: &mut D, number: u64, block: &mut Block| {
        let mut last = None;
        for _ in 0..RECORD_TRIES {
            match device.read_block(number, block) {
                Ok(()) => return Ok(true),
                // An encrypted volume writes no record (its commits do
                // not), so neither of these two is met today; kept for
                // one that would. A seal that does not hold is the
                // wrong bytes, not a read error: no use trying again.
                Err(error) if error.what == crate::seal::SEAL_FAILED => return Ok(false),
                // A user's key not loaded: not the medium; tried the same.
                Err(error) => last = Some(error),
            }
        }
        Err((number, last.expect("RECORD_TRIES > 0")))
    };
    if !read(device, number, &mut block)? || block_check(&block) != check {
        return Ok(false);
    }
    let Some(record) = CommitRecord::parse(&block, sb.version) else {
        return Ok(false);
    };
    if !record.is_for(sb.generation) {
        return Ok(false);
    }
    for &(number, check) in record.blocks.iter() {
        if number >= sb.total_blocks || number == SUPER_A || number == SUPER_B {
            return Ok(false);
        }
        if !read(device, number, &mut block)? || block_check(&block) != check {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Which of two valid slots a mount takes: the newer whose commit landed
/// whole (`record_holds`); on a tie, slot A. If neither did - damage, not
/// a commit cut short, which leaves the slot before it whole - the newer.
/// With it, when the newer was passed over for a block of its record the
/// device did not give (`record_read`'s Err), that block and why, in
/// words: the mount and fsck say it as a fallback, and the mount keeps
/// the block out of use - a bad sector (taajfs-fallback-1).
pub fn live_slot<D: BlockDevice>(device: &mut D, a: &Superblock, b: &Superblock) -> (usize, Option<(u64, String)>) {
    let (newer, older) = if b.generation > a.generation { (1, 0) } else { (0, 1) };
    let sbs = [a, b];
    let newer_read = record_read(device, sbs[newer]);
    if newer_read == Ok(true) || !record_holds(device, sbs[older]) {
        return (newer, None);
    }
    let why = newer_read.err().map(|(number, error)| (number, format!("block {number} of its commit record cannot be read ({error}, {RECORD_TRIES} tries); it is kept out of use")));
    (older, why)
}

/// Why a slot cannot be mounted (`mount_needs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Need {
    /// Damage: a block that is not what was written (a checksum, a seal
    /// that does not hold), or that makes no sense - what a commit cut
    /// short or a disk that lied leaves. A mount takes the other slot.
    Damaged(String),
    /// A block the device did not give: an I/O error, a disk gone, a
    /// user's key not loaded. Nothing is known of what was written, and
    /// the slot is not passed over for it (the next commit would make
    /// that for good) - as `Volume::mount` passes over damage alone.
    Unread(String),
}

/// A device whose reads are watched for errors that are not damage
/// (`mount_needs`): the walk and the map's read turn every error into
/// words, and these must not be taken for damage.
struct Watched<'a, D: BlockDevice> {
    inner: &'a mut D,
    unread: Option<String>,
}

impl<D: BlockDevice> Watched<'_, D> {
    fn watch<T>(&mut self, number: u64, result: core::result::Result<T, crate::device::DeviceError>) -> core::result::Result<T, crate::device::DeviceError> {
        if let Err(error) = &result {
            // A seal that does not hold is damage, as a checksum is; so is
            // a pool's block no side may give before the mount (fs-pool-1),
            // as `Volume::mount` takes it.
            let damage = error.what == crate::seal::SEAL_FAILED || error.what == crate::pool::NO_SIDE.what;
            if !damage && self.unread.is_none() {
                self.unread = Some(format!("block {number} cannot be read: {error}"));
            }
        }
        result
    }
}

impl<D: BlockDevice> BlockDevice for Watched<'_, D> {
    fn read_block(&mut self, number: u64, buffer: &mut Block) -> core::result::Result<(), crate::device::DeviceError> {
        let result = self.inner.read_block(number, buffer);
        self.watch(number, result)
    }
    // Checked reads go to the device's own (fs-pool-1: a pool's fail over
    // to another side, as `Volume::mount`'s do); on any other device the
    // same as the defaults.
    fn read_checked_block(&mut self, number: u64, buffer: &mut Block, check: u32) -> core::result::Result<bool, crate::device::DeviceError> {
        let result = self.inner.read_checked_block(number, buffer, check);
        self.watch(number, result)
    }
    fn read_checked_blocks(&mut self, first: u64, buffer: &mut [u8], checks: &[u32]) -> core::result::Result<Option<usize>, crate::device::DeviceError> {
        // (The run's first block named: which of them did not read, the
        // device does not say.)
        let result = self.inner.read_checked_blocks(first, buffer, checks);
        self.watch(first, result)
    }
    fn write_block(&mut self, _: u64, _: &Block) -> core::result::Result<(), crate::device::DeviceError> {
        Err(crate::device::DeviceError::new("a check writes nothing"))
    }
    fn flush(&mut self) -> core::result::Result<(), crate::device::DeviceError> {
        Ok(())
    }
}

/// What a mount needs of a slot beyond its superblock and its record
/// (taajfs-fallback-1): its root's first block, read through the check
/// its superblock carries (on a volume with copies, J116, its copy will
/// do); and its free map whole - or, as a mount then makes the map again
/// from the tree, every metadata block of the tree (data blocks are not
/// read). Err: what does not read, in words, and whether it is damage or
/// a block the device did not give (`Need`). `Volume::mount` does the
/// same steps on its own reads; the tests hold the two to one answer.
pub fn mount_needs<D: BlockDevice>(device: &mut D, sb: &Superblock) -> core::result::Result<(), Need> {
    let mut watched = Watched { inner: device, unread: None };
    let result = mount_needs_on(&mut watched, sb);
    match (result, watched.unread) {
        (Ok(()), _) => Ok(()),
        (Err(_), Some(unread)) => Err(Need::Unread(unread)),
        (Err(why), None) => Err(Need::Damaged(why)),
    }
}

fn mount_needs_on<D: BlockDevice>(device: &mut D, sb: &Superblock) -> core::result::Result<(), String> {
    let root = (sb.root_dir, sb.root_check);
    let mut walker = Walker::new(device, *sb);
    walker.verify_data = false;
    walker.read_meta(root, "").map_err(|why| format!("its root's first block: {why}"))?;
    let map = if sb.free_map() == 0 {
        String::from("it keeps none on the disk")
    } else {
        match read_map(walker.device, sb) {
            Ok(_) => return Ok(()),
            Err(why) => why,
        }
    };
    let whole = walker.walk(root, &mut |_| {});
    let damage = walker.problems.iter().find(|p| matches!(p.kind, Kind::Root | Kind::Directory | Kind::Damaged));
    match (whole, damage) {
        (true, None) => Ok(()),
        (_, Some(problem)) => Err(format!("its free map does not read ({map}), and the tree to make it again from does not either: {}: {}", display(&problem.path), problem.what)),
        (false, None) => Err(format!("its free map does not read ({map}), and the tree to make it again from does not either")),
    }
}

/// Reads both superblock slots, and which is live: the newest valid
/// one whose commit landed whole (`live_slot`; on a tie, slot A, as a
/// mount takes). Err: no valid one.
pub fn slots<D: BlockDevice>(device: &mut D) -> core::result::Result<([Slot; 2], usize), String> {
    slots_why(device).map(|(slots, live, _)| (slots, live))
}

/// `slots`, and the slot a mount takes as a mount takes it
/// (taajfs-fallback-1): `live_slot`'s pick, unless it is damaged where a
/// mount reads (`mount_needs`, `Need::Damaged`: never for a block the
/// device did not give) and the other valid slot reads - then the
/// other, and why, in words. Both unreadable: `live_slot`'s pick, no
/// words (a mount refuses the volume; a check reports what it finds).
pub fn slots_why<D: BlockDevice>(device: &mut D) -> core::result::Result<([Slot; 2], usize, Option<String>), String> {
    slots_pick(device).map(|(slots, live, why, _)| (slots, live, why))
}

/// `slots_why`, and the block of a passed-over record that did not read
/// (`live_slot`), which a mount keeps out of use and so does a repair.
fn slots_pick<D: BlockDevice>(device: &mut D) -> core::result::Result<([Slot; 2], usize, Option<String>, Option<u64>), String> {
    let mut slots = [Slot { letter: 'A', number: SUPER_A, sb: None }, Slot { letter: 'B', number: SUPER_B, sb: None }];
    for slot in slots.iter_mut() {
        let mut block = empty_block();
        if device.read_block(slot.number, &mut block).is_ok() && Superblock::block_is_valid(&block) {
            slot.sb = Some(Superblock::parse(&block));
        }
    }
    // A slot of more blocks than this code makes or mounts (version 26
    // may say up to MAX_BLOCKS26; `max_blocks` is what its maps reach
    // here): refused, as a mount refuses it (BadSize) - its walk would
    // need a map of that many bits.
    for sb in slots.iter().filter_map(|slot| slot.sb) {
        if sb.total_blocks > max_blocks(sb.version) {
            return Err(format!("a volume of {} blocks, more than this code mounts or checks ({})", sb.total_blocks, max_blocks(sb.version)));
        }
    }
    let live = match (slots[0].sb, slots[1].sb) {
        (Some(a), Some(b)) => live_slot(device, &a, &b),
        (Some(_), None) => return Ok((slots, 0, None, None)),
        (None, Some(_)) => return Ok((slots, 1, None, None)),
        (None, None) => return Err("no valid superblock in either slot".to_string()),
    };
    // Passed over for a record block that does not read: said as a
    // fallback, as the mount says it (`Volume::open`).
    let (live, unread) = live;
    let bad = unread.as_ref().map(|(number, _)| *number);
    let unread = unread.map(|(_, why)| {
        let (taken, passed) = (slots[live].sb.expect("valid"), slots[1 - live].sb.expect("valid"));
        fallback_words(slots[live].letter, taken.generation, slots[1 - live].letter, passed.generation, &why)
    });
    let other = 1 - live;
    let (taken, passed) = (slots[live].sb.expect("valid"), slots[other].sb.expect("valid"));
    // Damage alone passes a slot over: a block the device did not give
    // (`Need::Unread`) says nothing of what was written.
    let Err(Need::Damaged(why)) = mount_needs(device, &taken) else {
        return Ok((slots, live, unread, bad));
    };
    if mount_needs(device, &passed).is_err() {
        return Ok((slots, live, unread, bad));
    }
    let said = fallback_words(slots[other].letter, passed.generation, slots[live].letter, taken.generation, &why);
    Ok((slots, other, Some(said), None))
}

/// What a mount that fell back says (fs's console, fsck's line): the
/// slot taken, the slot passed over, and why.
pub fn fallback_words(taken: char, taken_generation: u64, passed: char, passed_generation: u64, why: &str) -> String {
    let lost = if passed_generation > taken_generation { format!(" - what slot {passed}'s commit changed is lost,") } else { String::from(" -") };
    format!("slot {taken} (generation {taken_generation}) taken, not slot {passed} (generation {passed_generation}): {why}{lost} and the next commit writes over slot {passed}")
}

/// Checks the volume on `device`: everything the live tree reaches, and
/// the free map. Err: it cannot be checked at all (no valid superblock).
pub fn check<D: BlockDevice>(device: &mut D) -> core::result::Result<Report, String> {
    let (slots, live, fallen_back, bad) = slots_pick(device)?;
    let sb = slots[live].sb.expect("the live slot is valid");
    let mut walker = Walker::new(device, sb);
    let whole = walker.walk((sb.root_dir, sb.root_check), &mut |_| {});
    let mut problems = core::mem::take(&mut walker.problems);
    let (files, directories, links, checked, unchecked, newest) = (walker.files, walker.directories, walker.links, walker.checked, walker.unchecked, walker.newest);
    let mut reached = core::mem::replace(&mut walker.reached, Bitmap::new(0));
    let quotas = sb.features() & FEATURE_QUOTAS != 0;
    // The quotas (J117) against the walk's count - unless damage hid
    // files from it: repair, removing them, counts again anyway.
    let damaged = problems.iter().any(|p| matches!(p.kind, Kind::Damaged | Kind::Directory | Kind::Root));
    if quotas && whole && !damaged {
        let stored = walker.quota_file.take().map(|bytes| quotas_from_bytes(&bytes));
        let what = match stored {
            None => Some("the quotas' file is missing or cannot be read".to_string()),
            Some(None) => Some("the quotas' file is not one".to_string()),
            Some(Some(stored)) => {
                let mut wrong = Vec::new();
                let owners: BTreeSet<u32> = stored.keys().chain(walker.usage.keys()).copied().collect();
                for owner in owners {
                    let said = stored.get(&owner).map_or((0, 0), |q| (q.blocks, q.files));
                    let counted = walker.usage.get(&owner).copied().unwrap_or((0, 0));
                    if said != counted {
                        wrong.push(format!("owner {owner} uses {} blocks and {} files, the file says {} and {}", counted.0, counted.1, said.0, said.1));
                    }
                }
                (!wrong.is_empty()).then(|| wrong.join("; "))
            }
        };
        if let Some(what) = what {
            problems.push(Problem { path: QUOTAS_FILE.into(), block: None, what, kind: Kind::Quotas });
        }
    }
    reached.set(SUPER_A, true);
    reached.set(SUPER_B, true);
    // The live commit's record (version 22): the map keeps it used.
    if let Some((record, _)) = sb.record() {
        reached.set(record, true);
    }
    // A block of the passed-over record that did not read: kept out of
    // use, as the mount keeps it - reached, so a repair keeps it marked.
    let mut kept_out: Vec<u64> = bad.filter(|&number| number < sb.total_blocks).into_iter().collect();
    for &number in &kept_out {
        reached.set(number, true);
    }
    let mut in_use = reached.count();

    // The free map against the tree.
    if sb.free_map() != 0 {
        match read_map(device, &sb) {
            Err(why) => problems.push(Problem { path: "-".into(), block: Some(sb.free_map()), what: format!("the free map cannot be read: {why}"), kind: Kind::Map }),
            Ok(map) if whole => {
                in_use += map.blocks.len() as u64;
                let mut expected = reached.clone();
                for &number in &map.blocks {
                    expected.set(number, true);
                }
                // Compared page by page: those either has in use only.
                let mut leaked = expected.freed_since(&map.marked);
                let unmarked: BTreeSet<u64> = map.marked.freed_since(&expected).into_iter().collect();
                // Damage hides what is under it: its blocks are not
                // reached, and are not lost but the damage's own - and
                // repair, writing the map again, frees them anyway.
                let damaged = problems.iter().any(|p| matches!(p.kind, Kind::Damaged | Kind::Directory));
                // Those that do not read: bad sectors, kept out of use
                // (taajfs-fallback-1) - reached, so a repair keeps them,
                // damage elsewhere or not.
                let mut block = empty_block();
                leaked.retain(|&number| match device.read_block(number, &mut block) {
                    Err(error) if error.what != crate::seal::SEAL_FAILED && error.what != crate::seal::KEY_ABSENT => {
                        kept_out.push(number);
                        reached.set(number, true);
                        false
                    }
                    _ => true,
                });
                if !leaked.is_empty() && !damaged {
                    problems.push(Problem {
                        path: "-".into(),
                        block: leaked.first().copied(),
                        what: format!("{} blocks marked used that nothing reaches (lost): {}", leaked.len(), ranges(&leaked)),
                        kind: Kind::Leaked,
                    });
                }
                if !unmarked.is_empty() {
                    // Who has them: walked again, asking.
                    let mut again = Walker::new(device, sb);
                    again.verify_data = false;
                    again.wanted = unmarked.clone();
                    again.walk((sb.root_dir, sb.root_check), &mut |_| {});
                    for number in unmarked {
                        let path = again.owners.get(&number).cloned().unwrap_or_default();
                        problems.push(Problem { path, block: Some(number), what: format!("block {number} is in use, and the free map says it is free"), kind: Kind::Unmarked });
                    }
                }
            }
            Ok(map) => in_use += map.blocks.len() as u64,
        }
    }

    // A live tree that cannot be read from its root: is the other one
    // sound?
    let mut fallback = None;
    // (Not for a root the device did not give: that is no damage, and a
    // repair would make the older tree the volume's for good.)
    if !whole && !matches!(mount_needs(device, &sb), Err(Need::Unread(_))) {
        let other = 1 - live;
        if let Some(other_sb) = slots[other].sb {
            let mut walker = Walker::new(device, other_sb);
            let sound = walker.walk((other_sb.root_dir, other_sb.root_check), &mut |_| {})
                && walker.problems.iter().all(|p| matches!(p.kind, Kind::Size(_)));
            if sound {
                fallback = Some(other);
            }
        }
    }
    Ok(Report {
        slots,
        live,
        version: sb.version,
        total: sb.total_blocks,
        problems,
        files,
        directories,
        links,
        checked,
        unchecked,
        in_use,
        newest,
        reached,
        fallback,
        quotas,
        passed_over: match (slots[0].sb, slots[1].sb) {
            _ if fallen_back.is_some() => Some(1 - live),
            (Some(a), Some(b)) => Some(if b.generation > a.generation { 1 } else { 0 }).filter(|&newer| newer != live),
            _ => None,
        },
        fallen_back,
        kept_out,
    })
}

/// Block numbers as ranges: "3-7, 12, 40-41", the first few.
fn ranges(numbers: &[u64]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < numbers.len() && out.len() < 8 {
        let start = numbers[i];
        let mut end = start;
        while i + 1 < numbers.len() && numbers[i + 1] == end + 1 {
            i += 1;
            end += 1;
        }
        out.push(if start == end { format!("{start}") } else { format!("{start}-{end}") });
        i += 1;
    }
    let more = if i < numbers.len() { ", ..." } else { "" };
    format!("{}{more}", out.join(", "))
}

/// Repairs the volume on `device` (see the module's notes), and checks
/// it again. Returns the device, what was done (one line each), and the
/// check after. Err: it could not be repaired. What earlier rounds did
/// stays done - blocks mended from their copies, a round's commit, the
/// commit that made a fallen-back slot the volume's - each a whole
/// commit or a mend in place; the step that failed committed nothing.
pub fn repair<D: BlockDevice>(mut device: D) -> core::result::Result<(D, Vec<String>, Report), (D, String)> {
    let mut done = Vec::new();
    for _round in 0..3 {
        let report = match check(&mut device) {
            Ok(report) => report,
            Err(why) => return Err((device, why)),
        };
        // A mount takes the older slot (taajfs-fallback-1): asked to
        // repair, its tree is made the volume's by a commit, which goes
        // over the slot passed over - the next mount needs no fallback.
        if let Some(why) = &report.fallen_back {
            let slot = report.slots[report.live];
            let sb = slot.sb.expect("the live slot is valid");
            let mut volume = match Volume::open_for_repair(device, slot.number, &report.reached, report.newest) {
                Ok(volume) => volume,
                Err((device, error)) => return Err((device, format!("cannot open the volume to repair it: {error}"))),
            };
            volume.kept_out = report.kept_out.iter().copied().collect();
            let result = volume.finish_repair();
            device = volume.into_device();
            if let Err(error) = result {
                return Err((device, format!("taking slot {}'s tree: {error}", slot.letter)));
            }
            done.push(format!("{why}: slot {}'s tree (generation {}) is the volume's now", slot.letter, sb.generation));
            continue;
        }
        if report.is_clean() {
            return Ok((device, done, report));
        }
        // A metadata block or its copy (version 16) not what was written,
        // the other whole: written again from it, in place - the bytes
        // its pointer's check already says, so nothing that points to it
        // changes, and a power cut while writing leaves the other whole.
        let mut mended = false;
        for problem in &report.problems {
            let (from, to) = match problem.kind {
                Kind::Copy(number) => (number, copy_of(report.total, number)),
                Kind::Mend(number) => (copy_of(report.total, number), number),
                _ => continue,
            };
            let mut block = empty_block();
            if let Err(error) = device.read_block(from, &mut block).and_then(|()| device.write_block(to, &block)) {
                return Err((device, format!("mending block {to} from block {from}: {error}")));
            }
            done.push(format!("{}: wrote block {to} again from block {from}, its copy: {}", display(&problem.path), problem.what));
            mended = true;
        }
        if mended {
            if let Err(error) = device.flush() {
                return Err((device, format!("mending: {error}")));
            }
            continue;
        }
        // The live tree unreadable at its root: the other slot's, if it
        // reads whole, becomes the volume's.
        if report.problems.iter().any(|p| p.kind == Kind::Root) {
            let Some(other) = report.fallback else {
                // A root the device did not give: the other slot was not
                // tried (`check` gives no fallback then) - nothing is
                // known of it, and the live tree may read next time.
                let live = report.slots[report.live].sb.expect("the live slot is valid");
                if let Err(Need::Unread(what)) = mount_needs(&mut device, &live) {
                    return Err((device, format!("the device did not give the live root ({what}): not repaired")));
                }
                return Err((device, "the live tree cannot be read from its root, and the other slot's is not sound either: not repaired".into()));
            };
            let slot = report.slots[other];
            let sb = slot.sb.expect("a sound slot is valid");
            let reached = {
                let mut walker = Walker::new(&mut device, sb);
                walker.verify_data = false;
                walker.walk((sb.root_dir, sb.root_check), &mut |_| {});
                core::mem::replace(&mut walker.reached, Bitmap::new(0))
            };
            let mut volume = match Volume::open_for_repair(device, slot.number, &reached, report.newest) {
                Ok(volume) => volume,
                Err((device, error)) => return Err((device, format!("cannot open the volume to repair it: {error}"))),
            };
            let result = volume.finish_repair();
            device = volume.into_device();
            if let Err(error) = result {
                return Err((device, format!("taking slot {}'s tree: {error}", slot.letter)));
            }
            done.push(format!(
                "the live tree cannot be read from its root: slot {}'s tree (generation {}) is the volume's now - what changed after it is lost",
                slot.letter, sb.generation
            ));
            continue;
        }
        // Each directory to write again: by depth, shallowest first, so
        // the way down to a deeper one reads whole by the time it is
        // written.
        let mut fixes: BTreeMap<(usize, String), (Vec<Vec<u8>>, Vec<(Vec<u8>, u64)>)> = BTreeMap::new();
        let parent = |path: &str| -> (String, Vec<u8>) {
            match path.rfind('/') {
                Some(at) => (path[..at].to_string(), path.as_bytes()[at + 1..].to_vec()),
                None => (String::new(), path.as_bytes().to_vec()),
            }
        };
        let depth_of = |path: &str| if path.is_empty() { 0 } else { path.split('/').count() };
        for problem in &report.problems {
            match problem.kind {
                Kind::Damaged => {
                    let (directory, name) = parent(&problem.path);
                    // (A snapshot is read only: it cannot be mended.)
                    let snapshot = directory == SNAPSHOTS_DIR;
                    fixes.entry((depth_of(&directory), directory)).or_default().0.push(name);
                    match snapshot {
                        true => done.push(format!("deleted it: {} - a snapshot cannot be mended", problem.what)),
                        false => done.push(format!("removed {}: {} - its data is lost", problem.path, problem.what)),
                    }
                }
                Kind::Directory => {
                    fixes.entry((depth_of(&problem.path), problem.path.clone())).or_default();
                    done.push(format!("wrote {} again with what of it can be read: {}", display(&problem.path), problem.what));
                }
                Kind::Size(size) => {
                    let (directory, name) = parent(&problem.path);
                    fixes.entry((depth_of(&directory), directory)).or_default().1.push((name, size));
                    done.push(format!("{}: the directory now says the inode's size, {size}", problem.path));
                }
                Kind::Leaked | Kind::Unmarked | Kind::Map | Kind::Root | Kind::Links { .. } | Kind::Indexes | Kind::Copy(_) | Kind::Mend(_) | Kind::Quotas | Kind::Inline => {}
            }
        }
        // A directory that goes with its parent needs no repair of its own.
        let removed: Vec<String> = report.problems.iter().filter(|p| p.kind == Kind::Damaged).map(|p| p.path.clone()).collect();
        fixes.retain(|(_, path), _| !removed.iter().any(|gone| path == gone || path.starts_with(&format!("{gone}/"))));

        let mut volume = match Volume::open_for_repair(device, report.slots[report.live].number, &report.reached, report.newest) {
            Ok(volume) => volume,
            Err((device, error)) => return Err((device, format!("cannot open the volume to repair it: {error}"))),
        };
        // Bad sectors stay kept out in the map this repair writes.
        volume.kept_out = report.kept_out.iter().copied().collect();
        let mut failed = None;
        for ((_, path), (remove, sizes)) in &fixes {
            let names: Vec<&str> = path.split('/').filter(|n| !n.is_empty()).collect();
            if let Err(error) = volume.repair_directory(&names, remove, sizes) {
                failed = Some(format!("{}: {error}", display(path)));
                break;
            }
        }
        // A link count that is not the number of names (J109) - unless
        // the file went with a damaged name, which the next round sees.
        for problem in &report.problems {
            if let (Kind::Links { number, names }, None) = (problem.kind, &failed) {
                if removed.iter().any(|gone| problem.path == *gone) {
                    continue;
                }
                match volume.repair_links(number, names) {
                    Ok(()) => done.push(format!("{}: its inode says {names} names now, as it has", problem.path)),
                    Err(error) => failed = Some(format!("{}: {error}", problem.path)),
                }
            }
        }
        // An inline file that says more than its inode holds (version
        // 19): cut to what it has.
        for problem in report.problems.iter().filter(|p| p.kind == Kind::Inline) {
            if failed.is_some() || removed.iter().any(|gone| problem.path == *gone) {
                continue;
            }
            // (What its inode holds: JAI9's 4012 bytes where its attribute
            // block is past u32, JAI8's 4016 else.)
            let room = volume.lookup(&problem.path).and_then(|file| volume.read_inode((file.inode, file.check))).map_or(INLINE_MAX, |inode| Inode::room8(inode.attributes.0).min(INLINE_MAX));
            match volume.truncate(&problem.path, room as u64) {
                Ok(()) => done.push(format!("{}: cut to the {room} bytes its inode holds", problem.path)),
                Err(error) => failed = Some(format!("{}: {error}", problem.path)),
            }
        }
        // The indexes (J112), made again from a tree with nothing else
        // wrong in it - or the round after the one that mends it.
        let only_indexes = report.problems.iter().all(|p| matches!(p.kind, Kind::Indexes | Kind::Leaked | Kind::Unmarked | Kind::Map));
        if failed.is_none() && only_indexes && report.problems.iter().any(|p| p.kind == Kind::Indexes) {
            match volume.rebuild_indexes() {
                Ok(()) => done.push("made the indexes again from the tree".to_string()),
                Err(error) => failed = Some(format!("the indexes: {error}")),
            }
        }
        if failed.is_none() {
            match volume.finish_repair() {
                Ok(_) => {
                    if report.problems.iter().any(|p| matches!(p.kind, Kind::Leaked | Kind::Unmarked | Kind::Map)) {
                        done.push("wrote the free map again from the tree".to_string());
                    }
                }
                Err(error) => failed = Some(format!("the commit: {error}")),
            }
        }
        // The quotas (J117), counted again once the tree is sound: for a
        // count that was wrong, and after anything was removed.
        let recount = report.problems.iter().any(|p| matches!(p.kind, Kind::Quotas | Kind::Damaged | Kind::Directory));
        if failed.is_none() && recount && report.quotas {
            match volume.recount_quotas() {
                Ok(()) => done.push("counted again what each owner uses, for the quotas".to_string()),
                Err(error) => failed = Some(format!("the quotas: {error}")),
            }
        }
        device = volume.into_device();
        if let Some(why) = failed {
            return Err((device, format!("not repaired: {why}")));
        }
    }
    match check(&mut device) {
        Ok(report) => Ok((device, done, report)),
        Err(why) => Err((device, why)),
    }
}

/// The root's path, said.
fn display(path: &str) -> &str {
    if path.is_empty() { "the root" } else { path }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::MemDevice;
    use crate::format::{attribute_type, Attribute, INLINE8_BITS, TIMED_BLOCKS};
    use crate::volume::{format, format8};

    fn pattern(len: usize, seed: u8) -> Vec<u8> {
        (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
    }

    fn clock() -> u64 {
        7_000
    }

    /// A volume of 4096 blocks at `version`, with every kind of thing on
    /// it that version holds.
    fn populated(version: u32) -> Volume<MemDevice> {
        // (Room for copies from 16: a copy is half the volume away from
        // its block, past the big file's data.)
        let total = if version >= 16 { 8192 } else { 4096 };
        let mut device = MemDevice::new(total);
        format(&mut device, total).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.set_clock(clock);
        match version {
            1 => {}
            4 => v.allow_stamps().unwrap(),
            7 => v.allow_free_map().unwrap(),
            _ => v.allow_checksums().unwrap(),
        }
        v.put("small", &pattern(3 * BLOCK_SIZE + 9, 1)).unwrap();
        v.put("empty", b"").unwrap();
        if version >= 4 {
            v.make_directory("d").unwrap();
            v.make_directory("d/e").unwrap();
            v.put("d/e/deep", b"deep").unwrap();
            v.put("d/big", &pattern((TIMED_BLOCKS + 400) * BLOCK_SIZE, 2)).unwrap();
            v.make_directory("h").unwrap();
            for n in 0..400 {
                v.put(&format!("h/n{n}"), &[n as u8]).unwrap();
            }
        }
        if version >= 8 {
            v.create("holes").unwrap();
            v.write_at("holes", 100 * BLOCK_SIZE as u64, b"end").unwrap();
            v.symlink("link", b"d/e/deep").unwrap();
            v.set_mode("d", 0o700).unwrap();
        }
        if version >= 10 {
            v.set_attribute("small", Attribute::new("MAIL:from", attribute_type::STRING, b"alice")).unwrap();
            v.set_attribute("link", Attribute::new("rating", attribute_type::INT32, &5i32.to_le_bytes())).unwrap();
        }
        if version >= 11 {
            v.link("d/e/deep", "d/again").unwrap();
            v.make_index_as("MAIL:from", attribute_type::STRING, version.min(crate::format::VERSION_NAME_TREES)).unwrap();
            v.make_index_as("rating", attribute_type::INT32, version.min(crate::format::VERSION_NAME_TREES)).unwrap();
            v.set_attribute("d/again", Attribute::new("rating", attribute_type::INT32, &2i32.to_le_bytes())).unwrap();
        }
        if version >= 14 {
            v.make_index("size", attribute_type::INT64).unwrap();
            v.make_index("name", attribute_type::STRING).unwrap();
            v.put("d/later", b"made with them").unwrap();
        }
        if version >= 15 {
            // A snapshot, and the live tree changed after it: most blocks
            // shared, some the snapshot's alone.
            v.snapshot("s").unwrap();
            v.delete("d/big").unwrap();
            v.put("small", b"now small").unwrap();
            v.snapshot("t").unwrap();
        }
        if version >= 16 {
            v.allow_copies().unwrap();
        }
        if version >= 17 {
            // A name of 255 bytes, in a directory of its own.
            v.put(&format!("d/{}", "n".repeat(255)), b"a long name").unwrap();
        }
        if version >= 18 {
            // Quotas kept, and a file compressed.
            v.set_quota(0, 0, 0).unwrap();
            v.put("c", &[b'c'; 40_000]).unwrap();
            v.compress_file("c").unwrap();
        }
        if version >= 19 {
            // Files in their inodes: a new one, and one moved in.
            v.allow_inline().unwrap();
            v.put("in", b"kept in its inode").unwrap();
            v.truncate("c", 1000).unwrap();
        }
        if version >= 20 {
            // A volume id.
            v.set_volume_id(*b"every version...").unwrap();
            v.put("id", b"written with an id").unwrap();
        }
        v
    }

    fn checked(device: &mut MemDevice) -> Report {
        check(device).expect("checkable")
    }

    fn flip(device: &mut MemDevice, number: u64) {
        device.blocks[number as usize][100] ^= 0x40;
    }

    fn inode_at(device: &MemDevice, number: u64) -> Inode {
        Inode::parse(&device.blocks[number as usize], crate::format::VERSION_NEWEST)
    }

    /// The problems' paths and kinds.
    fn found(report: &Report) -> Vec<(String, Kind)> {
        report.problems.iter().map(|p| (p.path.clone(), p.kind)).collect()
    }

    fn read(v: &mut Volume<MemDevice>, path: &str) -> Vec<u8> {
        let file = v.lookup(path).unwrap();
        v.read_all(&file).unwrap()
    }

    /// Repairs, and says the volume then checks clean and mounts.
    fn repaired(device: MemDevice) -> (Volume<MemDevice>, Vec<String>) {
        let (device, done, report) = repair(device).map_err(|(_, why)| why).expect("repaired");
        assert!(report.is_clean(), "after repair: {:?}", report.problems);
        (Volume::mount(device).expect("mounts after repair"), done)
    }

    #[test]
    fn a_damaged_attribute_block_is_found_on_its_file() {
        let v = populated(10);
        let mut device = v.into_device();
        let mut v = Volume::mount(MemDevice { blocks: device.blocks.clone(), writes_left: None }).unwrap();
        let entry = v.lookup("small").unwrap();
        let number = inode_at(&device, entry.inode).attributes.0;
        assert_ne!(number, 0);
        flip(&mut device, number);
        let report = checked(&mut device);
        assert_eq!(found(&report), vec![(String::from("small"), Kind::Damaged)], "{:?}", report.problems);
    }

    #[test]
    fn a_damaged_index_is_removed_and_the_indexes_made_again() {
        let v = populated(11);
        let mut device = v.into_device();
        let before = checked(&mut device);
        // The data block of each file of the indexes, as a walk meets it.
        let sb = before.slots[before.live].sb.unwrap();
        let mut blocks = Vec::new();
        Walker::new(&mut device, sb).walk((sb.root_dir, sb.root_check), &mut |event| {
            if let Event::File { entry, inode, .. } = event {
                if inode.depth == 0 && entry.name_lossy().len() <= 5 && entry.kind == TYPE_FILE && inode.size > 0 && inode.size < 4096 && !inode.blocks.is_empty() {
                    blocks.push((entry.name_lossy(), inode.blocks[0]));
                }
            }
        });
        let names = blocks.iter().find(|(name, _)| name == NAMES_FILE).expect("the names map").1;
        flip(&mut device, names);
        let report = checked(&mut device);
        let kinds: Vec<Kind> = report.problems.iter().map(|p| p.kind).collect();
        assert!(kinds.contains(&Kind::Damaged) && kinds.contains(&Kind::Indexes), "{:?}", report.problems);
        assert_eq!(report.files, before.files, "the indexes' files are not the user's");
        let (mut v, done) = repaired(device);
        assert!(done.iter().any(|d| d == "made the indexes again from the tree"), "{done:?}");
        assert_eq!(v.query("", "rating > 0").unwrap(), ["d/again", "d/e/deep", "link"]);
        assert_eq!(v.query("d", r#"MAIL:from == "a*" || rating == 2"#).unwrap(), ["again", "e/deep"]);
    }

    /// Volumes of each of `versions`, populated, checked clean: the
    /// files and directories each report counts.
    fn versions_check_clean(versions: &[u32]) -> BTreeMap<u32, (u64, u64)> {
        let mut files = BTreeMap::new();
        for &version in versions {
            let v = populated(version);
            let used = v.superblock().total_blocks - v.free_blocks();
            let mut device = v.into_device();
            let report = checked(&mut device);
            assert!(report.is_clean(), "version {version}: {:?}", report.problems);
            assert_eq!(report.version, version);
            assert_eq!(report.in_use, used, "version {version}: the blocks in use are the volume's");
            files.insert(version, (report.files, report.directories));
        }
        files
    }

    // Every version, in two tests that run side by side (as one, it was
    // among the longest of taajfs's under coverage).
    #[test]
    fn volumes_of_later_versions_check_clean() {
        let files = versions_check_clean(&[14, 15, 16, 17, 18, 19, 20]);
        // The files counted are the live tree's: a snapshot's are not.
        assert_eq!(files[&15], (files[&14].0 - 1, files[&14].1));
        assert_eq!(files[&17], (files[&16].0 + 1, files[&16].1));
        assert_eq!(files[&18], (files[&17].0 + 1, files[&17].1));
        assert_eq!(files[&19], (files[&18].0 + 1, files[&18].1));
        assert_eq!(files[&20], (files[&19].0 + 1, files[&19].1));
    }

    #[test]
    fn volumes_of_earlier_versions_check_clean() {
        versions_check_clean(&[1, 4, 7, 8, 10, 11, 12, 13]);
        // Made as version 8 straight away, its map past the index's bits.
        let total = (INLINE8_BITS + 500) as u64;
        let mut device = MemDevice::new(total);
        format8(&mut device, total).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.put("f", &pattern(9000, 3)).unwrap();
        let mut device = v.into_device();
        let report = checked(&mut device);
        assert!(report.is_clean(), "{:?}", report.problems);
        assert!(report.checked > 3, "checks verified: {}", report.checked);
        // Repairing a clean volume does nothing.
        let generation = report.slots[report.live].sb.unwrap().generation;
        let (v, done) = repaired(device);
        assert!(done.is_empty());
        assert_eq!(v.superblock().generation, generation);
    }

    #[test]
    fn no_valid_superblock_cannot_be_checked() {
        let mut device = MemDevice::new(64);
        assert!(check(&mut device).is_err());
    }

    #[test]
    fn damage_is_found_with_its_path_and_repaired() {
        let mut v = populated(8);
        let small = v.lookup("small").unwrap().inode;
        let deep = v.lookup("d/e/deep").unwrap().inode;
        let big = v.lookup("d/big").unwrap().inode;
        let h = v.lookup("h").unwrap();
        let mut device = v.into_device();
        let index = inode_at(&device, big).blocks[0];
        let data = inode_at(&device, deep).blocks[0];
        // A bucket of h: the first one in use.
        let bucket = (0..256)
            .filter_map(|b| get_pointer(&device.blocks[h.inode as usize], HASH8_HEADER + POINTER * b, crate::format::VERSION_NEWEST))
            .find(|p| p.0 != 0)
            .unwrap();
        let bucket_names: Vec<String> = DirBlock::parse(&device.blocks[bucket.0 as usize], crate::format::VERSION_NEWEST).entries.iter().filter(|e| e.inode != 0).map(|e| e.name_lossy()).collect();
        for block in [small, data, index, bucket.0] {
            flip(&mut device, block);
        }
        let report = checked(&mut device);
        let problems = found(&report);
        assert!(problems.contains(&("small".into(), Kind::Damaged)), "{problems:?}");
        assert!(problems.contains(&("d/e/deep".into(), Kind::Damaged)), "a data block: {problems:?}");
        assert!(problems.contains(&("d/big".into(), Kind::Damaged)), "an index block: {problems:?}");
        assert!(problems.contains(&("h".into(), Kind::Directory)), "a bucket: {problems:?}");
        assert!(report.problems.iter().any(|p| p.block == Some(index) && p.what.contains("not what was written")));

        let (mut v, done) = repaired(device);
        assert!(done.iter().any(|line| line.starts_with("removed small")), "{done:?}");
        // What was damaged is gone; everything else is there.
        for gone in ["small", "d/e/deep", "d/big"] {
            assert!(v.lookup(gone).is_err(), "{gone}");
        }
        assert_eq!(v.list_in("h").unwrap().len(), 400 - bucket_names.len());
        for n in 0..400 {
            let name = format!("n{n}");
            if !bucket_names.contains(&name) {
                assert_eq!(read(&mut v, &format!("h/{name}")), [n as u8]);
            }
        }
        assert_eq!(read(&mut v, "holes").len(), 100 * BLOCK_SIZE + 3);
        assert_eq!(v.read_link("link").unwrap(), b"d/e/deep");
        assert_eq!(v.metadata("d").unwrap().mode, 0o700, "a directory written again keeps its metadata");
        assert!(v.lookup("d/e").is_ok());
    }

    /// What tfstool's dump reads off a walk (tools/tfstool-rs, dump.rs):
    /// on a volume just written, each block from 2 on that the map marks
    /// is one the walk reached or one of the map's own, and back; and the
    /// blocks it says are reachable - the walk's, the two superblocks and
    /// the map's - are the blocks the map marks.
    #[test]
    fn a_walk_reaches_what_the_map_marks() {
        let v = populated(14);
        let sb = *v.superblock();
        let mut device = v.into_device();
        let mut walker = Walker::new(&mut device, sb);
        assert!(walker.walk((sb.root_dir, sb.root_check), &mut |_| {}));
        let map = read_map(walker.device(), &sb).unwrap();
        let mut marked = 2;
        for n in 2..sb.total_blocks {
            assert_eq!(walker.is_reached(n) || map.blocks.contains(&n), map.is_marked(n), "block {n}");
            marked += u64::from(map.is_marked(n));
        }
        assert!(!map.is_marked(sb.total_blocks), "past the end");
        assert_eq!(walker.reached_count() + 2 + map.blocks.len() as u64, marked);
    }

    /// The check's own device (`Watched`, under `mount_needs`) writes
    /// nothing - a write is refused, the disk left as it was - and has
    /// nothing to flush; a read the device does not give is noted, once,
    /// as not damage.
    #[test]
    fn a_check_writes_nothing() {
        let mut device = MemDevice::new(64);
        let before = device.blocks.clone();
        let mut watched = Watched { inner: &mut device, unread: None };
        assert!(watched.write_block(3, &[0xAA; BLOCK_SIZE]).is_err());
        assert!(watched.flush().is_ok());
        let mut block = empty_block();
        assert!(watched.read_block(1000, &mut block).is_err());
        assert!(watched.read_block(2000, &mut block).is_err());
        assert!(watched.unread.as_deref().is_some_and(|why| why.starts_with("block 1000 cannot be read")), "{:?}", watched.unread);
        assert!(device.blocks == before, "a check wrote to the disk");
    }

    #[test]
    fn a_live_root_that_cannot_be_read_falls_back_to_the_other_slot() {
        let mut v = populated(8);
        v.put("before", b"in both trees").unwrap();
        v.put("after", b"only in the newest").unwrap();
        let root = v.superblock().root_dir;
        let mut device = v.into_device();
        flip(&mut device, root);
        // The live slot is the one a mount takes (taajfs-fallback-1): the
        // other, whole - and why.
        let report = checked(&mut device);
        assert_eq!(found(&report), []);
        assert_eq!(report.passed_over, Some(1 - report.live));
        assert!(report.fallen_back.as_ref().unwrap().contains(&format!("its root's first block: block {root} is not what was written")), "{:?}", report.fallen_back);
        let (mut v, done) = repaired(device);
        assert!(done.len() == 1 && done[0].contains("is the volume's now"), "{done:?}");
        assert_eq!(read(&mut v, "before"), b"in both trees");
        assert!(v.lookup("after").is_err(), "the newest change is lost");
        let v = Volume::mount(v.into_device()).unwrap();
        assert!(v.fallen_back().is_none(), "the repair's commit went over the slot passed over");
        // Both slots unreadable at the root: nothing to fall back to.
        let mut v = populated(8);
        v.put("x", b"x").unwrap();
        let newest = v.superblock().root_dir;
        let mut device = v.into_device();
        let older = (0..2).map(|s| Superblock::parse(&device.blocks[s])).find(|sb| sb.root_dir != newest).unwrap().root_dir;
        flip(&mut device, newest);
        flip(&mut device, older);
        assert!(repair(device).is_err());
    }

    #[test]
    fn a_directory_partly_damaged_keeps_what_can_be_read() {
        // A plain chain of three blocks (version 7: no checks - damage is
        // a block that is not a directory block), its second gone.
        let mut v = populated(7);
        v.make_directory("chain").unwrap();
        for n in 0..250 {
            v.create(&format!("chain/f{n:03}")).unwrap();
        }
        let first = v.lookup("chain").unwrap().inode;
        let mut device = v.into_device();
        let second = DirBlock::parse(&device.blocks[first as usize], crate::format::VERSION_NEWEST).next;
        let third = DirBlock::parse(&device.blocks[second as usize], crate::format::VERSION_NEWEST).next;
        assert_ne!(third, 0);
        let kept: Vec<String> = DirBlock::parse(&device.blocks[first as usize], crate::format::VERSION_NEWEST).entries.iter().map(|e| e.name_lossy()).collect();
        device.blocks[second as usize] = empty_block();
        let report = checked(&mut device);
        assert_eq!(found(&report), [("chain".into(), Kind::Directory)], "{:?}", report.problems);
        assert!(report.problems[0].what.contains("not a directory block"));
        let (mut v, _) = repaired(device);
        assert_eq!(v.list_in("chain").unwrap().len(), kept.len(), "the first block's names, and none after the damage");
        assert!(v.lookup(&format!("chain/{}", kept[0])).is_ok());
        assert_eq!(read(&mut v, "small"), pattern(3 * BLOCK_SIZE + 9, 1));
    }

    #[test]
    fn a_loop_and_a_directory_unreadable_at_its_start_are_removed() {
        let mut v = populated(7);
        v.make_directory("gone").unwrap();
        v.put("gone/inside", b"lost").unwrap();
        let d = v.lookup("d").unwrap().inode;
        let gone = v.lookup("gone").unwrap().inode;
        let root = v.superblock().root_dir;
        let mut device = v.into_device();
        // d/e becomes a name for the root: a loop.
        let mut dir = DirBlock::parse(&device.blocks[d as usize], crate::format::VERSION_NEWEST);
        for entry in dir.entries.iter_mut().filter(|e| e.is_named("e")) {
            entry.inode = root;
        }
        device.blocks[d as usize] = dir.to_block();
        device.blocks[gone as usize] = [0xEE; BLOCK_SIZE];
        let report = checked(&mut device);
        let problems = found(&report);
        assert!(problems.contains(&("d/e".into(), Kind::Damaged)), "{problems:?}");
        assert!(problems.contains(&("gone".into(), Kind::Damaged)), "{problems:?}");
        assert!(report.problems.iter().any(|p| p.what.contains("reached twice")));
        let (mut v, _) = repaired(device);
        assert!(v.lookup("d/e").is_err() && v.lookup("gone").is_err());
        assert_eq!(read(&mut v, "d/big").len(), (TIMED_BLOCKS + 400) * BLOCK_SIZE);
    }

    #[test]
    fn blocks_lost_by_removing_a_damaged_file_are_reclaimed() {
        let mut healthy = populated(8);
        healthy.delete("d/big").unwrap();
        let free = healthy.free_blocks();

        let mut v = populated(8);
        let big = v.lookup("d/big").unwrap().inode;
        flip(v.device_mut(), big);
        v.delete("d/big").unwrap();
        assert!(v.free_blocks() < free, "its blocks could not be read to be freed");
        let mut device = v.into_device();
        let report = checked(&mut device);
        assert_eq!(found(&report), [("-".into(), Kind::Leaked)], "{:?}", report.problems);
        let (v, done) = repaired(device);
        assert!(done.iter().any(|line| line.contains("free map")), "{done:?}");
        assert_eq!(v.free_blocks(), free, "every one of them free again");
    }

    #[test]
    fn a_map_that_marks_a_used_block_free_or_cannot_be_read() {
        // Version 7: the map's bits carry no check to catch it.
        let mut v = populated(7);
        let sb = *v.superblock();
        let free = v.free_blocks();
        let file = v.lookup("small").unwrap().inode;
        let mut device = v.into_device();
        let index = sb.free_map() as usize;
        let at = crate::format::MAP_HEADER + file as usize / 8;
        device.blocks[index][at] &= !(1 << (file % 8));
        let report = checked(&mut device);
        assert_eq!(found(&report), [("small".into(), Kind::Unmarked)], "{:?}", report.problems);
        let (v, _) = repaired(device);
        assert_eq!(v.free_blocks(), free);

        // Version 8: a map whose index is not what was written.
        let v = populated(8);
        let index = v.superblock().free_map();
        let free = v.free_blocks();
        let mut device = v.into_device();
        flip(&mut device, index);
        let report = checked(&mut device);
        assert_eq!(found(&report), [("-".into(), Kind::Map)]);
        let (v, _) = repaired(device);
        assert_eq!(v.free_blocks(), free);
    }

    /// Version 7's blocks carry no checks: damage is what a block says,
    /// forged here as a bad disk or a bad writer would leave it.
    fn forge_inode(device: &mut MemDevice, number: u64, change: impl FnOnce(&mut Inode)) {
        let mut inode = inode_at(device, number);
        change(&mut inode);
        device.blocks[number as usize] = inode.to_block();
    }

    #[test]
    fn what_a_file_s_inode_or_entry_says_wrongly_is_found_and_only_it_removed() {
        let mut v = populated(7);
        for name in ["not-inode", "shared-inode", "too-long", "outside", "shares-data", "kind"] {
            v.put(name, &pattern(2 * BLOCK_SIZE, name.len() as u8)).unwrap();
        }
        let total = v.superblock().total_blocks;
        let root = v.superblock().root_dir;
        let inode = |v: &mut Volume<MemDevice>, name: &str| v.lookup(name).unwrap().inode;
        let small = inode(&mut v, "small");
        let (too_long, outside, shares) = (inode(&mut v, "too-long"), inode(&mut v, "outside"), inode(&mut v, "shares-data"));
        let free = v.free_blocks();
        let mut device = v.into_device();
        // An entry naming a block that is not an inode (a free one, never
        // written); one naming another file's inode; one of a kind
        // version 7 does not hold (a symbolic link).
        let mut dir = DirBlock::parse(&device.blocks[root as usize], crate::format::VERSION_NEWEST);
        for entry in dir.entries.iter_mut() {
            match entry.name_lossy().as_str() {
                "not-inode" => entry.inode = total - 3,
                "shared-inode" => entry.inode = small,
                "kind" => entry.kind = TYPE_SYMLINK,
                _ => {}
            }
        }
        device.blocks[root as usize] = dir.to_block();
        // Inodes: a size past its blocks; a block past the volume; a block
        // that is small's.
        forge_inode(&mut device, too_long, |i| i.size = 40 * BLOCK_SIZE as u64);
        forge_inode(&mut device, outside, |i| i.blocks[1] = total + 7);
        let small_data = inode_at(&device, small).blocks[0];
        forge_inode(&mut device, shares, |i| i.blocks[0] = small_data);
        let report = checked(&mut device);
        let said = |path: &str, what: &str| report.problems.iter().any(|p| p.path == path && p.kind == Kind::Damaged && p.what.contains(what));
        assert!(said("not-inode", "is not an inode"), "{:?}", report.problems);
        assert!(said("shared-inode", "another name's too"), "{:?}", report.problems);
        assert!(said("too-long", "is past its 2 blocks"), "{:?}", report.problems);
        assert!(said("outside", &format!("a data block, {}, is outside the volume", total + 7)), "{:?}", report.problems);
        assert!(said("shares-data", "is another file's too") || said("small", "is another file's too"), "{:?}", report.problems);
        assert!(said("kind", "a kind this volume does not hold"), "{:?}", report.problems);
        // Repaired: what was wrong removed, nothing else; clean.
        let (mut v, done) = repaired(device);
        for gone in ["not-inode", "shared-inode", "too-long", "outside", "kind"] {
            assert!(v.lookup(gone).is_err(), "{gone}: {done:?}");
        }
        assert_eq!(read(&mut v, "d/e/deep"), b"deep");
        assert_eq!(read(&mut v, "d/big").len(), (TIMED_BLOCKS + 400) * BLOCK_SIZE);
        assert_eq!(v.list_in("h").unwrap().len(), 400);
        assert!(v.free_blocks() > free, "the removed files' blocks free again");
    }

    #[test]
    fn a_free_map_index_that_is_not_one_is_found_and_made_again() {
        // Version 7: the map's blocks carry no checks; what they say is
        // read as it is.
        let v = populated(7);
        let sb = *v.superblock();
        let free = v.free_blocks();
        let good = v.into_device();
        let index = sb.free_map() as usize;
        let cases: [(&str, &dyn Fn(&mut MemDevice)); 3] = [
            ("is not a free map's index", &|d: &mut MemDevice| d.blocks[index][..4].fill(0)),
            ("chunks; a volume this size has", &|d: &mut MemDevice| d.blocks[index][4] ^= 0x10),
            ("is outside the volume", &|d: &mut MemDevice| {
                let live = if Superblock::parse(&d.blocks[1]).generation > Superblock::parse(&d.blocks[0]).generation { 1 } else { 0 };
                let mut sb = Superblock::parse(&d.blocks[live]);
                sb.map_word = sb.total_blocks + 3;
                d.blocks[live] = sb.sealed().to_block();
            }),
        ];
        for (what, damage) in cases {
            let mut device = MemDevice { blocks: good.blocks.clone(), writes_left: None };
            damage(&mut device);
            let report = checked(&mut device);
            assert_eq!(found(&report), [("-".into(), Kind::Map)], "{what}: {:?}", report.problems);
            assert!(report.problems[0].what.contains(what), "{what}: {:?}", report.problems);
            let (mut v, done) = repaired(device);
            assert!(done.iter().any(|line| line.contains("free map")), "{what}: {done:?}");
            assert_eq!(v.free_blocks(), free, "{what}");
            assert_eq!(read(&mut v, "small"), pattern(3 * BLOCK_SIZE + 9, 1), "{what}");
        }
    }

    #[test]
    fn either_slot_alone_is_the_live_one() {
        let mut v = populated(7);
        v.put("newest", b"in the newest tree").unwrap();
        let good = v.into_device();
        let generations = [0, 1].map(|s| Superblock::parse(&good.blocks[s]).generation);
        for dead in [0usize, 1] {
            let mut device = MemDevice { blocks: good.blocks.clone(), writes_left: None };
            device.blocks[dead] = empty_block();
            let (slots, live) = super::slots(&mut device).unwrap();
            assert_eq!(live, 1 - dead);
            assert!(slots[dead].sb.is_none());
            assert_eq!(slots[live].sb.unwrap().generation, generations[live]);
            let report = checked(&mut device);
            assert!(report.is_clean(), "slot {dead} empty: {:?}", report.problems);
        }
    }

    #[test]
    fn a_size_the_directory_has_wrong_is_the_inodes_again() {
        let v = populated(4);
        let root = v.superblock().root_dir;
        let mut device = v.into_device();
        let mut dir = DirBlock::parse(&device.blocks[root as usize], crate::format::VERSION_NEWEST);
        for entry in dir.entries.iter_mut().filter(|e| e.is_named("small")) {
            entry.size = 5;
        }
        device.blocks[root as usize] = dir.to_block();
        let report = checked(&mut device);
        assert_eq!(found(&report), [("small".into(), Kind::Size(3 * BLOCK_SIZE as u64 + 9))]);
        let (mut v, _) = repaired(device);
        assert_eq!(read(&mut v, "small"), pattern(3 * BLOCK_SIZE + 9, 1));
    }

    #[test]
    fn an_upgraded_volume_has_every_block_checked() {
        let v = populated(7);
        let free = v.free_blocks();
        let mut device = v.into_device();
        let before = checked(&mut device);
        assert_eq!(before.checked, 0, "version 7 carries no checks");
        let mut v = Volume::mount(device).unwrap();
        v.upgrade().unwrap();
        // The same blocks of data; the tree's own written again, a few
        // more (version 8's blocks hold fewer pointers and names).
        assert!(v.free_blocks() < free && v.free_blocks() + 64 > free, "{} free, {free} before", v.free_blocks());
        let mut device = v.into_device();
        let after = checked(&mut device);
        assert!(after.is_clean(), "{:?}", after.problems);
        // Every block the tree reaches, checked: all but the superblocks
        // and the free map's index (the superblock checks that one).
        assert_eq!(after.checked, after.in_use - 3);
        let mut v = Volume::mount(device).unwrap();
        assert_eq!(read(&mut v, "d/big"), pattern((TIMED_BLOCKS + 400) * BLOCK_SIZE, 2));
        assert_eq!(read(&mut v, "h/n77"), [77]);
    }
}
