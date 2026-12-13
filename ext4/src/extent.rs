//! A file's extent tree changed (ext4-3): read whole into a list of
//! extents, the list changed, then written back as a tree - in the
//! inode's own 60 bytes if four extents or fewer, else in node blocks
//! under it (the old ones used again, more taken, the rest freed), as
//! many levels as it takes.

use alloc::vec;
use alloc::vec::Vec;

use crate::write::{put16, put32};
use crate::{u16_at, u32_at, Device, Error, Ext4, Inode, I_BLOCK};

const MAGIC: u16 = 0xF30A;
/// The longest extent, written; one not yet written (its length past
/// 32768 says so) is one shorter.
const LONGEST: u32 = 32768;
const LONGEST_UNWRITTEN: u32 = 32767;
/// Entries in the inode's own root.
const ROOT_ENTRIES: usize = 4;
/// The deepest tree read.
const DEPTH_MAX: u16 = 5;

/// A run of a file's blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Extent {
    pub(crate) logical: u32,
    pub(crate) length: u32,
    pub(crate) physical: u64,
    /// Allocated, not yet written: reads as zeros.
    pub(crate) unwritten: bool,
}

impl Extent {
    pub(crate) fn end(&self) -> u64 {
        u64::from(self.logical) + u64::from(self.length)
    }
}

/// Extents in order, neighbours that continue each other joined (as long
/// as an extent may be).
pub(crate) fn normalize(mut extents: Vec<Extent>) -> Vec<Extent> {
    extents.retain(|e| e.length > 0);
    extents.sort_by_key(|e| e.logical);
    let mut out: Vec<Extent> = Vec::with_capacity(extents.len());
    for e in extents {
        if let Some(last) = out.last_mut() {
            let longest = if e.unwritten { LONGEST_UNWRITTEN } else { LONGEST };
            if last.unwritten == e.unwritten && last.end() == u64::from(e.logical) && last.physical + u64::from(last.length) == e.physical && last.length + e.length <= longest {
                last.length += e.length;
                continue;
            }
        }
        out.push(e);
    }
    out
}

/// Where logical block `logical` is in `extents`: its index.
pub(crate) fn find(extents: &[Extent], logical: u64) -> Option<usize> {
    extents.iter().position(|e| u64::from(e.logical) <= logical && logical < e.end())
}

impl<D: Device> Ext4<D> {
    /// An inode's extents in order, and its tree's node blocks.
    pub(crate) fn extents(&mut self, inode: &Inode) -> Result<(Vec<Extent>, Vec<u64>), Error> {
        let mut extents = Vec::new();
        let mut nodes = Vec::new();
        let root = inode.i_block().to_vec();
        self.walk_tree(inode, &root, None, &mut extents, &mut nodes)?;
        for pair in extents.windows(2) {
            if pair[0].end() > u64::from(pair[1].logical) {
                return Err(Error::Corrupt("a file's extents overlap"));
            }
        }
        Ok((extents, nodes))
    }

    fn walk_tree(&mut self, inode: &Inode, node: &[u8], depth_wanted: Option<u16>, extents: &mut Vec<Extent>, nodes: &mut Vec<u64>) -> Result<(), Error> {
        if u16_at(node, 0) != MAGIC {
            return Err(Error::Corrupt("an extent tree's node has no magic number"));
        }
        let entries = usize::from(u16_at(node, 2));
        let max = usize::from(u16_at(node, 4));
        let depth = u16_at(node, 6);
        if entries > max || 12 + 12 * max > node.len() || depth > DEPTH_MAX || depth_wanted.is_some_and(|d| d != depth) {
            return Err(Error::Corrupt("an extent tree's node is not one it can be"));
        }
        if nodes.len() > 1 << 20 {
            return Err(Error::Corrupt("an extent tree with more nodes than any"));
        }
        for i in 0..entries {
            let e = &node[12 + 12 * i..24 + 12 * i];
            if depth == 0 {
                let raw = u32::from(u16_at(e, 4));
                let (length, unwritten) = if raw > LONGEST { (raw - LONGEST, true) } else { (raw, false) };
                let physical = u64::from(u32_at(e, 8)) | u64::from(u16_at(e, 6)) << 32;
                if physical.checked_add(u64::from(length)).is_none_or(|end| end > self.blocks) || physical < self.first_data_block {
                    return Err(Error::Corrupt("a file's extent is outside the volume"));
                }
                extents.push(Extent { logical: u32_at(e, 0), length, physical, unwritten });
            } else {
                let child = u64::from(u32_at(e, 4)) | u64::from(u16_at(e, 8)) << 32;
                if child >= self.blocks || child < self.first_data_block {
                    return Err(Error::Corrupt("an extent tree's node is outside the volume"));
                }
                nodes.push(child);
                let bytes = self.tree_block(inode, child)?;
                self.walk_tree(inode, &bytes, Some(depth - 1), extents, nodes)?;
            }
        }
        Ok(())
    }

    /// `extents` (normalized) made the inode's tree: in its root, or in
    /// node blocks under it - `old` used again first, more taken near
    /// `goal`, the rest freed. How many node blocks it has.
    pub(crate) fn set_extents(&mut self, inode: &mut Inode, extents: &[Extent], old: &[u64], goal: u64) -> Result<u64, Error> {
        let per = ((1usize << self.block_shift) - 12) / 12;
        // Each level's entries, from the leaves up: (first logical, the
        // entry's 12 bytes).
        let leaf_entries: Vec<(u32, [u8; 12])> = extents
            .iter()
            .map(|e| {
                let mut b = [0u8; 12];
                put32(&mut b, 0, e.logical);
                put16(&mut b, 4, if e.unwritten { (e.length + LONGEST) as u16 } else { e.length as u16 });
                put16(&mut b, 6, (e.physical >> 32) as u16);
                put32(&mut b, 8, e.physical as u32);
                (e.logical, b)
            })
            .collect();
        // Nodes below the root, level by level: (depth, entries).
        let mut levels: Vec<Vec<Vec<(u32, [u8; 12])>>> = Vec::new();
        let mut current = leaf_entries;
        while current.len() > ROOT_ENTRIES {
            let chunks: Vec<Vec<(u32, [u8; 12])>> = current.chunks(per).map(<[_]>::to_vec).collect();
            levels.push(chunks);
            // The level above: one index entry a node, its block filled in
            // once blocks are given out.
            current = levels.last().expect("just pushed").iter().map(|c| (c[0].0, [0u8; 12])).collect();
            if levels.len() > DEPTH_MAX as usize {
                return Err(Error::NotWritten("a file of more extents than five levels hold"));
            }
        }
        let count: usize = levels.iter().map(Vec::len).sum();
        // Blocks for the nodes: the old ones, then more.
        let mut blocks: Vec<u64> = old.iter().copied().take(count).collect();
        if blocks.len() < count {
            for (first, length) in self.alloc_blocks(goal, (count - blocks.len()) as u64)? {
                blocks.extend(first..first + length);
            }
        }
        for &extra in old.iter().skip(count) {
            self.free_blocks_run(extra, 1)?;
        }
        // Written from the leaves up, each level's index entries filled in.
        let seed = self.inode_seed(inode.number, inode.generation());
        let mut next = blocks.into_iter();
        let mut above: Vec<(u32, [u8; 12])> = Vec::new();
        for (depth, level) in levels.iter().enumerate() {
            let mut entries_up = Vec::with_capacity(level.len());
            for (n, chunk) in level.iter().enumerate() {
                let block = next.next().expect("as many blocks as nodes");
                let mut node = vec![0u8; 1 << self.block_shift];
                put16(&mut node, 0, MAGIC);
                put16(&mut node, 2, chunk.len() as u16);
                put16(&mut node, 4, per as u16);
                put16(&mut node, 6, depth as u16);
                for (i, (_, entry)) in chunk.iter().enumerate() {
                    let entry = if depth == 0 { *entry } else { above[n * per + i].1 };
                    node[12 + 12 * i..24 + 12 * i].copy_from_slice(&entry);
                }
                if let Some(seed) = seed {
                    let tail = 12 + 12 * per;
                    let sum = crate::crc32c(seed, &node[..tail]);
                    put32(&mut node, tail, sum);
                }
                self.put(block, node);
                let mut index = [0u8; 12];
                put32(&mut index, 0, chunk[0].0);
                put32(&mut index, 4, block as u32);
                put16(&mut index, 8, (block >> 32) as u16);
                entries_up.push((chunk[0].0, index));
            }
            above = entries_up;
        }
        // The root.
        let depth = levels.len();
        let root_entries = if depth == 0 { current } else { above };
        let raw = &mut inode.raw[I_BLOCK..I_BLOCK + 60];
        let generation = u32_at(raw, 8);
        raw.fill(0);
        put16(raw, 0, MAGIC);
        put16(raw, 2, root_entries.len() as u16);
        put16(raw, 4, ROOT_ENTRIES as u16);
        put16(raw, 6, depth as u16);
        put32(raw, 8, generation);
        for (i, (_, entry)) in root_entries.iter().enumerate() {
            raw[12 + 12 * i..24 + 12 * i].copy_from_slice(entry);
        }
        Ok(count as u64)
    }
}
