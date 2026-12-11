//! Writing exFAT (J119's third step): files and directories made,
//! written, cut, moved and removed.
//!
//! exFAT keeps no journal, so what a cut-off write leaves is decided by
//! the order of the writes. Each change here is written in this order:
//!
//! 1. **The volume marked dirty** (its boot sector's VolumeDirty), and
//!    flushed, before the first change after a mount or a `flush`.
//!    `flush` clears it again once everything is on the disk - unless it
//!    was set when the volume was mounted: that is not this mount's to
//!    clear.
//! 2. **Growing** (a write past the end, a directory that needs room, a
//!    new directory): the new clusters marked used in the bitmap, then
//!    (for a directory) zeros in them, then their links in the table,
//!    then a file's data, and **last the entry set** that makes them the
//!    file's - with its new length and ValidDataLength. Cut before the
//!    set, the clusters are marked used past the file's old end, and no
//!    set's length reaches them. A file in a row that must become a
//!    chain first gets its own clusters linked, ending where it ends,
//!    and its set says "chained" at its old length - two whole steps -
//!    before it grows.
//! 3. **Shrinking** (truncate) and **removing** go the other way: the
//!    entry set first (shorter, or deleted), then the table's end of
//!    chain, then the clusters freed in the bitmap. Cut between, the
//!    clusters are again used and past any set's end.
//! 4. **Moving** within a directory, to a name whose set fits in the old
//!    one's place inside one sector, is one sector written: nothing to
//!    cut. Else the new name's set is written, then the old one deleted -
//!    as the FAT side does: a cut between leaves two names for one file,
//!    never none.
//!
//! So no entry set ever names a cluster the bitmap says is free, or
//! bytes that were not written. What a cut leaves, as fsck.exfat says it
//! (`write_tests.rs` cuts a run after each of its writes; exfat-check.sh
//! holds every cut to fsck.exfat):
//!
//! - clusters marked used that no file holds: freed by fsck -y;
//! - "more clusters are allocated": clusters marked used right after a
//!   file in a row, or linked past a chain's length. fsck -y keeps them
//!   in the file, its size raised to their end; the bytes added read as
//!   zeros (they are past its ValidDataLength);
//! - "cluster is already allocated for the other file": a move cut in
//!   two. fsck -y empties one of the two names; the other keeps the
//!   file.
//!
//! An entry set of up to 16 entries (a name of up to 210 units) is
//! placed inside one 512-byte sector, so that its one write is a single
//! sector's. A longer one (to 19 entries, a name of 255 units) cannot be:
//! it is written in two steps, its secondary entries first with its file
//! entry not yet in use, then the file entry alone - one sector - and
//! deleted the other way round, the file entry first. A cut between
//! leaves secondary entries with no file entry before them, which the
//! reader passes over and fsck.exfat deletes ("unknown entry type"):
//! never a set half in use. A set is rewritten (sizes, times) by its first
//! two entries only, which a long set is placed to keep in one sector. (A
//! set another system placed across sectors can still be cut in two by a
//! rewrite: then its checksum fails, which fsck reports.) A file that grows keeps its clusters in a
//! row with no table links (NoFatChain) while the clusters after it are
//! free; when they are not, its table chain is written and it goes on
//! anywhere.

use alloc::vec;
use alloc::vec::Vec;

use super::*;
use crate::volume::unix_to_fat;

/// Entries of a set that fit in one device sector.
const SET_IN_SECTOR: usize = SECTOR / ENTRY;
/// The entry written between a directory's last set and a new one that
/// starts at the next sector: unused, but not the end of the directory.
const TYPE_SKIPPED: u8 = 0x05;
const ATTR_ARCHIVE: u16 = 0x20;
/// A UTC offset byte that says: valid, and zero.
const UTC: u8 = 0x80;
/// Zeros written at most at a time.
const ZEROS_MAX: usize = 64 << 10;

/// A directory, as writing needs it: its bytes' stream, and its own
/// entry (None for the root, which has none).
struct Dir {
    stream: Stream,
    entry: Option<ExEntry>,
}

/// Whether a name may be given to a new file: 1 to 255 units, none of
/// the characters exFAT forbids, not "." or "..".
fn check_name(units: &[u16]) -> Result<(), Error> {
    let dot = u16::from(b'.');
    if units.is_empty() || units.len() > NAME_MAX || units == [dot] || units == [dot, dot] {
        return Err(Error::Name);
    }
    if units.iter().any(|&u| u < 0x20 || matches!(u, 0x22 | 0x2A | 0x2F | 0x3A | 0x3C | 0x3E | 0x3F | 0x5C | 0x7C)) {
        return Err(Error::Name);
    }
    Ok(())
}

/// The stream's place, length and flags, into a set's stream entry.
fn put_stream(set: &mut [u8], stream: &Stream) {
    let s = &mut set[ENTRY..2 * ENTRY];
    s[1] = ALLOCATION_POSSIBLE | if stream.contiguous && stream.first != 0 { NO_FAT_CHAIN } else { 0 };
    s[8..16].copy_from_slice(&stream.valid.to_le_bytes());
    s[20..24].copy_from_slice(&stream.first.to_le_bytes());
    s[24..32].copy_from_slice(&stream.length.to_le_bytes());
}

/// The set's checksum, written into it.
fn seal(set: &mut [u8]) {
    let sum = set_checksum(set);
    set[2..4].copy_from_slice(&sum.to_le_bytes());
}

/// Where in a directory of `bytes` a set of `count` entries can go: the
/// first run of unused entries that holds it - inside one sector if it
/// fits in one - and, if that run starts past the directory's end, the
/// entry the end is at (the entries between are to be written as
/// skipped, or the set would lie past the end). None: no room.
fn find_slots(bytes: &[u8], count: usize) -> Option<(usize, Option<usize>)> {
    let total = bytes.len() / ENTRY;
    let kind = |i: usize| bytes[i * ENTRY];
    let end = (0..total).find(|&i| kind(i) == TYPE_END);
    let mut start = 0;
    while start + count <= total {
        if count <= SET_IN_SECTOR && start / SET_IN_SECTOR != (start + count - 1) / SET_IN_SECTOR {
            // Across a sector: from the next one.
            start = (start / SET_IN_SECTOR + 1) * SET_IN_SECTOR;
            continue;
        }
        if count > SET_IN_SECTOR && start % SET_IN_SECTOR == SET_IN_SECTOR - 1 {
            // A longer set's file and stream entries in one sector: they
            // are what a rewrite writes.
            start += 1;
            continue;
        }
        let past_end = |i: usize| end.is_some_and(|e| i >= e);
        match (start..start + count).find(|&i| !past_end(i) && kind(i) & IN_USE != 0) {
            Some(used) => start = used + 1,
            None => return Some((start, end.filter(|&e| e < start))),
        }
    }
    None
}

impl<D: Sectors> ExFat<D> {
    /// Where the times written come from: nanoseconds since 1970.
    pub fn set_clock(&mut self, clock: fn() -> u64) {
        self.clock = clock;
    }

    /// Whether this volume can be written: one table (not TexFAT's two),
    /// and its main boot region whole.
    pub fn writable(&self) -> bool {
        self.fats == 1 && !self.from_backup
    }

    /// Everything written so far, on the disk; and then the volume marked
    /// clean again, if this mount marked it dirty.
    pub fn flush(&mut self) -> Result<(), Error> {
        self.device.flush()?;
        if self.marked_dirty {
            self.set_volume_dirty(false)?;
            self.device.flush()?;
            self.marked_dirty = false;
        }
        Ok(())
    }

    // ---- what can be done ---------------------------------------------

    /// Makes the empty directory `path`, in a directory that is there.
    pub fn make_directory(&mut self, path: &str) -> Result<(), Error> {
        self.create(path, true).map(|_| ())
    }

    /// Marks the file or directory `path` changed now.
    pub fn touch(&mut self, path: &str) -> Result<(), Error> {
        let entry = self.walk(path)?.ok_or(Error::Name)?;
        self.begin()?;
        self.rewrite(&entry, entry.stream)?;
        Ok(())
    }

    /// Writes `data` at `offset` into the file `path`, making it if it is
    /// not there and filling any gap with zeros; its size after.
    pub fn write(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<u64, Error> {
        let end = offset.checked_add(data.len() as u64).ok_or(Error::TooBig)?;
        let mut entry = self.file_for_writing(path, if data.is_empty() { 0 } else { end })?;
        if data.is_empty() {
            return Ok(entry.stream.length);
        }
        let old = entry.stream;
        let length = old.length.max(end);
        let have = old.length.div_ceil(self.cluster_bytes());
        let want = length.div_ceil(self.cluster_bytes());
        let mut stream = self.extend(&old, have, want, false, Some(&mut entry))?;
        stream.length = want << self.cluster_shift;
        // What lies between the bytes written and this write reads as
        // zeros now (past ValidDataLength); it must still once that moves.
        if offset > old.valid {
            self.zero(&stream, old.valid, offset)?;
        }
        self.write_stream(&stream, offset, data)?;
        let new = Stream { length, valid: old.valid.max(end), ..stream };
        self.rewrite(&entry, new)?;
        Ok(length)
    }

    /// Gives the file `path` the size `length`, making it if it is not
    /// there. Grown, the new bytes read as zeros (they are past what was
    /// written); cut, the clusters it no longer needs are freed.
    pub fn truncate(&mut self, path: &str, length: u64) -> Result<(), Error> {
        let mut entry = self.file_for_writing(path, length)?;
        let old = entry.stream;
        let have = old.length.div_ceil(self.cluster_bytes());
        let want = length.div_ceil(self.cluster_bytes());
        if length >= old.length {
            let stream = self.extend(&old, have, want, false, Some(&mut entry))?;
            self.rewrite(&entry, Stream { length, ..stream })?;
            return Ok(());
        }
        let freed = self.clusters_of(&old, want, have)?;
        let new = if want == 0 {
            Stream { first: 0, length: 0, valid: 0, contiguous: false }
        } else {
            Stream { length, valid: old.valid.min(length), ..old }
        };
        // The set first: from now on the file is the shorter one.
        self.rewrite(&entry, new)?;
        if want > 0 && want < have && !old.contiguous {
            let last = self.cluster_at(&old, want - 1)?;
            self.link(&[(last, END_OF_CHAIN)])?;
        }
        self.mark(&freed, false)?;
        self.position = None;
        Ok(())
    }

    /// Removes the file `path`, or the directory if nothing is in it.
    pub fn remove(&mut self, path: &str) -> Result<(), Error> {
        let entry = self.walk(path)?.ok_or(Error::Name)?;
        if entry.directory && !self.entries(&entry.stream)?.is_empty() {
            return Err(Error::NotEmpty);
        }
        self.begin()?;
        let count = entry.stream.length.div_ceil(self.cluster_bytes());
        let clusters = self.clusters_of(&entry.stream, 0, count)?;
        // The set first, then its clusters freed.
        self.delete_set(&entry)?;
        self.mark(&clusters, false)?;
        self.position = None;
        Ok(())
    }

    /// Gives what `from` names the path `to` instead: a file, or a
    /// directory and all in it (exFAT's directories hold no `..`, so
    /// nothing in it changes). `to` must name nothing - but `from` itself,
    /// in other letters - in a directory that is there, not inside `from`.
    pub fn rename(&mut self, from: &str, to: &str) -> Result<(), Error> {
        let entry = self.walk(from)?.ok_or(Error::Name)?;
        let (to_parent, _) = split(to);
        let (mut dir, units) = self.parent_of(to)?;
        if let Some(there) = self.lookup(&dir, &units)? {
            if there.place != entry.place {
                return Err(Error::Exists);
            }
            if there.units == units {
                return Ok(());
            }
        }
        if entry.directory {
            // Not into itself: no directory on the way to `to` is it.
            let mut path = alloc::string::String::new();
            for name in to_parent.split('/').filter(|n| !n.is_empty()) {
                if !path.is_empty() {
                    path.push('/');
                }
                path.push_str(name);
                if self.walk(&path)?.is_some_and(|e| e.directory && e.stream.first == entry.stream.first) {
                    return Err(Error::IntoItself);
                }
            }
        }
        self.begin()?;
        let set = self.renamed_set(&entry.set, &units);
        // In the same directory, in its old set's place if it fits there
        // and that is inside one sector: one sector written, the new set
        // and what is left of the old one marked unused - nothing to cut.
        let (old_dir, at) = entry.place.ok_or(Error::Name)?;
        let old_end = at + entry.set.len() as u64 - 1;
        if old_dir.first == dir.stream.first && set.len() <= entry.set.len() && at / SECTOR as u64 == old_end / SECTOR as u64 {
            let mut out = set;
            for e in entry.set[out.len()..].chunks_exact(ENTRY) {
                let mut e = e.to_vec();
                e[0] &= !IN_USE;
                out.extend_from_slice(&e);
            }
            return self.write_stream(&old_dir, at, &out);
        }
        // Else the new name first; then the old one goes. Cut between, the
        // file has two names (fsck.exfat truncates one), never none.
        self.place_set(&mut dir, &set)?;
        self.delete_set(&entry)?;
        Ok(())
    }

    // ---- entries --------------------------------------------------------

    /// The file `path`, to be written up to `bytes`: made if it is not
    /// there - unless the clusters it will need are not free (then Full,
    /// and nothing made: a refused write changes nothing).
    fn file_for_writing(&mut self, path: &str, bytes: u64) -> Result<ExEntry, Error> {
        match self.walk(path) {
            Ok(Some(entry)) if entry.directory => Err(Error::IsDirectory),
            Ok(Some(entry)) => {
                self.begin()?;
                Ok(entry)
            }
            Ok(None) => Err(Error::IsDirectory),
            Err(Error::NotFound) => {
                // (Checked by `create` too; first, so as to fail as it
                // would before looking at free clusters.)
                self.parent_of(path)?;
                self.begin()?;
                if bytes.div_ceil(self.cluster_bytes()) > self.free_count() {
                    return Err(Error::Full);
                }
                self.create(path, false)
            }
            Err(error) => Err(error),
        }
    }

    /// Clusters the bitmap says are free.
    fn free_count(&self) -> u64 {
        let bytes = self.bitmap_bytes.as_ref().expect("begin() read the bitmap");
        let used: u64 = (FIRST_CLUSTER..FIRST_CLUSTER + self.clusters)
            .filter(|&c| {
                let bit = (c - FIRST_CLUSTER) as usize;
                bytes[bit / 8] & (1 << (bit % 8)) != 0
            })
            .count() as u64;
        u64::from(self.clusters) - used
    }

    /// A new, empty file - or directory, of one cluster of zeros - at
    /// `path`.
    fn create(&mut self, path: &str, directory: bool) -> Result<ExEntry, Error> {
        let (mut dir, units) = self.parent_of(path)?;
        if self.lookup(&dir, &units)?.is_some() {
            return Err(Error::Exists);
        }
        self.begin()?;
        // Room for its set first (the directory grown, if it must be: a
        // directory with more zeros is still the same one); then its
        // cluster, if it is a directory; then the set.
        let count = 2 + units.len().div_ceil(NAME_PER_ENTRY);
        loop {
            let bytes = self.directory_bytes(&dir.stream)?;
            if find_slots(&bytes, count).is_some() {
                break;
            }
            self.grow_directory(&mut dir)?;
        }
        let mut stream = Stream { first: 0, length: 0, valid: 0, contiguous: false };
        if directory {
            stream = self.extend(&stream, 0, 1, true, None)?;
            stream.length = self.cluster_bytes();
            stream.valid = stream.length;
        }
        let attributes = if directory { ATTR_DIRECTORY } else { ATTR_ARCHIVE };
        let set = self.new_set(&units, attributes, &stream);
        let at = self.place_set(&mut dir, &set)?;
        let (mut entry, _) = self.file_set(&set)?;
        entry.place = Some((dir.stream, at));
        Ok(entry)
    }

    /// The directory `path`'s last name goes in, and that name, checked.
    fn parent_of(&mut self, path: &str) -> Result<(Dir, Vec<u16>), Error> {
        let (parent, name) = split(path);
        let units: Vec<u16> = name.encode_utf16().collect();
        check_name(&units)?;
        let dir = match self.walk(parent)? {
            None => Dir { stream: self.root_stream(), entry: None },
            Some(entry) if entry.directory => Dir { stream: entry.stream, entry: Some(entry) },
            Some(_) => return Err(Error::NotDirectory),
        };
        Ok((dir, units))
    }

    /// The entry named `units` - without case, by the volume's table - in
    /// `dir`.
    fn lookup(&mut self, dir: &Dir, units: &[u16]) -> Result<Option<ExEntry>, Error> {
        let wanted = self.upcased(units);
        let hash = name_hash(&wanted);
        for (entry, h) in self.entries_hashed(&dir.stream)? {
            if h == hash && self.upcased(&entry.units) == wanted {
                return Ok(Some(entry));
            }
        }
        Ok(None)
    }

    /// A new set: a file entry, its stream, its name.
    fn new_set(&self, units: &[u16], attributes: u16, stream: &Stream) -> Vec<u8> {
        let mut set = vec![0u8; ENTRY * 2];
        set[0] = TYPE_FILE;
        set[4..6].copy_from_slice(&attributes.to_le_bytes());
        self.stamp(&mut set, true);
        set[ENTRY] = TYPE_STREAM;
        put_stream(&mut set, stream);
        self.renamed_set(&set, units)
    }

    /// `set` with the name `units`: its stream entry's length and hash,
    /// and its name entries, new (a vendor's entries after the name are
    /// not kept); sealed.
    fn renamed_set(&self, set: &[u8], units: &[u16]) -> Vec<u8> {
        let names = units.len().div_ceil(NAME_PER_ENTRY);
        let mut new = vec![0u8; ENTRY * (2 + names)];
        new[..2 * ENTRY].copy_from_slice(&set[..2 * ENTRY]);
        new[1] = (1 + names) as u8;
        new[ENTRY + 3] = units.len() as u8;
        let hash = name_hash(&self.upcased(units));
        new[ENTRY + 4..ENTRY + 6].copy_from_slice(&hash.to_le_bytes());
        for (n, chunk) in units.chunks(NAME_PER_ENTRY).enumerate() {
            let e = &mut new[(2 + n) * ENTRY..(3 + n) * ENTRY];
            e[0] = TYPE_NAME;
            for (i, unit) in chunk.iter().enumerate() {
                e[2 + 2 * i..4 + 2 * i].copy_from_slice(&unit.to_le_bytes());
            }
        }
        seal(&mut new);
        new
    }

    /// The time now into a set's file entry: changed and last read, and
    /// made too if `made`.
    fn stamp(&self, set: &mut [u8], made: bool) {
        let ns = (self.clock)();
        let seconds = ns / 1_000_000_000;
        let (date, time) = unix_to_fat(seconds);
        let stamp = (u32::from(date) << 16) | u32::from(time);
        // Hundredths past the two-second step.
        let hundredths = ((seconds % 2) * 100 + ns % 1_000_000_000 / 10_000_000) as u8;
        set[12..16].copy_from_slice(&stamp.to_le_bytes());
        set[16..20].copy_from_slice(&stamp.to_le_bytes());
        set[21] = hundredths;
        set[23] = UTC;
        set[24] = UTC;
        if made {
            set[8..12].copy_from_slice(&stamp.to_le_bytes());
            set[20] = hundredths;
            set[22] = UTC;
        }
    }

    /// The entry's set written again with `stream` and the time now: the
    /// write that makes a change the file's.
    fn rewrite(&mut self, entry: &ExEntry, stream: Stream) -> Result<ExEntry, Error> {
        let (dir, at) = entry.place.ok_or(Error::Name)?;
        let mut set = entry.set.clone();
        put_stream(&mut set, &stream);
        self.stamp(&mut set, false);
        seal(&mut set);
        // Only the file entry and the stream entry change (the checksum,
        // the times, the place and sizes): those two are written, which
        // a set is placed to keep in one sector.
        self.write_stream(&dir, at, &set[..2 * ENTRY])?;
        let (mut new, _) = self.file_set(&set)?;
        new.place = entry.place;
        Ok(new)
    }

    /// The entry's set marked unused: the file is gone (its clusters are
    /// still to be freed).
    ///
    /// The file entry first, alone, then the rest: a set longer than a
    /// sector cut off between them leaves secondary entries with no
    /// primary, which readers pass over and fsck.exfat deletes - never a
    /// set half in use.
    fn delete_set(&mut self, entry: &ExEntry) -> Result<(), Error> {
        let (dir, at) = entry.place.ok_or(Error::Name)?;
        let mut set = entry.set.clone();
        for e in set.chunks_exact_mut(ENTRY) {
            e[0] &= !IN_USE;
        }
        if set.len() / ENTRY <= SET_IN_SECTOR {
            return self.write_stream(&dir, at, &set);
        }
        self.write_stream(&dir, at, &set[..ENTRY])?;
        self.write_stream(&dir, at + ENTRY as u64, &set[ENTRY..])
    }

    /// Puts the sealed `set` into `dir`, which grows by a cluster at a
    /// time until it has room; where it went.
    fn place_set(&mut self, dir: &mut Dir, set: &[u8]) -> Result<u64, Error> {
        let count = set.len() / ENTRY;
        loop {
            let bytes = self.directory_bytes(&dir.stream)?;
            if let Some((start, skipped_from)) = find_slots(&bytes, count) {
                let from = skipped_from.unwrap_or(start);
                let mut out = vec![0u8; (start - from) * ENTRY];
                for e in out.chunks_exact_mut(ENTRY) {
                    e[0] = TYPE_SKIPPED;
                }
                if count <= SET_IN_SECTOR {
                    out.extend_from_slice(set);
                    self.write_stream(&dir.stream, (from * ENTRY) as u64, &out)?;
                    return Ok((start * ENTRY) as u64);
                }
                // Longer than a sector: its secondary entries first, its
                // file entry not yet in use - a cut leaves secondaries with
                // no primary, which readers pass over - then the file entry
                // alone, in one sector: the set is there whole, or not.
                let mut first = set.to_vec();
                first[0] &= !IN_USE;
                out.extend_from_slice(&first);
                self.write_stream(&dir.stream, (from * ENTRY) as u64, &out)?;
                self.write_stream(&dir.stream, (start * ENTRY) as u64, &set[..ENTRY])?;
                return Ok((start * ENTRY) as u64);
            }
            self.grow_directory(dir)?;
        }
    }

    /// One more cluster of zeros at the end of `dir`.
    fn grow_directory(&mut self, dir: &mut Dir) -> Result<(), Error> {
        let length = match dir.entry {
            None => self.chain_length(dir.stream.first)?,
            Some(_) => dir.stream.length,
        };
        if length + self.cluster_bytes() > DIRECTORY_MAX {
            return Err(Error::Full);
        }
        let have = length >> self.cluster_shift;
        let mut owner = dir.entry.take();
        let grown = self.extend(&Stream { length, valid: length, ..dir.stream }, have, have + 1, true, owner.as_mut())?;
        match owner {
            // The root has no set: the link to its new cluster is what
            // makes it the root's.
            None => {}
            Some(entry) => {
                let length = length + self.cluster_bytes();
                let entry = self.rewrite(&entry, Stream { length, valid: length, ..grown })?;
                dir.stream = entry.stream;
                dir.entry = Some(entry);
            }
        }
        Ok(())
    }

    // ---- clusters -------------------------------------------------------

    /// Ready to change the volume: writable, its bitmap in memory, and
    /// marked dirty on the disk.
    fn begin(&mut self) -> Result<(), Error> {
        if !self.writable() {
            return Err(Error::ReadOnly);
        }
        if self.bitmap_bytes.is_none() {
            let bitmap = self.bitmap;
            let mut bytes = vec![0u8; bitmap.length as usize];
            self.read_stream(&bitmap, 0, &mut bytes, false)?;
            self.bitmap_bytes = Some(bytes);
        }
        if !self.marked_dirty && !self.dirty {
            self.set_volume_dirty(true)?;
            self.device.flush()?;
            self.marked_dirty = true;
        }
        Ok(())
    }

    /// The boot sector's VolumeDirty, set or cleared. (Not in the boot
    /// checksum, and only the main region's: the backup is not changed.)
    fn set_volume_dirty(&mut self, dirty: bool) -> Result<(), Error> {
        let mut sector = [0u8; SECTOR];
        self.device.read(0, &mut sector)?;
        let mut flags = u16_at(&sector, 106);
        if dirty {
            flags |= VOLUME_DIRTY;
        } else {
            flags &= !VOLUME_DIRTY;
        }
        sector[106..108].copy_from_slice(&flags.to_le_bytes());
        self.device.write(0, &sector)?;
        Ok(())
    }

    fn free(&self, cluster: u32) -> bool {
        let bytes = self.bitmap_bytes.as_ref().expect("begin() read the bitmap");
        let bit = (cluster - FIRST_CLUSTER) as usize;
        bytes[bit / 8] & (1 << (bit % 8)) == 0
    }

    /// `count` free clusters in a row from `first`, if they are.
    fn run_at(&self, first: u32, count: u64) -> bool {
        u64::from(first) + count <= u64::from(self.clusters) + u64::from(FIRST_CLUSTER)
            && (0..count as u32).all(|n| self.free(first + n))
    }

    /// The stream's `have` clusters made `want`, and its new place: in a
    /// row still if the clusters after it are free (or, for one that has
    /// none, if a run that long is anywhere), else chained in the table -
    /// its own row made a chain first, if it was one. The bitmap, then (if
    /// `zero`) zeros in the new clusters, then the table: no set names
    /// them yet. Full, and nothing written, if there are not enough.
    ///
    /// A row made a chain is two whole steps before the new clusters:
    /// the table links its own clusters and ends the chain where its
    /// length does, then `owner`'s set (whose stream it is) says it is
    /// chained. (fsck.exfat follows the table of a file in a row too:
    /// links past its length before the set changes would be clusters
    /// past its end.)
    fn extend(&mut self, stream: &Stream, have: u64, want: u64, zero: bool, owner: Option<&mut ExEntry>) -> Result<Stream, Error> {
        if want <= have {
            return Ok(*stream);
        }
        let need = want - have;
        if need > u64::from(self.clusters) {
            return Err(Error::Full);
        }
        let last = if have == 0 { None } else { Some(self.cluster_at(stream, have - 1)?) };
        let bound = self.clusters + FIRST_CLUSTER;
        // In a row: right after its last cluster, or - with none yet -
        // the first run long enough.
        let mut row = None;
        match last {
            Some(last) if last + 1 < bound && self.run_at(last + 1, need) => row = Some(last + 1),
            None => {
                let (mut start, mut run) = (FIRST_CLUSTER, 0u64);
                for c in FIRST_CLUSTER..bound {
                    if !self.free(c) {
                        run = 0;
                        continue;
                    }
                    if run == 0 {
                        start = c;
                    }
                    run += 1;
                    if run == need {
                        row = Some(start);
                        break;
                    }
                }
            }
            _ => {}
        }
        let new: Vec<u32> = match row {
            Some(first) => (first..first + need as u32).collect(),
            None => {
                // Anywhere, from after its last cluster round to it.
                let from = last.map_or(FIRST_CLUSTER, |l| if l + 1 < bound { l + 1 } else { FIRST_CLUSTER });
                let mut found = Vec::new();
                let mut c = from;
                for _ in 0..self.clusters {
                    if self.free(c) {
                        found.push(c);
                        if found.len() as u64 == need {
                            break;
                        }
                    }
                    c = if c + 1 < bound { c + 1 } else { FIRST_CLUSTER };
                }
                if (found.len() as u64) < need {
                    return Err(Error::Full);
                }
                found
            }
        };
        let contiguous = (have == 0 || stream.contiguous) && row.is_some();
        let mut stream = *stream;
        if have > 0 && stream.contiguous && !contiguous {
            let owner = owner.ok_or(Error::Corrupt("a stream in a row with no entry of its own"))?;
            let run: Vec<u32> = (0..have as u32).map(|n| stream.first + n).collect();
            let mut links: Vec<(u32, u32)> = run.windows(2).map(|pair| (pair[0], pair[1])).collect();
            links.push((*run.last().expect("have > 0"), END_OF_CHAIN));
            self.link(&links)?;
            *owner = self.rewrite(owner, Stream { contiguous: false, ..owner.stream })?;
            stream.contiguous = false;
        }
        // The bitmap first; then zeros, if wanted, while nothing links to
        // the clusters (the root's link is what makes them the root's).
        self.mark(&new, true)?;
        if zero {
            let zeros = vec![0u8; (self.cluster_bytes() as usize).min(ZEROS_MAX)];
            for &cluster in &new {
                let place = self.heap_start + (u64::from(cluster - FIRST_CLUSTER) << self.cluster_shift);
                let mut done = 0;
                while done < self.cluster_bytes() {
                    let n = ((self.cluster_bytes() - done) as usize).min(zeros.len());
                    self.write_bytes(place + done, &zeros[..n])?;
                    done += n as u64;
                }
            }
        }
        // The table: a chain needs its links, from its last cluster on.
        if !contiguous {
            let mut chain: Vec<u32> = last.into_iter().collect();
            chain.extend_from_slice(&new);
            let mut links: Vec<(u32, u32)> = chain.windows(2).map(|pair| (pair[0], pair[1])).collect();
            links.push((*chain.last().expect("one cluster at least"), END_OF_CHAIN));
            self.link(&links)?;
        }
        self.position = None;
        let first = if have == 0 { new[0] } else { stream.first };
        Ok(Stream { first, contiguous, ..stream })
    }

    /// The stream's clusters from index `from` up to `to`.
    pub(super) fn clusters_of(&mut self, stream: &Stream, from: u64, to: u64) -> Result<Vec<u32>, Error> {
        if from >= to {
            return Ok(Vec::new());
        }
        if stream.contiguous {
            return Ok((from..to).map(|n| stream.first + n as u32).collect());
        }
        let mut cluster = self.cluster_at(stream, from)?;
        let mut out = vec![cluster];
        for _ in from + 1..to {
            let next = self.next(cluster)?;
            if next == END_OF_CHAIN {
                return Err(Error::Corrupt("a chain ends before its file does"));
            }
            cluster = self.checked_cluster(next)?;
            out.push(cluster);
        }
        Ok(out)
    }

    /// `clusters` marked used, or free, in the bitmap: in memory, then
    /// each of its sectors they are in.
    fn mark(&mut self, clusters: &[u32], used: bool) -> Result<(), Error> {
        if clusters.is_empty() {
            return Ok(());
        }
        let bytes = self.bitmap_bytes.as_mut().expect("begin() read the bitmap");
        let mut sectors: Vec<usize> = Vec::new();
        for &cluster in clusters {
            let bit = (cluster - FIRST_CLUSTER) as usize;
            if used {
                bytes[bit / 8] |= 1 << (bit % 8);
            } else {
                bytes[bit / 8] &= !(1 << (bit % 8));
            }
            sectors.push(bit / 8 / SECTOR);
        }
        sectors.sort_unstable();
        sectors.dedup();
        let bitmap = self.bitmap;
        for n in sectors {
            let bytes = self.bitmap_bytes.as_ref().expect("read above");
            let part = bytes[n * SECTOR..((n + 1) * SECTOR).min(bytes.len())].to_vec();
            self.write_stream(&bitmap, (n * SECTOR) as u64, &part)?;
        }
        self.bitmap_cache = None;
        Ok(())
    }

    /// The table's entries `(cluster, next)` written: each sector of it
    /// read, changed and written once.
    fn link(&mut self, links: &[(u32, u32)]) -> Result<(), Error> {
        let mut links = links.to_vec();
        links.sort_unstable();
        let mut i = 0;
        while i < links.len() {
            let sector = (self.fat_start + 4 * u64::from(links[i].0)) / SECTOR as u64;
            let mut block = [0u8; SECTOR];
            self.device.read(sector, &mut block)?;
            while i < links.len() && (self.fat_start + 4 * u64::from(links[i].0)) / SECTOR as u64 == sector {
                let at = ((self.fat_start + 4 * u64::from(links[i].0)) % SECTOR as u64) as usize;
                block[at..at + 4].copy_from_slice(&links[i].1.to_le_bytes());
                i += 1;
            }
            self.device.write(sector, &block)?;
        }
        self.fat_cache = None;
        self.position = None;
        Ok(())
    }

    /// Zeros in the stream from byte `from` to `to`.
    fn zero(&mut self, stream: &Stream, from: u64, to: u64) -> Result<(), Error> {
        let zeros = vec![0u8; ((to - from) as usize).min(ZEROS_MAX)];
        let mut at = from;
        while at < to {
            let n = ((to - at) as usize).min(zeros.len());
            self.write_stream(stream, at, &zeros[..n])?;
            at += n as u64;
        }
        Ok(())
    }

    /// `data` into the stream at `offset`, which its clusters must hold.
    fn write_stream(&mut self, stream: &Stream, offset: u64, data: &[u8]) -> Result<(), Error> {
        let mask = self.cluster_bytes() - 1;
        let mut done = 0;
        while done < data.len() {
            let at = offset + done as u64;
            let within = at & mask;
            let n = ((self.cluster_bytes() - within) as usize).min(data.len() - done);
            let cluster = self.cluster_at(stream, at >> self.cluster_shift)?;
            let cluster = self.checked_cluster(cluster)?;
            let place = self.heap_start + (u64::from(cluster - FIRST_CLUSTER) << self.cluster_shift) + within;
            self.write_bytes(place, &data[done..done + n])?;
            done += n;
        }
        Ok(())
    }

    /// Bytes onto the device from byte `at`: whole sectors as they are,
    /// part of one read, changed and written.
    fn write_bytes(&mut self, mut at: u64, mut data: &[u8]) -> Result<(), Error> {
        while !data.is_empty() {
            let sector = at / SECTOR as u64;
            let offset = (at % SECTOR as u64) as usize;
            if offset == 0 && data.len() >= SECTOR {
                let whole = data.len() / SECTOR * SECTOR;
                self.device.write(sector, &data[..whole])?;
                at += whole as u64;
                data = &data[whole..];
                continue;
            }
            let mut block = [0u8; SECTOR];
            self.device.read(sector, &mut block)?;
            let n = (SECTOR - offset).min(data.len());
            block[offset..offset + n].copy_from_slice(&data[..n]);
            self.device.write(sector, &block)?;
            at += n as u64;
            data = &data[n..];
        }
        Ok(())
    }
}

/// A path's directory and last name.
fn split(path: &str) -> (&str, &str) {
    let path = path.trim_matches('/');
    match path.rfind('/') {
        Some(i) => (&path[..i], &path[i + 1..]),
        None => ("", path),
    }
}
