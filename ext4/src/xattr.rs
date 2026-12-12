//! Extended attributes, read and written (ext4-5), as Linux keeps them:
//! first in the inode's own space past its extra fields, then in one
//! block of its own (the inode's i_file_acl).
//!
//! Both places hold entries - a name's length, its namespace index
//! (1 user, 2 and 3 POSIX ACLs, 4 trusted, 6 security, 7 system), where
//! its value is, the value's size, a hash of name and value - then the
//! name; the values are packed from the end. In the inode the entries
//! follow a magic number and are kept in the order they came; in a
//! block they follow a 32-byte header (magic, users, blocks, hash,
//! checksum) and are sorted, as Linux's ext4_xattr_set_entry sorts them.
//!
//! A block may be shared by several inodes (Linux's mbcache shares equal
//! ones): its header counts them. A change to a shared block is made in
//! a new block of the inode's own (copy on write), the old one counted
//! down. Each change is one transaction; values in their own inode
//! (ea_inode) are not read or written.

use alloc::vec;
use alloc::vec::Vec;

use crate::write::{put16, put32};
use crate::{crc32c, u16_at, u32_at, Device, Error, Ext4, Inode, GOOD_OLD_INODE};

/// The magic number at the start of the inode's attributes and of an
/// attributes block.
const XATTR_MAGIC: u32 = 0xEA02_0000;
/// An attributes block's header.
const BLOCK_HEAD: usize = 32;
/// An entry's fixed part.
const ENTRY_HEAD: usize = 16;
/// The compatible feature: the volume has extended attributes.
const COMPAT_EXT_ATTR: u32 = 0x0008;

/// The namespace of `user.` attributes: what a program sets.
pub const USER_ATTRIBUTES: u8 = 1;

/// One extended attribute: its namespace index, its name without the
/// namespace's prefix, its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    pub index: u8,
    pub name: Vec<u8>,
    pub value: Vec<u8>,
}

/// An entry's bytes, its name padded to four.
fn entry_room(name: &[u8]) -> usize {
    (ENTRY_HEAD + name.len() + 3) & !3
}

/// A value's bytes, padded to four.
fn value_room(value: &[u8]) -> usize {
    (value.len() + 3) & !3
}

/// The hash of an entry, as Linux's ext4_xattr_hash_entry (names'
/// bytes unsigned, as Linux since 6.2; e2fsck takes both).
fn entry_hash(name: &[u8], value: &[u8]) -> u32 {
    let mut hash = 0u32;
    for &c in name {
        hash = (hash << 5) ^ (hash >> 27) ^ u32::from(c);
    }
    for word in value.chunks(4) {
        let mut padded = [0u8; 4];
        padded[..word.len()].copy_from_slice(word);
        hash = (hash << 16) ^ (hash >> 16) ^ u32::from_le_bytes(padded);
    }
    hash
}

/// The entries in `bytes` from `first`: `values_base` is where value
/// offsets count from, `end` where the space ends.
fn parse(bytes: &[u8], first: usize, values_base: usize, end: usize) -> Result<Vec<Attribute>, Error> {
    let mut list = Vec::new();
    let mut at = first;
    while at + 4 <= end && u32_at(bytes, at) != 0 {
        if at + ENTRY_HEAD > end {
            return Err(Error::Corrupt("an extended attribute entry runs past its space"));
        }
        let name_len = usize::from(bytes[at]);
        let index = bytes[at + 1];
        let value_at = usize::from(u16_at(bytes, at + 2));
        let value_inode = u32_at(bytes, at + 4);
        let value_size = u32_at(bytes, at + 8) as usize;
        let next = at + ((ENTRY_HEAD + name_len + 3) & !3);
        if next > end {
            return Err(Error::Corrupt("an extended attribute's name runs past its space"));
        }
        if value_inode != 0 {
            return Err(Error::Unsupported("ea_inode"));
        }
        let from = values_base + value_at;
        let Some(to) = from.checked_add(value_size).filter(|&to| to <= end && (value_size == 0 || from >= next)) else {
            return Err(Error::Corrupt("an extended attribute's value is outside its space"));
        };
        list.push(Attribute { index, name: bytes[at + ENTRY_HEAD..at + ENTRY_HEAD + name_len].to_vec(), value: bytes[from..to].to_vec() });
        at = next;
    }
    Ok(list)
}

/// `list` laid out in `space` bytes: entries from `first`, values packed
/// from the end, value offsets counted from `values_base`. None if it
/// does not fit (with the four zero bytes ending the entries).
fn lay_out(list: &[Attribute], space: usize, first: usize, values_base: usize) -> Option<Vec<u8>> {
    let entries: usize = list.iter().map(|a| entry_room(&a.name)).sum();
    let values: usize = list.iter().map(|a| value_room(&a.value)).sum();
    if first + entries + 4 + values > space {
        return None;
    }
    let mut bytes = vec![0u8; space];
    let mut at = first;
    let mut value_end = space;
    for a in list {
        let value_at = if a.value.is_empty() {
            0
        } else {
            value_end -= value_room(&a.value);
            bytes[value_end..value_end + a.value.len()].copy_from_slice(&a.value);
            value_end - values_base
        };
        bytes[at] = a.name.len() as u8;
        bytes[at + 1] = a.index;
        put16(&mut bytes, at + 2, value_at as u16);
        put32(&mut bytes, at + 8, a.value.len() as u32);
        put32(&mut bytes, at + 12, entry_hash(&a.name, &a.value));
        bytes[at + ENTRY_HEAD..at + ENTRY_HEAD + a.name.len()].copy_from_slice(&a.name);
        at += entry_room(&a.name);
    }
    Some(bytes)
}

/// Linux's order of entries in a block: by index, name length, name.
fn block_order(a: &Attribute, b: &Attribute) -> core::cmp::Ordering {
    (a.index, a.name.len(), &a.name).cmp(&(b.index, b.name.len(), &b.name))
}

/// Where the inode's own attributes are, and how far they reach: None if
/// it has no room for them (128-byte inodes).
fn inode_space(inode: &Inode) -> Option<(usize, usize)> {
    let start = GOOD_OLD_INODE + inode.extra();
    (inode.raw.len() >= start + 4 + ENTRY_HEAD + 4).then_some((start, inode.raw.len()))
}

/// The inode's own attributes.
fn inode_attributes(inode: &Inode) -> Result<Vec<Attribute>, Error> {
    let Some((start, end)) = inode_space(inode) else { return Ok(Vec::new()) };
    if u32_at(&inode.raw, start) != XATTR_MAGIC {
        return Ok(Vec::new());
    }
    parse(&inode.raw, start + 4, start + 4, end)
}

/// An attributes block as read: its number, its users, its attributes.
struct Block {
    number: u64,
    users: u32,
    list: Vec<Attribute>,
}

impl<D: Device> Ext4<D> {
    /// The checksum of attributes block `block`, as Linux's
    /// ext4_xattr_block_csum: the block's number, then the block with its
    /// checksum taken as 0.
    pub(crate) fn xattr_block_sum(&self, block: u64, bytes: &mut [u8]) -> Option<u32> {
        let seed = self.csum_seed?;
        let kept = u32_at(bytes, 0x10);
        put32(bytes, 0x10, 0);
        let sum = crc32c(crc32c(seed, &block.to_le_bytes()), bytes);
        put32(bytes, 0x10, kept);
        Some(sum)
    }

    /// The inode's attributes block, read and checked.
    fn attribute_block(&mut self, inode: &Inode) -> Result<Option<Block>, Error> {
        let number = inode.xattr_block();
        if number == 0 {
            return Ok(None);
        }
        if number >= self.blocks || number < self.first_data_block {
            return Err(Error::Corrupt("an extended attributes block is outside the volume"));
        }
        let mut bytes = self.read_block(number)?;
        if u32_at(&bytes, 0) != XATTR_MAGIC || u32_at(&bytes, 8) != 1 {
            return Err(Error::Corrupt("an extended attributes block has no magic number"));
        }
        if let Some(sum) = self.xattr_block_sum(number, &mut bytes) {
            if u32_at(&bytes, 0x10) != sum {
                return Err(Error::Checksum("an extended attributes block", number));
            }
        }
        let list = parse(&bytes, BLOCK_HEAD, 0, bytes.len())?;
        Ok(Some(Block { number, users: u32_at(&bytes, 4), list }))
    }

    /// Every extended attribute of inode `number`: its own, then its
    /// block's.
    pub fn attributes(&mut self, number: u32) -> Result<Vec<Attribute>, Error> {
        let inode = self.inode(number)?;
        let mut list = inode_attributes(&inode)?;
        if let Some(block) = self.attribute_block(&inode)? {
            list.extend(block.list);
        }
        Ok(list)
    }

    /// The value of inode `number`'s attribute `name` in namespace
    /// `index`, if it has one.
    pub fn attribute(&mut self, number: u32, index: u8, name: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        Ok(self.attributes(number)?.into_iter().find(|a| a.index == index && a.name == name).map(|a| a.value))
    }

    /// Gives inode `number` the attribute `name` in namespace `index`,
    /// in place of one of that name: in its own space if it fits, else in
    /// its block (made, or copied if shared). TooBig if neither has room.
    pub fn set_attribute(&mut self, number: u32, index: u8, name: &[u8], value: &[u8]) -> Result<(), Error> {
        if name.is_empty() || name.len() > 255 || value.len() > (1 << self.block_shift) - BLOCK_HEAD - ENTRY_HEAD - 4 {
            return Err(Error::Name);
        }
        self.transaction(|v| {
            let new = Attribute { index, name: name.to_vec(), value: value.to_vec() };
            v.change_attributes(number, |own, block| {
                own.retain(|a| a.index != index || a.name != name);
                block.retain(|a| a.index != index || a.name != name);
                own.push(new);
                Ok(())
            })
        })
    }

    /// Takes inode `number`'s attribute `name` in namespace `index`:
    /// NotFound if it has none.
    pub fn remove_attribute(&mut self, number: u32, index: u8, name: &[u8]) -> Result<(), Error> {
        self.transaction(|v| {
            v.change_attributes(number, |own, block| {
                let count = own.len() + block.len();
                own.retain(|a| a.index != index || a.name != name);
                block.retain(|a| a.index != index || a.name != name);
                if own.len() + block.len() == count {
                    return Err(Error::NotFound);
                }
                Ok(())
            })
        })
    }

    /// Inode `number`'s attributes changed by `change` (its own, its
    /// block's), then laid out again: the last of its own moved to the
    /// block while they don't fit, the block given up if it is left
    /// empty, written in place if it is the inode's alone, else copied.
    fn change_attributes(&mut self, number: u32, change: impl FnOnce(&mut Vec<Attribute>, &mut Vec<Attribute>) -> Result<(), Error>) -> Result<(), Error> {
        let mut inode = self.inode(number)?;
        let mut own = inode_attributes(&inode)?;
        let old_block = self.attribute_block(&inode)?;
        let mut block = old_block.as_ref().map(|b| b.list.clone()).unwrap_or_default();
        let block_before = block.clone();
        change(&mut own, &mut block)?;
        // The inode's own space: as many as fit, the rest to the block.
        let own_bytes = loop {
            match inode_space(&inode) {
                None => {
                    block.append(&mut own);
                    break None;
                }
                Some((start, end)) => {
                    if own.is_empty() {
                        break Some(vec![0u8; end - start]);
                    }
                    if let Some(mut bytes) = lay_out(&own, end - start, 4, 4) {
                        put32(&mut bytes, 0, XATTR_MAGIC);
                        break Some(bytes);
                    }
                    block.push(own.pop().expect("not empty"));
                }
            }
        };
        if let (Some(bytes), Some((start, _))) = (own_bytes, inode_space(&inode)) {
            inode.raw[start..].copy_from_slice(&bytes);
        }
        block.sort_by(block_order);
        let sectors = 1u64 << (self.block_shift - 9);
        if block != block_before || block.is_empty() != old_block.is_none() {
            if block.is_empty() {
                // Given up: counted down or freed.
                if old_block.is_some() {
                    self.drop_attributes(&mut inode)?;
                    self.add_sectors(&mut inode, -(sectors as i64));
                }
            } else {
                let size = 1usize << self.block_shift;
                let mut bytes = lay_out(&block, size, BLOCK_HEAD, 0).ok_or(Error::TooBig)?;
                put32(&mut bytes, 0, XATTR_MAGIC);
                put32(&mut bytes, 4, 1);
                put32(&mut bytes, 8, 1);
                // The block's hash, as Linux's ext4_xattr_rehash.
                let mut hash = 0u32;
                let mut at = BLOCK_HEAD;
                for a in &block {
                    hash = (hash << 16) ^ (hash >> 16) ^ u32_at(&bytes, at + 12);
                    at += entry_room(&a.name);
                }
                put32(&mut bytes, 0xC, hash);
                let target = match &old_block {
                    Some(b) if b.users <= 1 => b.number,
                    _ => {
                        // Made, or copied from one shared: a block of its
                        // own near the inode.
                        let goal = self.first_data_block + u64::from((number - 1) / self.inodes_per_group) * self.blocks_per_group;
                        let (fresh, _) = self.alloc_blocks(goal, 1)?[0];
                        if old_block.is_some() {
                            self.drop_attributes(&mut inode)?;
                        } else {
                            self.add_sectors(&mut inode, sectors as i64);
                        }
                        put32(&mut inode.raw, 0x68, fresh as u32);
                        put16(&mut inode.raw, 0x76, (fresh >> 32) as u16);
                        fresh
                    }
                };
                if let Some(sum) = self.xattr_block_sum(target, &mut bytes) {
                    put32(&mut bytes, 0x10, sum);
                }
                self.put(target, bytes);
            }
        }
        let compat = u32_at(&self.superblock()?, 0x5C);
        if compat & COMPAT_EXT_ATTR == 0 {
            self.change_superblock(|sb| put32(sb, 0x5C, compat | COMPAT_EXT_ATTR))?;
        }
        self.touch(&mut inode, false);
        self.put_inode(&mut inode)
    }

    /// The inode's i_blocks moved by `sectors`.
    fn add_sectors(&self, inode: &mut Inode, sectors: i64) {
        let count = u64::from(u32_at(&inode.raw, 0x1C)) | u64::from(u16_at(&inode.raw, 0x74)) << 32;
        let count = count.saturating_add_signed(sectors);
        put32(&mut inode.raw, 0x1C, count as u32);
        put16(&mut inode.raw, 0x74, (count >> 32) as u16);
    }
}
