//! Writing (ntfs-2): a file's bytes changed in place, and files grown and
//! shrunk - the subset Linux's ntfs3 and ntfs-3g agree on, nothing more.
//!
//! **The log.** NTFS keeps its metadata whole across a cut through
//! $LogFile: Windows writes what it will change there first, and replays
//! it after a cut. This crate writes no log records. It writes only a
//! volume whose log is empty or clean (`mount` refuses any other), and
//! leaves the log as it found it - so Windows and ntfs-3g mount the volume
//! after with no replay, and there is nothing in the log to replay over
//! what was written here.
//!
//! What stands in for the log is the **order** of the writes, as in
//! ntfs-3g (which keeps no log either, and sets no flag while it writes):
//! a cut at any write leaves a volume Windows and ntfs-3g mount, at worst
//! with clusters marked used that no file has (chkdsk frees them) or a
//! directory entry's copy of a size not yet the new one - never a file
//! whose clusters are marked free, never a record pointing at clusters
//! another file may take:
//!
//! - growing: clusters marked used in $Bitmap first, then the record;
//! - shrinking: the record first, then the clusters freed;
//! - a file's index entries (their copy of its sizes and times) last.
//!
//! $Volume's dirty flag is not used for this. It is mirrored ($Volume's
//! record is one of the four $MFTMirr keeps), and a cut between the two
//! copies leaves $MFT and $MFTMirr different - which ntfs-3g refuses to
//! mount (ntfs-2, Bug 2). A volume marked dirty when mounted is not
//! written at all (`read_only_because`).
//!
//! Refused per file, with the reason, and nothing written: compressed,
//! sparse and encrypted streams; a reparse point; a file whose attributes
//! are in more than one record (an attribute list); the system's files; a
//! run list that would no longer fit in the record.

use alloc::vec;
use alloc::vec::Vec;

use crate::data::Run;
use crate::record::{Form, Record};
use crate::{
    record_of, u16_at, u32_at, u64_at, Device, Error, Kind, Ntfs, AT_ATTRIBUTE_LIST, AT_DATA, AT_FILE_NAME, AT_INDEX_ROOT, AT_STANDARD_INFORMATION,
    BITMAP, FIRST_USER,
};

const MFT_MIRROR: u64 = 1;
const END: u32 = 0xFFFF_FFFF;
/// An index entry's flags: it leads down; it is its node's last.
const ENTRY_NODE: u16 = 0x1;
const ENTRY_END: u16 = 0x2;

pub(crate) fn put16(b: &mut [u8], at: usize, v: u16) {
    b[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

pub(crate) fn put32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

pub(crate) fn put64(b: &mut [u8], at: usize, v: u64) {
    b[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

fn align8(n: usize) -> usize {
    (n + 7) & !7
}

/// The update sequence put back on a block before it is written: a new
/// number, each stride's last two bytes saved aside and replaced by it.
pub(crate) fn unfix(block: &mut [u8]) -> Result<(), Error> {
    let at = usize::from(u16_at(block, 4));
    let count = usize::from(u16_at(block, 6));
    let strides = block.len() / 512;
    if count != strides + 1 || at + 2 * count > 510 {
        return Err(Error::Corrupt("a block's update sequence is not one it can have"));
    }
    let mut number = u16_at(block, at).wrapping_add(1);
    if number == 0 || number == 0xFFFF {
        number = 1;
    }
    put16(block, at, number);
    for i in 0..strides {
        let end = i * 512 + 510;
        block[at + 2 + 2 * i] = block[end];
        block[at + 3 + 2 * i] = block[end + 1];
        put16(block, end, number);
    }
    Ok(())
}

/// A run list, encoded: each run's length and its distance from the one
/// before, in as few bytes as they take signed; then a 0.
pub(crate) fn encode_runs(runs: &[Run]) -> Vec<u8> {
    fn bytes_of(v: i64) -> usize {
        let mut n = 1;
        while n < 8 {
            let shift = 64 - 8 * n as u32;
            if (v << shift) >> shift == v {
                break;
            }
            n += 1;
        }
        n
    }
    let mut out = Vec::new();
    let mut last = 0i64;
    for run in runs {
        let lcn = run.lcn.expect("written files have no sparse runs") as i64;
        let length = run.length as i64;
        let delta = lcn - last;
        let (ls, ps) = (bytes_of(length), bytes_of(delta));
        out.push((ps << 4 | ls) as u8);
        out.extend_from_slice(&length.to_le_bytes()[..ls]);
        out.extend_from_slice(&delta.to_le_bytes()[..ps]);
        last = lcn;
    }
    out.push(0);
    out
}

/// Where an attribute is in a record's bytes: its offset and length.
pub(crate) fn find_attribute(record: &[u8], kind: u32, name: &[u16]) -> Option<(usize, usize)> {
    let used = u32_at(record, 0x18) as usize;
    let mut at = usize::from(u16_at(record, 0x14));
    while at + 8 <= used {
        let k = u32_at(record, at);
        if k == END {
            return None;
        }
        let length = u32_at(record, at + 4) as usize;
        if length < 0x18 || at + length > used {
            return None;
        }
        let name_length = usize::from(record[at + 9]);
        let name_at = at + usize::from(u16_at(record, at + 0xA));
        let same_name = name_length == name.len() && (0..name_length).all(|i| name_at + 2 * i + 2 <= used && u16_at(record, name_at + 2 * i) == name[i]);
        if k == kind && same_name {
            return Some((at, length));
        }
        at += length;
    }
    None
}

/// Replaces `old` bytes at `at` of a record with `new`, moving what
/// follows; None if it would not fit in the record.
pub(crate) fn splice(record: &mut [u8], at: usize, old: usize, new: &[u8]) -> Option<()> {
    let used = u32_at(record, 0x18) as usize;
    let allocated = (u32_at(record, 0x1C) as usize).min(record.len());
    let new_used = used - old + new.len();
    if new_used > allocated {
        return None;
    }
    let tail: Vec<u8> = record[at + old..used].to_vec();
    record[at..at + new.len()].copy_from_slice(new);
    record[at + new.len()..at + new.len() + tail.len()].copy_from_slice(&tail);
    if new_used < used {
        record[new_used..used].fill(0);
    }
    put32(record, 0x18, new_used as u32);
    Some(())
}

impl<D: Device> Ntfs<D> {
    /// Why nothing is written to this volume, or None if it may be: it
    /// was marked dirty when mounted (cut off, or chkdsk wanted).
    pub fn read_only_because(&self) -> Option<&'static str> {
        if self.dirty_at_mount {
            Some("it is marked dirty (cut off, or chkdsk wanted): Windows' chkdsk or ntfsfix can check it")
        } else {
            None
        }
    }

    /// Where the time comes from, for the times a change sets:
    /// nanoseconds since 1970. Without one, times are left as they are.
    pub fn set_clock(&mut self, clock: fn() -> u64) {
        self.clock = Some(clock);
    }

    /// Everything written so far on the disk.
    pub fn flush(&mut self) -> Result<(), Error> {
        self.device.flush()?;
        Ok(())
    }

    /// Before the first change: whether there may be one.
    fn begin(&mut self) -> Result<(), Error> {
        self.begin_check()
    }

    /// A record written back: a new update sequence, at its place in
    /// $MFT - and in $MFTMirr, for the records it mirrors.
    pub(crate) fn write_record(&mut self, record: &mut Record) -> Result<(), Error> {
        let mut bytes = record.bytes.clone();
        unfix(&mut bytes)?;
        let at = record.number * self.record_size as u64;
        let runs = self.mft_runs.clone();
        self.write_runs(&runs, at, &bytes)?;
        if record.number < 4 {
            let mirror = self.record(MFT_MIRROR)?;
            let mirror_runs = self.data_runs(&mirror, AT_DATA, &[])?;
            let mirrored = mirror_runs.last().map_or(0, |r| (r.vcn + r.length) << self.cluster_shift);
            if at + bytes.len() as u64 <= mirrored {
                self.write_runs(&mirror_runs, at, &bytes)?;
            }
        }
        // What the record now reads as, its sequence numbers in place.
        record.bytes[..usize::from(u16_at(&bytes, 4)) + 2].copy_from_slice(&bytes[..usize::from(u16_at(&bytes, 4)) + 2]);
        Ok(())
    }

    /// Bytes written into a stream whose runs are `runs`, from `offset`.
    pub(crate) fn write_runs(&mut self, runs: &[Run], offset: u64, data: &[u8]) -> Result<(), Error> {
        let shift = self.cluster_shift;
        let mut done = 0;
        while done < data.len() {
            let at = offset + done as u64;
            let vcn = at >> shift;
            let run = runs.iter().find(|r| vcn >= r.vcn && vcn - r.vcn < r.length).ok_or(Error::Corrupt("a stream is written past its runs"))?;
            let lcn = run.lcn.ok_or(Error::NotWritten("a sparse stream"))?;
            let end = (run.vcn + run.length) << shift;
            let n = ((end - at) as usize).min(data.len() - done);
            let place = ((lcn + (vcn - run.vcn)) << shift) + (at & ((1 << shift) - 1));
            self.device.write(place, &data[done..done + n])?;
            done += n;
        }
        Ok(())
    }

    // ---- clusters ----------------------------------------------------------

    /// Marks `length` clusters from `lcn` used or free in $Bitmap.
    pub(crate) fn mark(&mut self, lcn: u64, length: u64, used: bool) -> Result<(), Error> {
        let bitmap = self.record(BITMAP)?;
        let runs = self.data_runs(&bitmap, AT_DATA, &[])?;
        let (first, last) = (lcn / 8, (lcn + length - 1) / 8);
        let mut bytes = vec![0u8; (last - first + 1) as usize];
        if self.read_record_data(&bitmap, first, &mut bytes)? < bytes.len() {
            return Err(Error::Corrupt("$Bitmap is shorter than the volume"));
        }
        for c in lcn..lcn + length {
            let (byte, bit) = ((c / 8 - first) as usize, c % 8);
            if used {
                bytes[byte] |= 1 << bit;
            } else {
                bytes[byte] &= !(1 << bit);
            }
        }
        if runs.is_empty() {
            return Err(Error::NotWritten("a resident $Bitmap"));
        }
        self.write_runs(&runs, first, &bytes)
    }

    /// `count` free clusters, from `near` on (then from the start): as
    /// few runs as it finds them in. Not yet marked used.
    pub(crate) fn find_free(&mut self, count: u64, near: u64) -> Result<Vec<(u64, u64)>, Error> {
        let bitmap = self.record(BITMAP)?;
        let total = self.clusters;
        let mut found: Vec<(u64, u64)> = Vec::new();
        let mut want = count;
        let mut chunk = vec![0u8; 4096];
        for (from, to) in [(near.min(total), total), (0, near.min(total))] {
            let mut c = from;
            while c < to && want > 0 {
                let byte = c / 8;
                let n = ((to.div_ceil(8) - byte) as usize).min(chunk.len());
                if self.read_record_data(&bitmap, byte, &mut chunk[..n])? < n {
                    return Err(Error::Corrupt("$Bitmap is shorter than the volume"));
                }
                let end = ((byte + n as u64) * 8).min(to);
                while c < end && want > 0 {
                    let free = chunk[(c / 8 - byte) as usize] & (1 << (c % 8)) == 0;
                    if free {
                        match found.last_mut() {
                            Some((start, length)) if *start + *length == c => *length += 1,
                            _ => found.push((c, 1)),
                        }
                        want -= 1;
                    }
                    c += 1;
                }
            }
        }
        if want > 0 {
            return Err(Error::Full);
        }
        Ok(found)
    }

    // ---- files ---------------------------------------------------------------

    /// The base record of a file that may be written, its unnamed $DATA's
    /// place in it; or why not.
    fn writable_file(&mut self, number: u64) -> Result<(Record, usize), Error> {
        self.begin_check()?;
        if number < FIRST_USER {
            return Err(Error::NotWritten("the system's files"));
        }
        let stat = self.stat(number)?;
        match stat.kind {
            Kind::Directory => return Err(Error::IsDirectory),
            Kind::Symlink | Kind::Reparse => return Err(Error::NotWritten("a link or reparse point")),
            Kind::File => {}
        }
        if stat.compressed {
            return Err(Error::NotWritten("a compressed file"));
        }
        if stat.sparse {
            return Err(Error::NotWritten("a sparse file"));
        }
        if stat.encrypted {
            return Err(Error::NotWritten("an encrypted file"));
        }
        let record = self.record(number)?;
        if find_attribute(&record.bytes, AT_ATTRIBUTE_LIST, &[]).is_some() {
            return Err(Error::NotWritten("a file whose attributes are in more than one record"));
        }
        let (at, _) = find_attribute(&record.bytes, AT_DATA, &[]).ok_or(Error::NotWritten("a file with no data stream"))?;
        if record.bytes[at + 8] != 0 && u64_at(&record.bytes, at + 0x10) != 0 {
            return Err(Error::NotWritten("a file whose data is in more than one record"));
        }
        Ok((record, at))
    }

    pub(crate) fn begin_check(&self) -> Result<(), Error> {
        match self.read_only_because() {
            Some(why) => Err(Error::ReadOnly(why)),
            None => Ok(()),
        }
    }

    /// Writes `data` into file `number` from `offset`, growing it if it
    /// ends past the file's end.
    pub fn write(&mut self, number: u64, offset: u64, data: &[u8]) -> Result<(), Error> {
        let (_, _) = self.writable_file(number)?;
        if data.is_empty() {
            return Ok(());
        }
        let end = offset.checked_add(data.len() as u64).ok_or(Error::NotWritten("a file past 2^64 bytes"))?;
        self.begin()?;
        if end > self.stat(number)?.size {
            self.resize(number, end)?;
        }
        let (mut record, at) = self.writable_file(number)?;
        if record.bytes[at + 8] == 0 {
            let value = at + usize::from(u16_at(&record.bytes, at + 0x14));
            let length = u64::from(u32_at(&record.bytes, at + 0x10));
            if end > length || value as u64 + end > u64::from(u32_at(&record.bytes, 0x18)) {
                return Err(Error::Corrupt("a resident file is shorter than it was just made"));
            }
            let start = value + offset as usize;
            record.bytes[start..start + data.len()].copy_from_slice(data);
            self.touch(&mut record);
            self.write_record(&mut record)?;
        } else {
            let runs = self.data_runs(&record, AT_DATA, &[])?;
            let initialized = u64_at(&record.bytes, at + 0x38);
            // What lies between the initialized end and the write: zeros,
            // written, so that the initialized size may move past it.
            let mut from = initialized;
            let zeros = vec![0u8; 64 << 10];
            while from < offset {
                let n = (offset - from).min(zeros.len() as u64) as usize;
                self.write_runs(&runs, from, &zeros[..n])?;
                from += n as u64;
            }
            self.write_runs(&runs, offset, data)?;
            if end > initialized {
                put64(&mut record.bytes, at + 0x38, end);
            }
            self.touch(&mut record);
            self.write_record(&mut record)?;
        }
        self.update_entries(number)
    }

    /// Makes file `number` `length` bytes long: cut, or grown with zeros.
    pub fn truncate(&mut self, number: u64, length: u64) -> Result<(), Error> {
        self.writable_file(number)?;
        if self.stat(number)?.size == length {
            return Ok(());
        }
        self.begin()?;
        self.resize(number, length)?;
        self.update_entries(number)
    }

    /// Sets the modified and changed times, if there is a clock.
    fn touch(&self, record: &mut Record) {
        let Some(clock) = self.clock else { return };
        let now = clock() / 100 + 116_444_736_000_000_000;
        if let Some((at, _)) = find_attribute(&record.bytes, AT_STANDARD_INFORMATION, &[]) {
            let value = at + usize::from(u16_at(&record.bytes, at + 0x14));
            put64(&mut record.bytes, value + 0x08, now);
            put64(&mut record.bytes, value + 0x10, now);
        }
    }

    /// The new size, in the record and in $Bitmap, in the safe order.
    fn resize(&mut self, number: u64, length: u64) -> Result<(), Error> {
        let (mut record, at) = self.writable_file(number)?;
        let cluster = 1u64 << self.cluster_shift;
        if record.bytes[at + 8] == 0 {
            let value_at = usize::from(u16_at(&record.bytes, at + 0x14));
            let old_length = u32_at(&record.bytes, at + 0x10) as usize;
            let attr_length = u32_at(&record.bytes, at + 4) as usize;
            // Resident still, if it fits.
            if length <= u64::from(u32::MAX) {
                let mut attr = record.bytes[at..at + value_at].to_vec();
                let mut value = record.bytes[at + value_at..at + value_at + old_length].to_vec();
                value.resize(length as usize, 0);
                put32(&mut attr, 0x10, length as u32);
                attr.extend_from_slice(&value);
                attr.resize(align8(attr.len()), 0);
                let length = attr.len() as u32;
    put32(&mut attr, 4, length);
                let mut bytes = record.bytes.clone();
                if splice(&mut bytes, at, attr_length, &attr).is_some() {
                    record.bytes = bytes;
                    self.touch(&mut record);
                    return self.write_record(&mut record);
                }
            }
            // Non-resident: clusters for it, its bytes written there, then
            // the record.
            let value = record.bytes[at + value_at..at + value_at + old_length].to_vec();
            let count = length.div_ceil(cluster);
            let near = self.mft_end();
            let pieces = self.find_free(count, near)?;
            let runs = runs_of_pieces(&pieces, 0);
            for &(lcn, n) in &pieces {
                self.mark(lcn, n, true)?;
            }
            self.device.flush()?;
            self.write_runs(&runs, 0, &value)?;
            let attr = non_resident(&record.bytes[at..at + attr_length], &runs, count * cluster, length, old_length as u64);
            if splice(&mut record.bytes, at, attr_length, &attr).is_none() {
                for &(lcn, n) in &pieces {
                    self.mark(lcn, n, false)?;
                }
                return Err(Error::NotWritten("a file whose record has no room for its run list"));
            }
            self.touch(&mut record);
            return self.write_record(&mut record);
        }
        let attr_length = u32_at(&record.bytes, at + 4) as usize;
        let runs = self.data_runs(&record, AT_DATA, &[])?;
        let have = runs.last().map_or(0, |r| r.vcn + r.length);
        let need = length.div_ceil(cluster);
        let initialized = u64_at(&record.bytes, at + 0x38).min(length);
        if length == 0 {
            // Empty: resident again, then its clusters freed.
            let mut attr = record.bytes[at..at + 0x18].to_vec();
            attr[8] = 0;
            put32(&mut attr, 4, 0x18);
            put32(&mut attr, 0x10, 0);
            put16(&mut attr, 0x14, 0x18);
            attr[0x16] = 0;
            attr[0x17] = 0;
            splice(&mut record.bytes, at, attr_length, &attr).expect("smaller");
            self.touch(&mut record);
            self.write_record(&mut record)?;
            self.device.flush()?;
            for run in &runs {
                self.mark(run.lcn.expect("not sparse"), run.length, false)?;
            }
            return Ok(());
        }
        if need > have {
            let last_end = runs.last().and_then(|r| r.lcn.map(|l| l + r.length)).unwrap_or_else(|| self.mft_end());
            let pieces = self.find_free(need - have, last_end)?;
            let mut all = runs.clone();
            for run in runs_of_pieces(&pieces, have) {
                match all.last_mut() {
                    Some(last) if last.lcn.zip(run.lcn).is_some_and(|(a, b)| a + last.length == b) => last.length += run.length,
                    _ => all.push(run),
                }
            }
            let attr = non_resident(&record.bytes[at..at + attr_length], &all, need * cluster, length, initialized);
            if splice(&mut record.bytes, at, attr_length, &attr).is_none() {
                return Err(Error::NotWritten("a file too scattered for its record's run list"));
            }
            for &(lcn, n) in &pieces {
                self.mark(lcn, n, true)?;
            }
            self.device.flush()?;
            self.touch(&mut record);
            self.write_record(&mut record)
        } else {
            // Shrunk, or grown within its clusters.
            let mut kept: Vec<Run> = Vec::new();
            let mut freed: Vec<(u64, u64)> = Vec::new();
            for run in &runs {
                let lcn = run.lcn.expect("not sparse");
                if run.vcn >= need {
                    freed.push((lcn, run.length));
                } else if run.vcn + run.length > need {
                    let keep = need - run.vcn;
                    kept.push(Run { vcn: run.vcn, length: keep, lcn: Some(lcn) });
                    freed.push((lcn + keep, run.length - keep));
                } else {
                    kept.push(*run);
                }
            }
            let attr = non_resident(&record.bytes[at..at + attr_length], &kept, need * cluster, length, initialized);
            splice(&mut record.bytes, at, attr_length, &attr).ok_or(Error::NotWritten("a file whose record has no room for its run list"))?;
            self.touch(&mut record);
            self.write_record(&mut record)?;
            self.device.flush()?;
            for (lcn, n) in freed {
                self.mark(lcn, n, false)?;
            }
            Ok(())
        }
    }

    /// The cluster after $MFT's last: where new clusters are looked for
    /// first, away from the start of the volume.
    fn mft_end(&self) -> u64 {
        self.mft_runs.iter().filter_map(|r| r.lcn.map(|l| l + r.length)).max().unwrap_or(0)
    }

    /// Each directory entry of file `number` - one a name - given its
    /// sizes and times as its record now has them.
    pub(crate) fn update_entries(&mut self, number: u64) -> Result<(), Error> {
        let record = self.record(number)?;
        let attributes = self.attributes(&record)?;
        let (allocated, size) = match attributes.iter().find(|a| a.kind == AT_DATA && a.name.is_empty()).map(|a| &a.form) {
            Some(Form::Resident(value)) => (align8(value.len()) as u64, value.len() as u64),
            Some(Form::NonResident { runs, size, .. }) => (runs.last().map_or(0, |r| (r.vcn + r.length) << self.cluster_shift), *size),
            None => (0, 0),
        };
        let times = attributes.iter().find(|a| a.kind == AT_STANDARD_INFORMATION).and_then(|a| a.resident()).filter(|v| v.len() >= 0x20).map(|v| v[..0x20].to_vec());
        let names: Vec<Vec<u8>> = attributes.iter().filter(|a| a.kind == AT_FILE_NAME).filter_map(|a| a.resident()).filter(|v| v.len() >= 0x42).map(|v| v.to_vec()).collect();
        for name in names {
            let parent = record_of(u64_at(&name, 0));
            let key_name = name[0x40..].to_vec();
            self.update_entry(parent, number, &key_name, allocated, size, times.as_deref())?;
        }
        Ok(())
    }

    /// The entry naming `number` by `key_name` (its $FILE_NAME from byte
    /// 0x40: length, namespace, name) in directory `parent`: its sizes
    /// and times set. An entry not found is damage.
    fn update_entry(&mut self, parent: u64, number: u64, key_name: &[u8], allocated: u64, size: u64, times: Option<&[u8]>) -> Result<(), Error> {
        let patch = |key: &mut [u8]| {
            put64(key, 0x28, allocated);
            put64(key, 0x30, size);
            if let Some(t) = times {
                key[0x08..0x28].copy_from_slice(&t[..0x20]);
            }
        };
        let mut record = self.record(parent)?;
        let (root_at, _) = find_attribute(&record.bytes, AT_INDEX_ROOT, &I30).ok_or(Error::Corrupt("a directory has no index root"))?;
        let value = root_at + usize::from(u16_at(&record.bytes, root_at + 0x14));
        let mut downs = Vec::new();
        if let Some(at) = find_entry(&record.bytes, value + 0x10, number, key_name, &mut downs)? {
            patch(&mut record.bytes[at + 0x10..]);
            return self.write_record(&mut record);
        }
        // The index blocks: each looked in once.
        let allocation = self.data_runs(&record, crate::AT_INDEX_ALLOCATION, &I30)?;
        let block_size = self.index_block_size;
        let vcn_shift = if (1usize << self.cluster_shift) <= block_size { self.cluster_shift } else { 9 };
        let mut seen = Vec::new();
        while let Some(vcn) = downs.pop() {
            if seen.contains(&vcn) || seen.len() > 1 << 16 {
                continue;
            }
            seen.push(vcn);
            let at = vcn << vcn_shift;
            let mut block = vec![0u8; block_size];
            let place = self.read_runs(&allocation, at, &mut block)?;
            if &block[..4] != b"INDX" || crate::record::fixup(&mut block).is_err() {
                return Err(Error::Torn("an index block", place));
            }
            if let Some(found) = find_entry(&block, 0x18, number, key_name, &mut downs)? {
                patch(&mut block[found + 0x10..]);
                unfix(&mut block)?;
                return self.write_runs(&allocation, at, &block);
            }
        }
        Err(Error::Corrupt("a file's name is not in its directory's index"))
    }
}

const I30: [u16; 4] = [b'$' as u16, b'I' as u16, b'3' as u16, b'0' as u16];

/// In the index node whose header is at `header` of `block`: the offset
/// of the entry for `number` named `key_name`, if there; the nodes below
/// it added to `downs`.
fn find_entry(block: &[u8], header: usize, number: u64, key_name: &[u8], downs: &mut Vec<u64>) -> Result<Option<usize>, Error> {
    if header + 16 > block.len() {
        return Err(Error::Corrupt("an index node's header is past its end"));
    }
    let first = header + u32_at(block, header) as usize;
    let end = (header + u32_at(block, header + 4) as usize).min(block.len());
    let mut at = first;
    while at + 16 <= end {
        let length = usize::from(u16_at(block, at + 8));
        let key_length = usize::from(u16_at(block, at + 10));
        let flags = u16_at(block, at + 12);
        if length < 16 || at + length > end {
            return Err(Error::Corrupt("an index entry's length is not one it can have"));
        }
        if flags & ENTRY_NODE != 0 && length >= 24 {
            downs.push(u64_at(block, at + length - 8));
        }
        if flags & ENTRY_END != 0 {
            return Ok(None);
        }
        let key = &block[at + 16..at + 16 + key_length.min(length - 16)];
        if record_of(u64_at(block, at)) == number && key.len() >= 0x40 + key_name.len() && &key[0x40..0x40 + key_name.len()] == key_name {
            return Ok(Some(at));
        }
        at += length;
    }
    Ok(None)
}

/// Runs for pieces of free clusters, from stream cluster `vcn`.
fn runs_of_pieces(pieces: &[(u64, u64)], mut vcn: u64) -> Vec<Run> {
    let mut runs = Vec::new();
    for &(lcn, length) in pieces {
        runs.push(Run { vcn, length, lcn: Some(lcn) });
        vcn += length;
    }
    runs
}

/// A non-resident attribute like `old` (its type, flags, id; no name):
/// these runs and sizes.
fn non_resident(old: &[u8], runs: &[Run], allocated: u64, size: u64, initialized: u64) -> Vec<u8> {
    let pairs = encode_runs(runs);
    let mut attr = vec![0u8; 0x40];
    attr[..4].copy_from_slice(&old[..4]);
    attr[8] = 1;
    attr[9] = 0;
    put16(&mut attr, 0xA, 0x40);
    attr[0xC..0x10].copy_from_slice(&old[0xC..0x10]);
    put64(&mut attr, 0x10, 0);
    let last = runs.last().map_or(0, |r| r.vcn + r.length);
    put64(&mut attr, 0x18, last.wrapping_sub(1));
    put16(&mut attr, 0x20, 0x40);
    put64(&mut attr, 0x28, allocated);
    put64(&mut attr, 0x30, size);
    put64(&mut attr, 0x38, initialized.min(size));
    attr.extend_from_slice(&pairs);
    attr.resize(align8(attr.len()), 0);
    let length = attr.len() as u32;
    put32(&mut attr, 4, length);
    attr
}
