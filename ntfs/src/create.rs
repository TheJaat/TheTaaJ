//! Files and directories made, removed and renamed (ntfs-2, ntfs-3): a
//! new record from $MFT's own bitmap, and its name put into its
//! directory's index (`tree.rs`: split, merged and rebalanced as a B+
//! tree). $MFT is not grown: with no free record, a file is refused
//! (Full) - growing it rewrites $MFT's record 0, which $MFTMirr mirrors,
//! and a cut between the two copies leaves a volume ntfs-3g will not
//! mount.
//!
//! Names (ntfs-4): new ones get no DOS 8.3 name beside them (as ntfs-3g
//! makes none, and as Windows makes none on a volume with 8.3 names
//! turned off); a long name removed or renamed takes its DOS name with
//! it. A file with several names (hard links) loses only the one named,
//! its record and clusters freed with its last.
//!
//! The order, so that a cut leaves what chkdsk tidies and nothing that
//! names what another file may take:
//!
//! - making: the record marked used in $MFT's bitmap; the record; its
//!   name in the index (a cut before it leaves a record no directory
//!   names: chkdsk puts it in found.000);
//! - removing one of several names: the name out of the index; then out
//!   of the record, its link count one less (a cut between leaves a name
//!   in the record that no index lists, which chkdsk takes out);
//! - removing: the name out of the index; the record marked not in use
//!   (its sequence number moved on, so an old reference is seen to be
//!   stale); its clusters and its record freed in the bitmaps;
//! - renaming: the new name into the (new) directory's index; the
//!   record's $FILE_NAME changed; the old name out. A cut between leaves
//!   the file under both names - never under none.
//!
//! A directory's own times, and its entry's copies of them in its parent,
//! move when a name is added to it or taken from it (with a clock).

use alloc::vec;
use alloc::vec::Vec;

use crate::record::{Form, Record};
use crate::tree::I30;
use crate::write::{find_attribute, put16, put32, put64, splice};
use crate::{record_of, u16_at, u32_at, u64_at, Device, Error, Kind, Ntfs, AT_BITMAP, AT_DATA, AT_FILE_NAME, AT_INDEX_ROOT, AT_STANDARD_INFORMATION, FIRST_USER, MFT, ROOT};

const END: u32 = 0xFFFF_FFFF;
const AT_SECURITY_DESCRIPTOR: u32 = 0x50;
/// The first record a file of the user's is put in: Windows keeps the
/// ones before for the system.
const FIRST_FREE: u64 = 24;
/// $FILE_NAME's namespaces: POSIX (as ntfs-3g names what it makes),
/// Win32 (a long name with a DOS one beside it), and DOS (an 8.3 name
/// Windows made beside a long one).
const NAMESPACE_POSIX: u8 = 0;
const NAMESPACE_WIN32: u8 = 1;
const NAMESPACE_DOS: u8 = 2;
/// FILE_ATTRIBUTE_ARCHIVE: a new file's attributes, as Windows sets them.
const ARCHIVE: u32 = 0x20;
/// $FILE_NAME's flag for a directory: it has an index of file names.
const DUP_FILE_NAME_INDEX_PRESENT: u32 = 0x1000_0000;

fn valid_name(name: &str) -> Result<Vec<u16>, Error> {
    let units: Vec<u16> = name.encode_utf16().collect();
    if units.is_empty() || units.len() > 255 || name == "." || name == ".." || name.chars().any(|c| (c as u32) < 0x20 || "\"*/:<>?\\|".contains(c)) {
        return Err(Error::Name);
    }
    Ok(units)
}

impl<D: Device> Ntfs<D> {
    /// NTFS's time now, if there is a clock.
    fn now(&self) -> Option<u64> {
        self.clock.map(|clock| clock() / 100 + 116_444_736_000_000_000)
    }

    /// A new, empty file named `name` in directory `parent`: its record
    /// number.
    pub fn create(&mut self, parent: u64, name: &str) -> Result<u64, Error> {
        self.make(parent, name, false)
    }

    /// A new, empty directory named `name` in directory `parent`.
    pub fn make_directory(&mut self, parent: u64, name: &str) -> Result<u64, Error> {
        self.make(parent, name, true)
    }

    fn make(&mut self, parent: u64, name: &str, directory: bool) -> Result<u64, Error> {
        self.begin_check()?;
        let units = valid_name(name)?;
        if self.stat(parent)?.kind != Kind::Directory {
            return Err(Error::NotDirectory);
        }
        if self.find_in(parent, &units)?.is_some() {
            return Err(Error::Exists);
        }
        let parent_record = self.record(parent)?;
        let number = self.free_record()?;
        let sequence = self.old_sequence(number)?;
        let reference = (u64::from(parent_record.sequence) << 48) | parent;
        let attributes = self.attributes(&parent_record)?;
        let parent_info = attributes.iter().find(|a| a.kind == AT_STANDARD_INFORMATION).and_then(|a| a.resident()).ok_or(Error::Corrupt("a directory has no standard information"))?.to_vec();
        let security = attributes.iter().find(|a| a.kind == AT_SECURITY_DESCRIPTOR && a.name.is_empty()).and_then(|a| a.resident()).map(<[u8]>::to_vec);
        let root_head = {
            let (at, _) = find_attribute(&parent_record.bytes, AT_INDEX_ROOT, &I30).ok_or(Error::Corrupt("a directory has no index root"))?;
            let value = at + usize::from(u16_at(&parent_record.bytes, at + 0x14));
            parent_record.bytes[value..value + 0x10].to_vec()
        };
        let now = self.now().unwrap_or_else(|| u64_at(&parent_info, 8));
        let file_name = file_name_value(reference, now, &units, directory);
        let mut record = self.new_record(number, sequence, &parent_info, security.as_deref(), now, &file_name, directory.then_some(&root_head[..]))?;
        // 1. The record marked used; 2. the record; 3. its name.
        self.mark_record(number, true)?;
        self.device.flush()?;
        self.write_record(&mut record)?;
        self.device.flush()?;
        if let Err(error) = self.index_insert(parent, (u64::from(sequence) << 48) | number, &file_name, self.now()) {
            // Not named: given back, as if never made.
            let mut record = self.record(number)?;
            let flags = u16_at(&record.bytes, 0x16);
            put16(&mut record.bytes, 0x16, flags & !0x1);
            self.write_record(&mut record)?;
            self.mark_record(number, false)?;
            return Err(error);
        }
        self.update_entries(parent)?;
        Ok(number)
    }

    /// Removes the file named `name` in directory `parent`: its names,
    /// its record, its clusters. One with other names (hard links) loses
    /// only this one (and its DOS 8.3 name).
    pub fn remove(&mut self, parent: u64, name: &str) -> Result<(), Error> {
        self.remove_as(parent, name, false)
    }

    /// Removes the empty directory named `name` in directory `parent`.
    pub fn remove_directory(&mut self, parent: u64, name: &str) -> Result<(), Error> {
        self.remove_as(parent, name, true)
    }

    fn remove_as(&mut self, parent: u64, name: &str, directory: bool) -> Result<(), Error> {
        self.begin_check()?;
        let units: Vec<u16> = name.encode_utf16().collect();
        let number = self.find_in(parent, &units)?.ok_or(Error::NotFound)?;
        if number < FIRST_USER {
            return Err(Error::NotWritten("the system's files"));
        }
        let stat = self.stat(number)?;
        match (stat.kind, directory) {
            (Kind::Directory, false) => return Err(Error::IsDirectory),
            (Kind::Directory, true) => {
                if !self.list(number)?.is_empty() {
                    return Err(Error::NotEmpty);
                }
            }
            (_, true) => return Err(Error::NotDirectory),
            (_, false) => {}
        }
        let record = self.record(number)?;
        let attributes = self.attributes(&record)?;
        if attributes.iter().any(|a| a.kind == crate::AT_ATTRIBUTE_LIST) {
            return Err(Error::NotWritten("a file whose attributes are in more than one record"));
        }
        let names = names_of(&attributes);
        let going = self.names_meant(&names, parent, &units)?;
        if going.len() < names.len() {
            // Other names (hard links) stay: only this one goes.
            return self.unlink(number, parent, &going);
        }
        // 1. Its names out of the index (a long name and its DOS one).
        for name in &going {
            self.index_remove(parent, number, &name[0x40..], self.now())?;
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
        // 3. Its clusters (its data's, or its index blocks'), and the
        // record, free.
        for a in attributes.iter().filter(|a| (a.kind == AT_DATA && a.name.is_empty()) || ((a.kind == crate::AT_INDEX_ALLOCATION || a.kind == AT_BITMAP) && a.name == I30)) {
            if let Form::NonResident { runs, .. } = &a.form {
                for run in runs.clone() {
                    if let Some(lcn) = run.lcn {
                        self.mark(lcn, run.length, false)?;
                    }
                }
            }
        }
        self.mark_record(number, false)?;
        self.update_entries(parent)
    }

    /// Gives what `from_name` names in `from` the name `to_name` in `to`.
    /// Nothing else may have that name (a store removes it first); a name
    /// that is already another of the file's own (a hard link) is left as
    /// it is, as POSIX's rename does. Only the name renamed changes: a
    /// file's other names (hard links) stay. A directory moved into itself
    /// is refused.
    pub fn rename(&mut self, from: u64, from_name: &str, to: u64, to_name: &str) -> Result<(), Error> {
        self.begin_check()?;
        let units = valid_name(to_name)?;
        let from_units: Vec<u16> = from_name.encode_utf16().collect();
        let number = self.find_in(from, &from_units)?.ok_or(Error::NotFound)?;
        if number < FIRST_USER {
            return Err(Error::NotWritten("the system's files"));
        }
        if self.stat(to)?.kind != Kind::Directory {
            return Err(Error::NotDirectory);
        }
        let there = self.find_in(to, &units)?;
        if there.is_some_and(|there| there != number) {
            return Err(Error::Exists);
        }
        let stat = self.stat(number)?;
        if stat.kind == Kind::Directory {
            // Not into itself: no directory from `to` up may be it.
            let mut up = to;
            for _ in 0..1024 {
                if up == number {
                    return Err(Error::IntoItself);
                }
                if up == ROOT {
                    break;
                }
                let r = self.record(up)?;
                let attributes = self.attributes(&r)?;
                up = names_of(&attributes).first().map(|n| record_of(u64_at(n, 0))).ok_or(Error::Corrupt("a directory with no name"))?;
            }
        }
        let record = self.record(number)?;
        let attributes = self.attributes(&record)?;
        if attributes.iter().any(|a| a.kind == crate::AT_ATTRIBUTE_LIST) {
            return Err(Error::NotWritten("a file whose attributes are in more than one record"));
        }
        let names = names_of(&attributes);
        let going = self.names_meant(&names, from, &from_units)?;
        if there.is_some() {
            // The new name is the file's already: the one renamed (in
            // other letters, or its own DOS name), or another of its names
            // - which it keeps, and the old one too.
            let met = self.names_meant(&names, to, &units)?;
            if !going.contains(&met[0]) {
                return Ok(());
            }
        }
        let long = going.iter().find(|n| n[0x41] != NAMESPACE_DOS).unwrap_or(&going[0]).clone();
        let to_record = self.record(to)?;
        let reference = (u64::from(to_record.sequence) << 48) | to;
        // The new name: its times, sizes and flags the old one's.
        let mut new_name = file_name_value(reference, 0, &units, stat.kind == Kind::Directory);
        new_name[0x08..0x40].copy_from_slice(&long[0x08..0x40]);
        let own = (u64::from(record.sequence) << 48) | number;
        // 1. The new name in.
        self.index_insert(to, own, &new_name, self.now())?;
        self.device.flush()?;
        // 2. The record's names: the old one (and its DOS 8.3 name, which
        // is not one for the new) out, the new one in.
        let mut record = self.record(number)?;
        rewrite_names(&mut record.bytes, &going, Some(&new_name)).ok_or(Error::NotWritten("a file whose record has no room for its new name"))?;
        self.write_record(&mut record)?;
        self.device.flush()?;
        // 3. The old names out.
        for name in &going {
            self.index_remove(from, number, &name[0x40..], self.now())?;
        }
        self.update_entries(number)?;
        self.update_entries(from)?;
        if to != from {
            self.update_entries(to)?;
        }
        Ok(())
    }

    /// One of a file's names taken away, the others (hard links) left:
    /// out of `parent`'s index, then out of the record, its link count
    /// one less for each. A cut between leaves a name in the record that
    /// no index lists (chkdsk takes it out) - the file still named by
    /// the others.
    fn unlink(&mut self, number: u64, parent: u64, going: &[Vec<u8>]) -> Result<(), Error> {
        for name in going {
            self.index_remove(parent, number, &name[0x40..], self.now())?;
        }
        self.device.flush()?;
        let mut record = self.record(number)?;
        rewrite_names(&mut record.bytes, going, None).ok_or(Error::Corrupt("a file's names are not where its record says"))?;
        if let Some(now) = self.now() {
            // Its status changed.
            if let Some((si, _)) = find_attribute(&record.bytes, AT_STANDARD_INFORMATION, &[]) {
                let value = si + usize::from(u16_at(&record.bytes, si + 0x14));
                put64(&mut record.bytes, value + 0x10, now);
            }
        }
        self.write_record(&mut record)?;
        self.device.flush()?;
        self.update_entries(number)?;
        self.update_entries(parent)
    }

    /// Which of a file's $FILE_NAMEs `units` in directory `parent` means:
    /// the one with that name (as written, else in other letters), and its
    /// pair - a Win32 name's DOS 8.3 name, or a DOS name's Win32 one - as
    /// Windows and ntfs-3g take the two away together.
    fn names_meant(&self, names: &[Vec<u8>], parent: u64, units: &[u16]) -> Result<Vec<Vec<u8>>, Error> {
        let here: Vec<&Vec<u8>> = names.iter().filter(|n| record_of(u64_at(n, 0)) == parent).collect();
        let upper = |u: &[u16]| -> Vec<u16> { u.iter().map(|&x| self.up(x)).collect() };
        let found = here
            .iter()
            .find(|n| name_units(n).as_deref() == Some(units))
            .or_else(|| here.iter().find(|n| name_units(n).is_some_and(|u| upper(&u) == upper(units))))
            .ok_or(Error::Corrupt("a directory names a file that does not name it back"))?;
        let mut out = vec![(*found).clone()];
        let pair = match found[0x41] {
            NAMESPACE_WIN32 => Some(NAMESPACE_DOS),
            NAMESPACE_DOS => Some(NAMESPACE_WIN32),
            _ => None,
        };
        if let Some(pair) = pair.and_then(|ns| here.iter().find(|n| n[0x41] == ns)) {
            out.push((*pair).clone());
        }
        Ok(out)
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
            // In $MFT's own record, which $MFTMirr mirrors: a cut between
            // the two copies would leave a volume ntfs-3g will not mount.
            Form::Resident(_) => return Err(Error::NotWritten("a volume whose $MFT bitmap is in $MFT's own (mirrored) record")),
            Form::NonResident { runs, .. } => {
                self.read_runs(&runs.clone(), 0, &mut bytes)?;
            }
        }
        (FIRST_FREE..records).find(|&n| bytes[(n / 8) as usize] & (1 << (n % 8)) == 0).ok_or(Error::Full)
    }

    /// Marks record `number` used or free in $MFT's bitmap.
    fn mark_record(&mut self, number: u64, used: bool) -> Result<(), Error> {
        let mft = self.record(MFT)?;
        let (at, _) = find_attribute(&mft.bytes, AT_BITMAP, &[]).ok_or(Error::Corrupt("$MFT has no bitmap"))?;
        let set = |byte: &mut u8| {
            if used {
                *byte |= 1 << (number % 8);
            } else {
                *byte &= !(1 << (number % 8));
            }
        };
        if mft.bytes[at + 8] == 0 {
            return Err(Error::NotWritten("a volume whose $MFT bitmap is in $MFT's own (mirrored) record"));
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

    /// A new record: $STANDARD_INFORMATION (its times now, its security
    /// as its directory's: its security id, or a copy of its security
    /// descriptor), $FILE_NAME; then an empty $DATA, or (a directory,
    /// `root_head` its index root's first bytes) an empty $I30 root.
    #[allow(clippy::too_many_arguments)]
    fn new_record(&mut self, number: u64, sequence: u16, parent_info: &[u8], security: Option<&[u8]>, now: u64, file_name: &[u8], root_head: Option<&[u8]>) -> Result<Record, Error> {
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
        put16(&mut b, 0x16, if root_head.is_some() { 0x3 } else { 0x1 });
        put32(&mut b, 0x1C, size as u32);
        put32(&mut b, 0x2C, number as u32);
        let mut at = first;
        let mut id = 0u16;
        let mut attribute = |b: &mut [u8], kind: u32, name: &[u16], value: &[u8], indexed: bool| -> Result<(), Error> {
            let name_at = 0x18;
            let value_at = (name_at + 2 * name.len() + 7) & !7;
            let length = (value_at + value.len() + 7) & !7;
            if at + length + 8 > size {
                return Err(Error::NotWritten("a new record's attributes would not fit"));
            }
            put32(b, at, kind);
            put32(b, at + 4, length as u32);
            b[at + 9] = name.len() as u8;
            put16(b, at + 0xA, name_at as u16);
            put16(b, at + 0xE, id);
            put32(b, at + 0x10, value.len() as u32);
            put16(b, at + 0x14, value_at as u16);
            b[at + 0x16] = u8::from(indexed);
            for (i, u) in name.iter().enumerate() {
                put16(b, at + name_at + 2 * i, *u);
            }
            b[at + value_at..at + value_at + value.len()].copy_from_slice(value);
            at += length;
            id += 1;
            Ok(())
        };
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
        attribute(&mut b, AT_STANDARD_INFORMATION, &[], &info, false)?;
        attribute(&mut b, AT_FILE_NAME, &[], file_name, true)?;
        if let Some(descriptor) = security {
            attribute(&mut b, AT_SECURITY_DESCRIPTOR, &[], descriptor, false)?;
        }
        match root_head {
            None => attribute(&mut b, AT_DATA, &[], &[], false)?,
            Some(head) => {
                // An empty index of file names: its header, one last entry.
                let mut root = head.to_vec();
                root.resize(0x30, 0);
                put32(&mut root, 0x10, 0x10);
                put32(&mut root, 0x14, 0x20);
                put32(&mut root, 0x18, 0x20);
                root[0x1C] = 0;
                put16(&mut root, 0x20 + 8, 0x10);
                put16(&mut root, 0x20 + 12, 0x2);
                attribute(&mut b, AT_INDEX_ROOT, &I30, &root, false)?;
            }
        }
        put32(&mut b, at, END);
        put32(&mut b, 0x18, (at + 8) as u32);
        put16(&mut b, 0x28, id);
        Ok(Record { number, bytes: b, directory: root_head.is_some(), sequence, base: 0 })
    }
}

/// A file's $FILE_NAME values.
fn names_of(attributes: &[crate::record::Attribute]) -> Vec<Vec<u8>> {
    attributes.iter().filter(|a| a.kind == AT_FILE_NAME).filter_map(|a| a.resident()).filter(|v| v.len() >= 0x42).map(<[u8]>::to_vec).collect()
}

/// A $FILE_NAME value's name.
fn name_units(v: &[u8]) -> Option<Vec<u16>> {
    let n = usize::from(*v.get(0x40)?);
    Some(v.get(0x42..0x42 + 2 * n)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect())
}

/// A record's names: those in `going` taken out, `value` (if any) put in
/// after the names left, with the first one's header; its link count then as many as its
/// names (DOS ones counted, as Windows and ntfs-3g count them). None if
/// it would not fit, or a name in `going` is not there.
fn rewrite_names(b: &mut [u8], going: &[Vec<u8>], value: Option<&[u8]>) -> Option<()> {
    // Each $FILE_NAME of the record: its place, its length, its value.
    let names = |b: &[u8]| -> Option<Vec<(usize, usize, Vec<u8>)>> {
        let mut out = Vec::new();
        let mut at = usize::from(u16_at(b, 0x14));
        while u32_at(b, at) != END {
            let length = u32_at(b, at + 4) as usize;
            if length == 0 || at + length > b.len() {
                return None;
            }
            if u32_at(b, at) == AT_FILE_NAME && b[at + 8] == 0 {
                let v = at + usize::from(u16_at(b, at + 0x14));
                let size = u32_at(b, at + 0x10) as usize;
                out.push((at, length, b.get(v..v + size)?.to_vec()));
            }
            at += length;
        }
        Some(out)
    };
    let mut header: Option<Vec<u8>> = None;
    for gone in going {
        let (at, length, _) = names(b)?.into_iter().find(|n| &n.2 == gone)?;
        header.get_or_insert_with(|| b[at..at + usize::from(u16_at(b, at + 0x14))].to_vec());
        splice(b, at, length, &[])?;
    }
    if let Some(value) = value {
        // After the names left (attributes go in order of their type).
        let mut at = usize::from(u16_at(b, 0x14));
        while u32_at(b, at) != END && u32_at(b, at) <= AT_FILE_NAME {
            at += (u32_at(b, at + 4) as usize).max(8);
        }
        let mut attr = header?;
        put32(&mut attr, 0x10, value.len() as u32);
        attr.extend_from_slice(value);
        attr.resize((attr.len() + 7) & !7, 0);
        let total = attr.len() as u32;
        put32(&mut attr, 4, total);
        splice(b, at, 0, &attr)?;
    }
    let count = names(b)?.len() as u16;
    put16(b, 0x12, count);
    Some(())
}

/// A $FILE_NAME: in `parent`, its times `now`, no bytes yet.
fn file_name_value(parent: u64, now: u64, units: &[u16], directory: bool) -> Vec<u8> {
    let mut v = vec![0u8; 0x42 + 2 * units.len()];
    put64(&mut v, 0, parent);
    for t in 0..4 {
        put64(&mut v, 8 + 8 * t, now);
    }
    put32(&mut v, 0x38, ARCHIVE | if directory { DUP_FILE_NAME_INDEX_PRESENT } else { 0 });
    v[0x40] = units.len() as u8;
    v[0x41] = NAMESPACE_POSIX;
    for (i, u) in units.iter().enumerate() {
        put16(&mut v, 0x42 + 2 * i, *u);
    }
    v
}
