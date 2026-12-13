//! Files removed while still open (ext4-4, ext4-5): kept on the volume,
//! with no name, until they are let go - and freed by Linux's mount,
//! e2fsck or this crate's mount if a cut comes first.
//!
//! ext4 has two places for them, and this crate writes both, as Linux:
//! - **the orphan file** (orphan_file, e2fsprogs 1.47's default): an
//!   inode the superblock names (s_orphan_file_inum) whose blocks are
//!   slots of inode numbers, each block ending in a magic number and a
//!   checksum. While a slot is taken the volume carries orphan_present
//!   (read-only compatible: a writer that doesn't know the file must
//!   not write), else e2fsck takes the slots for damage;
//! - **the orphan list** (s_last_orphan): the superblock names the first
//!   orphan, each orphan's deletion time names the next. Used without
//!   orphan_file, or when every slot of the file is taken.

use alloc::vec;
use alloc::vec::Vec;

use crate::dir::check_name;
use crate::write::{put16, put32};
use crate::{crc32c, u16_at, u32_at, Device, Error, Ext4, Kind};

/// Where the superblock names the first orphan of the list.
const LAST_ORPHAN: usize = 0xE8;
/// Where the superblock names the orphan file's inode.
const ORPHAN_FILE_INODE: usize = 0x280;
/// The compatible feature: the volume has an orphan file.
const COMPAT_ORPHAN_FILE: u32 = 0x1000;
/// The read-only compatible feature: the orphan file has orphans.
pub(crate) const RO_COMPAT_ORPHAN_PRESENT: u32 = 0x10000;
/// An orphan file block's magic number, in its tail.
const ORPHAN_MAGIC: u32 = 0x0B10_CA04;

/// The orphan file: its inode number, generation, and its blocks.
struct OrphanFile {
    number: u32,
    generation: u32,
    blocks: Vec<u64>,
}

impl<D: Device> Ext4<D> {
    /// The name `name` in directory `parent` taken away, as `unlink`, but
    /// a file losing its last name kept - in the orphan file, else on the
    /// orphan list - for its readers, until `release_orphan`. Its inode.
    pub fn orphan(&mut self, parent: u32, name: &[u8]) -> Result<u32, Error> {
        let mut orphaned = false;
        let number = self.transaction(|v| {
            check_name(name)?;
            let number = v.find_in(parent, name)?;
            let mut inode = v.inode(number)?;
            if inode.kind() == Kind::Directory {
                return Err(Error::IsDirectory);
            }
            v.remove_name(parent, name)?;
            let links = u16_at(&inode.raw, 0x1A);
            if links > 1 {
                put16(&mut inode.raw, 0x1A, links - 1);
            } else {
                put16(&mut inode.raw, 0x1A, 0);
                if !v.file_orphan(number)? {
                    let head = u32_at(&v.superblock()?, LAST_ORPHAN);
                    put32(&mut inode.raw, 0x14, head);
                    v.change_superblock(|sb| put32(sb, LAST_ORPHAN, number))?;
                }
                orphaned = true;
            }
            v.touch(&mut inode, false);
            v.put_inode(&mut inode)?;
            Ok(number)
        })?;
        if orphaned {
            self.orphans.insert(number);
        }
        Ok(number)
    }

    /// A file `orphan` kept, let go: freed if it is an orphan (it has no
    /// name), else left (it has another).
    pub fn release_orphan(&mut self, number: u32) -> Result<(), Error> {
        if !self.orphans.contains(&number) {
            return Ok(());
        }
        self.transaction(|v| {
            let inode = v.inode(number)?;
            v.unorphan(number, u32_at(&inode.raw, 0x14))?;
            v.release(inode)
        })?;
        self.orphans.remove(&number);
        Ok(())
    }

    /// A file `orphan` kept, given the name `name` in `parent` again.
    pub fn adopt(&mut self, number: u32, parent: u32, name: &[u8]) -> Result<(), Error> {
        let was_orphan = self.orphans.contains(&number);
        self.transaction(|v| {
            v.check_new(parent, name)?;
            let mut inode = v.inode(number)?;
            if was_orphan {
                v.unorphan(number, u32_at(&inode.raw, 0x14))?;
                put32(&mut inode.raw, 0x14, 0);
                put16(&mut inode.raw, 0x1A, 1);
            } else {
                let links = u16_at(&inode.raw, 0x1A);
                put16(&mut inode.raw, 0x1A, links + 1);
            }
            v.touch(&mut inode, false);
            v.put_inode(&mut inode)?;
            let kind = if inode.kind() == Kind::Symlink { 7 } else { 1 };
            v.insert_name(parent, name, number, kind)
        })?;
        self.orphans.remove(&number);
        Ok(())
    }

    /// Inode `number` no longer an orphan: its slot in the orphan file
    /// emptied, or (whose next on the list is `next`) taken off the list.
    fn unorphan(&mut self, number: u32, next: u32) -> Result<(), Error> {
        if self.file_unorphan(number)? {
            return Ok(());
        }
        let head = u32_at(&self.superblock()?, LAST_ORPHAN);
        if head == number {
            return self.change_superblock(|sb| put32(sb, LAST_ORPHAN, next));
        }
        let mut at = head;
        for _ in 0..self.inodes {
            if at == 0 {
                break;
            }
            let mut inode = self.inode(at)?;
            let after = u32_at(&inode.raw, 0x14);
            if after == number {
                put32(&mut inode.raw, 0x14, next);
                return self.put_inode(&mut inode);
            }
            at = after;
        }
        Err(Error::Corrupt("an orphan is in neither the orphan file nor the orphan list"))
    }

    // ---- the orphan file ----------------------------------------------------

    /// The orphan file, if the volume has one.
    fn orphan_file(&mut self) -> Result<Option<OrphanFile>, Error> {
        let sb = self.superblock()?;
        let number = u32_at(&sb, ORPHAN_FILE_INODE);
        if u32_at(&sb, 0x5C) & COMPAT_ORPHAN_FILE == 0 || number == 0 {
            return Ok(None);
        }
        let inode = self.inode(number)?;
        let size = inode.size();
        if size == 0 || size % (1 << self.block_shift) != 0 {
            return Err(Error::Corrupt("the orphan file is not a whole number of blocks"));
        }
        let mut blocks = Vec::new();
        for logical in 0..size >> self.block_shift {
            match self.map(&inode, logical)? {
                Some(block) => blocks.push(block),
                None => return Err(Error::Corrupt("the orphan file has a hole")),
            }
        }
        Ok(Some(OrphanFile { number, generation: inode.generation(), blocks }))
    }

    /// Slots in each orphan file block.
    fn orphan_slots(&self) -> usize {
        ((1usize << self.block_shift) - 8) / 4
    }

    /// The checksum of orphan file block `block`, as Linux's
    /// ext4_orphan_file_block_csum: the volume's seed, the file's inode
    /// number and generation, the block's number, then its slots.
    fn orphan_block_sum(&self, file: &OrphanFile, block: u64, bytes: &[u8]) -> Option<u32> {
        let seed = self.csum_seed?;
        let sum = crc32c(seed, &file.number.to_le_bytes());
        let sum = crc32c(sum, &file.generation.to_le_bytes());
        let sum = crc32c(sum, &block.to_le_bytes());
        Some(crc32c(sum, &bytes[..self.orphan_slots() * 4]))
    }

    /// Orphan file block `block`, read and checked.
    fn orphan_block(&mut self, file: &OrphanFile, block: u64) -> Result<Vec<u8>, Error> {
        let bytes = self.read_block(block)?;
        let tail = bytes.len() - 8;
        if u32_at(&bytes, tail) != ORPHAN_MAGIC {
            return Err(Error::Corrupt("an orphan file block has no magic number"));
        }
        if let Some(sum) = self.orphan_block_sum(file, block, &bytes) {
            if u32_at(&bytes, tail + 4) != sum {
                return Err(Error::Corrupt("an orphan file block's checksum is wrong"));
            }
        }
        Ok(bytes)
    }

    /// Orphan file block `block` as `bytes`, its checksum set.
    fn put_orphan_block(&mut self, file: &OrphanFile, block: u64, mut bytes: Vec<u8>) {
        if let Some(sum) = self.orphan_block_sum(file, block, &bytes) {
            let tail = bytes.len() - 4;
            put32(&mut bytes, tail, sum);
        }
        self.put(block, bytes);
    }

    /// Sets or clears orphan_present.
    fn mark_orphans_present(&mut self, present: bool) -> Result<(), Error> {
        let ro_compat = u32_at(&self.superblock()?, 0x64);
        let wanted = if present { ro_compat | RO_COMPAT_ORPHAN_PRESENT } else { ro_compat & !RO_COMPAT_ORPHAN_PRESENT };
        if wanted != ro_compat {
            self.change_superblock(|sb| put32(sb, 0x64, wanted))?;
        }
        Ok(())
    }

    /// Inode `number` put in the orphan file's first free slot, as
    /// orphan_present says. False if there is no orphan file, or no free
    /// slot in it (then the list takes it, as Linux's ext4_orphan_add).
    fn file_orphan(&mut self, number: u32) -> Result<bool, Error> {
        let Some(file) = self.orphan_file()? else { return Ok(false) };
        for &block in &file.blocks {
            let mut bytes = self.orphan_block(&file, block)?;
            if let Some(slot) = (0..self.orphan_slots()).find(|&slot| u32_at(&bytes, slot * 4) == 0) {
                put32(&mut bytes, slot * 4, number);
                self.put_orphan_block(&file, block, bytes);
                self.mark_orphans_present(true)?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Inode `number`'s slot in the orphan file emptied; orphan_present
    /// cleared with the last. False if it has none.
    fn file_unorphan(&mut self, number: u32) -> Result<bool, Error> {
        let Some(file) = self.orphan_file()? else { return Ok(false) };
        let mut found = false;
        let mut others = false;
        for &block in &file.blocks {
            let mut bytes = self.orphan_block(&file, block)?;
            let mut changed = false;
            for slot in 0..self.orphan_slots() {
                match u32_at(&bytes, slot * 4) {
                    0 => {}
                    n if n == number && !found => {
                        put32(&mut bytes, slot * 4, 0);
                        found = true;
                        changed = true;
                    }
                    _ => others = true,
                }
            }
            if changed {
                self.put_orphan_block(&file, block, bytes);
            }
        }
        if found && !others {
            self.mark_orphans_present(false)?;
        }
        Ok(found)
    }

    // ---- at mount -----------------------------------------------------------

    /// At mount, a volume written: the orphans a Linux (or this crate)
    /// left - files removed while open, then cut off - freed, as Linux's
    /// mount frees them, from the orphan file and from the list; the file
    /// emptied, orphan_present cleared, the list ended.
    pub(crate) fn clear_orphans(&mut self) -> Result<(), Error> {
        let sb = self.superblock()?;
        let present = u32_at(&sb, 0x64) & RO_COMPAT_ORPHAN_PRESENT != 0;
        let mut at = u32_at(&sb, LAST_ORPHAN);
        let mut chain = Vec::new();
        while at != 0 {
            if at > self.inodes || chain.len() as u32 >= self.inodes || chain.contains(&at) {
                return Err(Error::Corrupt("the orphan list is not a list"));
            }
            chain.push(at);
            let mut raw = vec![0u8; self.inode_size];
            let (block, within) = self.inode_place(at)?;
            self.read_block_part(block, within, &mut raw)?;
            at = u32_at(&raw, 0x14);
        }
        // The file's slots, read only with orphan_present: without it
        // they are not orphans (e2fsck takes them for damage).
        let file = if present { self.orphan_file()? } else { None };
        let mut in_file = Vec::new();
        let mut used_blocks = Vec::new();
        if let Some(file) = &file {
            for &block in &file.blocks {
                let bytes = self.orphan_block(file, block)?;
                let before = in_file.len();
                for slot in 0..self.orphan_slots() {
                    let n = u32_at(&bytes, slot * 4);
                    if n != 0 {
                        if n > self.inodes || n < 11 || in_file.contains(&n) || chain.contains(&n) {
                            return Err(Error::Corrupt("the orphan file names an inode twice, or one that cannot be"));
                        }
                        in_file.push(n);
                    }
                }
                if in_file.len() > before {
                    used_blocks.push(block);
                }
            }
        }
        if chain.is_empty() && in_file.is_empty() && !present {
            return Ok(());
        }
        self.orphans.extend(chain.iter().chain(&in_file));
        let result = self.transaction(|v| {
            for &number in chain.iter().chain(&in_file) {
                let mut inode = v.inode(number)?;
                if u16_at(&inode.raw, 0x1A) == 0 {
                    v.release(inode)?;
                } else if chain.contains(&number) {
                    put32(&mut inode.raw, 0x14, 0);
                    v.put_inode(&mut inode)?;
                }
            }
            if let Some(file) = &file {
                for &block in &used_blocks {
                    let mut bytes = v.orphan_block(file, block)?;
                    bytes[..v.orphan_slots() * 4].fill(0);
                    v.put_orphan_block(file, block, bytes);
                }
            }
            v.mark_orphans_present(false)?;
            v.change_superblock(|sb| put32(sb, LAST_ORPHAN, 0))
        });
        for number in chain.iter().chain(&in_file) {
            self.orphans.remove(number);
        }
        result
    }
}
