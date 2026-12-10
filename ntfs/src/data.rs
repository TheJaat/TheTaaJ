//! A file's bytes: resident in its record, or in runs of clusters.
//!
//! A run list is a chain of (length, where) pairs, each a header byte -
//! how many bytes the length takes, and how many the place - then the
//! length, then the place as a signed distance from the run before's.
//! A pair with no place is sparse: zeros, with no clusters. Past a
//! stream's initialized size it reads as zeros too.
//!
//! A compressed stream comes in units of 16 clusters (4 KiB clusters at
//! most). A unit that has all 16 of its clusters is stored as it is; one
//! with fewer, and sparse runs to make up the 16, holds LZNT1 chunks
//! (`lznt1.rs`) that decompress to the unit; one with none is zeros.

use alloc::vec;
use alloc::vec::Vec;

use crate::lznt1::decompress_chunk;
use crate::record::{Attribute, Form, Record};
use crate::{Device, Error, Ntfs, AT_DATA};

/// A run: from cluster `vcn` of the stream, `length` clusters, at
/// cluster `lcn` of the volume - or sparse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Run {
    pub(crate) vcn: u64,
    pub(crate) length: u64,
    pub(crate) lcn: Option<u64>,
}

/// A run list's bytes, from `first_vcn`, each run checked to lie in a
/// volume of `clusters`.
pub(crate) fn decode_runs(bytes: &[u8], first_vcn: u64, clusters: u64) -> Result<Vec<Run>, Error> {
    let mut runs = Vec::new();
    let (mut vcn, mut lcn) = (first_vcn, 0i64);
    let mut at = 0;
    while at < bytes.len() && bytes[at] != 0 {
        let header = bytes[at];
        let (length_size, place_size) = (usize::from(header & 0xF), usize::from(header >> 4));
        if length_size == 0 || length_size > 8 || place_size > 8 || at + 1 + length_size + place_size > bytes.len() {
            return Err(Error::Corrupt("a run list's entry is not one it can have"));
        }
        let field = |from: usize, size: usize| -> u64 {
            let mut v = 0u64;
            for i in 0..size {
                v |= u64::from(bytes[from + i]) << (8 * i);
            }
            v
        };
        let length = field(at + 1, length_size);
        if length == 0 || length > clusters {
            return Err(Error::Corrupt("a run is empty, or longer than the volume"));
        }
        let place = if place_size == 0 {
            None
        } else {
            let raw = field(at + 1 + length_size, place_size);
            // Sign-extended from its top byte.
            let shift = 64 - 8 * place_size as u32;
            let delta = ((raw << shift) as i64) >> shift;
            lcn = lcn.checked_add(delta).ok_or(Error::Corrupt("a run's place overflows"))?;
            if lcn < 0 || (lcn as u64).checked_add(length).is_none_or(|end| end > clusters) {
                return Err(Error::Corrupt("a run lies outside the volume"));
            }
            Some(lcn as u64)
        };
        runs.push(Run { vcn, length, lcn: place });
        vcn = vcn.checked_add(length).ok_or(Error::Corrupt("a run list overflows"))?;
        at += 1 + length_size + place_size;
    }
    Ok(runs)
}

impl<D: Device> Ntfs<D> {
    /// Bytes of a stream whose runs are `runs`, from `offset`: the
    /// volume's byte where they start (for what a damaged block says).
    pub(crate) fn read_runs(&mut self, runs: &[Run], offset: u64, out: &mut [u8]) -> Result<u64, Error> {
        let shift = self.cluster_shift;
        let mut done = 0;
        let mut first_place = 0;
        while done < out.len() {
            let at = offset + done as u64;
            let vcn = at >> shift;
            let run = runs.iter().find(|r| vcn >= r.vcn && vcn - r.vcn < r.length).ok_or(Error::Corrupt("a stream is read past its runs"))?;
            let end = (run.vcn + run.length) << shift;
            let n = ((end - at) as usize).min(out.len() - done);
            match run.lcn {
                Some(lcn) => {
                    let place = ((lcn + (vcn - run.vcn)) << shift) + (at & ((1 << shift) - 1));
                    if done == 0 {
                        first_place = place;
                    }
                    self.device.read(place, &mut out[done..done + n])?;
                }
                None => out[done..done + n].fill(0),
            }
            done += n;
        }
        Ok(first_place)
    }

    /// The runs of the file's attribute `kind` named `name`, all its
    /// extents in order.
    pub(crate) fn data_runs(&mut self, record: &Record, kind: u32, name: &[u16]) -> Result<Vec<Run>, Error> {
        let attributes = self.attributes(record)?;
        runs_of(&attributes, kind, name)
    }

    /// The size of the file's unnamed $DATA.
    pub(crate) fn data_size(&mut self, record: &Record) -> Result<u64, Error> {
        let attributes = self.attributes(record)?;
        Ok(unnamed_data(&attributes).map_or(0, |a| a.size()))
    }

    /// Bytes of the file's unnamed $DATA from `offset`: how many.
    pub(crate) fn read_record_data(&mut self, record: &Record, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        let attributes = self.attributes(record)?;
        let Some(data) = unnamed_data(&attributes) else { return Ok(0) };
        let size = data.size();
        if offset >= size {
            return Ok(0);
        }
        let total = (size - offset).min(out.len() as u64) as usize;
        let out = &mut out[..total];
        let (compression_unit, initialized) = match &data.form {
            Form::Resident(value) => {
                out.copy_from_slice(&value[offset as usize..offset as usize + total]);
                return Ok(total);
            }
            Form::NonResident { compression_unit, initialized, .. } => (*compression_unit, *initialized),
        };
        let runs = runs_of(&attributes, AT_DATA, &[])?;
        let mapped = runs.last().map_or(0, |r| (r.vcn + r.length) << self.cluster_shift);
        if size > mapped && !(data.compressed() && compression_unit != 0) {
            return Err(Error::Corrupt("a file is longer than its runs"));
        }
        if data.compressed() && compression_unit != 0 {
            self.read_compressed(record.number, &runs, compression_unit, offset, out)?;
        } else {
            let valid = initialized.saturating_sub(offset).min(total as u64) as usize;
            self.read_runs(&runs, offset, &mut out[..valid])?;
            out[valid..].fill(0);
        }
        Ok(total)
    }

    fn read_compressed(&mut self, record: u64, runs: &[Run], unit_shift: u8, offset: u64, out: &mut [u8]) -> Result<(), Error> {
        if unit_shift != 4 || self.cluster_shift > 12 {
            return Err(Error::Unsupported("compression other than 16 clusters of at most 4 KiB"));
        }
        let unit_clusters = 1u64 << unit_shift;
        let unit_bytes = (unit_clusters << self.cluster_shift) as usize;
        let mut done = 0;
        while done < out.len() {
            let at = offset + done as u64;
            let unit = at / unit_bytes as u64;
            let within = (at % unit_bytes as u64) as usize;
            let n = (unit_bytes - within).min(out.len() - done);
            if self.unit_cache.as_ref().is_none_or(|(r, u, _)| *r != record || *u != unit) {
                let bytes = self.unit(runs, unit * unit_clusters, unit_clusters, unit_bytes)?;
                self.unit_cache = Some((record, unit, bytes));
            }
            let (_, _, bytes) = self.unit_cache.as_ref().expect("made just now");
            out[done..done + n].copy_from_slice(&bytes[within..within + n]);
            done += n;
        }
        Ok(())
    }

    /// One compression unit, `count` clusters from `vcn`, as it reads.
    fn unit(&mut self, runs: &[Run], vcn: u64, count: u64, unit_bytes: usize) -> Result<Vec<u8>, Error> {
        // Its clusters that have a place, in order.
        let mut stored = 0u64;
        for c in vcn..vcn + count {
            match runs.iter().find(|r| c >= r.vcn && c - r.vcn < r.length) {
                Some(Run { lcn: Some(_), .. }) => stored += 1,
                Some(_) | None => {}
            }
        }
        if stored == 0 {
            return Ok(vec![0u8; unit_bytes]);
        }
        let mut raw = vec![0u8; (stored << self.cluster_shift) as usize];
        // (A run list keeps a unit's stored clusters first.)
        self.read_runs(runs, vcn << self.cluster_shift, &mut raw)?;
        if stored == count {
            return Ok(raw);
        }
        let mut unit = vec![0u8; unit_bytes];
        let mut at = 0;
        let mut written = 0;
        while at + 2 <= raw.len() && written < unit_bytes {
            let header = u16::from_le_bytes([raw[at], raw[at + 1]]);
            if header == 0 {
                break;
            }
            let length = usize::from(header & 0x0FFF) + 1;
            if at + 2 + length > raw.len() || (header >> 12) & 0x7 != 3 {
                return Err(Error::Corrupt("a compressed chunk's header is not one it can have"));
            }
            let chunk = &raw[at + 2..at + 2 + length];
            let room = (unit_bytes - written).min(4096);
            let target = &mut unit[written..written + room];
            if header & 0x8000 != 0 {
                let n = decompress_chunk(chunk, target)?;
                // A chunk short of 4 KiB is the stream's end: zeros after.
                written += if n < room { room } else { n };
            } else {
                if length > room {
                    return Err(Error::Corrupt("an uncompressed chunk is longer than its room"));
                }
                target[..length].copy_from_slice(chunk);
                written += room;
            }
            at += 2 + length;
        }
        Ok(unit)
    }
}

/// The unnamed $DATA - its first extent, which has the sizes.
fn unnamed_data(attributes: &[Attribute]) -> Option<&Attribute> {
    attributes.iter().filter(|a| a.kind == AT_DATA && a.name.is_empty()).min_by_key(|a| match &a.form {
        Form::Resident(_) => 0,
        Form::NonResident { lowest_vcn, .. } => *lowest_vcn,
    })
}

/// The runs of all the extents of the attribute `kind` named `name`, in
/// order, each starting where the one before ended.
fn runs_of(attributes: &[Attribute], kind: u32, name: &[u16]) -> Result<Vec<Run>, Error> {
    let mut extents: Vec<(u64, &Vec<Run>)> = attributes
        .iter()
        .filter(|a| a.kind == kind && a.name == name)
        .filter_map(|a| match &a.form {
            Form::NonResident { lowest_vcn, runs, .. } => Some((*lowest_vcn, runs)),
            Form::Resident(_) => None,
        })
        .collect();
    extents.sort_by_key(|e| e.0);
    let mut out: Vec<Run> = Vec::new();
    for (lowest, runs) in extents {
        let next = out.last().map_or(0, |r| r.vcn + r.length);
        if lowest != next {
            return Err(Error::Corrupt("an attribute's extents leave a gap, or overlap"));
        }
        out.extend_from_slice(runs);
    }
    Ok(out)
}
