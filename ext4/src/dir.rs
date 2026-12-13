//! Directories: entries in blocks (linear), in the inode (inline_data),
//! or in blocks under a hash index (htree, dir_index).
//!
//! An entry is an inode number, its own length (to the next entry), the
//! name's length, the file's type (with the filetype feature) and the
//! name. Every block is a chain of them; a deleted entry is folded into
//! the one before it, or has inode 0.
//!
//! A hashed directory's block 0 holds "." and ".." and then the root of
//! the index: entries of (hash, block), in hash order, the first with no
//! hash. Inner index blocks look like one empty entry the size of the
//! block. A name's hash leads from the root down to the one leaf block
//! it can be in - or, if hashes collide across leaves, to the next ones
//! (an index entry whose hash has its low bit set continues the one
//! before it).
//!
//! Read linearly, a hashed directory is still a directory: its index
//! blocks hold no entries. So a listing reads every block; a lookup in a
//! hashed directory follows the index, as Linux does.

use alloc::string::String;
use alloc::vec::Vec;

use crate::{u16_at, u32_at, Device, Error, Ext4, Inode, Kind};

/// A name in a directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The name as bytes, as ext4 keeps it.
    pub bytes: Vec<u8>,
    /// The same, as text (a byte that is not UTF-8 shown as U+FFFD).
    pub name: String,
    pub inode: u32,
    pub kind: Kind,
}

/// The longest name.
const NAME_MAX: usize = 255;
/// The entry at a checksummed leaf block's end: inode 0, length 12, name
/// length 0, type 0xDE, then the checksum.
pub(crate) const LEAF_TAIL: usize = 12;
/// Where the count and limit of a hashed directory's index are, in its
/// root block and in an inner block.
pub(crate) const ROOT_COUNT: usize = 32;
pub(crate) const NODE_COUNT: usize = 8;
/// A directory longer than this is not read (Linux's own largest, with
/// large_dir, is far below it).
const DIRECTORY_MAX: u64 = 1 << 32;

// The hash versions a hashed directory says.
const HASH_LEGACY: u8 = 0;
const HASH_HALF_MD4: u8 = 1;
const HASH_TEA: u8 = 2;
const HASH_LEGACY_UNSIGNED: u8 = 3;
const HASH_HALF_MD4_UNSIGNED: u8 = 4;
const HASH_TEA_UNSIGNED: u8 = 5;

/// One level of a lookup's way down an index: its entries (the first's
/// hash 0) and which was taken.
struct Level {
    entries: Vec<(u32, u32)>,
    at: usize,
}

pub(crate) fn check_name(name: &[u8]) -> Result<(), Error> {
    if name.is_empty() || name.len() > NAME_MAX || name.contains(&b'/') || name.contains(&0) || name == b"." || name == b".." {
        return Err(Error::Name);
    }
    Ok(())
}

impl<D: Device> Ext4<D> {
    /// The names in directory `number` (not "." or ".."), in the order
    /// they are kept.
    pub fn list(&mut self, number: u32) -> Result<Vec<Entry>, Error> {
        let dir = self.directory(number)?;
        let mut raw = Vec::new();
        self.each_entry(&dir, &mut |name, inode, kind| {
            raw.push((name.to_vec(), inode, kind));
            Ok(false)
        })?;
        let mut out = Vec::with_capacity(raw.len());
        for (bytes, inode, kind) in raw {
            if bytes == b"." || bytes == b".." {
                continue;
            }
            let kind = match kind {
                Some(kind) => kind,
                None => self.inode(inode)?.kind(),
            };
            out.push(Entry { name: String::from_utf8_lossy(&bytes).into_owned(), bytes, inode, kind });
        }
        Ok(out)
    }

    /// Whether directory `number` is hashed (htree), and by which hash:
    /// 0 legacy, 1 half-MD4, 2 TEA (as its index's root says it; of
    /// unsigned bytes if the volume says so).
    pub fn directory_hash(&mut self, number: u32) -> Result<Option<u8>, Error> {
        let dir = self.directory(number)?;
        let (indexing, _) = self.dir_index();
        if !indexing || !dir.indexed() || dir.inline() {
            return Ok(None);
        }
        let root = self.dir_block(&dir, 0)?;
        Ok(Some(root[28]))
    }

    /// How many levels of index blocks a hashed directory has under its
    /// root (its root's indirect_levels: 0 to 2), or None if it is not
    /// hashed.
    pub fn directory_levels(&mut self, number: u32) -> Result<Option<u8>, Error> {
        if self.directory_hash(number)?.is_none() {
            return Ok(None);
        }
        let dir = self.directory(number)?;
        Ok(Some(self.dir_block(&dir, 0)?[30]))
    }

    /// The inode named `name` in directory `number`.
    pub(crate) fn find_in(&mut self, number: u32, name: &[u8]) -> Result<u32, Error> {
        check_name(name)?;
        let dir = self.directory(number)?;
        let (indexing, _) = self.dir_index();
        if indexing && dir.indexed() && !dir.inline() {
            return self.find_hashed(&dir, name)?.ok_or(Error::NotFound);
        }
        let mut found = None;
        self.each_entry(&dir, &mut |entry, inode, _| {
            if entry == name {
                found = Some(inode);
                return Ok(true);
            }
            Ok(false)
        })?;
        found.ok_or(Error::NotFound)
    }

    /// Inode `number`, which must be a directory.
    pub(crate) fn directory(&mut self, number: u32) -> Result<Inode, Error> {
        let inode = self.inode(number)?;
        if inode.kind() != Kind::Directory {
            return Err(Error::NotDirectory);
        }
        if !inode.inline() && (inode.size() % self.block_size() != 0 || inode.size() > DIRECTORY_MAX) {
            return Err(Error::Corrupt("a directory's size is not a whole number of blocks, or is past 4 GiB"));
        }
        Ok(inode)
    }

    /// Calls `each` with every entry of `dir` - its name, inode and (with
    /// the filetype feature) kind - until it returns true.
    fn each_entry(&mut self, dir: &Inode, each: &mut dyn FnMut(&[u8], u32, Option<Kind>) -> Result<bool, Error>) -> Result<(), Error> {
        let typed = self.incompat & 0x2 != 0;
        if dir.inline() {
            // The parent's number, then entries; and more in the inode's
            // "system.data" attribute.
            let parent = u32_at(dir.i_block(), 0);
            if each(b"..", parent, Some(Kind::Directory))? {
                return Ok(());
            }
            let first = dir.i_block()[4..].to_vec();
            if entries_in(&first, typed, each)? {
                return Ok(());
            }
            if let Some(rest) = dir.inline_attribute(7, b"data")? {
                let rest = rest.to_vec();
                if !rest.is_empty() {
                    entries_in(&rest, typed, each)?;
                }
            }
            return Ok(());
        }
        let (indexing, _) = self.dir_index();
        let hashed = indexing && dir.indexed();
        let blocks = dir.size() >> self.block_shift;
        for logical in 0..blocks {
            let block = self.dir_block(dir, logical)?;
            if hashed && (logical == 0 || is_index_node(&block)) {
                self.check_index_block(dir, &block, if logical == 0 { ROOT_COUNT } else { NODE_COUNT }, logical)?;
                continue;
            }
            let usable = self.check_leaf(dir, &block, logical)?;
            if entries_in(&block[..usable], typed, each)? {
                return Ok(());
            }
        }
        Ok(())
    }

    /// The directory's logical block `logical`, read: a hole in a
    /// directory is damage.
    pub(crate) fn dir_block(&mut self, dir: &Inode, logical: u64) -> Result<Vec<u8>, Error> {
        match self.map(dir, logical)? {
            Some(block) => self.read_block(block),
            None => Err(Error::Corrupt("a directory has a hole")),
        }
    }

    /// A leaf block's checksum (metadata_csum), if it has one: how many of
    /// its bytes are entries.
    fn check_leaf(&mut self, dir: &Inode, block: &[u8], logical: u64) -> Result<usize, Error> {
        let Some(seed) = self.inode_seed(dir.number, dir.generation()) else {
            return Ok(block.len());
        };
        let tail = block.len() - LEAF_TAIL;
        let t = &block[tail..];
        if u32_at(t, 0) != 0 || u16_at(t, 4) != LEAF_TAIL as u16 || t[6] != 0 || t[7] != 0xDE {
            return Err(Error::Corrupt("a directory block has no room kept for its checksum"));
        }
        if crate::crc32c(seed, &block[..tail]) != u32_at(t, 8) {
            let at = self.map(dir, logical)?.unwrap_or(0);
            return Err(Error::Checksum("a directory block", at));
        }
        Ok(tail)
    }

    /// An index block's count and limit, and its checksum (metadata_csum):
    /// its entries, the first with hash 0.
    pub(crate) fn check_index_block(&mut self, dir: &Inode, block: &[u8], count_at: usize, logical: u64) -> Result<Vec<(u32, u32)>, Error> {
        let limit = usize::from(u16_at(block, count_at));
        let count = usize::from(u16_at(block, count_at + 2));
        let seed = self.inode_seed(dir.number, dir.generation());
        let room = (block.len() - count_at - if seed.is_some() { 8 } else { 0 }) / 8;
        if count == 0 || count > limit || limit > room {
            return Err(Error::Corrupt("a directory's hash index holds more than it has room for, or nothing"));
        }
        if let Some(seed) = seed {
            let tail = count_at + limit * 8;
            let mut sum = crate::crc32c(seed, &block[..count_at + count * 8]);
            sum = crate::crc32c(sum, &block[tail..tail + 4]);
            sum = crate::crc32c(sum, &[0; 4]);
            if sum != u32_at(block, tail + 4) {
                let at = self.map(dir, logical)?.unwrap_or(0);
                return Err(Error::Checksum("a directory's hash index", at));
            }
        }
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let e = count_at + 8 * i;
            let hash = if i == 0 { 0 } else { u32_at(block, e) };
            if entries.last().is_some_and(|&(before, _)| before > hash) {
                return Err(Error::Corrupt("a directory's hash index is not in hash order"));
            }
            entries.push((hash, u32_at(block, e + 4) & 0x0FFF_FFFF));
        }
        Ok(entries)
    }

    /// `name` in the hashed directory `dir`, through its index.
    fn find_hashed(&mut self, dir: &Inode, name: &[u8]) -> Result<Option<u32>, Error> {
        let root = self.dir_block(dir, 0)?;
        if u32_at(&root, 24) != 0 || root[29] != 8 {
            return Err(Error::Corrupt("a hashed directory's root is not one"));
        }
        let (_, large) = self.dir_index();
        let levels = usize::from(root[30]);
        if levels >= if large { 3 } else { 2 } {
            return Err(Error::Corrupt("a hashed directory's index is deeper than ext4's"));
        }
        let mut version = root[28];
        if version <= HASH_TEA && self.unsigned_hash {
            version += 3;
        }
        if version > HASH_TEA_UNSIGNED {
            return Err(Error::Unsupported("a directory hash other than legacy, half-MD4 or TEA"));
        }
        let _ = self.hash_version;
        let (hash, _) = hash_name(name, version, &self.hash_seed);
        // Down the index to a leaf.
        let mut path: Vec<Level> = Vec::new();
        let mut entries = self.check_index_block(dir, &root, ROOT_COUNT, 0)?;
        loop {
            let at = entries.iter().rposition(|&(h, _)| h <= hash).unwrap_or(0);
            let child = u64::from(entries[at].1);
            path.push(Level { entries, at });
            if path.len() > levels {
                break;
            }
            let block = self.dir_block(dir, child)?;
            if !is_index_node(&block) {
                return Err(Error::Corrupt("a hashed directory's index leads to a block that is not one of its own"));
            }
            entries = self.check_index_block(dir, &block, NODE_COUNT, child)?;
        }
        let typed = self.incompat & 0x2 != 0;
        loop {
            let leaf = {
                let level = path.last().expect("one level at least");
                u64::from(level.entries[level.at].1)
            };
            if leaf >= dir.size() >> self.block_shift {
                return Err(Error::Corrupt("a hashed directory's index names a block past its end"));
            }
            let block = self.dir_block(dir, leaf)?;
            let usable = self.check_leaf(dir, &block, leaf)?;
            let mut found = None;
            entries_in(&block[..usable], typed, &mut |entry, inode, _| {
                if entry == name {
                    found = Some(inode);
                    return Ok(true);
                }
                Ok(false)
            })?;
            if found.is_some() {
                return Ok(found);
            }
            // The next leaf, if the hash goes on into it: up to the
            // deepest level with an entry after the one taken, then down
            // its first entries.
            let mut depth = path.len();
            loop {
                if depth == 0 {
                    return Ok(None);
                }
                let level = &mut path[depth - 1];
                if level.at + 1 < level.entries.len() {
                    level.at += 1;
                    break;
                }
                depth -= 1;
            }
            let next_hash = path[depth - 1].entries[path[depth - 1].at].0;
            if next_hash & !1 != hash {
                return Ok(None);
            }
            path.truncate(depth);
            while path.len() <= levels {
                let level = path.last().expect("one level at least");
                let child = u64::from(level.entries[level.at].1);
                let block = self.dir_block(dir, child)?;
                if !is_index_node(&block) {
                    return Err(Error::Corrupt("a hashed directory's index leads to a block that is not one of its own"));
                }
                let entries = self.check_index_block(dir, &block, NODE_COUNT, child)?;
                path.push(Level { entries, at: 0 });
            }
        }
    }
}

/// Whether a hashed directory's block is an inner index block: one empty
/// entry the size of the block.
pub(crate) fn is_index_node(block: &[u8]) -> bool {
    u32_at(block, 0) == 0 && rec_len(block, 0) == block.len() && block[6] == 0
}

/// An entry's length, as ext4 keeps it (with 64 KiB blocks, 0 and 65535
/// mean the whole block).
pub(crate) fn rec_len(block: &[u8], at: usize) -> usize {
    let len = usize::from(u16_at(block, at + 4));
    if block.len() >= 65536 && (len == 65535 || len == 0) {
        65536
    } else {
        len
    }
}

/// Calls `each` with the entries in `bytes` (one block's, or an inline
/// directory's), each checked to lie within it; true if `each` did.
fn entries_in(bytes: &[u8], typed: bool, each: &mut dyn FnMut(&[u8], u32, Option<Kind>) -> Result<bool, Error>) -> Result<bool, Error> {
    let mut at = 0;
    while at < bytes.len() {
        if at + 8 > bytes.len() {
            return Err(Error::Corrupt("a directory entry runs past its block"));
        }
        let inode = u32_at(bytes, at);
        let length = rec_len(bytes, at);
        let name_len = if typed { usize::from(bytes[at + 6]) } else { usize::from(u16_at(bytes, at + 6)) };
        if length < 8 || length % 4 != 0 || at + length > bytes.len() || 8 + name_len > length || name_len > NAME_MAX {
            return Err(Error::Corrupt("a directory entry's length is not one it can have"));
        }
        if inode != 0 {
            if name_len == 0 {
                return Err(Error::Corrupt("a directory entry has no name"));
            }
            let kind = if typed {
                match bytes[at + 7] {
                    1 => Some(Kind::File),
                    2 => Some(Kind::Directory),
                    7 => Some(Kind::Symlink),
                    3..=6 => Some(Kind::Special),
                    _ => None,
                }
            } else {
                None
            };
            if each(&bytes[at + 8..at + 8 + name_len], inode, kind)? {
                return Ok(true);
            }
        }
        at += length;
    }
    Ok(false)
}

// ---- the hashes -----------------------------------------------------------

/// The hash of `name` a hashed directory keeps it under, by the hash
/// `version` (3 to 5: the first three, of unsigned bytes) and the
/// volume's `seed`: (hash, minor hash). As Linux's ext4fs_dirhash.
pub fn hash_name(name: &[u8], version: u8, seed: &[u32; 4]) -> (u32, u32) {
    let unsigned = version >= HASH_LEGACY_UNSIGNED;
    let mut buf = [0x6745_2301u32, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476];
    if seed.iter().any(|&s| s != 0) {
        buf = *seed;
    }
    let (hash, minor) = match version {
        HASH_LEGACY | HASH_LEGACY_UNSIGNED => (legacy(name, unsigned), 0),
        HASH_HALF_MD4 | HASH_HALF_MD4_UNSIGNED => {
            let mut rest = name;
            loop {
                let block = to_words::<8>(rest, unsigned);
                half_md4(&mut buf, &block);
                if rest.len() <= 32 {
                    break;
                }
                rest = &rest[32..];
            }
            (buf[1], buf[2])
        }
        _ => {
            let mut rest = name;
            loop {
                let block = to_words::<4>(rest, unsigned);
                tea(&mut buf, &block);
                if rest.len() <= 16 {
                    break;
                }
                rest = &rest[16..];
            }
            (buf[0], buf[1])
        }
    };
    let mut hash = hash & !1;
    // (0xFFFFFFFE stands for "the end" in Linux's readdir.)
    if hash == 0x7FFF_FFFF << 1 {
        hash = (0x7FFF_FFFF - 1) << 1;
    }
    (hash, minor)
}

/// Linux's str2hashbuf: up to `N` words of `bytes`, four to a word, the
/// first in the high byte, padded with the length.
fn to_words<const N: usize>(bytes: &[u8], unsigned: bool) -> [u32; N] {
    let len = bytes.len() as u32;
    let mut pad = len | (len << 8);
    pad |= pad << 16;
    let mut out = [pad; N];
    let mut value = pad;
    let mut word = 0;
    let take = bytes.len().min(N * 4);
    for (i, &byte) in bytes[..take].iter().enumerate() {
        let c = if unsigned { u32::from(byte) } else { i32::from(byte as i8) as u32 };
        value = c.wrapping_add(value << 8);
        if i % 4 == 3 {
            out[word] = value;
            value = pad;
            word += 1;
        }
    }
    if word < N {
        out[word] = value;
    }
    out
}

fn half_md4(buf: &mut [u32; 4], input: &[u32; 8]) {
    let f = |x: u32, y: u32, z: u32| z ^ (x & (y ^ z));
    let g = |x: u32, y: u32, z: u32| (x & y).wrapping_add((x ^ y) & z);
    let h = |x: u32, y: u32, z: u32| x ^ y ^ z;
    const K2: u32 = 0o13240474631;
    const K3: u32 = 0o15666365641;
    let [mut a, mut b, mut c, mut d] = *buf;
    macro_rules! round {
        ($f:expr, $a:ident, $b:ident, $c:ident, $d:ident, $x:expr, $s:expr) => {
            $a = $a.wrapping_add($f($b, $c, $d)).wrapping_add($x).rotate_left($s);
        };
    }
    let x = input;
    round!(f, a, b, c, d, x[0], 3);
    round!(f, d, a, b, c, x[1], 7);
    round!(f, c, d, a, b, x[2], 11);
    round!(f, b, c, d, a, x[3], 19);
    round!(f, a, b, c, d, x[4], 3);
    round!(f, d, a, b, c, x[5], 7);
    round!(f, c, d, a, b, x[6], 11);
    round!(f, b, c, d, a, x[7], 19);
    round!(g, a, b, c, d, x[1].wrapping_add(K2), 3);
    round!(g, d, a, b, c, x[3].wrapping_add(K2), 5);
    round!(g, c, d, a, b, x[5].wrapping_add(K2), 9);
    round!(g, b, c, d, a, x[7].wrapping_add(K2), 13);
    round!(g, a, b, c, d, x[0].wrapping_add(K2), 3);
    round!(g, d, a, b, c, x[2].wrapping_add(K2), 5);
    round!(g, c, d, a, b, x[4].wrapping_add(K2), 9);
    round!(g, b, c, d, a, x[6].wrapping_add(K2), 13);
    round!(h, a, b, c, d, x[3].wrapping_add(K3), 3);
    round!(h, d, a, b, c, x[7].wrapping_add(K3), 9);
    round!(h, c, d, a, b, x[2].wrapping_add(K3), 11);
    round!(h, b, c, d, a, x[6].wrapping_add(K3), 15);
    round!(h, a, b, c, d, x[1].wrapping_add(K3), 3);
    round!(h, d, a, b, c, x[5].wrapping_add(K3), 9);
    round!(h, c, d, a, b, x[0].wrapping_add(K3), 11);
    round!(h, b, c, d, a, x[4].wrapping_add(K3), 15);
    buf[0] = buf[0].wrapping_add(a);
    buf[1] = buf[1].wrapping_add(b);
    buf[2] = buf[2].wrapping_add(c);
    buf[3] = buf[3].wrapping_add(d);
}

fn tea(buf: &mut [u32; 4], input: &[u32; 4]) {
    const DELTA: u32 = 0x9E37_79B9;
    let (mut b0, mut b1) = (buf[0], buf[1]);
    let [a, b, c, d] = *input;
    let mut sum = 0u32;
    for _ in 0..16 {
        sum = sum.wrapping_add(DELTA);
        b0 = b0.wrapping_add(((b1 << 4).wrapping_add(a)) ^ b1.wrapping_add(sum) ^ ((b1 >> 5).wrapping_add(b)));
        b1 = b1.wrapping_add(((b0 << 4).wrapping_add(c)) ^ b0.wrapping_add(sum) ^ ((b0 >> 5).wrapping_add(d)));
    }
    buf[0] = buf[0].wrapping_add(b0);
    buf[1] = buf[1].wrapping_add(b1);
}

fn legacy(name: &[u8], unsigned: bool) -> u32 {
    let (mut hash0, mut hash1) = (0x12A3_FE2Du32, 0x37AB_E8F9u32);
    for &byte in name {
        let c = if unsigned { u32::from(byte) } else { i32::from(byte as i8) as u32 };
        let mut hash = hash1.wrapping_add(hash0 ^ c.wrapping_mul(7_152_373));
        if hash & 0x8000_0000 != 0 {
            hash = hash.wrapping_sub(0x7FFF_FFFF);
        }
        hash1 = hash0;
        hash0 = hash;
    }
    hash0 << 1
}
