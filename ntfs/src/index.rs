//! Directories: an index of $FILE_NAME keys, a B+ tree.
//!
//! Its root is the record's $INDEX_ROOT ("$I30"); a bigger one's other
//! nodes are index blocks ("INDX", each with its update sequence) in its
//! $INDEX_ALLOCATION. A node is a list of entries in name order, the last
//! with no key; an entry may lead down to a node of the names before it.
//! A listing walks the tree in order. A lookup goes down it, comparing
//! names as NTFS orders them - by the volume's $UpCase table, then as
//! they are - so it reads one node a level.
//!
//! A name is in one of four namespaces: POSIX, Win32, DOS (an 8.3 name
//! Windows made for a long one: hidden here), or Win32 and DOS at once.
//! A file named in more than one directory entry not a DOS name has hard
//! links.

use alloc::collections::BTreeSet;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;

use crate::data::Run;
use crate::record::{fixup, Record};
use crate::{record_of, u16_at, u32_at, u64_at, Device, Error, Kind, Ntfs, AT_FILE_NAME, AT_INDEX_ALLOCATION, AT_INDEX_ROOT, FIRST_USER};

pub(crate) const NAMESPACE_DOS: u8 = 2;
/// An entry leads down to a node; it is its node's last (with no key).
const ENTRY_NODE: u16 = 0x1;
const ENTRY_END: u16 = 0x2;
/// How deep an index may be: far more than NTFS's own reach.
const DEPTH_MAX: usize = 32;
/// The directory index's name.
const I30: [u16; 4] = [b'$' as u16, b'I' as u16, b'3' as u16, b'0' as u16];

/// A name in a directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// As UTF-16, as NTFS keeps it.
    pub units: Vec<u16>,
    /// As text (an unpaired surrogate shown as U+FFFD).
    pub name: String,
    pub record: u64,
    pub kind: Kind,
}

/// An index entry, as read.
struct IndexEntry {
    reference: u64,
    flags: u16,
    /// The $FILE_NAME key.
    key: Vec<u8>,
    /// The node below it (its VCN), if any.
    below: Option<u64>,
}

impl IndexEntry {
    /// The key's name and namespace.
    fn name(&self) -> Result<(&[u8], u8), Error> {
        let k = &self.key;
        if k.len() < 0x42 {
            return Err(Error::Corrupt("an index entry's file name is too short"));
        }
        let length = usize::from(k[0x40]);
        if 0x42 + 2 * length > k.len() || length == 0 {
            return Err(Error::Corrupt("an index entry's file name is past its end"));
        }
        Ok((&k[0x42..0x42 + 2 * length], k[0x41]))
    }
}

fn units_of(bytes: &[u8]) -> Vec<u16> {
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

/// The entries of a node: its header at `header` in `block`.
fn entries_in(block: &[u8], header: usize) -> Result<Vec<IndexEntry>, Error> {
    if header + 16 > block.len() {
        return Err(Error::Corrupt("an index node's header is past its end"));
    }
    let first = header + u32_at(block, header) as usize;
    let end = header + u32_at(block, header + 4) as usize;
    if first > end || end > block.len() {
        return Err(Error::Corrupt("an index node's entries are not within it"));
    }
    let mut out = Vec::new();
    let mut at = first;
    loop {
        if at + 16 > end {
            return Err(Error::Corrupt("an index node has no last entry"));
        }
        let length = usize::from(u16_at(block, at + 8));
        let key_length = usize::from(u16_at(block, at + 10));
        let flags = u16_at(block, at + 12);
        if length < 16 || length % 8 != 0 || at + length > end || 16 + key_length > length {
            return Err(Error::Corrupt("an index entry's length is not one it can have"));
        }
        let below = if flags & ENTRY_NODE != 0 {
            if length < 24 {
                return Err(Error::Corrupt("an index entry has no room for the node below it"));
            }
            Some(u64_at(block, at + length - 8))
        } else {
            None
        };
        let last = flags & ENTRY_END != 0;
        out.push(IndexEntry {
            reference: u64_at(block, at),
            flags,
            key: if last { Vec::new() } else { block[at + 16..at + 16 + key_length].to_vec() },
            below,
        });
        if last {
            return Ok(out);
        }
        at += length;
        if out.len() > block.len() / 16 {
            return Err(Error::Corrupt("an index node holds more entries than it has room for"));
        }
    }
}

/// A directory's index, what of it is read.
struct Index {
    root: Vec<IndexEntry>,
    blocks: Vec<Run>,
    block_size: usize,
    /// Bytes of a VCN: a cluster, or 512 when a cluster is bigger than a
    /// block.
    vcn_shift: u32,
}

impl<D: Device> Ntfs<D> {
    fn index(&mut self, record: &Record) -> Result<Index, Error> {
        if !record.directory {
            return Err(Error::NotDirectory);
        }
        let attributes = self.attributes(record)?;
        let root = attributes
            .iter()
            .find(|a| a.kind == AT_INDEX_ROOT && a.name == I30)
            .and_then(|a| a.resident())
            .ok_or(Error::Corrupt("a directory has no index root"))?;
        if root.len() < 0x20 || u32_at(root, 0) != AT_FILE_NAME {
            return Err(Error::Corrupt("a directory's index root is not of file names"));
        }
        let block_size = u32_at(root, 8) as usize;
        if block_size != self.index_block_size {
            return Err(Error::Corrupt("a directory's index block size is not the boot sector's"));
        }
        let entries = entries_in(root, 0x10)?;
        let blocks = if entries.iter().any(|e| e.below.is_some()) { self.data_runs(record, AT_INDEX_ALLOCATION, &I30)? } else { Vec::new() };
        let vcn_shift = if (1usize << self.cluster_shift) <= block_size { self.cluster_shift } else { 9 };
        Ok(Index { root: entries, blocks, block_size, vcn_shift })
    }

    /// The index block at `vcn`, checked: its update sequence, its own
    /// VCN.
    fn index_block(&mut self, index: &Index, vcn: u64) -> Result<Vec<IndexEntry>, Error> {
        let at = vcn.checked_shl(index.vcn_shift).ok_or(Error::Corrupt("an index block's place overflows"))?;
        let mut block = vec![0u8; index.block_size];
        let place = self.read_runs(&index.blocks, at, &mut block)?;
        if &block[..4] != b"INDX" {
            return Err(Error::Corrupt("an index block has no INDX signature"));
        }
        if fixup(&mut block).is_err() {
            return Err(Error::Torn("an index block", place));
        }
        if u64_at(&block, 0x10) != vcn {
            return Err(Error::Corrupt("an index block is not where its index says"));
        }
        entries_in(&block, 0x18)
    }

    /// Calls `each` with every key of the directory `record`, in order.
    fn walk(&mut self, record: &Record, each: &mut dyn FnMut(&IndexEntry) -> Result<(), Error>) -> Result<(), Error> {
        let index = self.index(record)?;
        let mut seen = BTreeSet::new();
        let root: Vec<IndexEntry> = index.root.iter().map(clone_entry).collect();
        self.walk_node(&index, &root, each, &mut seen, 0)
    }

    fn walk_node(
        &mut self,
        index: &Index,
        entries: &[IndexEntry],
        each: &mut dyn FnMut(&IndexEntry) -> Result<(), Error>,
        seen: &mut BTreeSet<u64>,
        depth: usize,
    ) -> Result<(), Error> {
        if depth > DEPTH_MAX {
            return Err(Error::Corrupt("a directory's index is deeper than any"));
        }
        for entry in entries {
            if let Some(vcn) = entry.below {
                if !seen.insert(vcn) {
                    return Err(Error::Corrupt("a directory's index reaches one block twice"));
                }
                let below = self.index_block(index, vcn)?;
                self.walk_node(index, &below, each, seen, depth + 1)?;
            }
            if entry.flags & ENTRY_END == 0 {
                each(entry)?;
            }
        }
        Ok(())
    }

    /// The names in directory `number` but DOS 8.3 ones and the system's
    /// files, in name order.
    pub fn list(&mut self, number: u64) -> Result<Vec<Entry>, Error> {
        let record = self.record(number)?;
        let mut found: Vec<(Vec<u16>, u64)> = Vec::new();
        self.walk(&record, &mut |entry| {
            let (name, namespace) = entry.name()?;
            let target = record_of(entry.reference);
            if namespace != NAMESPACE_DOS && target >= FIRST_USER {
                found.push((units_of(name), entry.reference));
            }
            Ok(())
        })?;
        let mut out = Vec::with_capacity(found.len());
        for (units, reference) in found {
            let target = self.referenced(reference)?;
            let kind = self.stat(target)?.kind;
            let name = char::decode_utf16(units.iter().copied()).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect();
            out.push(Entry { units, name, record: target, kind });
        }
        Ok(out)
    }

    /// The record named `name` in directory `number`, by its index: one
    /// node a level. The name as written if it is there; else one that
    /// differs only in case (as Windows finds names).
    pub(crate) fn find_in(&mut self, number: u64, name: &[u16]) -> Result<Option<u64>, Error> {
        let record = self.record(number)?;
        let index = self.index(&record)?;
        let wanted: Vec<u16> = name.iter().map(|&u| self.up(u)).collect();
        let mut entries: Vec<IndexEntry> = index.root.iter().map(clone_entry).collect();
        let mut other_case = None;
        let mut seen = BTreeSet::new();
        for _ in 0..=DEPTH_MAX {
            let mut down = None;
            for entry in &entries {
                if entry.flags & ENTRY_END != 0 {
                    down = entry.below;
                    break;
                }
                let (key, _) = entry.name()?;
                let units = units_of(key);
                let upper: Vec<u16> = units.iter().map(|&u| self.up(u)).collect();
                match wanted.cmp(&upper) {
                    Ordering::Less => {
                        down = entry.below;
                        break;
                    }
                    Ordering::Equal => {
                        if units == name {
                            return self.referenced(entry.reference).map(Some);
                        }
                        other_case.get_or_insert(entry.reference);
                    }
                    Ordering::Greater => {}
                }
            }
            let Some(vcn) = down else {
                return match other_case {
                    Some(reference) => self.referenced(reference).map(Some),
                    None => Ok(None),
                };
            };
            if !seen.insert(vcn) {
                return Err(Error::Corrupt("a directory's index reaches one block twice"));
            }
            entries = self.index_block(&index, vcn)?;
        }
        Err(Error::Corrupt("a directory's index is deeper than any"))
    }

    /// The record a directory entry's file reference names, if it is
    /// still that file: its sequence number (the reference's top 16 bits)
    /// must be the record's, or the record was freed and used again.
    fn referenced(&mut self, reference: u64) -> Result<u64, Error> {
        let number = record_of(reference);
        let sequence = (reference >> 48) as u16;
        if sequence != 0 && self.record(number)?.sequence != sequence {
            return Err(Error::Corrupt("a directory names a record that has since been used again"));
        }
        Ok(number)
    }

    /// A unit's capital, by $UpCase.
    pub(crate) fn up(&self, unit: u16) -> u16 {
        self.upcase.get(usize::from(unit)).copied().unwrap_or(unit)
    }
}

fn clone_entry(e: &IndexEntry) -> IndexEntry {
    IndexEntry { reference: e.reference, flags: e.flags, key: e.key.clone(), below: e.below }
}

/// A reparse point's target, if it is a plain link: a symbolic link
/// marked relative, its path with '/' for '\'. A junction, an absolute
/// link, or any other reparse point: None.
pub(crate) fn reparse_target(value: &[u8]) -> Option<Vec<u8>> {
    const SYMLINK: u32 = 0xA000_000C;
    const RELATIVE: u32 = 0x1;
    if value.len() < 20 || u32_at(value, 0) != SYMLINK {
        return None;
    }
    let data_length = usize::from(u16_at(value, 4));
    if 8 + data_length > value.len() || data_length < 12 {
        return None;
    }
    let (offset, length) = (usize::from(u16_at(value, 8)), usize::from(u16_at(value, 10)));
    if u32_at(value, 16) & RELATIVE == 0 {
        return None;
    }
    let buffer = &value[20..8 + data_length];
    let path = buffer.get(offset..offset.checked_add(length)?)?;
    if path.is_empty() || path.len() % 2 != 0 {
        return None;
    }
    let target: String = char::decode_utf16(units_of(path)).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect();
    Some(target.replace('\\', "/").into_bytes())
}
