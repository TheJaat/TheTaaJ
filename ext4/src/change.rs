//! Changes a program asks for (ext4-3): a file's bytes written - in
//! place, past its end, into holes - and its length cut or grown. Each is
//! one transaction (`write.rs`): its new blocks' bytes written first,
//! then its metadata through the journal.

use alloc::vec;
use alloc::vec::Vec;

use crate::extent::{find, normalize, Extent};
use crate::write::{put16, put32};
use crate::{u16_at, u32_at, Device, Error, Ext4, Inode, Kind, INODE_FLAG_EA_INODE, INODE_FLAG_HUGE_FILE};

/// The last logical block an extent can name.
const LOGICAL_MAX: u64 = u32::MAX as u64;

impl<D: Device> Ext4<D> {
    /// Runs `change` as one transaction: committed if it succeeds,
    /// dropped (nothing written but the bytes of blocks no metadata names
    /// yet) if not.
    pub(crate) fn transaction<T>(&mut self, change: impl FnOnce(&mut Self) -> Result<T, Error>) -> Result<T, Error> {
        self.may_write()?;
        // The free counts kept in memory, as committed: put back if the
        // change is dropped.
        let counts = (self.free_blocks, self.free_inodes);
        let result = change(self).and_then(|value| self.commit().map(|()| value));
        if result.is_err() {
            self.abandon();
            (self.free_blocks, self.free_inodes) = counts;
        }
        result
    }

    /// Inode `number`, a file whose bytes this crate writes: one of
    /// extents (not ext3's indirect blocks), not inline.
    fn file_to_write(&mut self, number: u32) -> Result<Inode, Error> {
        let inode = self.inode(number)?;
        match inode.kind() {
            Kind::File => {}
            Kind::Directory => return Err(Error::IsDirectory),
            _ => return Err(Error::NotWritten("a link, device, pipe or socket's bytes")),
        }
        if inode.inline() {
            return Err(Error::NotWritten("a file whose bytes are in its inode (inline_data)"));
        }
        if !inode.extents() {
            return Err(Error::NotWritten("a file whose blocks are mapped by ext3's indirect blocks"));
        }
        if inode.flags() & (INODE_FLAG_HUGE_FILE | INODE_FLAG_EA_INODE) != 0 {
            return Err(Error::NotWritten("a huge file, or an inode of extended attributes"));
        }
        Ok(inode)
    }

    /// The block the inode's blocks are best put near: after its last
    /// one, or at its group's start.
    fn goal(&self, inode: &Inode, extents: &[Extent], logical: u64) -> u64 {
        let before = extents.iter().filter(|e| u64::from(e.logical) < logical).max_by_key(|e| e.logical);
        match before {
            Some(e) => e.physical + u64::from(e.length),
            None => self.first_data_block + u64::from((inode.number - 1) / self.inodes_per_group) * self.blocks_per_group,
        }
    }

    /// Writes `data` at byte `offset` of file `number`: in place where it
    /// has blocks, into new ones where it has none (holes, past its end).
    /// Its new size.
    pub fn write(&mut self, number: u32, offset: u64, data: &[u8]) -> Result<u64, Error> {
        self.transaction(|v| v.write_in(number, offset, data))
    }

    fn write_in(&mut self, number: u32, offset: u64, data: &[u8]) -> Result<u64, Error> {
        let mut inode = self.file_to_write(number)?;
        let shift = self.block_shift;
        let size = 1usize << shift;
        let old_size = inode.size();
        let end = offset.checked_add(data.len() as u64).ok_or(Error::NotWritten("a file past 16 TiB"))?;
        if data.is_empty() {
            return Ok(old_size);
        }
        if (end - 1) >> shift > LOGICAL_MAX {
            return Err(Error::NotWritten("a file past 16 TiB"));
        }
        let (mut extents, nodes) = self.extents(&inode)?;
        if offset > old_size {
            self.zero_past_end(&extents, old_size)?;
        }
        let first = offset >> shift;
        let last = (end - 1) >> shift;
        // The part of `data` that falls in logical block `logical`: where
        // in the block, and which bytes.
        let part = |logical: u64| -> (usize, &[u8]) {
            let block_start = logical << shift;
            let from = offset.max(block_start);
            let to = end.min(block_start + size as u64);
            ((from - block_start) as usize, &data[(from - offset) as usize..(to - offset) as usize])
        };
        let mut logical = first;
        while logical <= last {
            match find(&extents, logical) {
                Some(i) if !extents[i].unwritten => {
                    // In place: as many of its blocks as are in this extent
                    // and wanted, whole ones in one write.
                    let e = extents[i];
                    let physical = e.physical + (logical - u64::from(e.logical));
                    let (within, bytes) = part(logical);
                    self.write_data(physical, within, bytes)?;
                    logical += 1;
                }
                Some(i) => {
                    // Allocated, not yet written: this block written whole
                    // (zeros round the data), and made a written extent of
                    // its own.
                    let e = extents[i];
                    let physical = e.physical + (logical - u64::from(e.logical));
                    let mut block = vec![0u8; size];
                    let (within, bytes) = part(logical);
                    block[within..within + bytes.len()].copy_from_slice(bytes);
                    self.write_data(physical, 0, &block)?;
                    let before = (logical - u64::from(e.logical)) as u32;
                    extents.remove(i);
                    extents.push(Extent { logical: e.logical, length: before, physical: e.physical, unwritten: true });
                    extents.push(Extent { logical: logical as u32, length: 1, physical, unwritten: false });
                    extents.push(Extent { logical: logical as u32 + 1, length: e.length - before - 1, physical: physical + 1, unwritten: true });
                    extents = normalize(extents);
                    logical += 1;
                }
                None => {
                    // A hole (or past the end): new blocks for the run of
                    // them up to the next block it has.
                    let mut stop = last + 1;
                    for e in &extents {
                        if u64::from(e.logical) > logical && u64::from(e.logical) < stop {
                            stop = u64::from(e.logical);
                        }
                    }
                    let goal = self.goal(&inode, &extents, logical);
                    let mut at = logical;
                    for (physical, count) in self.alloc_blocks(goal, stop - logical)? {
                        let mut bytes = vec![0u8; size * count as usize];
                        for k in 0..count {
                            let (within, piece) = part(at + k);
                            let base = k as usize * size + within;
                            bytes[base..base + piece.len()].copy_from_slice(piece);
                        }
                        self.write_data_run(physical, &bytes)?;
                        extents.push(Extent { logical: at as u32, length: count as u32, physical, unwritten: false });
                        at += count;
                    }
                    extents = normalize(extents);
                    logical = stop;
                }
            }
        }
        let extents = normalize(extents);
        let goal = self.goal(&inode, &extents, 0);
        let node_count = self.set_extents(&mut inode, &extents, &nodes, goal)?;
        let new_size = old_size.max(end);
        self.set_size(&mut inode, new_size, &extents, node_count)?;
        self.touch(&mut inode, true);
        self.put_inode(&mut inode)?;
        Ok(new_size)
    }

    /// File `number` made `size` bytes long: cut (its blocks past the end
    /// freed, the last one's bytes past it zeroed) or grown (with a hole).
    pub fn truncate(&mut self, number: u32, size: u64) -> Result<(), Error> {
        self.transaction(|v| v.truncate_in(number, size))
    }

    fn truncate_in(&mut self, number: u32, size: u64) -> Result<(), Error> {
        let mut inode = self.file_to_write(number)?;
        let shift = self.block_shift;
        let old_size = inode.size();
        if size > old_size && size.div_ceil(1 << shift) > LOGICAL_MAX {
            return Err(Error::NotWritten("a file past 16 TiB"));
        }
        let (extents, nodes) = self.extents(&inode)?;
        let mut kept = Vec::with_capacity(extents.len());
        if size < old_size {
            let keep = size.div_ceil(1 << shift);
            for e in extents {
                if u64::from(e.logical) >= keep {
                    self.free_blocks_run(e.physical, u64::from(e.length))?;
                } else if e.end() > keep {
                    let cut = (keep - u64::from(e.logical)) as u32;
                    self.free_blocks_run(e.physical + u64::from(cut), u64::from(e.length - cut))?;
                    kept.push(Extent { length: cut, ..e });
                } else {
                    kept.push(e);
                }
            }
            // The last block's bytes past the end: zeros, as Linux keeps
            // them (a later growth reads zeros there). Written through the
            // journal, with the size, so a cut leaves the old bytes or the
            // new length - not zeros inside the old length.
            let within = (size & ((1 << shift) - 1)) as usize;
            if within != 0 {
                if let Some(i) = find(&kept, size >> shift) {
                    let e = kept[i];
                    if !e.unwritten {
                        let physical = e.physical + ((size >> shift) - u64::from(e.logical));
                        let mut block = self.read_block(physical)?;
                        block[within..].fill(0);
                        self.put(physical, block);
                    }
                }
            }
        } else {
            if size > old_size {
                self.zero_past_end(&extents, old_size)?;
            }
            kept = extents;
        }
        let kept = normalize(kept);
        let goal = self.goal(&inode, &kept, 0);
        let node_count = self.set_extents(&mut inode, &kept, &nodes, goal)?;
        self.set_size(&mut inode, size, &kept, node_count)?;
        self.touch(&mut inode, true);
        self.put_inode(&mut inode)
    }

    /// The bytes of the block holding a file's old end, past it: zeros
    /// before the file grows over them. Written in place, before the
    /// commit - past the committed end, so a cut shows nothing of it.
    fn zero_past_end(&mut self, extents: &[Extent], old_size: u64) -> Result<(), Error> {
        let shift = self.block_shift;
        let within = (old_size & ((1 << shift) - 1)) as usize;
        if within == 0 {
            return Ok(());
        }
        if let Some(i) = find(extents, old_size >> shift) {
            let e = extents[i];
            if !e.unwritten {
                let physical = e.physical + ((old_size >> shift) - u64::from(e.logical));
                let zeros = vec![0u8; (1 << shift) - within];
                self.write_data(physical, within, &zeros)?;
            }
        }
        Ok(())
    }

    /// Bytes written straight to a run of blocks from `first`.
    fn write_data_run(&mut self, first: u64, bytes: &[u8]) -> Result<(), Error> {
        let count = (bytes.len() >> self.block_shift) as u64;
        if first + count > self.blocks || (first..first + count).any(|b| self.pending.contains_key(&b)) {
            return Err(Error::Corrupt("a file's new blocks are outside the volume, or metadata"));
        }
        self.device.write(first << self.block_shift, bytes)?;
        Ok(())
    }

    /// The inode's size, and its blocks counted (data, extent tree nodes,
    /// its extended attributes' block) in 512-byte sectors.
    pub(crate) fn set_size(&mut self, inode: &mut Inode, size: u64, extents: &[Extent], node_count: u64) -> Result<(), Error> {
        let raw = &mut inode.raw;
        put32(raw, 0x4, size as u32);
        put32(raw, 0x6C, (size >> 32) as u32);
        let attribute = u64::from(u32_at(raw, 0x68) != 0 || u16_at(raw, 0x76) != 0);
        let blocks: u64 = extents.iter().map(|e| u64::from(e.length)).sum::<u64>() + node_count + attribute;
        let sectors = blocks << (self.block_shift - 9);
        if sectors >> 48 != 0 {
            return Err(Error::NotWritten("a file past 2^48 sectors"));
        }
        put32(raw, 0x1C, sectors as u32);
        put16(raw, 0x74, (sectors >> 32) as u16);
        Ok(())
    }

    /// Its times changed now (and modified, if `modified`), with a clock.
    pub(crate) fn touch(&self, inode: &mut Inode, modified: bool) {
        let Some((seconds, extra)) = self.now() else { return };
        let mut set = |at: usize, extra_at: usize| {
            put32(&mut inode.raw, at, seconds);
            if inode.has(extra_at, 4) {
                put32(&mut inode.raw, extra_at, extra);
            }
        };
        set(0xC, 0x84);
        if modified {
            set(0x10, 0x88);
        }
    }
}
