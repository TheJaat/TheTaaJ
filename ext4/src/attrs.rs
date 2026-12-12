//! What else a file has, changed (ext4-4): symbolic links made, fast
//! (the target in the inode) and slow (in a block of its own); a file's
//! mode, owner and times set; its extended attributes' block given up
//! when it goes (counted down, or freed with its last user) - each change
//! one transaction (`write.rs`). Files removed while open: `orphan.rs`.

use alloc::vec;

use crate::extent::Extent;
use crate::write::{put16, put32};
use crate::{crc32c, u32_at, Device, Error, Ext4, Inode, I_BLOCK};

/// An extended attributes block's magic number.
const XATTR_MAGIC: u32 = 0xEA02_0000;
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
}
