//! Where a file's blocks are: an extent tree (ext4's), or direct and
//! indirect block numbers (ext2's and ext3's).

use alloc::vec::Vec;

use crate::{u16_at, u32_at, Device, Error, Ext4, Inode};

/// An extent tree node's magic number.
const EXTENT_MAGIC: u16 = 0xF30A;
/// The deepest an extent tree may be.
const EXTENT_DEPTH_MAX: u16 = 5;
/// An extent's length past this says: allocated, not yet written (it
/// reads as zeros); its length is what is past it.
const EXTENT_INIT_MAX: u16 = 32768;
/// Direct block numbers in i_block, before the indirect one.
const DIRECT: u64 = 12;

impl<D: Device> Ext4<D> {
    /// The volume's block holding the inode's logical block `logical`; None
    /// for a hole, or an extent not yet written: zeros.
    pub(crate) fn map(&mut self, inode: &Inode, logical: u64) -> Result<Option<u64>, Error> {
        let block = if inode.extents() { self.map_extent(inode, logical)? } else { self.map_indirect(inode, logical)? };
        match block {
            Some(block) if block >= self.blocks || block < self.first_data_block => Err(Error::Corrupt("a file's block is outside the volume")),
            other => Ok(other),
        }
    }

    fn map_extent(&mut self, inode: &Inode, logical: u64) -> Result<Option<u64>, Error> {
        if logical > u64::from(u32::MAX) {
            return Ok(None);
        }
        let logical = logical as u32;
        let mut node: Vec<u8> = inode.i_block().to_vec();
        let mut depth_wanted = None;
        for _ in 0..=EXTENT_DEPTH_MAX {
            if u16_at(&node, 0) != EXTENT_MAGIC {
                return Err(Error::Corrupt("an extent tree's node has no magic number"));
            }
            let entries = usize::from(u16_at(&node, 2));
            let max = usize::from(u16_at(&node, 4));
            let depth = u16_at(&node, 6);
            if entries > max || 12 + 12 * max > node.len() {
                return Err(Error::Corrupt("an extent tree's node holds more than it has room for"));
            }
            if depth > EXTENT_DEPTH_MAX || depth_wanted.is_some_and(|wanted| wanted != depth) {
                return Err(Error::Corrupt("an extent tree's depth is not what its parent says"));
            }
            let entry = |i: usize| &node[12 + 12 * i..24 + 12 * i];
            if depth == 0 {
                for i in 0..entries {
                    let e = entry(i);
                    let first = u32_at(e, 0);
                    let raw = u16_at(e, 4);
                    let (length, unwritten) = if raw > EXTENT_INIT_MAX { (raw - EXTENT_INIT_MAX, true) } else { (raw, false) };
                    if logical >= first && u64::from(logical) < u64::from(first) + u64::from(length) {
                        if unwritten {
                            return Ok(None);
                        }
                        let start = u64::from(u32_at(e, 8)) | u64::from(u16_at(e, 6)) << 32;
                        return Ok(Some(start + u64::from(logical - first)));
                    }
                }
                return Ok(None);
            }
            // The last index that starts at or before the block.
            let mut child = None;
            for i in 0..entries {
                let e = entry(i);
                if u32_at(e, 0) > logical {
                    break;
                }
                child = Some(u64::from(u32_at(e, 4)) | u64::from(u16_at(e, 8)) << 32);
            }
            let Some(child) = child else { return Ok(None) };
            node = self.tree_block(inode, child)?;
            depth_wanted = Some(depth - 1);
        }
        Err(Error::Corrupt("an extent tree is deeper than five"))
    }

    /// An extent tree's node block, checked against its checksum.
    pub(crate) fn tree_block(&mut self, inode: &Inode, block: u64) -> Result<Vec<u8>, Error> {
        if let Some((cached, bytes)) = &self.map_cache {
            if *cached == block {
                return Ok(bytes.clone());
            }
        }
        let bytes = self.read_block(block)?;
        if let Some(seed) = self.inode_seed(inode.number, inode.generation()) {
            if u16_at(&bytes, 0) == EXTENT_MAGIC {
                let tail = 12 + 12 * usize::from(u16_at(&bytes, 4));
                if tail + 4 > bytes.len() {
                    return Err(Error::Corrupt("an extent tree's node has no room for its checksum"));
                }
                if crate::crc32c(seed, &bytes[..tail]) != u32_at(&bytes, tail) {
                    return Err(Error::Checksum("an extent tree's node", block));
                }
            }
        }
        self.map_cache = Some((block, bytes.clone()));
        Ok(bytes)
    }

    fn map_indirect(&mut self, inode: &Inode, logical: u64) -> Result<Option<u64>, Error> {
        let per = 1u64 << (self.block_shift - 2);
        let pointer = |bytes: &[u8], i: u64| u64::from(u32_at(bytes, 4 * i as usize));
        if logical < DIRECT {
            return Ok(Some(pointer(inode.i_block(), logical)).filter(|&b| b != 0));
        }
        let mut rest = logical - DIRECT;
        let mut levels = 1;
        let mut span = per;
        while rest >= span {
            rest -= span;
            levels += 1;
            if levels > 3 {
                return Ok(None);
            }
            span *= per;
        }
        let mut block = pointer(inode.i_block(), DIRECT + levels - 1);
        for level in (0..levels).rev() {
            if block == 0 {
                return Ok(None);
            }
            if block >= self.blocks {
                return Err(Error::Corrupt("an indirect block is outside the volume"));
            }
            let index = (rest / per.pow(level as u32)) % per;
            let bytes = match &self.map_cache {
                Some((cached, bytes)) if *cached == block => bytes.clone(),
                _ => {
                    let bytes = self.read_block(block)?;
                    self.map_cache = Some((block, bytes.clone()));
                    bytes
                }
            };
            block = pointer(&bytes, index);
        }
        Ok(Some(block).filter(|&b| b != 0))
    }
}
