//! Records of $MFT, and their attributes.
//!
//! A record is 1 KiB (as the boot sector says): "FILE", its update
//! sequence, its flags (in use, a directory), where its attributes start,
//! and - for an extension record - the record it extends. Its attributes
//! follow, each a header (type, length, resident or not, name, flags) and
//! either its value (resident) or where its value is: a run list and the
//! sizes (non-resident). Type 0xFFFFFFFF ends them.
//!
//! A file with too many attributes for one record has an attribute list
//! ($ATTRIBUTE_LIST): which record each of its attributes is in. Those
//! extension records are read and their attributes taken as the file's.

use alloc::collections::BTreeSet;
use alloc::vec;
use alloc::vec::Vec;

use crate::data::{decode_runs, Run};
use crate::{record_of, u16_at, u32_at, u64_at, Device, Error, Ntfs, AT_ATTRIBUTE_LIST};

/// The stride of an update sequence: each 512 bytes' last two.
const STRIDE: usize = 512;
/// An attribute list longer than this is damage (Windows' longest
/// is far below).
const ATTRIBUTE_LIST_MAX: u64 = 1 << 20;

/// Applies the update sequence of `block` (a record, an index block, a
/// log page): each stride's last two bytes must be the sequence number,
/// and are given back what was there.
pub(crate) fn fixup(block: &mut [u8]) -> Result<(), ()> {
    if block.len() < STRIDE || block.len() % STRIDE != 0 {
        return Err(());
    }
    let at = usize::from(u16_at(block, 4));
    let count = usize::from(u16_at(block, 6));
    let strides = block.len() / STRIDE;
    if count != strides + 1 || at % 2 != 0 || at + 2 * count > STRIDE - 2 {
        return Err(());
    }
    let number = u16_at(block, at);
    for i in 0..strides {
        let end = i * STRIDE + STRIDE - 2;
        if u16_at(block, end) != number {
            return Err(());
        }
        let saved = [block[at + 2 + 2 * i], block[at + 3 + 2 * i]];
        block[end..end + 2].copy_from_slice(&saved);
    }
    Ok(())
}

/// A record, its update sequence applied.
#[derive(Clone, Debug)]
pub(crate) struct Record {
    pub(crate) number: u64,
    pub(crate) bytes: Vec<u8>,
    pub(crate) directory: bool,
    pub(crate) sequence: u16,
    /// The record this one extends (0 for a base record).
    pub(crate) base: u64,
}

/// An attribute, as read.
#[derive(Clone, Debug)]
pub(crate) struct Attribute {
    pub(crate) kind: u32,
    pub(crate) name: Vec<u16>,
    pub(crate) flags: u16,
    pub(crate) form: Form,
}

#[derive(Clone, Debug)]
pub(crate) enum Form {
    Resident(Vec<u8>),
    NonResident {
        lowest_vcn: u64,
        runs: Vec<Run>,
        /// log2 of a compression unit's clusters (0: not compressed).
        compression_unit: u8,
        /// The real sizes - in the extent with lowest_vcn 0 only.
        size: u64,
        initialized: u64,
    },
}

impl Attribute {
    pub(crate) fn resident(&self) -> Option<&[u8]> {
        match &self.form {
            Form::Resident(value) => Some(value),
            Form::NonResident { .. } => None,
        }
    }

    pub(crate) fn size(&self) -> u64 {
        match &self.form {
            Form::Resident(value) => value.len() as u64,
            Form::NonResident { size, .. } => *size,
        }
    }

    pub(crate) fn compressed(&self) -> bool {
        self.flags & 0x00FF != 0
    }

    pub(crate) fn encrypted(&self) -> bool {
        self.flags & 0x4000 != 0
    }

    pub(crate) fn sparse(&self) -> bool {
        self.flags & 0x8000 != 0
    }
}

impl<D: Device> Ntfs<D> {
    /// Record `number` of $MFT, its update sequence checked.
    pub(crate) fn record(&mut self, number: u64) -> Result<Record, Error> {
        let at = number.checked_mul(self.record_size as u64).ok_or(Error::Corrupt("a record number is past any volume's"))?;
        let mut bytes = vec![0u8; self.record_size];
        let runs = self.mft_runs.clone();
        let place = self.read_runs(&runs, at, &mut bytes).map_err(|e| match e {
            Error::Corrupt(_) => Error::Corrupt("a record number is past $MFT's end"),
            other => other,
        })?;
        if &bytes[..4] != b"FILE" {
            return Err(Error::Corrupt("a record has no FILE signature: never used, or damaged"));
        }
        if fixup(&mut bytes).is_err() {
            return Err(Error::Torn("a record", place));
        }
        let flags = u16_at(&bytes, 0x16);
        if flags & 0x1 == 0 {
            return Err(Error::Corrupt("a record that is not in use is named"));
        }
        let first = usize::from(u16_at(&bytes, 0x14));
        let used = u32_at(&bytes, 0x18) as usize;
        if first < 0x30 || first > used || used > bytes.len() || first % 8 != 0 {
            return Err(Error::Corrupt("a record's attributes are not within it"));
        }
        Ok(Record {
            number,
            directory: flags & 0x2 != 0,
            sequence: u16_at(&bytes, 0x10),
            base: record_of(u64_at(&bytes, 0x20)),
            bytes,
        })
    }

    /// The attributes of `record` itself.
    fn own_attributes(&self, record: &Record) -> Result<Vec<Attribute>, Error> {
        let b = &record.bytes;
        let used = u32_at(b, 0x18) as usize;
        let mut at = usize::from(u16_at(b, 0x14));
        let mut out = Vec::new();
        while at + 8 <= used {
            let kind = u32_at(b, at);
            if kind == 0xFFFF_FFFF {
                return Ok(out);
            }
            let length = u32_at(b, at + 4) as usize;
            if length < 0x18 || length % 8 != 0 || at + length > used {
                return Err(Error::Corrupt("an attribute's length is not one it can have"));
            }
            let a = &b[at..at + length];
            let non_resident = a[8] != 0;
            let name_length = usize::from(a[9]);
            let name_at = usize::from(u16_at(a, 0xA));
            if name_length > 0 && name_at + 2 * name_length > length {
                return Err(Error::Corrupt("an attribute's name is past its end"));
            }
            let name: Vec<u16> = (0..name_length).map(|i| u16_at(a, name_at + 2 * i)).collect();
            let flags = u16_at(a, 0xC);
            let form = if !non_resident {
                let value_length = u32_at(a, 0x10) as usize;
                let value_at = usize::from(u16_at(a, 0x14));
                let end = value_at.checked_add(value_length).filter(|&end| end <= length);
                let end = end.ok_or(Error::Corrupt("a resident attribute's value is past its end"))?;
                Form::Resident(a[value_at..end].to_vec())
            } else {
                if length < 0x40 {
                    return Err(Error::Corrupt("a non-resident attribute is too short"));
                }
                let lowest_vcn = u64_at(a, 0x10);
                let highest_vcn = u64_at(a, 0x18);
                let pairs = usize::from(u16_at(a, 0x20));
                if pairs < 0x40 || pairs > length || highest_vcn.checked_add(1).is_none_or(|n| n < lowest_vcn) {
                    return Err(Error::Corrupt("a non-resident attribute's runs are not within it"));
                }
                let runs = decode_runs(&a[pairs..], lowest_vcn, self.clusters)?;
                let last = runs.last().map_or(lowest_vcn, |r| r.vcn + r.length);
                if !runs.is_empty() && last != highest_vcn + 1 {
                    return Err(Error::Corrupt("a non-resident attribute's runs do not cover what it says"));
                }
                let size = u64_at(a, 0x30);
                let initialized = u64_at(a, 0x38);
                Form::NonResident { lowest_vcn, runs, compression_unit: a[0x22], size, initialized: initialized.min(size) }
            };
            out.push(Attribute { kind, name, flags, form });
            at += length;
        }
        Err(Error::Corrupt("a record's attributes have no end"))
    }

    /// All the attributes of the file whose base record is `record`: its
    /// own, and those its attribute list puts in extension records.
    pub(crate) fn attributes(&mut self, record: &Record) -> Result<Vec<Attribute>, Error> {
        let mut all = self.own_attributes(record)?;
        let Some(list) = all.iter().find(|a| a.kind == AT_ATTRIBUTE_LIST).cloned() else {
            return Ok(all);
        };
        let bytes = match &list.form {
            Form::Resident(value) => value.clone(),
            Form::NonResident { runs, size, .. } => {
                if *size > ATTRIBUTE_LIST_MAX {
                    return Err(Error::Corrupt("an attribute list is longer than any file's"));
                }
                let mut bytes = vec![0u8; *size as usize];
                self.read_runs(runs, 0, &mut bytes)?;
                bytes
            }
        };
        // The records it names, but the base itself, each once.
        let mut others = BTreeSet::new();
        let mut at = 0;
        while at + 0x1A <= bytes.len() {
            let length = usize::from(u16_at(&bytes, at + 4));
            if length < 0x1A || at + length > bytes.len() {
                return Err(Error::Corrupt("an attribute list's entry is not within it"));
            }
            let other = record_of(u64_at(&bytes, at + 0x10));
            if other != record.number {
                others.insert(other);
            }
            at += length;
        }
        for other in others {
            let extension = self.record(other)?;
            if extension.base != record.number {
                return Err(Error::Corrupt("an attribute list names a record that is not its file's"));
            }
            all.extend(self.own_attributes(&extension)?.into_iter().filter(|a| a.kind != AT_ATTRIBUTE_LIST));
        }
        Ok(all)
    }
}
