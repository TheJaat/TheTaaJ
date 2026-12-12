//! What else a file has, changed (ext4-4): symbolic links made, fast
//! (the target in the inode) and slow (in a block of its own); a file's
//! mode, owner and times set; its extended attributes' block given up
//! when it goes (counted down, or freed with its last user); and files
//! removed while still open, kept on the volume's orphan list until they
//! are let go - each change one transaction (`write.rs`).
//!
//! The orphan list is ext4's first one (s_last_orphan): the superblock
//! names the first orphan, each orphan's deletion time names the next.
//! Linux's mount and e2fsck both empty it - a file removed while open,
//! then cut off, is freed by either - and so does this crate's mount,
//! when the volume is written. Volumes with orphan_file keep the list
//! too: Linux and e2fsck read both.

use alloc::vec;
use alloc::vec::Vec;

use crate::dir::check_name;
use crate::extent::Extent;
use crate::write::{put16, put32};
use crate::{crc32c, u16_at, u32_at, Device, Error, Ext4, Inode, Kind, I_BLOCK};

/// An extended attributes block's magic number.
const XATTR_MAGIC: u32 = 0xEA02_0000;
/// Where the superblock names the first orphan.
const LAST_ORPHAN: usize = 0xE8;
/// The longest target a symbolic link may have (PATH_MAX, its NUL out).
const TARGET_MAX: usize = 4095;

/// A time in nanoseconds since 1970 as an inode keeps it: seconds, and
/// the extra field (epoch bits, nanoseconds).
fn encode(ns: u64) -> (u32, u32) {
    let seconds = ns / 1_000_000_000;
    let nanoseconds = (ns % 1_000_000_000) as u32;
    (seconds as u32, ((seconds >> 32) as u32 & 3) | (nanoseconds << 2))
}

impl<D: Device> Ext4<D> {
    // ---- extended attributes ----------------------------------------------

    /// The inode's extended attributes' block given up: one user fewer
    /// counted in it, or (its last) freed. The inode no longer names it.
    pub(crate) fn drop_attributes(&mut self, inode: &mut Inode) -> Result<(), Error> {
        let block = inode.xattr_block();
        if block == 0 {
            return Ok(());
        }
        if block >= self.blocks || block < self.first_data_block {
            return Err(Error::Corrupt("an extended attributes block is outside the volume"));
        }
        let mut bytes = self.read_block(block)?;
        if u32_at(&bytes, 0) != XATTR_MAGIC || u32_at(&bytes, 8) != 1 {
            return Err(Error::Corrupt("an extended attributes block has no magic number"));
        }
        let users = u32_at(&bytes, 4);
        if users <= 1 {
            self.free_blocks_run(block, 1)?;
        } else {
            put32(&mut bytes, 4, users - 1);
            if let Some(seed) = self.csum_seed {
                // As Linux's ext4_xattr_block_csum: the block's number,
                // then the block with its checksum taken as 0.
                put32(&mut bytes, 0x10, 0);
                let sum = crc32c(crc32c(seed, &block.to_le_bytes()), &bytes);
                put32(&mut bytes, 0x10, sum);
            }
            self.put(block, bytes);
        }
        put32(&mut inode.raw, 0x68, 0);
        put16(&mut inode.raw, 0x76, 0);
        Ok(())
    }

    // ---- symbolic links ---------------------------------------------------

    /// A symbolic link `name` in directory `parent`, to `target`: in the
    /// inode if it is shorter than its 60 bytes (fast), else in a block
    /// (slow), as Linux makes them. Its inode.
    pub fn symlink(&mut self, parent: u32, name: &[u8], target: &[u8]) -> Result<u32, Error> {
        if target.is_empty() || target.len() > TARGET_MAX || target.len() >= 1 << self.block_shift {
            return Err(Error::Name);
        }
        self.transaction(|v| {
            v.check_new(parent, name)?;
            let mut inode = v.new_inode(parent, 0o120777, 1)?;
            if target.len() < 60 {
                put32(&mut inode.raw, 0x20, 0);
                let room = &mut inode.raw[I_BLOCK..I_BLOCK + 60];
                room.fill(0);
                room[..target.len()].copy_from_slice(target);
                put32(&mut inode.raw, 0x4, target.len() as u32);
            } else {
                let goal = v.first_data_block + u64::from((inode.number - 1) / v.inodes_per_group) * v.blocks_per_group;
                let (physical, _) = v.alloc_blocks(goal, 1)?[0];
                let mut block = vec![0u8; 1 << v.block_shift];
                block[..target.len()].copy_from_slice(target);
                v.write_data(physical, 0, &block)?;
                let extents = [Extent { logical: 0, length: 1, physical, unwritten: false }];
                let nodes = v.set_extents(&mut inode, &extents, &[], goal)?;
                v.set_size(&mut inode, target.len() as u64, &extents, nodes)?;
            }
            v.put_inode(&mut inode)?;
            v.insert_name(parent, name, inode.number, 7)?;
            Ok(inode.number)
        })
    }

    // ---- mode, owner, times -------------------------------------------------

    /// Inode `number` changed by `change`, its time changed now.
    fn change_inode(&mut self, number: u32, change: impl FnOnce(&mut Inode)) -> Result<(), Error> {
        self.transaction(|v| {
            let mut inode = v.inode(number)?;
            change(&mut inode);
            v.touch(&mut inode, false);
            v.put_inode(&mut inode)
        })
    }

    /// Its permissions (and set-id, sticky bits): the low 12 bits of
    /// `mode`; its kind stays.
    pub fn set_mode(&mut self, number: u32, mode: u16) -> Result<(), Error> {
        self.change_inode(number, |inode| {
            let kept = inode.mode() & 0o170000;
            put16(&mut inode.raw, 0, kept | (mode & 0o7777));
        })
    }

    /// Its owner and group (32 bits each: the high halves past the
    /// first 128 bytes).
    pub fn set_owner(&mut self, number: u32, owner: u32, group: u32) -> Result<(), Error> {
        self.change_inode(number, |inode| {
            put16(&mut inode.raw, 0x2, owner as u16);
            put16(&mut inode.raw, 0x78, (owner >> 16) as u16);
            put16(&mut inode.raw, 0x18, group as u16);
            put16(&mut inode.raw, 0x7A, (group >> 16) as u16);
        })
    }

    /// Its times last read and last modified, in nanoseconds since 1970
    /// (None: left as they are).
    pub fn set_times(&mut self, number: u32, accessed: Option<u64>, modified: Option<u64>) -> Result<(), Error> {
        self.change_inode(number, |inode| {
            for (ns, at, extra_at) in [(accessed, 0x8, 0x8C), (modified, 0x10, 0x88)] {
                if let Some(ns) = ns {
                    let (seconds, extra) = encode(ns);
                    put32(&mut inode.raw, at, seconds);
                    if inode.has(extra_at, 4) {
                        put32(&mut inode.raw, extra_at, extra);
                    }
                }
            }
        })
    }

    // ---- the orphan list ------------------------------------------------------

    /// The name `name` in directory `parent` taken away, as `unlink`, but
    /// a file losing its last name kept - on the orphan list - for its
    /// readers, until `release_orphan`. Its inode.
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
                let head = u32_at(&v.superblock()?, LAST_ORPHAN);
                put16(&mut inode.raw, 0x1A, 0);
                put32(&mut inode.raw, 0x14, head);
                v.change_superblock(|sb| put32(sb, LAST_ORPHAN, number))?;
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

    /// A file `orphan` kept, let go: freed if it is on the orphan list
    /// (it has no name), else left (it has another).
    pub fn release_orphan(&mut self, number: u32) -> Result<(), Error> {
        if !self.orphans.contains(&number) {
            return Ok(());
        }
        self.transaction(|v| {
            let inode = v.inode(number)?;
            v.unchain(number, u32_at(&inode.raw, 0x14))?;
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
                v.unchain(number, u32_at(&inode.raw, 0x14))?;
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

    /// Inode `number` (whose next on the list is `next`) taken off the
    /// orphan list.
    fn unchain(&mut self, number: u32, next: u32) -> Result<(), Error> {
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
        Err(Error::Corrupt("an orphan is not on the orphan list"))
    }

    /// At mount, a volume written: the orphans a Linux (or this crate)
    /// left - files removed while open, then cut off - freed, as Linux's
    /// mount frees them.
    pub(crate) fn clear_orphans(&mut self) -> Result<(), Error> {
        let mut at = u32_at(&self.superblock()?, LAST_ORPHAN);
        if at == 0 {
            return Ok(());
        }
        let mut chain = Vec::new();
        while at != 0 {
            if at > self.inodes || chain.len() as u32 >= self.inodes || chain.contains(&at) {
                return Err(Error::Corrupt("the orphan list is not a list"));
            }
            chain.push(at);
            self.orphans.insert(at);
            let mut raw = vec![0u8; self.inode_size];
            let (block, within) = self.inode_place(at)?;
            self.read_block_part(block, within, &mut raw)?;
            at = u32_at(&raw, 0x14);
        }
        let result = self.transaction(|v| {
            for &number in &chain {
                let mut inode = v.inode(number)?;
                if u16_at(&inode.raw, 0x1A) == 0 {
                    v.release(inode)?;
                } else {
                    put32(&mut inode.raw, 0x14, 0);
                    v.put_inode(&mut inode)?;
                }
            }
            v.change_superblock(|sb| put32(sb, LAST_ORPHAN, 0))
        });
        for number in chain {
            self.orphans.remove(&number);
        }
        result
    }
}
