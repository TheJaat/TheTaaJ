//! The repository's format, version 1: every byte that goes on the
//! target, written out in `docs/design/backup.md` ("The format"), which
//! a reader in ten years needs alone. Here: the objects (sealed and
//! opened), trees, lists, snapshots, the config and key files.
//!
//! Everything decoded here comes from a disk that may be damaged, or from
//! someone who wants to hurt the machine restoring it (a backup handed
//! over with its password). So every decoder: checks each length against
//! what is left before reading it; never allocates from a count it has
//! not checked against the bytes there; refuses anything the format does
//! not allow (unknown kinds, flags, codecs, names that are not one name)
//! rather than guessing; and never panics (the fuzz test holds it to
//! that, tests/hostile.rs).

use alloc::string::String;
use alloc::vec::Vec;

use crypto::blake2::Blake2b;
use crypto::sha2::Sha256;

/// An object's id: BLAKE2b-256 under the id key of its kind and plain
/// bytes.
pub type Id = [u8; 32];

/// The most plain bytes an object holds (16 MiB): a chunk is at most 4
/// MiB; a tree or a list that would be more is refused when made.
pub const PLAIN_MAX: usize = 16 << 20;
/// An object's header: magic, kind, codec, reserved, lengths, id, nonce.
pub const HEADER: usize = 60;
/// Poly1305's tag, after the stored bytes.
pub const TAG: usize = 16;
/// What an object adds to its stored bytes.
pub const OVERHEAD: usize = HEADER + TAG;
/// The largest object file there may be.
pub const OBJECT_MAX: usize = PLAIN_MAX + OVERHEAD;

pub const OBJECT_MAGIC: &[u8; 4] = b"TBOB";
pub const CONFIG_MAGIC: &[u8; 8] = b"TAAJBKUP";
pub const KEY_MAGIC: &[u8; 8] = b"TBKEY\0\0\0";
pub const VERSION: u32 = 1;

/// A name in a tree: 1 to 255 bytes.
pub const NAME_MAX: usize = 255;
/// A symbolic link's target: 1 to 4095 bytes.
pub const LINK_TARGET_MAX: usize = 4095;
/// An attribute's value (TaajFS's limit, J111: 64 KiB less a byte).
pub const ATTRIBUTE_MAX: usize = 65535;
/// Ids a file's entry holds itself; more go into lists.
pub const DIRECT_IDS_MAX: usize = 1024;
/// Ids in one list object.
pub const LIST_IDS_MAX: usize = 131_072;
/// A key file's Argon2id memory, in KiB, at most (256 MiB): a hostile
/// key file must not make a restore ask for more than a machine has.
pub const ARGON2_MEMORY_MAX: u32 = 262_144;
pub const ARGON2_PASSES_MAX: u32 = 64;
pub const ARGON2_LANES_MAX: u32 = 16;

/// What an object is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Chunk = 1,
    Tree = 2,
    List = 3,
    Snapshot = 4,
    Config = 5,
}

impl Kind {
    fn from_u8(byte: u8) -> Option<Kind> {
        match byte {
            1 => Some(Kind::Chunk),
            2 => Some(Kind::Tree),
            3 => Some(Kind::List),
            4 => Some(Kind::Snapshot),
            5 => Some(Kind::Config),
            _ => None,
        }
    }
}

/// How an object's plain bytes are stored.
pub const CODEC_STORED: u8 = 0;
pub const CODEC_LZ4: u8 = 1;

/// Why something read could not be used. Each says what, for the
/// message a person reads; none says more than the bytes did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Damage {
    /// Shorter than its fields say, or longer than it should be.
    Length,
    /// Not the magic this is.
    Magic,
    /// A version this program does not read.
    Version,
    /// A kind other than the one expected there, or none the format has.
    Kind,
    /// A codec this program does not know.
    Codec,
    /// A field the format says is 0, or a flag it does not have.
    Reserved,
    /// The tag does not match: changed, or never made with this key.
    Forged,
    /// The stored bytes do not decompress to the length said.
    Compression,
    /// The id is not the hash of what is in it, or not its file's name.
    Id,
    /// A name that is not one name (empty, too long, "/" or NUL in it,
    /// "." or ".."), or text that is not UTF-8.
    Name,
    /// Names not in strictly increasing order: one repeats, or the tree
    /// was not made by a writer of this format.
    Order,
    /// A count or a value outside what the format allows.
    Range,
}

impl Damage {
    pub fn describe(self) -> &'static str {
        match self {
            Damage::Length => "damaged: its length is wrong",
            Damage::Magic => "not a backup object",
            Damage::Version => "a format version this program does not read",
            Damage::Kind => "damaged: not the kind of object expected",
            Damage::Codec => "a compression this program does not know",
            Damage::Reserved => "damaged: a field that must be 0 is not",
            Damage::Forged => "damaged or changed: its authentication tag does not match",
            Damage::Compression => "damaged: it does not decompress",
            Damage::Id => "damaged or misplaced: its id is not its contents'",
            Damage::Name => "damaged: a name that is not one name",
            Damage::Order => "damaged: names out of order, or one repeated",
            Damage::Range => "damaged: a value out of range",
        }
    }
}

// ---- reading and writing fields ---------------------------------------

/// Bytes read from the front, each field checked against what is left.
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { bytes, at: 0 }
    }

    pub fn left(&self) -> usize {
        self.bytes.len() - self.at
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8], Damage> {
        if n > self.left() {
            return Err(Damage::Length);
        }
        let piece = &self.bytes[self.at..self.at + n];
        self.at += n;
        Ok(piece)
    }

    pub fn u8(&mut self) -> Result<u8, Damage> {
        Ok(self.take(1)?[0])
    }

    pub fn u16(&mut self) -> Result<u16, Damage> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().map_err(|_| Damage::Length)?))
    }

    pub fn u32(&mut self) -> Result<u32, Damage> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().map_err(|_| Damage::Length)?))
    }

    pub fn u64(&mut self) -> Result<u64, Damage> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().map_err(|_| Damage::Length)?))
    }

    pub fn id(&mut self) -> Result<Id, Damage> {
        self.take(32)?.try_into().map_err(|_| Damage::Length)
    }

    /// A u16 length, and that much UTF-8.
    pub fn str16(&mut self) -> Result<String, Damage> {
        let n = self.u16()? as usize;
        let bytes = self.take(n)?;
        core::str::from_utf8(bytes).map(String::from).map_err(|_| Damage::Name)
    }

    /// A u32 length (at most `max`), and that many bytes.
    pub fn bytes32(&mut self, max: usize) -> Result<&'a [u8], Damage> {
        let n = self.u32()? as usize;
        if n > max {
            return Err(Damage::Range);
        }
        self.take(n)
    }

    /// `count` items of `each` bytes at least: refused before anything
    /// is allocated for them if the bytes left cannot hold them.
    pub fn room_for(&self, count: usize, each: usize) -> Result<(), Damage> {
        match count.checked_mul(each) {
            Some(n) if n <= self.left() => Ok(()),
            _ => Err(Damage::Length),
        }
    }

    /// Nothing may be left.
    pub fn end(&self) -> Result<(), Damage> {
        if self.left() == 0 {
            Ok(())
        } else {
            Err(Damage::Length)
        }
    }
}

pub fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}
pub fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
pub fn put_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}
/// A str16: strings longer than 65535 bytes are cut at a character's
/// edge (only free text can be: names and paths are checked before).
pub fn put_str16(out: &mut Vec<u8>, text: &str) {
    let mut end = text.len().min(u16::MAX as usize);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    put_u16(out, end as u16);
    out.extend_from_slice(&text.as_bytes()[..end]);
}
pub fn put_bytes32(out: &mut Vec<u8>, bytes: &[u8]) {
    put_u32(out, bytes.len() as u32);
    out.extend_from_slice(bytes);
}

/// Whether `name` is one name, as a tree may hold: 1 to 255 bytes, no
/// "/" and no NUL, not "." or "..". The only names a restore joins into
/// a path - so a path it makes never leaves its directory.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= NAME_MAX && name != "." && name != ".." && !name.bytes().any(|b| b == b'/' || b == 0)
}

pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 15) as usize] as char);
    }
    out
}

/// 64 hex digits (lower case) to an id.
pub fn parse_id(text: &str) -> Option<Id> {
    let mut id = [0u8; 32];
    parse_hex(text, &mut id).then_some(id)
}

/// Lower-case hex of exactly `out.len()` bytes.
pub fn parse_hex(text: &str, out: &mut [u8]) -> bool {
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    if text.len() != out.len() * 2 {
        return false;
    }
    for (i, pair) in text.as_bytes().chunks(2).enumerate() {
        match (digit(pair[0]), digit(pair[1])) {
            (Some(high), Some(low)) => out[i] = high << 4 | low,
            _ => return false,
        }
    }
    true
}

// ---- keys ---------------------------------------------------------------

/// The keys made from the master key: see "Keys" in the format.
pub struct Keys {
    object: [u8; 32],
    id: [u8; 32],
    nonce: [u8; 32],
    /// The chunker's gear table (writers only).
    pub gear: [u64; 256],
}

impl Drop for Keys {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.object);
        crypto::ct::wipe(&mut self.id);
        crypto::ct::wipe(&mut self.nonce);
        crypto::ct::wipe_words(&mut self.gear);
    }
}

impl Keys {
    pub fn derive(master: &[u8; 32], repository: &[u8; 16]) -> Keys {
        let mut keys = Keys { object: [0; 32], id: [0; 32], nonce: [0; 32], gear: [0; 256] };
        let expand = |info: &[u8], out: &mut [u8]| crypto::hkdf::hkdf::<Sha256>(repository, master, info, out).expect("within HKDF's 8160 bytes");
        expand(b"taaj-backup 1 object key", &mut keys.object);
        expand(b"taaj-backup 1 id key", &mut keys.id);
        expand(b"taaj-backup 1 nonce key", &mut keys.nonce);
        let mut gear = [0u8; 2048];
        expand(b"taaj-backup 1 gear", &mut gear);
        for (word, bytes) in keys.gear.iter_mut().zip(gear.chunks_exact(8)) {
            *word = u64::from_le_bytes(bytes.try_into().expect("8 bytes"));
        }
        crypto::ct::wipe(&mut gear);
        keys
    }

    /// An object's id: BLAKE2b-256, keyed with the id key, of its kind's
    /// byte and its plain bytes.
    pub fn id(&self, kind: Kind, plain: &[u8]) -> Id {
        let mut hash = Blake2b::new(32, &self.id).expect("32 bytes out, a 32-byte key");
        hash.update(&[kind as u8]);
        hash.update(plain);
        let mut id = [0u8; 32];
        hash.finish_into(&mut id);
        id
    }

    /// The object of `kind` holding `plain`: its id and its bytes, as
    /// they go in its file. Compressed with LZ4 when that is smaller.
    pub fn seal(&self, kind: Kind, plain: &[u8]) -> (Id, Vec<u8>) {
        assert!(plain.len() <= PLAIN_MAX, "an object is at most 16 MiB: the caller splits");
        let id = self.id(kind, plain);
        let compressed = if plain.len() >= 64 { Some(taajfs::lz4::compress(plain)) } else { None };
        let (codec, stored): (u8, &[u8]) = match &compressed {
            Some(packed) if !packed.is_empty() && packed.len() < plain.len() => (CODEC_LZ4, packed),
            _ => (CODEC_STORED, plain),
        };
        let mut out = Vec::with_capacity(OVERHEAD + stored.len());
        out.extend_from_slice(OBJECT_MAGIC);
        out.push(kind as u8);
        out.push(codec);
        put_u16(&mut out, 0);
        put_u32(&mut out, plain.len() as u32);
        put_u32(&mut out, stored.len() as u32);
        out.extend_from_slice(&id);
        // The nonce: a keyed hash of the header so far and the stored
        // bytes (SIV): the same only for the same bytes.
        let mut hash = Blake2b::new(12, &self.nonce).expect("12 bytes out, a 32-byte key");
        hash.update(&out[..48]);
        hash.update(stored);
        let mut nonce = [0u8; 12];
        hash.finish_into(&mut nonce);
        out.extend_from_slice(&nonce);
        let header_end = out.len();
        out.extend_from_slice(stored);
        let (header, body) = out.split_at_mut(header_end);
        let tag = crypto::chacha20poly1305::seal(&self.object, &nonce, header, body);
        out.extend_from_slice(&tag);
        (id, out)
    }

    /// An object's plain bytes, from its file's bytes: `kind` must be
    /// what it says, and `name` (its file's name, for one in `data/` or
    /// `snapshots/`) its id. Every check in the format's "To read one".
    pub fn open(&self, kind: Kind, bytes: &[u8], name: Option<&Id>) -> Result<Vec<u8>, Damage> {
        let (plain_length, id) = Self::header(kind, bytes)?;
        let (header, rest) = bytes.split_at(HEADER);
        let (sealed, tag) = rest.split_at(rest.len() - TAG);
        let nonce: [u8; 12] = header[48..60].try_into().map_err(|_| Damage::Length)?;
        let tag: [u8; 16] = tag.try_into().map_err(|_| Damage::Length)?;
        let mut stored = sealed.to_vec();
        crypto::chacha20poly1305::open(&self.object, &nonce, header, &mut stored, &tag).map_err(|_| Damage::Forged)?;
        let plain = match header[5] {
            CODEC_STORED => stored,
            _ => taajfs::lz4::decompress(&stored, plain_length).ok_or(Damage::Compression)?,
        };
        if plain.len() != plain_length || self.id(kind, &plain) != id || name.is_some_and(|name| *name != id) {
            return Err(Damage::Id);
        }
        Ok(plain)
    }

    /// An object's header checked, before anything is decrypted: its
    /// plain length and id.
    pub fn header(kind: Kind, bytes: &[u8]) -> Result<(usize, Id), Damage> {
        if bytes.len() < OVERHEAD {
            return Err(Damage::Length);
        }
        let mut r = Reader::new(bytes);
        if r.take(4)? != OBJECT_MAGIC {
            return Err(Damage::Magic);
        }
        if Kind::from_u8(r.u8()?) != Some(kind) {
            return Err(Damage::Kind);
        }
        let codec = r.u8()?;
        if r.u16()? != 0 {
            return Err(Damage::Reserved);
        }
        let plain = r.u32()? as usize;
        let stored = r.u32()? as usize;
        let id = r.id()?;
        if plain > PLAIN_MAX || stored > PLAIN_MAX {
            return Err(Damage::Range);
        }
        match codec {
            CODEC_STORED if stored == plain => {}
            CODEC_LZ4 if stored >= 1 && stored < plain => {}
            CODEC_STORED | CODEC_LZ4 => return Err(Damage::Range),
            _ => return Err(Damage::Codec),
        }
        if bytes.len() != OVERHEAD + stored {
            return Err(Damage::Length);
        }
        Ok((plain, id))
    }
}

// ---- trees ----------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    /// TaajFS's four letters (J111).
    pub kind: u32,
    pub value: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    /// The chunks' ids.
    Direct(Vec<Id>),
    /// The ids of lists, whose ids in order are the chunks'.
    Lists(Vec<Id>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    File { size: u64, content: Content },
    Directory { tree: Id },
    Symlink { target: String },
}

pub const FLAG_TORN: u8 = 1;
pub const FLAG_LINK_GROUP: u8 = 2;
const FLAGS_KNOWN: u8 = FLAG_TORN | FLAG_LINK_GROUP;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// The permission bits (0o7777).
    pub mode: u32,
    pub owner: u32,
    pub group: u32,
    /// Nanoseconds since 1970, 0 if not known.
    pub modified: u64,
    /// The source's change time (ctime) and file number when it was
    /// read: not restored - the next run's way to know a file has not
    /// changed without reading it. 0: not known.
    pub changed: u64,
    pub file: u64,
    /// Changed while it was read, three times: the copy may be torn.
    pub torn: bool,
    /// Its hard-link group: entries of one backup with the same number
    /// are one file with several names.
    pub link_group: Option<u64>,
    pub attributes: Vec<Attribute>,
    pub what: What,
}

/// A directory: its entries, by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tree {
    pub entries: Vec<Entry>,
}

pub fn encode_tree(tree: &Tree) -> Vec<u8> {
    let mut out = Vec::new();
    put_u32(&mut out, tree.entries.len() as u32);
    for entry in &tree.entries {
        put_str16(&mut out, &entry.name);
        out.push(match entry.what {
            What::File { .. } => 1,
            What::Directory { .. } => 2,
            What::Symlink { .. } => 3,
        });
        put_u32(&mut out, entry.mode & 0o7777);
        put_u32(&mut out, entry.owner);
        put_u32(&mut out, entry.group);
        put_u64(&mut out, entry.modified);
        put_u64(&mut out, entry.changed);
        put_u64(&mut out, entry.file);
        let flags = if entry.torn { FLAG_TORN } else { 0 } | if entry.link_group.is_some() { FLAG_LINK_GROUP } else { 0 };
        out.push(flags);
        if let Some(group) = entry.link_group {
            put_u64(&mut out, group);
        }
        put_u16(&mut out, entry.attributes.len() as u16);
        for attribute in &entry.attributes {
            put_str16(&mut out, &attribute.name);
            put_u32(&mut out, attribute.kind);
            put_bytes32(&mut out, &attribute.value);
        }
        match &entry.what {
            What::File { size, content } => {
                put_u64(&mut out, *size);
                let (form, ids) = match content {
                    Content::Direct(ids) => (0, ids),
                    Content::Lists(ids) => (1, ids),
                };
                out.push(form);
                put_u32(&mut out, ids.len() as u32);
                for id in ids {
                    out.extend_from_slice(id);
                }
            }
            What::Directory { tree } => out.extend_from_slice(tree),
            What::Symlink { target } => put_bytes32(&mut out, target.as_bytes()),
        }
    }
    out
}

/// The fewest bytes any entry takes, well formed or not (an empty name,
/// a link's empty target): only a bound on what a count may ask to be
/// allocated, so that a bad name is still said as a bad name.
const ENTRY_MIN: usize = 2 + 1 + 4 + 4 + 4 + 8 + 8 + 8 + 1 + 2 + 4;

pub fn decode_tree(bytes: &[u8]) -> Result<Tree, Damage> {
    let mut r = Reader::new(bytes);
    let count = r.u32()? as usize;
    r.room_for(count, ENTRY_MIN)?;
    let mut entries: Vec<Entry> = Vec::with_capacity(count);
    for _ in 0..count {
        let name = r.str16()?;
        if !valid_name(&name) {
            return Err(Damage::Name);
        }
        if entries.last().is_some_and(|last| last.name.as_bytes() >= name.as_bytes()) {
            return Err(Damage::Order);
        }
        let kind = r.u8()?;
        let mode = r.u32()?;
        if mode & !0o7777 != 0 {
            return Err(Damage::Range);
        }
        let owner = r.u32()?;
        let group = r.u32()?;
        let modified = r.u64()?;
        let changed = r.u64()?;
        let file = r.u64()?;
        let flags = r.u8()?;
        if flags & !FLAGS_KNOWN != 0 {
            return Err(Damage::Reserved);
        }
        let link_group = if flags & FLAG_LINK_GROUP != 0 { Some(r.u64()?) } else { None };
        let attribute_count = r.u16()? as usize;
        r.room_for(attribute_count, 2 + 4 + 4)?;
        let mut attributes = Vec::with_capacity(attribute_count);
        for _ in 0..attribute_count {
            let name = r.str16()?;
            if name.is_empty() || name.len() > NAME_MAX || name.bytes().any(|b| b == 0) {
                return Err(Damage::Name);
            }
            let kind = r.u32()?;
            let value = r.bytes32(ATTRIBUTE_MAX)?.to_vec();
            attributes.push(Attribute { name, kind, value });
        }
        let what = match kind {
            1 => {
                let size = r.u64()?;
                let form = r.u8()?;
                let n = r.u32()? as usize;
                r.room_for(n, 32)?;
                let mut ids = Vec::with_capacity(n);
                for _ in 0..n {
                    ids.push(r.id()?);
                }
                match form {
                    0 => What::File { size, content: Content::Direct(ids) },
                    1 => What::File { size, content: Content::Lists(ids) },
                    _ => return Err(Damage::Reserved),
                }
            }
            2 => What::Directory { tree: r.id()? },
            3 => {
                let target = r.bytes32(LINK_TARGET_MAX)?;
                if target.is_empty() || target.contains(&0) {
                    return Err(Damage::Range);
                }
                What::Symlink { target: String::from(core::str::from_utf8(target).map_err(|_| Damage::Name)?) }
            }
            _ => return Err(Damage::Kind),
        };
        // Only a file has a link group, or is torn.
        if !matches!(what, What::File { .. }) && flags != 0 {
            return Err(Damage::Reserved);
        }
        entries.push(Entry { name, mode, owner, group, modified, changed, file, torn: flags & FLAG_TORN != 0, link_group, attributes, what });
    }
    r.end()?;
    Ok(Tree { entries })
}

pub fn encode_list(ids: &[Id]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + 32 * ids.len());
    put_u32(&mut out, ids.len() as u32);
    for id in ids {
        out.extend_from_slice(id);
    }
    out
}

pub fn decode_list(bytes: &[u8]) -> Result<Vec<Id>, Damage> {
    let mut r = Reader::new(bytes);
    let count = r.u32()? as usize;
    if count > LIST_IDS_MAX {
        return Err(Damage::Range);
    }
    r.room_for(count, 32)?;
    let mut ids = Vec::with_capacity(count);
    for _ in 0..count {
        ids.push(r.id()?);
    }
    r.end()?;
    Ok(ids)
}

// ---- snapshots ----------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub path: String,
    pub what: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts {
    pub files: u64,
    pub directories: u64,
    pub links: u64,
    pub bytes: u64,
    pub new_bytes: u64,
    pub new_objects: u64,
}

/// One backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub started: u64,
    pub finished: u64,
    pub tree: Id,
    pub source: String,
    pub machine: String,
    pub user: String,
    /// Read from a TaajFS snapshot: one point in time.
    pub consistent: bool,
    pub counts: Counts,
    pub problems: Vec<Problem>,
    pub excluded: Vec<String>,
    /// The backup compared against for speed, or none.
    pub parent: Option<Id>,
}

/// Problems kept in a snapshot, at most: more are counted in the last.
pub const PROBLEMS_KEPT: usize = 1000;

pub fn encode_snapshot(s: &Snapshot) -> Vec<u8> {
    let mut out = Vec::new();
    put_u32(&mut out, 1);
    put_u64(&mut out, s.started);
    put_u64(&mut out, s.finished);
    out.extend_from_slice(&s.tree);
    put_str16(&mut out, &s.source);
    put_str16(&mut out, &s.machine);
    put_str16(&mut out, &s.user);
    out.push(u8::from(s.consistent));
    let c = &s.counts;
    for n in [c.files, c.directories, c.links, c.bytes, c.new_bytes, c.new_objects] {
        put_u64(&mut out, n);
    }
    put_u32(&mut out, s.problems.len() as u32);
    for problem in &s.problems {
        put_str16(&mut out, &problem.path);
        put_str16(&mut out, &problem.what);
    }
    put_u16(&mut out, s.excluded.len() as u16);
    for pattern in &s.excluded {
        put_str16(&mut out, pattern);
    }
    out.extend_from_slice(&s.parent.unwrap_or([0; 32]));
    out
}

pub fn decode_snapshot(bytes: &[u8]) -> Result<Snapshot, Damage> {
    let mut r = Reader::new(bytes);
    if r.u32()? != 1 {
        return Err(Damage::Version);
    }
    let started = r.u64()?;
    let finished = r.u64()?;
    let tree = r.id()?;
    let source = r.str16()?;
    let machine = r.str16()?;
    let user = r.str16()?;
    let consistent = match r.u8()? {
        0 => false,
        1 => true,
        _ => return Err(Damage::Range),
    };
    let counts = Counts { files: r.u64()?, directories: r.u64()?, links: r.u64()?, bytes: r.u64()?, new_bytes: r.u64()?, new_objects: r.u64()? };
    let problem_count = r.u32()? as usize;
    r.room_for(problem_count, 4)?;
    let mut problems = Vec::with_capacity(problem_count);
    for _ in 0..problem_count {
        problems.push(Problem { path: r.str16()?, what: r.str16()? });
    }
    let excluded_count = r.u16()? as usize;
    r.room_for(excluded_count, 2)?;
    let mut excluded = Vec::with_capacity(excluded_count);
    for _ in 0..excluded_count {
        excluded.push(r.str16()?);
    }
    let parent = r.id()?;
    r.end()?;
    Ok(Snapshot { started, finished, tree, source, machine, user, consistent, counts, problems, excluded, parent: (parent != [0; 32]).then_some(parent) })
}

// ---- the config ---------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub chunk_min: u32,
    pub mask_bits: u32,
    pub chunk_max: u32,
    pub made: u64,
    pub made_by: String,
}

pub const CHUNK_MIN: u32 = 256 << 10;
pub const MASK_BITS: u32 = 20;
pub const CHUNK_MAX: u32 = 4 << 20;

impl Config {
    pub fn new(made: u64, made_by: &str) -> Config {
        Config { chunk_min: CHUNK_MIN, mask_bits: MASK_BITS, chunk_max: CHUNK_MAX, made, made_by: String::from(made_by) }
    }
}

pub fn encode_config_body(c: &Config) -> Vec<u8> {
    let mut out = Vec::new();
    put_u32(&mut out, c.chunk_min);
    put_u32(&mut out, c.mask_bits);
    put_u32(&mut out, c.chunk_max);
    put_u64(&mut out, c.made);
    put_str16(&mut out, &c.made_by);
    out
}

pub fn decode_config_body(bytes: &[u8]) -> Result<Config, Damage> {
    let mut r = Reader::new(bytes);
    let c = Config { chunk_min: r.u32()?, mask_bits: r.u32()?, chunk_max: r.u32()?, made: r.u64()?, made_by: r.str16()? };
    r.end()?;
    // What a writer may be asked to cut with: a chunk of at most 4 MiB
    // (so objects stay far below PLAIN_MAX), at least 4 KiB.
    if c.chunk_min < 4096 || c.chunk_min > c.chunk_max || c.chunk_max > 4 << 20 || !(8..=28).contains(&c.mask_bits) {
        return Err(Damage::Range);
    }
    Ok(c)
}

/// The config file: magic, version, repository id, then the body's
/// object. Its id, and version.
pub fn encode_config(repository: &[u8; 16], body_object: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(28 + body_object.len());
    out.extend_from_slice(CONFIG_MAGIC);
    put_u32(&mut out, VERSION);
    out.extend_from_slice(repository);
    out.extend_from_slice(body_object);
    out
}

/// The config file's repository id and body object, unopened.
pub fn decode_config(bytes: &[u8]) -> Result<([u8; 16], &[u8]), Damage> {
    let mut r = Reader::new(bytes);
    if r.take(8)? != CONFIG_MAGIC {
        return Err(Damage::Magic);
    }
    if r.u32()? != VERSION {
        return Err(Damage::Version);
    }
    let repository: [u8; 16] = r.take(16)?.try_into().map_err(|_| Damage::Length)?;
    Ok((repository, &bytes[28..]))
}

// ---- key files ----------------------------------------------------------------

pub const KEY_PASSWORD: u32 = 1;
/// Reserved: the master key sealed by a keyd key (not made by backup-1).
pub const KEY_KEYRING: u32 = 2;
pub const KEY_FILE_SIZE: usize = 136;

/// A password key file's Argon2id parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Argon {
    pub memory: u32,
    pub passes: u32,
    pub lanes: u32,
}

/// What `init` makes: 64 MiB, 3 passes, 1 lane (RFC 9106's second
/// recommended option's memory; TheTaaJ's machines have 512 MiB and up).
pub const ARGON_DEFAULT: Argon = Argon { memory: 65_536, passes: 3, lanes: 1 };

/// What a key file says, before the password is tried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyFile {
    Password { repository: [u8; 16], argon: Argon, salt: [u8; 32], nonce: [u8; 12], wrapped: [u8; 48], aad: [u8; 76] },
    /// A kind this program does not open (the keyring's, or later ones).
    Other,
}

pub fn decode_key_file(bytes: &[u8]) -> Result<KeyFile, Damage> {
    let mut r = Reader::new(bytes);
    if r.take(8)? != KEY_MAGIC {
        return Err(Damage::Magic);
    }
    if r.u32()? != VERSION {
        return Err(Damage::Version);
    }
    if r.u32()? != KEY_PASSWORD {
        return Ok(KeyFile::Other);
    }
    if bytes.len() != KEY_FILE_SIZE {
        return Err(Damage::Length);
    }
    let repository: [u8; 16] = r.take(16)?.try_into().map_err(|_| Damage::Length)?;
    let argon = Argon { memory: r.u32()?, passes: r.u32()?, lanes: r.u32()? };
    if argon.lanes == 0 || argon.lanes > ARGON2_LANES_MAX || argon.passes == 0 || argon.passes > ARGON2_PASSES_MAX || argon.memory < 8 * argon.lanes || argon.memory > ARGON2_MEMORY_MAX {
        return Err(Damage::Range);
    }
    let salt: [u8; 32] = r.take(32)?.try_into().map_err(|_| Damage::Length)?;
    let nonce: [u8; 12] = r.take(12)?.try_into().map_err(|_| Damage::Length)?;
    let wrapped: [u8; 48] = r.take(48)?.try_into().map_err(|_| Damage::Length)?;
    r.end()?;
    let aad: [u8; 76] = bytes[..76].try_into().map_err(|_| Damage::Length)?;
    Ok(KeyFile::Password { repository, argon, salt, nonce, wrapped, aad })
}

/// A password key file: the master key wrapped under Argon2id of the
/// password. `salt` and `nonce` random.
pub fn make_key_file(repository: &[u8; 16], argon: Argon, password: &[u8], salt: &[u8; 32], nonce: &[u8; 12], master: &[u8; 32]) -> Result<Vec<u8>, crypto::Error> {
    let mut out = Vec::with_capacity(KEY_FILE_SIZE);
    out.extend_from_slice(KEY_MAGIC);
    put_u32(&mut out, VERSION);
    put_u32(&mut out, KEY_PASSWORD);
    out.extend_from_slice(repository);
    put_u32(&mut out, argon.memory);
    put_u32(&mut out, argon.passes);
    put_u32(&mut out, argon.lanes);
    out.extend_from_slice(salt);
    let mut kek = password_key(argon, password, salt)?;
    let mut body = *master;
    let tag = crypto::chacha20poly1305::seal(&kek, nonce, &out, &mut body);
    crypto::ct::wipe(&mut kek);
    out.extend_from_slice(nonce);
    out.extend_from_slice(&body);
    out.extend_from_slice(&tag);
    Ok(out)
}

/// The master key from a password key file, or Forged (a wrong password,
/// or a changed file).
pub fn open_key_file(file: &KeyFile, password: &[u8]) -> Result<[u8; 32], crypto::Error> {
    let KeyFile::Password { argon, salt, nonce, wrapped, aad, .. } = file else {
        return Err(crypto::Error::Unsupported);
    };
    let mut kek = password_key(*argon, password, salt)?;
    let mut master: [u8; 32] = wrapped[..32].try_into().expect("32 bytes");
    let tag: [u8; 16] = wrapped[32..].try_into().expect("16 bytes");
    let opened = crypto::chacha20poly1305::open(&kek, nonce, aad, &mut master, &tag);
    crypto::ct::wipe(&mut kek);
    match opened {
        Ok(()) => Ok(master),
        Err(error) => {
            crypto::ct::wipe(&mut master);
            Err(error)
        }
    }
}

fn password_key(argon: Argon, password: &[u8], salt: &[u8; 32]) -> Result<[u8; 32], crypto::Error> {
    let mut kek = [0u8; 32];
    crypto::argon2::argon2id(crypto::argon2::Params { passes: argon.passes, memory: argon.memory, lanes: argon.lanes }, password, salt, &[], &[], &mut kek)?;
    Ok(kek)
}
