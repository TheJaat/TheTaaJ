//! Writing (ext4-3): every change to the volume's metadata goes through
//! its journal, as Linux's ext4 does in data=ordered mode.
//!
//! A change is made in memory first: each metadata block it touches -
//! bitmaps, group descriptors, the superblock, inode table blocks, extent
//! tree nodes, directory blocks - read, changed, its checksum set, and
//! kept in `pending` (which every read looks in first). Then `commit`:
//!
//! 1. the files' new bytes, already written to their blocks (blocks no
//!    committed metadata points at yet, or a file's own in place), are
//!    flushed;
//! 2. the transaction - descriptor blocks, the metadata blocks, then the
//!    commit block - is written into the journal's ring from its first
//!    block, the volume marked needs_recovery and the journal's start set
//!    before the commit block, each step flushed;
//! 3. checkpoint: each block written to its home;
//! 4. the journal emptied (its start 0, its sequence one on), then
//!    needs_recovery cleared.
//!
//! A cut before the commit block leaves the old volume (the journal's
//! incomplete transaction is not replayed); a cut after it leaves a
//! journal that Linux's mount, e2fsck, and this crate's own mount (ext4-2)
//! replay to the new one. Blocks freed by a transaction are not given out
//! again until it is written: until then they are their old file's.
//!
//! Only a volume whose journal is empty and whose every feature this
//! crate writes is written; any other is read only, and
//! `read_only_because` says why.

use alloc::vec;
use alloc::vec::Vec;

use crate::{crc16, crc32c, u16_at, u32_at, Device, Error, Ext4, Inode, GOOD_OLD_INODE, INCOMPAT_META_BG, INCOMPAT_RECOVER, RO_COMPAT_GDT_CSUM, SUPERBLOCK, SUPERBLOCK_CHECKSUM, SUPERBLOCK_SIZE};

/// A group's flags: its inode bitmap, its block bitmap never set up.
const BG_INODE_UNINIT: u16 = 0x1;
const BG_BLOCK_UNINIT: u16 = 0x2;

/// The incompatible features this crate writes, and the read-only
/// compatible ones (a writer must know every one of those).
const INCOMPAT_WRITTEN: u32 = 0x0002 | 0x0010 | 0x0040 | 0x0080 | 0x0200 | 0x2000 | 0x4000;
const RO_COMPAT_WRITTEN: u32 = 0x0001 | 0x0002 | 0x0004 | 0x0008 | 0x0010 | 0x0020 | 0x0040 | 0x0400;

/// Why a volume with an incompatible or read-only-compatible feature
/// this crate does not write is read only.
const NOT_WRITTEN: [(bool, u32, &str); 14] = [
    (true, 0x10000, "it uses encryption, which is not written here"),
    (true, 0x20000, "it uses casefold, which is not written here"),
    (true, 0x0100, "it uses mmp (multiple-mount protection), which is not written here"),
    (true, 0x0400, "it uses ea_inode, which is not written here"),
    (true, 0x8000, "it uses inline_data, which is not written here"),
    (false, 0x0100, "it uses quota, which is not written here"),
    (false, 0x0200, "it uses bigalloc, which is not written here"),
    (false, 0x0800, "it uses replica, which is not written here"),
    (false, 0x1000, "it is marked read-only (the readonly feature)"),
    (false, 0x2000, "it uses project quotas, which are not written here"),
    (false, 0x4000, "it uses shared_blocks, which is not written here"),
    (false, 0x8000, "it uses verity, which is not written here"),
    (false, 0x10000, "it has orphans to finish (orphan_present): Linux or e2fsck must first"),
    (false, 0, "it uses a feature not written here"),
];

pub(crate) fn put16(bytes: &mut [u8], at: usize, value: u16) {
    bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

pub(crate) fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

impl<D: Device> Ext4<D> {
    /// Why nothing is written to this volume, or None if it may be.
    pub fn read_only_because(&self) -> Option<&'static str> {
        self.read_only_because
    }

    /// Makes it read only, saying why (a disk that cannot be written).
    pub fn set_read_only(&mut self, why: &'static str) {
        self.read_only_because.get_or_insert(why);
    }

    /// Where the time comes from: nanoseconds since 1970. Without a
    /// clock, times are left as they are.
    pub fn set_clock(&mut self, clock: fn() -> u64) {
        self.clock = Some(clock);
    }

    /// The time now, as an inode keeps it: seconds, and the extra field
    /// (the epoch bits and nanoseconds).
    pub(crate) fn now(&self) -> Option<(u32, u32)> {
        self.clock.map(|clock| {
            let ns = clock();
            let seconds = ns / 1_000_000_000;
            let nanoseconds = (ns % 1_000_000_000) as u32;
            (seconds as u32, ((seconds >> 32) as u32 & 3) | (nanoseconds << 2))
        })
    }

    /// Decides at mount whether the volume is written: see
    /// `read_only_because`.
    pub(crate) fn decide_writable(&mut self) {
        self.read_only_because = match self.why_read_only() {
            Ok(why) => why,
            Err(_) => Some("its journal could not be read, to be written through"),
        };
        if self.read_only_because.is_none() && self.clear_orphans().is_err() {
            self.read_only_because = Some("its orphan list (files removed while open) could not be cleared");
        }
    }

    fn why_read_only(&mut self) -> Result<Option<&'static str>, Error> {
        if self.mounted_recovering {
            return Ok(Some("it was not unmounted cleanly: its journal was replayed in memory only, and Linux or e2fsck must replay it on the disk first"));
        }
        if !self.clean() {
            return Ok(Some("it was not unmounted cleanly: e2fsck should check it first"));
        }
        if self.has_errors() {
            return Ok(Some("Linux found errors in it that e2fsck has not mended"));
        }
        if !self.journaled() {
            return Ok(Some("it has no journal (ext2's), and every change here goes through one"));
        }
        for &(incompat, bit, why) in &NOT_WRITTEN {
            let set = if incompat { self.incompat } else { self.ro_compat };
            if bit != 0 && set & bit != 0 {
                return Ok(Some(why));
            }
        }
        if self.incompat & !(INCOMPAT_WRITTEN | INCOMPAT_RECOVER) != 0 || self.ro_compat & !RO_COMPAT_WRITTEN != 0 {
            return Ok(Some(NOT_WRITTEN[NOT_WRITTEN.len() - 1].2));
        }
        if self.incompat & 0x0040 == 0 {
            return Ok(Some("its files are ext3's (no extents feature), mapped by indirect blocks, which are not written here"));
        }
        if self.block_shift > 15 {
            return Ok(Some("its blocks are 64 KiB, which are not written here"));
        }
        let sb = self.superblock()?;
        let journal = u32_at(&sb, 0xE0);
        if journal == 0 {
            return Ok(Some("its journal is on another device"));
        }
        if self.incompat & INCOMPAT_RECOVER != 0 {
            return Ok(Some("it is marked as needing its journal replayed"));
        }
        self.journal_writable(journal)
    }

    /// The error a change gets on a volume not written, or Ok.
    pub(crate) fn may_write(&self) -> Result<(), Error> {
        match self.read_only_because {
            Some(why) => Err(Error::ReadOnly(why)),
            None => Ok(()),
        }
    }

    // ---- the transaction being made ----------------------------------------

    /// Block `block` as the transaction has it now.
    pub(crate) fn put(&mut self, block: u64, bytes: Vec<u8>) {
        self.desc_cache = None;
        self.map_cache = None;
        self.pending.insert(block, bytes);
    }

    /// Drops the transaction being made: nothing it changed is written.
    pub(crate) fn abandon(&mut self) {
        self.pending.clear();
        self.freed_now.clear();
        self.desc_cache = None;
        self.map_cache = None;
    }

    /// Bytes written straight to the volume (a file's own): `data` at
    /// block `block`, from `within`.
    pub(crate) fn write_data(&mut self, block: u64, within: usize, data: &[u8]) -> Result<(), Error> {
        if block >= self.blocks || within + data.len() > 1 << self.block_shift {
            return Err(Error::Corrupt("a block number is outside the volume"));
        }
        if self.pending.contains_key(&block) {
            return Err(Error::Corrupt("a file's block is metadata in the same change"));
        }
        self.device.write((block << self.block_shift) + within as u64, data)?;
        Ok(())
    }

    /// The superblock's block and its place in it.
    fn superblock_place(&self) -> (u64, usize) {
        let block = SUPERBLOCK >> self.block_shift;
        (block, (SUPERBLOCK - (block << self.block_shift)) as usize)
    }

    /// The superblock as the transaction has it, changed by `change`, its
    /// checksum set.
    pub(crate) fn change_superblock(&mut self, change: impl FnOnce(&mut [u8])) -> Result<(), Error> {
        let (block, within) = self.superblock_place();
        let mut bytes = self.read_block(block)?;
        let sb = &mut bytes[within..within + SUPERBLOCK_SIZE];
        change(sb);
        if self.csum_seed.is_some() {
            let sum = crc32c(!0, &sb[..SUPERBLOCK_CHECKSUM]);
            put32(sb, SUPERBLOCK_CHECKSUM, sum);
        }
        self.put(block, bytes);
        Ok(())
    }

    /// The free counts in the superblock moved by `blocks` and `inodes`.
    fn count_free(&mut self, blocks: i64, inodes: i64) -> Result<(), Error> {
        let wide = self.desc_size >= 64;
        self.change_superblock(|sb| {
            let free = (u64::from(u32_at(sb, 0xC)) | if wide { u64::from(u32_at(sb, 0x158)) << 32 } else { 0 }) as i64 + blocks;
            put32(sb, 0xC, free as u32);
            if wide {
                put32(sb, 0x158, (free as u64 >> 32) as u32);
            }
            put32(sb, 0x10, (i64::from(u32_at(sb, 0x10)) + inodes) as u32);
        })?;
        self.free_blocks = (self.free_blocks as i64 + blocks) as u64;
        self.free_inodes = (i64::from(self.free_inodes) + inodes) as u32;
        Ok(())
    }

    // ---- group descriptors -------------------------------------------------

    /// Group `group`'s descriptor's bytes, as the transaction has them.
    pub(crate) fn desc(&mut self, group: u32) -> Result<Vec<u8>, Error> {
        self.group(group)?;
        let (block, at) = self.desc_place(group);
        let bytes = self.read_block(block)?;
        Ok(bytes[at..at + self.desc_size].to_vec())
    }

    /// Group `group`'s descriptor written back, its checksum set.
    pub(crate) fn put_desc(&mut self, group: u32, mut d: Vec<u8>) -> Result<(), Error> {
        if let Some(seed) = self.csum_seed {
            let mut sum = crc32c(seed, &group.to_le_bytes());
            sum = crc32c(sum, &d[..0x1E]);
            sum = crc32c(sum, &[0, 0]);
            sum = crc32c(sum, &d[0x20..]);
            put16(&mut d, 0x1E, sum as u16);
        } else if self.ro_compat & RO_COMPAT_GDT_CSUM != 0 {
            let mut sum = crc16(!0, &self.uuid);
            sum = crc16(sum, &group.to_le_bytes());
            sum = crc16(sum, &d[..0x1E]);
            if self.desc_size > 0x20 {
                sum = crc16(sum, &d[0x20..]);
            }
            put16(&mut d, 0x1E, sum);
        }
        let (block, at) = self.desc_place(group);
        let mut bytes = self.read_block(block)?;
        bytes[at..at + self.desc_size].copy_from_slice(&d);
        self.put(block, bytes);
        Ok(())
    }

    /// A descriptor's field of `lo` (2 or 4 bytes, `size`) and, with
    /// 64-byte descriptors, its high half at `hi`.
    pub(crate) fn field(&self, d: &[u8], lo: usize, hi: usize, size: usize) -> u64 {
        let wide = self.desc_size >= 64;
        if size == 2 {
            u64::from(u16_at(d, lo)) | if wide { u64::from(u16_at(d, hi)) << 16 } else { 0 }
        } else {
            u64::from(u32_at(d, lo)) | if wide { u64::from(u32_at(d, hi)) << 32 } else { 0 }
        }
    }

    pub(crate) fn set_field(&self, d: &mut [u8], lo: usize, hi: usize, size: usize, value: u64) {
        let wide = self.desc_size >= 64;
        if size == 2 {
            put16(d, lo, value as u16);
            if wide {
                put16(d, hi, (value >> 16) as u16);
            }
        } else {
            put32(d, lo, value as u32);
            if wide {
                put32(d, hi, (value >> 32) as u32);
            }
        }
    }

    fn checked_groups(&self) -> bool {
        self.csum_seed.is_some() || self.ro_compat & RO_COMPAT_GDT_CSUM != 0
    }

    // ---- bitmaps -------------------------------------------------------------

    /// Group `group`'s block bitmap (or, `inodes`, its inode bitmap), as
    /// the transaction has it: one never set up (BLOCK_UNINIT,
    /// INODE_UNINIT) made as Linux makes it.
    fn bitmap(&mut self, group: u32, inodes: bool) -> Result<(u64, Vec<u8>), Error> {
        let d = self.desc(group)?;
        let block = if inodes { self.field(&d, 0x4, 0x24, 4) } else { self.field(&d, 0x0, 0x20, 4) };
        if block >= self.blocks || block < self.first_data_block {
            return Err(Error::Corrupt("a group's bitmap is outside the volume"));
        }
        let flags = u16_at(&d, 0x12);
        let bits = 8usize << self.block_shift;
        if self.checked_groups() && inodes && flags & BG_INODE_UNINIT != 0 {
            let mut bytes = vec![0u8; 1 << self.block_shift];
            mark(&mut bytes, self.inodes_per_group as usize, bits);
            return Ok((block, bytes));
        }
        if self.checked_groups() && !inodes && flags & BG_BLOCK_UNINIT != 0 {
            return Ok((block, self.first_block_bitmap(group, &d)?));
        }
        Ok((block, self.read_block(block)?))
    }

    /// A block bitmap as Linux sets one up (ext4_init_block_bitmap): the
    /// superblock's copy and the descriptors (if the group has them), the
    /// group's own bitmaps and inode table (where they are in it), and
    /// the bits past its last block.
    fn first_block_bitmap(&mut self, group: u32, d: &[u8]) -> Result<Vec<u8>, Error> {
        if self.incompat & INCOMPAT_META_BG != 0 {
            return Err(Error::NotWritten("a group never used, on a meta_bg volume"));
        }
        let mut bytes = vec![0u8; 1 << self.block_shift];
        let start = self.first_data_block + u64::from(group) * self.blocks_per_group;
        let count = self.blocks_per_group.min(self.blocks - start);
        if self.has_super(group) {
            let sb = self.superblock()?;
            let descriptors = (u64::from(self.groups) * self.desc_size as u64).div_ceil(1 << self.block_shift);
            let reserved = u64::from(u16_at(&sb, 0xCE));
            mark(&mut bytes, 0, (1 + descriptors + reserved) as usize);
        }
        let table = (u64::from(self.inodes_per_group) * self.inode_size as u64).div_ceil(1 << self.block_shift);
        let own = [(self.field(d, 0x0, 0x20, 4), 1), (self.field(d, 0x4, 0x24, 4), 1), (self.field(d, 0x8, 0x28, 4), table)];
        for (first, length) in own {
            for b in first..first + length {
                if b >= start && b < start + count {
                    mark(&mut bytes, (b - start) as usize, (b - start + 1) as usize);
                }
            }
        }
        mark(&mut bytes, count as usize, 8 << self.block_shift);
        Ok(bytes)
    }

    /// A bitmap written back: its group's flag that it was never set up
    /// cleared, its checksum in the descriptor set (metadata_csum).
    fn put_bitmap(&mut self, inodes: bool, block: u64, bytes: Vec<u8>, d: &mut [u8]) {
        let flags = u16_at(d, 0x12) & !if inodes { BG_INODE_UNINIT } else { BG_BLOCK_UNINIT };
        put16(d, 0x12, flags);
        if let Some(seed) = self.csum_seed {
            let size = if inodes { self.inodes_per_group as usize / 8 } else { (self.blocks_per_group / 8) as usize };
            let sum = crc32c(seed, &bytes[..size]);
            let (lo, hi) = if inodes { (0x1A, 0x3A) } else { (0x18, 0x38) };
            put16(d, lo, sum as u16);
            if self.desc_size >= 64 {
                put16(d, hi, (sum >> 16) as u16);
            }
        }
        self.put(block, bytes);
    }

    // ---- blocks --------------------------------------------------------------

    /// The group block `block` is in.
    pub(crate) fn group_of(&self, block: u64) -> u32 {
        (block.saturating_sub(self.first_data_block) / self.blocks_per_group).min(u64::from(self.groups) - 1) as u32
    }

    /// `count` free blocks, as few runs as can be, from `goal` on (and
    /// round the volume): taken in their bitmaps, the counts moved.
    pub(crate) fn alloc_blocks(&mut self, goal: u64, count: u64) -> Result<Vec<(u64, u64)>, Error> {
        if count == 0 {
            return Ok(Vec::new());
        }
        if count > self.free_blocks {
            return Err(Error::Full);
        }
        let mut out: Vec<(u64, u64)> = Vec::new();
        let mut want = count;
        let first_group = self.group_of(goal.max(self.first_data_block));
        for n in 0..self.groups {
            if want == 0 {
                break;
            }
            let group = (first_group + n) % self.groups;
            let mut d = self.desc(group)?;
            let free = self.field(&d, 0xC, 0x2C, 2);
            if free == 0 {
                continue;
            }
            let (block, mut bits) = self.bitmap(group, false)?;
            let start = self.first_data_block + u64::from(group) * self.blocks_per_group;
            let size = self.blocks_per_group.min(self.blocks - start);
            let from = if n == 0 && goal > start { (goal - start).min(size) } else { 0 };
            let mut taken = 0;
            // From the goal to the group's end, then from its start.
            for (lo, hi) in [(from, size), (0, from)] {
                let mut i = lo;
                while i < hi && want > 0 {
                    let free_here = |i: u64, bits: &[u8], me: &Self| bits[(i / 8) as usize] & (1 << (i % 8)) == 0 && !me.freed_now.contains(&(start + i));
                    if !free_here(i, &bits, self) {
                        i += 1;
                        continue;
                    }
                    let mut j = i;
                    while j < hi && j - i < want && free_here(j, &bits, self) {
                        bits[(j / 8) as usize] |= 1 << (j % 8);
                        j += 1;
                    }
                    let run = (start + i, j - i);
                    match out.last_mut() {
                        Some(last) if last.0 + last.1 == run.0 => last.1 += run.1,
                        _ => out.push(run),
                    }
                    want -= j - i;
                    taken += j - i;
                    i = j;
                }
            }
            if taken > 0 {
                self.put_bitmap(false, block, bits, &mut d);
                self.set_field(&mut d, 0xC, 0x2C, 2, free.saturating_sub(taken));
                self.put_desc(group, d)?;
            }
        }
        if want > 0 {
            return Err(Error::Full);
        }
        self.count_free(-(count as i64), 0)?;
        Ok(out)
    }

    /// Blocks `first`.. (`count` of them) freed: not given out again by
    /// this transaction.
    pub(crate) fn free_blocks_run(&mut self, first: u64, count: u64) -> Result<(), Error> {
        let mut at = first;
        let end = first + count;
        while at < end {
            let group = self.group_of(at);
            let start = self.first_data_block + u64::from(group) * self.blocks_per_group;
            let stop = end.min(start + self.blocks_per_group);
            let mut d = self.desc(group)?;
            let (block, mut bits) = self.bitmap(group, false)?;
            for b in at..stop {
                let i = b - start;
                if bits[(i / 8) as usize] & (1 << (i % 8)) == 0 {
                    return Err(Error::Corrupt("a block freed that is free already"));
                }
                bits[(i / 8) as usize] &= !(1 << (i % 8));
                self.freed_now.insert(b);
            }
            self.put_bitmap(false, block, bits, &mut d);
            let free = self.field(&d, 0xC, 0x2C, 2);
            self.set_field(&mut d, 0xC, 0x2C, 2, free + (stop - at));
            self.put_desc(group, d)?;
            at = stop;
        }
        self.count_free(count as i64, 0)
    }

    // ---- inodes --------------------------------------------------------------

    /// Where inode `number` is: its block and its place in it.
    pub(crate) fn inode_place(&mut self, number: u32) -> Result<(u64, usize), Error> {
        if number == 0 || number > self.inodes {
            return Err(Error::Corrupt("an inode number is outside the volume"));
        }
        let group = (number - 1) / self.inodes_per_group;
        let index = (number - 1) % self.inodes_per_group;
        let d = self.desc(group)?;
        let table = self.field(&d, 0x8, 0x28, 4);
        let at = u64::from(index) * self.inode_size as u64;
        Ok((table + (at >> self.block_shift), (at & ((1 << self.block_shift) - 1)) as usize))
    }

    /// An inode written back, its checksum set (metadata_csum).
    pub(crate) fn put_inode(&mut self, inode: &mut Inode) -> Result<(), Error> {
        if let Some(seed) = self.inode_seed(inode.number, inode.generation()) {
            let has_hi = inode.has(0x82, 2);
            let raw = &mut inode.raw;
            put16(raw, 0x7C, 0);
            if has_hi {
                put16(raw, 0x82, 0);
            }
            let mut sum = crc32c(seed, &raw[..GOOD_OLD_INODE]);
            if raw.len() > GOOD_OLD_INODE {
                sum = crc32c(sum, &raw[GOOD_OLD_INODE..]);
            }
            put16(raw, 0x7C, sum as u16);
            if has_hi {
                put16(raw, 0x82, (sum >> 16) as u16);
            }
        }
        let (block, at) = self.inode_place(inode.number)?;
        let mut bytes = self.read_block(block)?;
        bytes[at..at + self.inode_size].copy_from_slice(&inode.raw);
        self.put(block, bytes);
        Ok(())
    }

    /// A free inode, near group `near` (a directory's: in the emptiest
    /// group with free inodes from there): taken in its bitmap, the
    /// counts moved, its group's unused inodes fewer if it was one.
    pub(crate) fn alloc_inode(&mut self, near: u32, directory: bool) -> Result<u32, Error> {
        if self.free_inodes == 0 {
            return Err(Error::Full);
        }
        for n in 0..self.groups {
            let group = (near + n) % self.groups;
            let mut d = self.desc(group)?;
            let free = self.field(&d, 0xE, 0x2E, 2);
            if free == 0 {
                continue;
            }
            let (block, mut bits) = self.bitmap(group, true)?;
            let Some(index) = (0..self.inodes_per_group).find(|&i| bits[(i / 8) as usize] & (1 << (i % 8)) == 0) else {
                continue;
            };
            // The first ten inodes are the volume's own.
            let number = group * self.inodes_per_group + index + 1;
            if number < 11 {
                return Err(Error::Corrupt("a reserved inode is free in its bitmap"));
            }
            bits[(index / 8) as usize] |= 1 << (index % 8);
            self.put_bitmap(true, block, bits, &mut d);
            self.set_field(&mut d, 0xE, 0x2E, 2, free - 1);
            if directory {
                let dirs = self.field(&d, 0x10, 0x30, 2);
                self.set_field(&mut d, 0x10, 0x30, 2, dirs + 1);
            }
            if self.checked_groups() {
                let unused = self.field(&d, 0x1C, 0x32, 2);
                let used = u64::from(self.inodes_per_group) - unused;
                if u64::from(index) >= used {
                    self.set_field(&mut d, 0x1C, 0x32, 2, u64::from(self.inodes_per_group) - u64::from(index) - 1);
                }
            }
            self.put_desc(group, d)?;
            self.count_free(0, -1)?;
            return Ok(number);
        }
        Err(Error::Full)
    }

    /// Inode `number` freed in its bitmap, the counts moved.
    pub(crate) fn free_inode(&mut self, number: u32, directory: bool) -> Result<(), Error> {
        let group = (number - 1) / self.inodes_per_group;
        let index = (number - 1) % self.inodes_per_group;
        let mut d = self.desc(group)?;
        let (block, mut bits) = self.bitmap(group, true)?;
        if bits[(index / 8) as usize] & (1 << (index % 8)) == 0 {
            return Err(Error::Corrupt("an inode freed that is free already"));
        }
        bits[(index / 8) as usize] &= !(1 << (index % 8));
        self.put_bitmap(true, block, bits, &mut d);
        let free = self.field(&d, 0xE, 0x2E, 2);
        self.set_field(&mut d, 0xE, 0x2E, 2, free + 1);
        if directory {
            let dirs = self.field(&d, 0x10, 0x30, 2);
            self.set_field(&mut d, 0x10, 0x30, 2, dirs.saturating_sub(1));
        }
        self.put_desc(group, d)?;
        self.count_free(0, 1)
    }

    // ---- commit --------------------------------------------------------------

    /// The transaction made: written through the journal, then home (see
    /// the module's description). Nothing to write, nothing done.
    pub(crate) fn commit(&mut self) -> Result<(), Error> {
        if self.pending.is_empty() {
            self.freed_now.clear();
            return Ok(());
        }
        let journal = u32_at(&self.superblock()?, 0xE0);
        // The superblock in the transaction, marked needs_recovery: so its
        // home copy keeps the mark until the journal is emptied.
        self.change_superblock(|sb| put32(sb, 0x60, u32_at(sb, 0x60) | INCOMPAT_RECOVER))?;
        let blocks = core::mem::take(&mut self.pending);
        let now = self.clock.map_or((0, 0), |clock| {
            let ns = clock();
            (ns / 1_000_000_000, (ns % 1_000_000_000) as u32)
        });
        let written = match self.lay_out(journal, &blocks, now) {
            Ok(written) => written,
            Err(error) => {
                self.abandon();
                return Err(error);
            }
        };
        let shift = self.block_shift;
        // 1. The files' bytes.
        self.device.flush()?;
        // 2. The transaction, the volume marked, the journal started; the
        // commit block.
        for (block, bytes) in &written.blocks {
            self.device.write(block << shift, bytes)?;
        }
        self.mark_recovering(true)?;
        self.device.write(written.superblock << shift, &written.started)?;
        self.device.flush()?;
        self.device.write(written.commit.0 << shift, &written.commit.1)?;
        self.device.flush()?;
        // 3. Home.
        for (block, bytes) in &blocks {
            self.device.write(block << shift, bytes)?;
        }
        self.device.flush()?;
        // 4. The journal emptied, then the mark taken off.
        self.device.write(written.superblock << shift, &written.emptied)?;
        self.device.flush()?;
        self.mark_recovering(false)?;
        self.device.flush()?;
        self.freed_now.clear();
        self.desc_cache = None;
        self.map_cache = None;
        Ok(())
    }

    /// The superblock on the disk, needs_recovery set or cleared: written
    /// straight there (as Linux does), not through the journal.
    fn mark_recovering(&mut self, on: bool) -> Result<(), Error> {
        let mut sb = vec![0u8; SUPERBLOCK_SIZE];
        self.device.read(SUPERBLOCK, &mut sb)?;
        let incompat = u32_at(&sb, 0x60);
        put32(&mut sb, 0x60, if on { incompat | INCOMPAT_RECOVER } else { incompat & !INCOMPAT_RECOVER });
        if self.csum_seed.is_some() {
            let sum = crc32c(!0, &sb[..SUPERBLOCK_CHECKSUM]);
            put32(&mut sb, SUPERBLOCK_CHECKSUM, sum);
        }
        self.device.write(SUPERBLOCK, &sb)?;
        Ok(())
    }
}

/// Bits `from`..`to` of a bitmap set.
fn mark(bytes: &mut [u8], from: usize, to: usize) {
    for i in from..to.min(bytes.len() * 8) {
        bytes[i / 8] |= 1 << (i % 8);
    }
}
