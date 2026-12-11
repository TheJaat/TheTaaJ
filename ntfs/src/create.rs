//! Files made and removed in a directory that is there (ntfs-2): a new
//! record from $MFT's own bitmap, and its name put into the directory's
//! index - its root in the directory's record, or the leaf block it falls
//! in - where there is room. An index that would have to split, or (on
//! removal) a node that would be left empty, or a name in a node that
//! leads down, is refused: that is a B+ tree's rebalancing, not written
//! here. $MFT is not grown: with no free record, a file is refused (Full).
//!
//! The order, so that a cut leaves what chkdsk tidies and nothing that
//! names what another file may take:
//!
//! - making: the record marked used in $MFT's bitmap; the record; its
//!   name in the index (a cut before it leaves a record no directory
//!   names: chkdsk puts it in found.000);
//! - removing: the name out of the index; the record marked not in use
//!   (its sequence number moved on, so an old reference is seen to be
//!   stale); its clusters and its record freed in the bitmaps.

use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;

use crate::record::{fixup, Form};
use crate::write::{find_attribute, put16, put32, put64, unfix};
use crate::{
    record_of, u16_at, u32_at, u64_at, Device, Error, Kind, Ntfs, AT_DATA, AT_FILE_NAME, AT_INDEX_ALLOCATION, AT_INDEX_ROOT, AT_STANDARD_INFORMATION,
    FIRST_USER, MFT,
};

const AT_BITMAP: u32 = 0xB0;
const END: u32 = 0xFFFF_FFFF;
const ENTRY_NODE: u16 = 0x1;
const ENTRY_END: u16 = 0x2;
const I30: [u16; 4] = [b'$' as u16, b'I' as u16, b'3' as u16, b'0' as u16];
/// The first record a file of the user's is put in: Windows keeps the
/// ones before for the system.
const FIRST_FREE: u64 = 24;
/// $FILE_NAME's namespace: POSIX, as ntfs-3g names what it makes.
const NAMESPACE_POSIX: u8 = 0;
/// FILE_ATTRIBUTE_ARCHIVE: a new file's attributes, as Windows sets them.
const ARCHIVE: u32 = 0x20;

/// Where an index node is: the directory's record (its root), or an index
/// block at a VCN.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Node {
    Root,
    Block(u64),
}

/// An entry's place: its node, its offset in the node's bytes, its
/// length, whether it leads down.
struct Place {
    node: Node,
    at: usize,
    length: usize,
    down: bool,
}

/// A node's bytes and where its header is in them.
struct NodeBytes {
    bytes: Vec<u8>,
    header: usize,
}

impl<D: Device> Ntfs<D> {
    /// A new, empty file named `name` in directory `parent`: its record
    /// number.
    pub fn create(&mut self, parent: u64, name: &str) -> Result<u64, Error> {
        self.begin_check()?;
        let units: Vec<u16> = name.encode_utf16().collect();
        if units.is_empty() || units.len() > 255 || name == "." || name == ".." || name.chars().any(|c| (c as u32) < 0x20 || "\"*/:<>?\\|".contains(c)) {
            return Err(Error::Name);
        }
        if self.stat(parent)?.kind != Kind::Directory {
            return Err(Error::NotDirectory);
        }
        if self.find_in(parent, &units)?.is_some() {
            return Err(Error::Exists);
        }
        let parent_record = self.record(parent)?;
        // Where its name goes, and that there is room: before anything is
        // written.
        let (node, at) = self.insertion(&parent_record, &units)?;
        let number = self.free_record()?;
        let sequence = self.old_sequence(number)?;
        let reference = (u64::from(parent_record.sequence) << 48) | parent;
        let attributes = self.attributes(&parent_record)?;
        let parent_info = attributes.iter().find(|a| a.kind == AT_STANDARD_INFORMATION).and_then(|a| a.resident()).ok_or(Error::Corrupt("a directory has no standard information"))?;
        let now = match self.clock {
            Some(clock) => clock() / 100 + 116_444_736_000_000_000,
            None => u64_at(parent_info, 8),
        };
        let file_name = file_name_value(reference, now, &units);
        let entry = index_entry((u64::from(sequence) << 48) | number, &file_name);
        // Room in the node, checked again with the entry's real length.
        let mut node_bytes = self.node_bytes(&parent_record, node)?;
        if !room_for(&node_bytes, node, entry.len(), self.record_size) {
            return Err(Error::NotWritten("a directory index that would have to split"));
        }
        // 1. The record marked used; 2. the record.
        self.mark_record(number, true)?;
        self.device.flush()?;
        let mut record = self.new_record(number, sequence, parent_info, now, &file_name)?;
        self.write_record(&mut record)?;
        self.device.flush()?;
        // 3. Its name in the index.
        insert(&mut node_bytes, at, &entry);
        self.write_node(parent, node, node_bytes, entry.len() as i64)?;
        Ok(number)
    }

    /// Removes the file named `name` in directory `parent`: its name, its
    /// record, its clusters. One with other names (hard links) is
    /// refused, as is a directory.
    pub fn remove(&mut self, parent: u64, name: &str) -> Result<(), Error> {
        self.begin_check()?;
        let units: Vec<u16> = name.encode_utf16().collect();
        let number = self.find_in(parent, &units)?.ok_or(Error::NotFound)?;
        if number < FIRST_USER {
            return Err(Error::NotWritten("the system's files"));
        }
        let stat = self.stat(number)?;
        if stat.kind == Kind::Directory {
            return Err(Error::NotWritten("removing a directory"));
        }
        let record = self.record(number)?;
        let attributes = self.attributes(&record)?;
        if attributes.iter().any(|a| a.kind == crate::AT_ATTRIBUTE_LIST) {
            return Err(Error::NotWritten("a file whose attributes are in more than one record"));
        }
        let names: Vec<Vec<u8>> = attributes.iter().filter(|a| a.kind == AT_FILE_NAME).filter_map(|a| a.resident()).filter(|v| v.len() >= 0x42).map(|v| v.to_vec()).collect();
        if names.iter().any(|n| record_of(u64_at(n, 0)) != parent) || stat.links > 1 {
            return Err(Error::NotWritten("a file with other names (hard links)"));
        }
        // Its entries (a long name and its DOS one, say): each in a leaf,
        // none leaving a block empty. Checked before anything is written.
        let parent_record = self.record(parent)?;
        let mut places = Vec::new();
        for name in &names {
            let place = self.place_of(&parent_record, number, &name[0x40..])?.ok_or(Error::Corrupt("a file's name is not in its directory's index"))?;
            if place.down {
                return Err(Error::NotWritten("a name in an index node that leads down (the index would have to be rebalanced)"));
            }
            places.push(place);
        }
        for place in &places {
            if let Node::Block(_) = place.node {
                let node = self.node_bytes(&parent_record, place.node)?;
                let left = entries_of(&node).len() - places.iter().filter(|p| p.node == place.node).count();
                if left < 2 {
                    return Err(Error::NotWritten("an index block that would be left empty (the index would have to be rebalanced)"));
                }
            }
        }
        // 1. The names out of the index, the later of two in one node
        // first, so that the earlier's offset still holds.
        places.sort_by(|a, b| b.at.cmp(&a.at));
        for place in places {
            let parent_record = self.record(parent)?;
            let mut node = self.node_bytes(&parent_record, place.node)?;
            remove_entry(&mut node, place.at, place.length);
            self.write_node(parent, place.node, node, -(place.length as i64))?;
        }
        self.device.flush()?;
        // 2. The record not in use, its sequence moved on.
        let mut record = self.record(number)?;
        let flags = u16_at(&record.bytes, 0x16);
        put16(&mut record.bytes, 0x16, flags & !0x1);
        let mut sequence = record.sequence.wrapping_add(1);
        if sequence == 0 {
            sequence = 1;
        }
        put16(&mut record.bytes, 0x10, sequence);
        self.write_record(&mut record)?;
        self.device.flush()?;
        // 3. Its clusters, and the record, free.
        if let Some(Form::NonResident { runs, .. }) = attributes.iter().find(|a| a.kind == AT_DATA && a.name.is_empty()).map(|a| &a.form) {
            for run in runs.clone() {
                if let Some(lcn) = run.lcn {
                    self.mark(lcn, run.length, false)?;
                }
            }
        }
        self.mark_record(number, false)
    }

    // ---- records -----------------------------------------------------------

    /// A record no file has, from FIRST_FREE, within $MFT as it is.
    fn free_record(&mut self) -> Result<u64, Error> {
        let mft = self.record(MFT)?;
        let records = self.data_size(&mft)? / self.record_size as u64;
        let attributes = self.attributes(&mft)?;
        let bitmap = attributes.iter().find(|a| a.kind == AT_BITMAP && a.name.is_empty()).ok_or(Error::Corrupt("$MFT has no bitmap"))?.clone();
        let size = bitmap.size().min(records.div_ceil(8));
        let mut bytes = vec![0u8; size as usize];
        match &bitmap.form {
            Form::Resident(value) => bytes.copy_from_slice(&value[..size as usize]),
            Form::NonResident { runs, .. } => {
                self.read_runs(&runs.clone(), 0, &mut bytes)?;
            }
        }
        (FIRST_FREE..records).find(|&n| bytes[(n / 8) as usize] & (1 << (n % 8)) == 0).ok_or(Error::Full)
    }

    /// Marks record `number` used or free in $MFT's bitmap.
    fn mark_record(&mut self, number: u64, used: bool) -> Result<(), Error> {
        let mut mft = self.record(MFT)?;
        let (at, _) = find_attribute(&mft.bytes, AT_BITMAP, &[]).ok_or(Error::Corrupt("$MFT has no bitmap"))?;
        let set = |byte: &mut u8| {
            if used {
                *byte |= 1 << (number % 8);
            } else {
                *byte &= !(1 << (number % 8));
            }
        };
        if mft.bytes[at + 8] == 0 {
            let value = at + usize::from(u16_at(&mft.bytes, at + 0x14));
            set(&mut mft.bytes[value + (number / 8) as usize]);
            return self.write_record(&mut mft);
        }
        let runs = self.data_runs(&mft, AT_BITMAP, &[])?;
        let mut byte = [0u8];
        self.read_runs(&runs, number / 8, &mut byte)?;
        set(&mut byte[0]);
        self.write_runs(&runs, number / 8, &byte)
    }

    /// The sequence number a record that is not in use left: the one its
    /// next file takes (1 for one never used).
    fn old_sequence(&mut self, number: u64) -> Result<u16, Error> {
        let mut bytes = vec![0u8; self.record_size];
        let runs = self.mft_runs.clone();
        self.read_runs(&runs, number * self.record_size as u64, &mut bytes)?;
        if &bytes[..4] != b"FILE" {
            return Ok(1);
        }
        if u16_at(&bytes, 0x16) & 0x1 != 0 {
            return Err(Error::Corrupt("$MFT's bitmap says a record in use is free"));
        }
        Ok(u16_at(&bytes, 0x10).max(1))
    }

    /// A new file's record: $STANDARD_INFORMATION (its times now, its
    /// security as its directory's), $FILE_NAME, an empty $DATA.
    fn new_record(&mut self, number: u64, sequence: u16, parent_info: &[u8], now: u64, file_name: &[u8]) -> Result<crate::record::Record, Error> {
        let size = self.record_size;
        let mut b = vec![0u8; size];
        b[..4].copy_from_slice(b"FILE");
        let count = size / 512 + 1;
        put16(&mut b, 4, 0x30);
        put16(&mut b, 6, count as u16);
        put16(&mut b, 0x30, 1);
        put16(&mut b, 0x10, sequence);
        put16(&mut b, 0x12, 1);
        let first = (0x30 + 2 * count + 7) & !7;
        put16(&mut b, 0x14, first as u16);
        put16(&mut b, 0x16, 0x1);
        put32(&mut b, 0x1C, size as u32);
        put32(&mut b, 0x2C, number as u32);
        let mut at = first;
        let mut id = 0u16;
        let mut attribute = |b: &mut [u8], kind: u32, value: &[u8], indexed: bool| {
            let length = (0x18 + value.len() + 7) & !7;
            put32(b, at, kind);
            put32(b, at + 4, length as u32);
            put16(b, at + 0xE, id);
            put32(b, at + 0x10, value.len() as u32);
            put16(b, at + 0x14, 0x18);
            b[at + 0x16] = u8::from(indexed);
            b[at + 0x18..at + 0x18 + value.len()].copy_from_slice(value);
            at += length;
            id += 1;
        };
        // Its standard information: as long as its directory's (0x48 on
        // NTFS 3.x, with the security id), its times now.
        let mut info = parent_info.to_vec();
        for t in 0..4 {
            put64(&mut info, 8 * t, now);
        }
        put32(&mut info, 0x20, ARCHIVE);
        if info.len() >= 0x48 {
            // No quota charged, no change journal entry yet.
            put64(&mut info, 0x38, 0);
            put64(&mut info, 0x40, 0);
        }
        attribute(&mut b, AT_STANDARD_INFORMATION, &info, false);
        attribute(&mut b, AT_FILE_NAME, file_name, true);
        attribute(&mut b, AT_DATA, &[], false);
        put32(&mut b, at, END);
        put32(&mut b, 0x18, (at + 8) as u32);
        put16(&mut b, 0x28, id);
        // As read: the update sequence's places hold the data (zeros).
        Ok(crate::record::Record { number, bytes: b, directory: false, sequence, base: 0 })
    }

    // ---- the index ---------------------------------------------------------

    /// The bytes of an index node, its update sequence applied.
    fn node_bytes(&mut self, directory: &crate::record::Record, node: Node) -> Result<NodeBytes, Error> {
        match node {
            Node::Root => {
                let (at, _) = find_attribute(&directory.bytes, AT_INDEX_ROOT, &I30).ok_or(Error::Corrupt("a directory has no index root"))?;
                let value = at + usize::from(u16_at(&directory.bytes, at + 0x14));
                Ok(NodeBytes { bytes: directory.bytes.clone(), header: value + 0x10 })
            }
            Node::Block(vcn) => {
                let runs = self.data_runs(directory, AT_INDEX_ALLOCATION, &I30)?;
                let mut block = vec![0u8; self.index_block_size];
                let place = self.read_runs(&runs, vcn << self.index_vcn_shift(), &mut block)?;
                if &block[..4] != b"INDX" || fixup(&mut block).is_err() {
                    return Err(Error::Torn("an index block", place));
                }
                Ok(NodeBytes { bytes: block, header: 0x18 })
            }
        }
    }

    fn index_vcn_shift(&self) -> u32 {
        if (1usize << self.cluster_shift) <= self.index_block_size {
            self.cluster_shift
        } else {
            9
        }
    }

    /// A node written back: a block with its update sequence; the root,
    /// its attribute grown or shrunk by `change` bytes in the record.
    fn write_node(&mut self, directory: u64, node: Node, mut node_bytes: NodeBytes, change: i64) -> Result<(), Error> {
        match node {
            Node::Block(vcn) => {
                let record = self.record(directory)?;
                let runs = self.data_runs(&record, AT_INDEX_ALLOCATION, &I30)?;
                unfix(&mut node_bytes.bytes)?;
                self.write_runs(&runs, vcn << self.index_vcn_shift(), &node_bytes.bytes)
            }
            Node::Root => {
                let mut record = self.record(directory)?;
                let b = &mut node_bytes.bytes;
                let (at, _) = find_attribute(b, AT_INDEX_ROOT, &I30).ok_or(Error::Corrupt("a directory has no index root"))?;
                // The value, its header's sizes, the attribute's length,
                // the record's used bytes: each by `change`.
                let value_length = (u32_at(b, at + 0x10) as i64 + change) as u32;
                put32(b, at + 0x10, value_length);
                let header = node_bytes.header;
                let allocated = (u32_at(b, header + 8) as i64 + change) as u32;
                put32(b, header + 8, allocated);
                let length = (u32_at(b, at + 4) as i64 + change) as u32;
                put32(b, at + 4, length);
                let used = (u32_at(b, 0x18) as i64 + change) as u32;
                put32(b, 0x18, used);
                if change < 0 {
                    let end = used as usize;
                    b[end..end + (-change) as usize].fill(0);
                }
                record.bytes = node_bytes.bytes;
                self.write_record(&mut record)
            }
        }
    }

    /// Where a new name goes: the node (the leaf it falls in) and the
    /// offset of the entry it goes before.
    fn insertion(&mut self, directory: &crate::record::Record, units: &[u16]) -> Result<(Node, usize), Error> {
        let upper: Vec<u16> = units.iter().map(|&u| self.up(u)).collect();
        let mut node = Node::Root;
        for _ in 0..32 {
            let bytes = self.node_bytes(directory, node)?;
            let mut chosen = None;
            for e in entries_of(&bytes) {
                let before = e.flags & ENTRY_END != 0 || {
                    let key = &bytes.bytes[e.at + 16..e.at + 16 + e.key_length];
                    let name = key_units(key)?;
                    let theirs: Vec<u16> = name.iter().map(|&u| self.up(u)).collect();
                    upper.cmp(&theirs).then_with(|| units.cmp(&name[..])) == Ordering::Less
                };
                if before {
                    chosen = Some(e);
                    break;
                }
            }
            let e = chosen.ok_or(Error::Corrupt("an index node has no last entry"))?;
            match e.down {
                Some(vcn) => node = Node::Block(vcn),
                None => return Ok((node, e.at)),
            }
        }
        Err(Error::Corrupt("a directory's index is deeper than any"))
    }

    /// The entry naming record `number` by `key_name` ($FILE_NAME from
    /// byte 0x40), anywhere in the directory's index.
    fn place_of(&mut self, directory: &crate::record::Record, number: u64, key_name: &[u8]) -> Result<Option<Place>, Error> {
        let mut todo = vec![Node::Root];
        let mut seen = 0;
        while let Some(node) = todo.pop() {
            seen += 1;
            if seen > 1 << 16 {
                return Err(Error::Corrupt("a directory's index reaches one block twice"));
            }
            let bytes = self.node_bytes(directory, node)?;
            for e in entries_of(&bytes) {
                if let Some(vcn) = e.down {
                    todo.push(Node::Block(vcn));
                }
                if e.flags & ENTRY_END != 0 {
                    continue;
                }
                let key = &bytes.bytes[e.at + 16..e.at + 16 + e.key_length];
                if record_of(e.reference) == number && key.len() >= 0x40 + key_name.len() && &key[0x40..0x40 + key_name.len()] == key_name {
                    return Ok(Some(Place { node, at: e.at, length: e.length, down: e.down.is_some() }));
                }
            }
        }
        Ok(None)
    }
}

/// An entry as found in a node.
struct Found {
    at: usize,
    length: usize,
    key_length: usize,
    flags: u16,
    reference: u64,
    down: Option<u64>,
}

/// A node's entries, as far as they are whole.
fn entries_of(node: &NodeBytes) -> Vec<Found> {
    let b = &node.bytes;
    let h = node.header;
    let mut out = Vec::new();
    if h + 16 > b.len() {
        return out;
    }
    let mut at = h + u32_at(b, h) as usize;
    let end = (h + u32_at(b, h + 4) as usize).min(b.len());
    while at + 16 <= end {
        let length = usize::from(u16_at(b, at + 8));
        let key_length = usize::from(u16_at(b, at + 10));
        let flags = u16_at(b, at + 12);
        if length < 16 || at + length > end || 16 + key_length > length {
            break;
        }
        let down = (flags & ENTRY_NODE != 0 && length >= 24).then(|| u64_at(b, at + length - 8));
        out.push(Found { at, length, key_length, flags, reference: u64_at(b, at), down });
        if flags & ENTRY_END != 0 {
            break;
        }
        at += length;
    }
    out
}

fn key_units(key: &[u8]) -> Result<Vec<u16>, Error> {
    if key.len() < 0x42 {
        return Err(Error::Corrupt("an index entry's file name is too short"));
    }
    let length = usize::from(key[0x40]);
    if 0x42 + 2 * length > key.len() {
        return Err(Error::Corrupt("an index entry's file name is past its end"));
    }
    Ok(key[0x42..0x42 + 2 * length].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect())
}

/// Whether a node has room for `more` bytes: a block within its size; the
/// root within its record.
fn room_for(node: &NodeBytes, kind: Node, more: usize, record_size: usize) -> bool {
    let b = &node.bytes;
    match kind {
        Node::Block(_) => u32_at(b, node.header + 4) as usize + more <= u32_at(b, node.header + 8) as usize,
        Node::Root => u32_at(b, 0x18) as usize + more <= (u32_at(b, 0x1C) as usize).min(record_size),
    }
}

/// `entry` put in at `at`, what follows moved on; the node's length (and
/// for a root, what follows the root in the record) with it.
fn insert(node: &mut NodeBytes, at: usize, entry: &[u8]) {
    let h = node.header;
    let b = &mut node.bytes;
    let node_end = h + u32_at(b, h + 4) as usize;
    // A root's record goes on past the node: all of it moves.
    let end = if h == 0x18 { node_end } else { u32_at(b, 0x18) as usize };
    let tail: Vec<u8> = b[at..end].to_vec();
    b[at..at + entry.len()].copy_from_slice(entry);
    b[at + entry.len()..at + entry.len() + tail.len()].copy_from_slice(&tail);
    let length = u32_at(b, h + 4) + entry.len() as u32;
    put32(b, h + 4, length);
}

/// The entry at `at`, `length` bytes, taken out.
fn remove_entry(node: &mut NodeBytes, at: usize, length: usize) {
    let h = node.header;
    let b = &mut node.bytes;
    let node_end = h + u32_at(b, h + 4) as usize;
    let end = if h == 0x18 { node_end } else { u32_at(b, 0x18) as usize };
    b.copy_within(at + length..end, at);
    b[end - length..end].fill(0);
    let new = u32_at(b, h + 4) - length as u32;
    put32(b, h + 4, new);
}

/// A new file's $FILE_NAME: in `parent`, its times `now`, no bytes yet.
fn file_name_value(parent: u64, now: u64, units: &[u16]) -> Vec<u8> {
    let mut v = vec![0u8; 0x42 + 2 * units.len()];
    put64(&mut v, 0, parent);
    for t in 0..4 {
        put64(&mut v, 8 + 8 * t, now);
    }
    put32(&mut v, 0x38, ARCHIVE);
    v[0x40] = units.len() as u8;
    v[0x41] = NAMESPACE_POSIX;
    for (i, u) in units.iter().enumerate() {
        put16(&mut v, 0x42 + 2 * i, *u);
    }
    v
}

/// An index entry for `reference` with `key`, in a leaf.
fn index_entry(reference: u64, key: &[u8]) -> Vec<u8> {
    let length = (16 + key.len() + 7) & !7;
    let mut e = vec![0u8; length];
    put64(&mut e, 0, reference);
    put16(&mut e, 8, length as u16);
    put16(&mut e, 10, key.len() as u16);
    e[16..16 + key.len()].copy_from_slice(key);
    e
}
