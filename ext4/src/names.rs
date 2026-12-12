//! Names changed (ext4-3): files and directories made and removed,
//! renamed, linked again - in linear directories and in hashed (htree)
//! ones, each change one transaction (`write.rs`).
//!
//! A name goes into the first block with room for it (a linear
//! directory) or into the leaf its hash leads to (a hashed one); with no
//! room, a linear directory gets a block more, and a hashed one's leaf
//! is split as Linux splits it - its entries sorted by hash, the upper
//! half moved to a new block at the directory's end, an index entry for
//! it put after the old one's. An index block with no room for that is
//! not split here (a level more, or a node split): the change is refused
//! NotWritten, and Linux (or e2fsck -D) can do it.
//!
//! A name taken out is folded into the entry before it in its block, or,
//! first in its block, has its inode set 0 - as Linux does. A file's
//! last name gone, its blocks and inode are freed at once (nothing here
//! keeps a file open past its name).

use alloc::vec;
use alloc::vec::Vec;

use crate::dir::{check_name, hash_name, is_index_node, rec_len, LEAF_TAIL, ROOT_COUNT, NODE_COUNT};
use crate::extent::{normalize, Extent};
use crate::write::{put16, put32};
use crate::{u16_at, u32_at, Device, Error, Ext4, Inode, Kind, INODE_FLAG_EXTENTS, INODE_FLAG_INDEX, I_BLOCK, ROOT};

/// The most links a file keeps (directories past it, with dir_nlink,
/// count 1).
const LINKS_MAX: u16 = 65000;
const S_IFREG: u16 = 0o100000;
const S_IFDIR: u16 = 0o040000;

/// An entry read from a leaf: where it is, its inode, name and type.
struct Found {
    at: usize,
    inode: u32,
    name: Vec<u8>,
    kind: u8,
}

/// An entry's size for a name of `len` bytes.
fn entry_size(len: usize) -> usize {
    (8 + len + 3) & !3
}

/// The type byte (filetype) for a mode.
fn type_of(mode: u16) -> u8 {
    match mode & 0o170000 {
        0o100000 => 1,
        0o040000 => 2,
        0o020000 => 3,
        0o060000 => 4,
        0o010000 => 5,
        0o140000 => 6,
        0o120000 => 7,
        _ => 0,
    }
}

impl<D: Device> Ext4<D> {
    fn typed(&self) -> bool {
        self.incompat & 0x2 != 0
    }

    /// Where a leaf's entries end: before its checksum's tail, if it has
    /// one.
    fn leaf_end(&self) -> usize {
        (1 << self.block_shift) - if self.csum_seed.is_some() { LEAF_TAIL } else { 0 }
    }

    fn hashed(&self, dir: &Inode) -> bool {
        self.dir_index().0 && dir.indexed()
    }

    /// The entries of a leaf block, each checked.
    fn leaf_entries(&self, block: &[u8]) -> Result<Vec<Found>, Error> {
        let end = self.leaf_end();
        let typed = self.typed();
        let mut out = Vec::new();
        let mut at = 0;
        while at < end {
            if at + 8 > end {
                return Err(Error::Corrupt("a directory entry runs past its block"));
            }
            let length = rec_len(block, at);
            let name_len = if typed { usize::from(block[at + 6]) } else { usize::from(u16_at(block, at + 6)) };
            if length < 8 || length % 4 != 0 || at + length > end || 8 + name_len > length {
                return Err(Error::Corrupt("a directory entry's length is not one it can have"));
            }
            out.push(Found { at, inode: u32_at(block, at), name: block[at + 8..at + 8 + name_len].to_vec(), kind: if typed { block[at + 7] } else { 0 } });
            at += length;
        }
        Ok(out)
    }

    /// An entry written at `at`, `length` long.
    fn put_entry(&self, block: &mut [u8], at: usize, length: usize, inode: u32, name: &[u8], kind: u8) {
        put32(block, at, inode);
        put16(block, at + 4, length as u16);
        if self.typed() {
            block[at + 6] = name.len() as u8;
            block[at + 7] = kind;
        } else {
            put16(block, at + 6, name.len() as u16);
        }
        block[at + 8..at + 8 + name.len()].copy_from_slice(name);
    }

    /// A leaf holding `entries` packed, the last reaching its end (none:
    /// one empty entry), its tail set.
    fn packed_leaf(&self, entries: &[(u32, &[u8], u8)]) -> Result<Vec<u8>, Error> {
        let mut block = vec![0u8; 1 << self.block_shift];
        let end = self.leaf_end();
        let mut at = 0;
        if entries.is_empty() {
            self.put_entry(&mut block, 0, end, 0, b"", 0);
        }
        for (i, &(inode, name, kind)) in entries.iter().enumerate() {
            let size = entry_size(name.len());
            let length = if i + 1 == entries.len() { end - at } else { size };
            if at + size > end {
                return Err(Error::Corrupt("a directory's entries do not fit the block they came from"));
            }
            self.put_entry(&mut block, at, length, inode, name, kind);
            at += length;
        }
        Ok(block)
    }

    /// `name` put into a leaf block where there is room: true if there
    /// was.
    fn add_to_leaf(&self, block: &mut [u8], inode: u32, name: &[u8], kind: u8) -> Result<bool, Error> {
        let need = entry_size(name.len());
        for e in self.leaf_entries(block)? {
            let length = rec_len(block, e.at);
            if e.inode == 0 && length >= need {
                self.put_entry(block, e.at, length, inode, name, kind);
                return Ok(true);
            }
            let used = entry_size(e.name.len());
            if e.inode != 0 && length - used >= need {
                put16(block, e.at + 4, used as u16);
                self.put_entry(block, e.at + used, length - used, inode, name, kind);
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// A directory block written back: its checksum set (a leaf's in its
    /// tail, an index block's in its own), into the transaction.
    fn put_dir_block(&mut self, dir: &Inode, logical: u64, mut block: Vec<u8>) -> Result<(), Error> {
        if let Some(seed) = self.inode_seed(dir.number, dir.generation()) {
            let hashed = self.hashed(dir);
            if hashed && (logical == 0 || is_index_node(&block)) {
                let count_at = if logical == 0 { ROOT_COUNT } else { NODE_COUNT };
                let limit = usize::from(u16_at(&block, count_at));
                let count = usize::from(u16_at(&block, count_at + 2));
                let tail = count_at + limit * 8;
                let mut sum = crate::crc32c(seed, &block[..count_at + count * 8]);
                sum = crate::crc32c(sum, &block[tail..tail + 4]);
                sum = crate::crc32c(sum, &[0; 4]);
                put32(&mut block, tail + 4, sum);
            } else {
                let tail = block.len() - LEAF_TAIL;
                put32(&mut block, tail, 0);
                put16(&mut block, tail + 4, LEAF_TAIL as u16);
                block[tail + 6] = 0;
                block[tail + 7] = 0xDE;
                let sum = crate::crc32c(seed, &block[..tail]);
                put32(&mut block, tail + 8, sum);
            }
        }
        let physical = self.map(dir, logical)?.ok_or(Error::Corrupt("a directory has a hole"))?;
        self.put(physical, block);
        Ok(())
    }

    /// A block more at the directory's end: its logical number. The
    /// inode (its extents, size and block count) changed, not yet put.
    fn grow_directory(&mut self, dir: &mut Inode, block: Vec<u8>) -> Result<u64, Error> {
        if !dir.extents() {
            return Err(Error::NotWritten("a directory mapped by ext3's indirect blocks, grown"));
        }
        let logical = dir.size() >> self.block_shift;
        if logical >= u64::from(u32::MAX) {
            return Err(Error::Full);
        }
        let (mut extents, nodes) = self.extents(dir)?;
        let goal = extents.last().map_or(self.first_data_block + u64::from((dir.number - 1) / self.inodes_per_group) * self.blocks_per_group, |e| e.physical + u64::from(e.length));
        let (physical, _) = self.alloc_blocks(goal, 1)?[0];
        extents.push(Extent { logical: logical as u32, length: 1, physical, unwritten: false });
        let extents = normalize(extents);
        let node_count = self.set_extents(dir, &extents, &nodes, goal)?;
        self.set_size(dir, dir.size() + (1 << self.block_shift), &extents, node_count)?;
        // Mapped now: written (and sealed) through the inode as it is.
        self.put_dir_block(dir, logical, block)?;
        Ok(logical)
    }

    /// The hash version of a hashed directory (from its root), as
    /// `hash_name` takes it.
    fn hash_of(&self, root: &[u8], name: &[u8]) -> Result<u32, Error> {
        let mut version = root[28];
        if version <= 2 && self.unsigned_hash {
            version += 3;
        }
        if version > 5 {
            return Err(Error::Unsupported("a directory hash other than legacy, half-MD4 or TEA"));
        }
        Ok(hash_name(name, version, &self.hash_seed).0)
    }

    /// `name` (inode `inode`, type `kind`) put into directory `number`,
    /// which must not have it; its times changed.
    pub(crate) fn insert_name(&mut self, number: u32, name: &[u8], inode: u32, kind: u8) -> Result<(), Error> {
        let mut dir = self.directory(number)?;
        if self.hashed(&dir) {
            self.insert_hashed(&mut dir, name, inode, kind)?;
        } else {
            let blocks = dir.size() >> self.block_shift;
            let mut done = false;
            for logical in 0..blocks {
                let mut block = self.dir_block(&dir, logical)?;
                if self.add_to_leaf(&mut block, inode, name, kind)? {
                    self.put_dir_block(&dir, logical, block)?;
                    done = true;
                    break;
                }
            }
            if !done && blocks == 1 && self.dir_index().0 && dir.extents() {
                // Past one block: hashed, as Linux makes it.
                self.make_hashed(&mut dir)?;
                self.insert_hashed(&mut dir, name, inode, kind)?;
            } else if !done {
                let block = self.packed_leaf(&[(inode, name, kind)])?;
                self.grow_directory(&mut dir, block)?;
            }
        }
        self.touch(&mut dir, true);
        self.put_inode(&mut dir)
    }

    fn insert_hashed(&mut self, dir: &mut Inode, name: &[u8], inode: u32, kind: u8) -> Result<(), Error> {
        let root = self.dir_block(dir, 0)?;
        if u32_at(&root, 24) != 0 || root[29] != 8 {
            return Err(Error::Corrupt("a hashed directory's root is not one"));
        }
        let levels = usize::from(root[30]);
        if levels >= if self.dir_index().1 { 3 } else { 2 } {
            return Err(Error::Corrupt("a hashed directory's index is deeper than ext4's"));
        }
        let hash = self.hash_of(&root, name)?;
        let root_copy = root.clone();
        // Down the index: each level's block (logical), entries, and the
        // one taken.
        let mut path: Vec<(u64, Vec<u8>, usize, usize)> = Vec::new();
        let mut logical = 0u64;
        let mut block = root;
        loop {
            let count_at = if logical == 0 { ROOT_COUNT } else { NODE_COUNT };
            let entries = self.check_index_block(dir, &block, count_at, logical)?;
            let at = entries.iter().rposition(|&(h, _)| h <= hash).unwrap_or(0);
            let child = u64::from(entries[at].1);
            path.push((logical, block, count_at, at));
            if child >= dir.size() >> self.block_shift {
                return Err(Error::Corrupt("a hashed directory's index names a block past its end"));
            }
            logical = child;
            block = self.dir_block(dir, logical)?;
            if path.len() > levels {
                break;
            }
            if !is_index_node(&block) {
                return Err(Error::Corrupt("a hashed directory's index leads to a block that is not one of its own"));
            }
        }
        let leaf = logical;
        let mut leaf_block = block;
        if self.add_to_leaf(&mut leaf_block, inode, name, kind)? {
            return self.put_dir_block(dir, leaf, leaf_block);
        }
        // Split the leaf: its parent must have room for one entry more
        // (index blocks split, or a level more, to make it).
        let bottom = path.len() - 1;
        self.make_room(dir, &mut path, bottom)?;
        let (parent, mut parent_block, count_at, at) = path.pop().expect("one level at least");
        let count = usize::from(u16_at(&parent_block, count_at + 2));
        let mut entries: Vec<(u32, u32, Vec<u8>, u8)> = Vec::new();
        for e in self.leaf_entries(&leaf_block)? {
            if e.inode != 0 {
                let h = self.hash_of(&root_copy, &e.name)?;
                entries.push((h, e.inode, e.name, e.kind));
            }
        }
        entries.sort_by_key(|e| e.0);
        // The upper part, half the bytes, moved: not starting within a run
        // of one hash if it can help it.
        let total: usize = entries.iter().map(|e| entry_size(e.2.len())).sum();
        let mut moved = 0;
        let mut split = entries.len();
        while split > 1 && moved + entry_size(entries[split - 1].2.len()) <= total / 2 {
            split -= 1;
            moved += entry_size(entries[split].2.len());
        }
        if split == entries.len() {
            split -= 1;
        }
        let hash2 = entries[split].0;
        let continued = u32::from(split > 0 && entries[split - 1].0 == hash2);
        let low: Vec<(u32, &[u8], u8)> = entries[..split].iter().map(|e| (e.1, &e.2[..], e.3)).collect();
        let high: Vec<(u32, &[u8], u8)> = entries[split..].iter().map(|e| (e.1, &e.2[..], e.3)).collect();
        let mut low_block = self.packed_leaf(&low)?;
        let mut high_block = self.packed_leaf(&high)?;
        let fits = if hash >= hash2 { self.add_to_leaf(&mut high_block, inode, name, kind)? } else { self.add_to_leaf(&mut low_block, inode, name, kind)? };
        if !fits {
            return Err(Error::NotWritten("a hashed directory's leaf that splitting gives no room"));
        }
        self.put_dir_block(dir, leaf, low_block)?;
        let new_leaf = self.grow_directory(dir, high_block)?;
        // The new leaf's index entry, after the old one's.
        let p = count_at + 8 * (at + 1);
        parent_block.copy_within(p..count_at + 8 * count, p + 8);
        put32(&mut parent_block, p, hash2 | continued);
        put32(&mut parent_block, p + 4, new_leaf as u32);
        put16(&mut parent_block, count_at + 2, (count + 1) as u16);
        self.put_dir_block(dir, parent, parent_block)
    }

    /// An index block's limit: the entries it has room for (its
    /// checksum's tail taking one, with metadata_csum).
    fn index_limit(&self, count_at: usize) -> usize {
        ((1usize << self.block_shift) - count_at) / 8 - usize::from(self.csum_seed.is_some())
    }

    /// A new inner index block holding `entries` (hash, block; the
    /// first's hash not kept).
    fn index_node(&self, entries: &[(u32, u32)]) -> Vec<u8> {
        let size = 1usize << self.block_shift;
        let mut node = vec![0u8; size];
        // One empty entry the size of the block (rec_len, as ext4 keeps
        // it: 0 for 64 KiB).
        put16(&mut node, 4, if size >= 65536 { 0 } else { size as u16 });
        put16(&mut node, NODE_COUNT, self.index_limit(NODE_COUNT) as u16);
        put_index_entries(&mut node, NODE_COUNT, entries);
        node
    }

    /// Frame `i` of a way down a hashed directory's index - (logical
    /// block, its bytes, where its count is, the entry taken) - given
    /// room for one entry more, as Linux's ext4_dx_add_entry does: a
    /// full inner block split in two (its parent given room first), a
    /// full root moved down into a new block under it - a level more,
    /// up to the volume's most (two levels, three with large_dir). How
    /// many frames were put in above `i`.
    fn make_room(&mut self, dir: &mut Inode, path: &mut Vec<(u64, Vec<u8>, usize, usize)>, i: usize) -> Result<usize, Error> {
        let count_at = path[i].2;
        let limit = usize::from(u16_at(&path[i].1, count_at));
        let count = usize::from(u16_at(&path[i].1, count_at + 2));
        if count < limit {
            return Ok(0);
        }
        let entries = index_entries(&path[i].1, count_at, count);
        if i == 0 {
            // The root full: its entries moved to a new block under it.
            let levels = path[0].1[30];
            let most = if self.dir_index().1 { 3 } else { 2 };
            if usize::from(levels) + 1 >= most {
                return Err(Error::Full);
            }
            let node = self.index_node(&entries);
            let logical = self.grow_directory(dir, node.clone())?;
            let root = &mut path[0].1;
            root[30] = levels + 1;
            put16(root, ROOT_COUNT + 2, 1);
            put32(root, ROOT_COUNT + 4, logical as u32);
            let at = path[0].3;
            path[0].3 = 0;
            let root = path[0].1.clone();
            self.put_dir_block(dir, 0, root)?;
            path.insert(1, (logical, node, NODE_COUNT, at));
            return Ok(1);
        }
        let above = self.make_room(dir, path, i - 1)?;
        let i = i + above;
        // An inner block split: its upper half to a new block, an entry
        // for it in its parent after its own.
        let half = count / 2;
        let node = self.index_node(&entries[half..]);
        let logical = self.grow_directory(dir, node.clone())?;
        let mut old = path[i].1.clone();
        put16(&mut old, count_at + 2, half as u16);
        old[count_at + 8 * half..count_at + 8 * count].fill(0);
        path[i].1 = old.clone();
        self.put_dir_block(dir, path[i].0, old)?;
        let (parent_logical, parent_count_at, parent_at) = (path[i - 1].0, path[i - 1].2, path[i - 1].3);
        let parent = &mut path[i - 1].1;
        let parent_count = usize::from(u16_at(parent, parent_count_at + 2));
        let p = parent_count_at + 8 * (parent_at + 1);
        parent.copy_within(p..parent_count_at + 8 * parent_count, p + 8);
        put32(parent, p, entries[half].0);
        put32(parent, p + 4, logical as u32);
        put16(parent, parent_count_at + 2, (parent_count + 1) as u16);
        let parent = parent.clone();
        self.put_dir_block(dir, parent_logical, parent)?;
        if path[i].3 >= half {
            path[i] = (logical, node, NODE_COUNT, path[i].3 - half);
            path[i - 1].3 += 1;
        }
        Ok(above)
    }

    /// A one-block linear directory made hashed, as Linux's
    /// make_indexed_dir does when it outgrows its block: its names moved
    /// to a new block 1, block 0 made the index's root (its "." and ".."
    /// kept) leading to it.
    fn make_hashed(&mut self, dir: &mut Inode) -> Result<(), Error> {
        let block0 = self.dir_block(dir, 0)?;
        let found = self.leaf_entries(&block0)?;
        if found.len() < 2 || found[0].name != b"." || found[1].name != b".." {
            return Err(Error::Corrupt("a directory's first block does not begin with . and .."));
        }
        let parent = found[1].inode;
        let names: Vec<(u32, &[u8], u8)> = found[2..].iter().filter(|e| e.inode != 0).map(|e| (e.inode, &e.name[..], e.kind)).collect();
        let leaf = self.packed_leaf(&names)?;
        let flags = dir.flags() | INODE_FLAG_INDEX;
        put32(&mut dir.raw, 0x20, flags);
        let logical = self.grow_directory(dir, leaf)?;
        let size = 1usize << self.block_shift;
        let mut root = vec![0u8; size];
        self.put_entry(&mut root, 0, 12, dir.number, b".", 2);
        self.put_entry(&mut root, 12, size - 12, parent, b"..", 2);
        let sb = self.superblock()?;
        root[28] = sb[0xFC].min(2);
        root[29] = 8;
        put16(&mut root, ROOT_COUNT, self.index_limit(ROOT_COUNT) as u16);
        put_index_entries(&mut root, ROOT_COUNT, &[(0, logical as u32)]);
        self.put_dir_block(dir, 0, root)
    }

    /// `name` taken out of directory `number`: the inode it named.
    pub(crate) fn remove_name(&mut self, number: u32, name: &[u8]) -> Result<u32, Error> {
        let mut dir = self.directory(number)?;
        let hashed = self.hashed(&dir);
        let blocks = dir.size() >> self.block_shift;
        for logical in 0..blocks {
            let mut block = self.dir_block(&dir, logical)?;
            if hashed && (logical == 0 || is_index_node(&block)) {
                continue;
            }
            let entries = self.leaf_entries(&block)?;
            let Some(i) = entries.iter().position(|e| e.inode != 0 && e.name == name) else {
                continue;
            };
            let found = entries[i].inode;
            if i == 0 {
                put32(&mut block, 0, 0);
            } else {
                let before = entries[i - 1].at;
                let length = rec_len(&block, before) + rec_len(&block, entries[i].at);
                put16(&mut block, before + 4, length as u16);
            }
            self.put_dir_block(&dir, logical, block)?;
            self.touch(&mut dir, true);
            self.put_inode(&mut dir)?;
            return Ok(found);
        }
        Err(Error::NotFound)
    }

    /// An inode's links moved by `by` (a directory's past LINKS_MAX
    /// counted 1, with dir_nlink); its time changed now.
    fn add_links(&mut self, number: u32, by: i32) -> Result<(), Error> {
        let mut inode = self.inode(number)?;
        let links = u16_at(&inode.raw, 0x1A);
        let directory = inode.kind() == Kind::Directory;
        let new = if directory && links == 1 {
            1
        } else {
            let n = i32::from(links) + by;
            if n >= i32::from(LINKS_MAX) {
                if !directory || self.ro_compat & 0x20 == 0 {
                    return Err(Error::NotWritten("a file with more links than ext4 keeps"));
                }
                1
            } else {
                n.max(0) as u16
            }
        };
        put16(&mut inode.raw, 0x1A, new);
        self.touch(&mut inode, false);
        if new == 0 {
            return self.release(inode);
        }
        self.put_inode(&mut inode)
    }

    /// A file whose last name is gone (or a directory whose own "." is
    /// all it has left): its blocks and inode freed.
    fn release(&mut self, mut inode: Inode) -> Result<(), Error> {
        let directory = inode.kind() == Kind::Directory;
        if inode.flags() & INODE_FLAG_EXTENTS != 0 {
            let (extents, nodes) = self.extents(&inode)?;
            for e in &extents {
                self.free_blocks_run(e.physical, u64::from(e.length))?;
            }
            for &n in &nodes {
                self.free_blocks_run(n, 1)?;
            }
        } else if inode.kind() != Kind::Symlink || u32_at(&inode.raw, 0x1C) != 0 {
            return Err(Error::NotWritten("a file mapped by ext3's indirect blocks, removed"));
        }
        let raw = &mut inode.raw;
        put16(raw, 0x1A, 0);
        put32(raw, 0x4, 0);
        put32(raw, 0x6C, 0);
        put32(raw, 0x1C, 0);
        put16(raw, 0x74, 0);
        let _ = raw;
        // The deletion time: now, or (with no clock) the volume's last
        // write - never a small number, which e2fsck takes for the next
        // inode of an orphan list.
        let changed = u32_at(raw, 0xC);
        let now = match self.now() {
            Some((seconds, _)) => seconds,
            None => changed.max(self.written_at).max(self.inodes + 1),
        };
        put32(&mut inode.raw, 0x14, now);
        if inode.flags() & INODE_FLAG_EXTENTS != 0 {
            let root = &mut inode.raw[I_BLOCK..I_BLOCK + 60];
            put16(root, 2, 0);
            put16(root, 6, 0);
            root[12..].fill(0);
        }
        self.put_inode(&mut inode)?;
        self.free_inode(inode.number, directory)
    }

    /// Whether removing `inode`'s last name can be done here: no
    /// extended attributes' block (shared, counted), no indirect blocks.
    fn removable(&self, inode: &Inode) -> Result<(), Error> {
        if inode.xattr_block() != 0 {
            return Err(Error::NotWritten("a file with an extended attributes block, removed"));
        }
        Ok(())
    }

    /// A new inode of `mode`, near directory `parent`: written, with no
    /// blocks yet and `links` links.
    fn new_inode(&mut self, parent: u32, mode: u16, links: u16) -> Result<Inode, Error> {
        let directory = mode & 0o170000 == S_IFDIR;
        let near = (parent - 1) / self.inodes_per_group;
        let number = self.alloc_inode(near, directory)?;
        let mut raw = vec![0u8; self.inode_size];
        put16(&mut raw, 0, mode);
        put16(&mut raw, 0x1A, links);
        put32(&mut raw, 0x20, INODE_FLAG_EXTENTS);
        let root = &mut raw[I_BLOCK..I_BLOCK + 60];
        put16(root, 0, 0xF30A);
        put16(root, 4, 4);
        if self.inode_size > 128 {
            let sb = self.superblock()?;
            let want = usize::from(u16_at(&sb, 0x15E)).max(32).min(self.inode_size - 128) & !3;
            put16(&mut raw, 0x80, want as u16);
        }
        let generation = self.now().map_or(number, |(s, extra)| s ^ extra ^ number.rotate_left(16));
        put32(&mut raw, 0x64, generation);
        let mut inode = Inode { number, raw };
        if let Some((seconds, extra)) = self.now().or(Some((self.written_at, 0))) {
            for (at, extra_at) in [(0x8, 0x8C), (0xC, 0x84), (0x10, 0x88), (0x90, 0x94)] {
                if at < 128 || inode.has(at, 4) {
                    put32(&mut inode.raw, at, seconds);
                }
                if inode.has(extra_at, 4) {
                    put32(&mut inode.raw, extra_at, extra);
                }
            }
        }
        Ok(inode)
    }

    /// The directory named `name` in `parent`, which must not have it.
    fn check_new(&mut self, parent: u32, name: &[u8]) -> Result<(), Error> {
        check_name(name)?;
        match self.find_in(parent, name) {
            Ok(_) => Err(Error::Exists),
            Err(Error::NotFound) => Ok(()),
            Err(error) => Err(error),
        }
    }

    // ---- the changes -----------------------------------------------------

    /// A new empty file `name` in directory `parent`, of permissions
    /// `mode`: its inode.
    pub fn create(&mut self, parent: u32, name: &[u8], mode: u16) -> Result<u32, Error> {
        self.transaction(|v| {
            v.check_new(parent, name)?;
            let mut inode = v.new_inode(parent, S_IFREG | (mode & 0o7777), 1)?;
            v.put_inode(&mut inode)?;
            v.insert_name(parent, name, inode.number, 1)?;
            Ok(inode.number)
        })
    }

    /// A new directory `name` in directory `parent`, of permissions
    /// `mode`: its inode.
    pub fn make_directory(&mut self, parent: u32, name: &[u8], mode: u16) -> Result<u32, Error> {
        self.transaction(|v| {
            v.check_new(parent, name)?;
            let mut inode = v.new_inode(parent, S_IFDIR | (mode & 0o7777), 2)?;
            let goal = v.first_data_block + u64::from((inode.number - 1) / v.inodes_per_group) * v.blocks_per_group;
            let (physical, _) = v.alloc_blocks(goal, 1)?[0];
            let extents = [Extent { logical: 0, length: 1, physical, unwritten: false }];
            let nodes = v.set_extents(&mut inode, &extents, &[], goal)?;
            v.set_size(&mut inode, 1 << v.block_shift, &extents, nodes)?;
            v.put_inode(&mut inode)?;
            let block = v.packed_leaf(&[(inode.number, b".", 2), (parent, b"..", 2)])?;
            v.put_dir_block(&inode, 0, block)?;
            v.insert_name(parent, name, inode.number, 2)?;
            v.add_links(parent, 1)?;
            Ok(inode.number)
        })
    }

    /// The name `name` in directory `parent` taken away: a file's (a
    /// directory's is IsDirectory), its blocks freed if it was its last.
    pub fn unlink(&mut self, parent: u32, name: &[u8]) -> Result<(), Error> {
        self.transaction(|v| {
            check_name(name)?;
            let number = v.find_in(parent, name)?;
            let inode = v.inode(number)?;
            if inode.kind() == Kind::Directory {
                return Err(Error::IsDirectory);
            }
            if u16_at(&inode.raw, 0x1A) == 1 {
                v.removable(&inode)?;
            }
            v.remove_name(parent, name)?;
            v.add_links(number, -1)
        })
    }

    /// The empty directory `name` in directory `parent` removed.
    pub fn remove_directory(&mut self, parent: u32, name: &[u8]) -> Result<(), Error> {
        self.transaction(|v| {
            check_name(name)?;
            let number = v.find_in(parent, name)?;
            v.drop_directory(parent, name, number)
        })
    }

    fn drop_directory(&mut self, parent: u32, name: &[u8], number: u32) -> Result<(), Error> {
        let inode = self.directory(number)?;
        if !self.list(number)?.is_empty() {
            return Err(Error::NotEmpty);
        }
        self.removable(&inode)?;
        self.remove_name(parent, name)?;
        self.release(inode)?;
        self.add_links(parent, -1)
    }

    /// A name more, `name` in directory `parent`, for file `number` (not a
    /// directory).
    pub fn link(&mut self, number: u32, parent: u32, name: &[u8]) -> Result<(), Error> {
        self.transaction(|v| {
            let inode = v.inode(number)?;
            if inode.kind() == Kind::Directory {
                return Err(Error::IsDirectory);
            }
            v.check_new(parent, name)?;
            v.insert_name(parent, name, number, type_of(inode.mode()))?;
            v.add_links(number, 1)
        })
    }

    /// The directory directory `number` is in (its ".." entry).
    fn parent_of(&mut self, number: u32) -> Result<u32, Error> {
        let dir = self.directory(number)?;
        let block = self.dir_block(&dir, 0)?;
        if &block[8..9] != b"." || rec_len(&block, 0) != 12 || &block[20..22] != b".." {
            return Err(Error::Corrupt("a directory's first block does not begin with . and .."));
        }
        Ok(u32_at(&block, 12))
    }

    /// `from` in directory `from_dir` renamed `to` in `to_dir`: what was
    /// there first removed (a file for a file; an empty directory for a
    /// directory), all in one transaction.
    pub fn rename(&mut self, from_dir: u32, from: &[u8], to_dir: u32, to: &[u8]) -> Result<(), Error> {
        self.transaction(|v| v.rename_in(from_dir, from, to_dir, to))
    }

    fn rename_in(&mut self, from_dir: u32, from: &[u8], to_dir: u32, to: &[u8]) -> Result<(), Error> {
        check_name(from)?;
        check_name(to)?;
        let number = self.find_in(from_dir, from)?;
        self.directory(to_dir)?;
        let inode = self.inode(number)?;
        let directory = inode.kind() == Kind::Directory;
        let there = match self.find_in(to_dir, to) {
            Ok(there) => Some(there),
            Err(Error::NotFound) => None,
            Err(error) => return Err(error),
        };
        if there == Some(number) {
            return Ok(());
        }
        if directory && from_dir != to_dir {
            // Not into itself: up from where it goes, it must not be met.
            let mut at = to_dir;
            for _ in 0..4096 {
                if at == number {
                    return Err(Error::IntoItself);
                }
                if at == ROOT {
                    break;
                }
                at = self.parent_of(at)?;
            }
        }
        if let Some(there) = there {
            let other = self.inode(there)?;
            match (directory, other.kind() == Kind::Directory) {
                (false, true) => return Err(Error::IsDirectory),
                (true, false) => return Err(Error::NotDirectory),
                (true, true) => self.drop_directory(to_dir, to, there)?,
                (false, false) => {
                    if u16_at(&other.raw, 0x1A) == 1 {
                        self.removable(&other)?;
                    }
                    self.remove_name(to_dir, to)?;
                    self.add_links(there, -1)?;
                }
            }
        }
        self.remove_name(from_dir, from)?;
        self.insert_name(to_dir, to, number, type_of(inode.mode()))?;
        if directory && from_dir != to_dir {
            // Its ".." to the new parent; the links moved.
            let dir = self.directory(number)?;
            let mut block = self.dir_block(&dir, 0)?;
            put32(&mut block, 12, to_dir);
            self.put_dir_block(&dir, 0, block)?;
            self.add_links(from_dir, -1)?;
            self.add_links(to_dir, 1)?;
        }
        let mut inode = self.inode(number)?;
        self.touch(&mut inode, false);
        self.put_inode(&mut inode)
    }
}

/// An index block's entries (hash, block): the first's hash 0.
fn index_entries(block: &[u8], count_at: usize, count: usize) -> Vec<(u32, u32)> {
    (0..count).map(|i| (if i == 0 { 0 } else { u32_at(block, count_at + 8 * i) }, u32_at(block, count_at + 8 * i + 4))).collect()
}

/// `entries` written into an index block whose limit is set: the count,
/// the first's block, the rest's hash and block.
fn put_index_entries(block: &mut [u8], count_at: usize, entries: &[(u32, u32)]) {
    put16(block, count_at + 2, entries.len() as u16);
    for (i, &(hash, number)) in entries.iter().enumerate() {
        if i > 0 {
            put32(block, count_at + 8 * i, hash);
        }
        put32(block, count_at + 8 * i + 4, number);
    }
}
