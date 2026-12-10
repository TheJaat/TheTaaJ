//! exFAT, read only (J119): the file system of most USB sticks and SD
//! cards of more than 32 GiB, and of many smaller ones made since.
//!
//! exFAT keeps FAT's idea - a table of 32-bit links between clusters -
//! and little else of it:
//!
//! - **The boot region** is twelve sectors, the last of them a checksum
//!   of the eleven before it, and there is a second copy after it. A
//!   sector may be 512 bytes to 4 KiB, a cluster up to 32 MiB.
//! - **Which clusters are used** is a bitmap, a file of the root, not
//!   the table: a file whose clusters follow each other needs no links
//!   at all (`NoFatChain`), and its table entries mean nothing.
//! - **A name** is up to 255 UTF-16 code units, compared without case
//!   through the volume's own up-case table, another file of the root.
//! - **A directory entry** is a set of 32-byte entries - the file, its
//!   stream (where its data is, how long), one entry per 15 characters
//!   of its name - with a checksum over the set, and a hash of the
//!   up-cased name to find it quickly.
//!
//! This module reads all of it, and checks what it reads: the boot
//! checksum (the backup region is used if the main one fails), the
//! up-case table's checksum, each entry set's checksum and name hash,
//! every cluster number, every length against what the clusters hold,
//! and that each cluster read is one the bitmap says is used. What is
//! wrong is an error that says what, never a panic or wrong bytes.
//!
//! It writes too (`write.rs`, J119's third step): files and directories
//! made, written, cut, moved and removed, in an order that leaves a
//! volume cut off at any write with at worst clusters no file holds -
//! see that file.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::device::{Sectors, SECTOR};
use crate::volume::{fat_to_unix, Error};

#[cfg(any(test, feature = "make"))]
pub mod make;
#[cfg(test)]
mod tests;
mod write;
#[cfg(test)]
mod write_tests;

/// Bytes of one directory entry.
const ENTRY: usize = 32;
/// Sectors of one boot region: the boot sector, eight extended boot
/// sectors, the OEM parameters, one reserved, and the checksum.
const BOOT_REGION: u64 = 12;
/// The sector of a boot region that holds the checksum of those before.
const CHECKSUM_SECTOR: u64 = 11;
/// The first cluster of the heap: 0 and 1 are not clusters.
const FIRST_CLUSTER: u32 = 2;
/// The most clusters exFAT allows (its table's numbers below
/// 0xFFFFFFF7, which says a bad cluster).
const CLUSTERS_MAX: u32 = 0xFFFF_FFF5;
/// A table entry: the last cluster of a chain.
const END_OF_CHAIN: u32 = 0xFFFF_FFFF;
/// A table entry: a cluster that cannot be used.
const BAD_CLUSTER: u32 = 0xFFFF_FFF7;
/// The longest a directory may be: 256 MiB, by the specification.
const DIRECTORY_MAX: u64 = 256 << 20;
/// The root's length, said: its chain's, which only following it tells.
const ROOT: u64 = u64::MAX;
/// The longest name, in UTF-16 code units.
pub const NAME_MAX: usize = 255;
/// Code units of a name in one name entry.
const NAME_PER_ENTRY: usize = 15;
/// The up-case table maps every UTF-16 code unit at most: 128 KiB.
const UPCASE_MAX: u64 = 2 * 65536;

// The entry types: a primary entry starts a set, its secondaries follow.
const TYPE_END: u8 = 0x00;
const IN_USE: u8 = 0x80;
const SECONDARY: u8 = 0x40;
const BENIGN: u8 = 0x20;
const TYPE_BITMAP: u8 = 0x81;
const TYPE_UPCASE: u8 = 0x82;
const TYPE_LABEL: u8 = 0x83;
const TYPE_FILE: u8 = 0x85;
const TYPE_STREAM: u8 = 0xC0;
const TYPE_NAME: u8 = 0xC1;

const ATTR_READ_ONLY: u16 = 0x01;
const ATTR_DIRECTORY: u16 = 0x10;
/// A stream's flags: it has clusters; they follow each other, with no
/// links in the table.
const ALLOCATION_POSSIBLE: u8 = 0x01;
const NO_FAT_CHAIN: u8 = 0x02;
/// The volume flags: the second table and bitmap are the live ones; the
/// volume was not cleanly put away.
const ACTIVE_FAT: u16 = 0x01;
const VOLUME_DIRTY: u16 = 0x02;

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut b = [0; 8];
    b.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(b)
}

/// The boot region's checksum over `region` (its first eleven sectors):
/// every byte but the volume flags and the percent in use, which change
/// without the region being written again.
pub(crate) fn boot_checksum(region: &[u8]) -> u32 {
    let mut sum = 0u32;
    for (i, &byte) in region.iter().enumerate() {
        if i == 106 || i == 107 || i == 112 {
            continue;
        }
        sum = sum.rotate_right(1).wrapping_add(u32::from(byte));
    }
    sum
}

/// The up-case table's checksum: the same, over every byte.
pub(crate) fn table_checksum(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0u32, |sum, &byte| sum.rotate_right(1).wrapping_add(u32::from(byte)))
}

/// An entry set's checksum: over its entries, but the checksum's own
/// two bytes in the first.
pub(crate) fn set_checksum(entries: &[u8]) -> u16 {
    let mut sum = 0u16;
    for (i, &byte) in entries.iter().enumerate() {
        if i == 2 || i == 3 {
            continue;
        }
        sum = sum.rotate_right(1).wrapping_add(u16::from(byte));
    }
    sum
}

/// The hash of an up-cased name: its code units' bytes, low first.
pub(crate) fn name_hash(upcased: &[u16]) -> u16 {
    let mut hash = 0u16;
    for unit in upcased {
        for byte in unit.to_le_bytes() {
            hash = hash.rotate_right(1).wrapping_add(u16::from(byte));
        }
    }
    hash
}

/// Where a file's or a directory's bytes are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stream {
    /// Its first cluster; 0 when it has none.
    first: u32,
    /// Its length, and how much of it was written: past that it reads
    /// as zeros.
    length: u64,
    valid: u64,
    /// Its clusters follow each other, with no links in the table.
    contiguous: bool,
}

/// A name found in a directory.
#[derive(Clone, Debug)]
pub struct ExEntry {
    /// Its name as written, case kept.
    pub name: String,
    pub directory: bool,
    pub read_only: bool,
    /// Bytes.
    pub size: u64,
    /// When it last changed, in seconds since 1970 (UTC when the volume
    /// says its offset; else the time as written).
    pub modified: u64,
    units: Vec<u16>,
    stream: Stream,
    /// Its entry set as read, and where: the directory it is in and the
    /// byte there (None for the root, which has no set).
    set: Vec<u8>,
    place: Option<(Stream, u64)>,
}

/// A mounted exFAT volume.
pub struct ExFat<D: Sectors> {
    device: D,
    /// Bytes in a cluster, as a power of two.
    cluster_shift: u32,
    /// Where the live table and the cluster heap start, in bytes.
    fat_start: u64,
    heap_start: u64,
    clusters: u32,
    root: u32,
    serial: u32,
    dirty: bool,
    label: String,
    /// The live allocation bitmap.
    bitmap: Stream,
    /// The up-case table, expanded: unit `u`'s capital is `upcase[u]`,
    /// or `u` itself past its end.
    upcase: Vec<u16>,
    /// The last device sector read of the table and of the bitmap.
    fat_cache: Option<(u64, [u8; SECTOR])>,
    bitmap_cache: Option<(u64, [u8; SECTOR])>,
    /// The last place found in a chain: its first cluster, a cluster's
    /// index in it, and that cluster - so a file read from start to end
    /// follows its chain once.
    position: Option<(u32, u64, u32)>,
    // What writing needs (write.rs):
    /// One table and bitmap, or two (TexFAT's, which is not written).
    fats: u8,
    /// Mounted from the backup boot region: the main one is damaged, and
    /// nothing is written.
    from_backup: bool,
    /// The bitmap, whole, once something is written.
    bitmap_bytes: Option<Vec<u8>>,
    /// The volume is marked dirty on the disk by this mount, to be
    /// cleared by `flush`.
    marked_dirty: bool,
    /// Nanoseconds since 1970, for the times written.
    clock: fn() -> u64,
}

/// The geometry a boot region gives.
struct Boot {
    cluster_shift: u32,
    fat_start: u64,
    heap_start: u64,
    clusters: u32,
    root: u32,
    serial: u32,
    flags: u16,
    fats: u8,
}

/// Whether `boot_sector`, a volume's first sector, says it is exFAT's
/// (its name at bytes 3 to 10) - to choose the reader by, before
/// mounting checks the rest.
pub fn is_exfat(boot_sector: &[u8]) -> bool {
    boot_sector.get(3..11) == Some(b"EXFAT   ")
}

impl<D: Sectors> ExFat<D> {
    /// The exFAT volume on `device`, checked as far as a mount can.
    pub fn mount(mut device: D) -> Result<ExFat<D>, Error> {
        let (boot, from_backup) = match read_boot(&mut device, false) {
            Ok(boot) => (boot, false),
            // The main boot region damaged: its backup, right after it.
            Err(main @ (Error::Corrupt(_) | Error::NotFat(_))) => (read_boot(&mut device, true).map_err(|_| main)?, true),
            Err(error) => return Err(error),
        };
        let mut volume = ExFat {
            device,
            cluster_shift: boot.cluster_shift,
            fat_start: boot.fat_start,
            heap_start: boot.heap_start,
            clusters: boot.clusters,
            root: boot.root,
            serial: boot.serial,
            dirty: boot.flags & VOLUME_DIRTY != 0,
            label: String::new(),
            bitmap: Stream { first: 0, length: 0, valid: 0, contiguous: false },
            upcase: Vec::new(),
            fat_cache: None,
            bitmap_cache: None,
            position: None,
            fats: boot.fats,
            from_backup,
            bitmap_bytes: None,
            marked_dirty: false,
            clock: no_clock,
        };
        // The root's own entries: the bitmap (the live one, of two when
        // there are two tables), the up-case table, the label.
        let second = boot.fats == 2 && boot.flags & ACTIVE_FAT != 0;
        let root = volume.root_stream();
        let bytes = volume.directory_bytes(&root)?;
        let (mut bitmap, mut upcase, mut label) = (None, None, None);
        for entry in bytes.chunks_exact(ENTRY) {
            match entry[0] {
                TYPE_END => break,
                TYPE_BITMAP if (entry[1] & 1 == 1) == second => {
                    if bitmap.is_some() {
                        return Err(Error::Corrupt("the root has two allocation bitmaps"));
                    }
                    bitmap = Some(Stream { first: u32_at(entry, 20), length: u64_at(entry, 24), valid: u64_at(entry, 24), contiguous: false });
                }
                TYPE_UPCASE => {
                    if upcase.is_some() {
                        return Err(Error::Corrupt("the root has two up-case tables"));
                    }
                    upcase = Some((u32_at(entry, 4), Stream { first: u32_at(entry, 20), length: u64_at(entry, 24), valid: u64_at(entry, 24), contiguous: false }));
                }
                TYPE_LABEL => {
                    let count = usize::from(entry[1]);
                    if count > 11 {
                        return Err(Error::Corrupt("the volume label is longer than 11 characters"));
                    }
                    let units: Vec<u16> = (0..count).map(|i| u16_at(entry, 2 + 2 * i)).collect();
                    label = Some(char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect());
                }
                _ => {}
            }
        }
        let bitmap = bitmap.ok_or(Error::Corrupt("the root has no allocation bitmap"))?;
        let needed = u64::from(volume.clusters).div_ceil(8);
        if bitmap.length < needed {
            return Err(Error::Corrupt("the allocation bitmap is shorter than the volume's clusters"));
        }
        volume.check_stream(&bitmap)?;
        volume.bitmap = bitmap;
        // (The bitmap and the up-case table are read through their table
        // chains; they are marked used too, but a mount must not depend
        // on the bitmap to read the bitmap.)
        let (checksum, table) = upcase.ok_or(Error::Corrupt("the root has no up-case table"))?;
        if table.length == 0 || table.length > UPCASE_MAX || table.length % 2 != 0 {
            return Err(Error::Corrupt("the up-case table's length is not one it can have"));
        }
        volume.check_stream(&table)?;
        let mut bytes = vec![0; table.length as usize];
        volume.read_stream(&table, 0, &mut bytes, false)?;
        if table_checksum(&bytes) != checksum {
            return Err(Error::Corrupt("the up-case table is not what its checksum says"));
        }
        volume.upcase = expand_upcase(&bytes)?;
        volume.label = label.unwrap_or_default();
        Ok(volume)
    }

    /// The volume's label ("" if it has none).
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Its serial number.
    pub fn serial(&self) -> u32 {
        self.serial
    }

    /// Whether it was not cleanly put away (removed while in use): what
    /// it says may then be partly written.
    pub fn dirty(&self) -> bool {
        self.dirty
    }

    pub fn cluster_bytes(&self) -> u64 {
        1 << self.cluster_shift
    }

    pub fn clusters(&self) -> u32 {
        self.clusters
    }

    /// How many clusters the bitmap says are free.
    pub fn free_clusters(&mut self) -> Result<u32, Error> {
        let mut used = 0u32;
        let mut chunk = [0u8; SECTOR];
        let bytes = u64::from(self.clusters).div_ceil(8);
        let mut at = 0;
        while at < bytes {
            let n = (bytes - at).min(SECTOR as u64) as usize;
            let bitmap = self.bitmap;
            self.read_stream(&bitmap, at, &mut chunk[..n], false)?;
            for (i, byte) in chunk[..n].iter().enumerate() {
                // (The bits past the last cluster are not clusters.)
                let first = (at + i as u64) * 8;
                let real = (u64::from(self.clusters) - first).min(8) as u32;
                let mask = if real == 8 { 0xFF } else { (1u16 << real) as u8 - 1 };
                used += (byte & mask).count_ones();
            }
            at += n as u64;
        }
        Ok(self.clusters - used)
    }

    pub fn into_device(self) -> D {
        self.device
    }

    /// The names in the directory `path` ("" or "/" for the root).
    pub fn list(&mut self, path: &str) -> Result<Vec<ExEntry>, Error> {
        let stream = match self.walk(path)? {
            None => self.root_stream(),
            Some(entry) if entry.directory => entry.stream,
            Some(_) => return Err(Error::NotDirectory),
        };
        self.entries(&stream)
    }

    /// The file or directory `path` names. The root has no entry: it is
    /// found as a directory with no name.
    pub fn find(&mut self, path: &str) -> Result<ExEntry, Error> {
        match self.walk(path)? {
            Some(entry) => Ok(entry),
            None => Ok(ExEntry {
                name: String::new(),
                directory: true,
                read_only: false,
                size: 0,
                modified: 0,
                units: Vec::new(),
                stream: self.root_stream(),
                set: Vec::new(),
                place: None,
            }),
        }
    }

    /// Bytes of the file `path` from `offset` into `out`: how many (0 at
    /// its end).
    pub fn read(&mut self, path: &str, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        let entry = self.find(path)?;
        self.read_entry(&entry, offset, out)
    }

    /// The same, of an entry `list` or `find` gave.
    pub fn read_entry(&mut self, entry: &ExEntry, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        if entry.directory {
            return Err(Error::IsDirectory);
        }
        self.read_stream(&entry.stream, offset, out, true)
    }

    // ---- names and directories ----------------------------------------

    /// The entry `path` leads to: None for the root.
    fn walk(&mut self, path: &str) -> Result<Option<ExEntry>, Error> {
        let mut found = None;
        let mut stream = self.root_stream();
        for name in path.split('/').filter(|n| !n.is_empty()) {
            if let Some(entry) = &found {
                let entry: &ExEntry = entry;
                if !entry.directory {
                    return Err(Error::NotDirectory);
                }
                stream = entry.stream;
            }
            let units: Vec<u16> = name.encode_utf16().collect();
            if units.len() > NAME_MAX || name == "." || name == ".." {
                return Err(Error::Name);
            }
            let wanted = self.upcased(&units);
            let hash = name_hash(&wanted);
            let mut next = None;
            for entry in self.entries_hashed(&stream)? {
                if entry.1 == hash && self.upcased(&entry.0.units) == wanted {
                    next = Some(entry.0);
                    break;
                }
            }
            found = Some(next.ok_or(Error::NotFound)?);
        }
        Ok(found)
    }

    /// `units` in capitals, by the volume's table.
    fn upcased(&self, units: &[u16]) -> Vec<u16> {
        units.iter().map(|&u| self.upcase.get(usize::from(u)).copied().unwrap_or(u)).collect()
    }

    fn root_stream(&self) -> Stream {
        // The root's length is its chain's (`ROOT`): read to its end.
        Stream { first: self.root, length: ROOT, valid: ROOT, contiguous: false }
    }

    fn entries(&mut self, stream: &Stream) -> Result<Vec<ExEntry>, Error> {
        Ok(self.entries_hashed(stream)?.into_iter().map(|(entry, _)| entry).collect())
    }

    /// The files and directories of the directory at `stream`, each with
    /// its set's name hash.
    fn entries_hashed(&mut self, stream: &Stream) -> Result<Vec<(ExEntry, u16)>, Error> {
        let bytes = self.directory_bytes(stream)?;
        let count = bytes.len() / ENTRY;
        let entry = |i: usize| &bytes[i * ENTRY..(i + 1) * ENTRY];
        let mut found = Vec::new();
        let mut i = 0;
        while i < count {
            let kind = entry(i)[0];
            if kind == TYPE_END {
                break;
            }
            // Unused, or deleted: the in-use bit clear.
            if kind & IN_USE == 0 {
                i += 1;
                continue;
            }
            // A secondary entry with no primary before it: what is left of
            // a set whose primary was deleted first, or not yet written -
            // the order writing keeps for a set longer than a sector (see
            // write.rs). Passed over, as fsck.exfat offers to delete it.
            if kind & SECONDARY != 0 {
                i += 1;
                continue;
            }
            let secondaries = usize::from(entry(i)[1]);
            match kind {
                TYPE_BITMAP | TYPE_UPCASE | TYPE_LABEL => {
                    i += 1;
                    continue;
                }
                TYPE_FILE => {}
                // Another primary entry: a benign one, with what follows
                // it, passed over; a critical one this reader does not
                // know cannot be read past safely.
                _ if kind & BENIGN != 0 => {
                    i += 1 + secondaries;
                    continue;
                }
                _ => return Err(Error::Corrupt("a directory has a critical entry of a kind this reader does not know")),
            }
            if !(2..=18).contains(&secondaries) || i + secondaries >= count {
                return Err(Error::Corrupt("a file's entry set is not a whole one"));
            }
            let set = &bytes[i * ENTRY..(i + 1 + secondaries) * ENTRY];
            if set_checksum(set) != u16_at(set, 2) {
                return Err(Error::Corrupt("a file's entry set is not what its checksum says"));
            }
            let (mut entry, hash) = self.file_set(set)?;
            entry.place = Some((*stream, (i * ENTRY) as u64));
            found.push((entry, hash));
            i += 1 + secondaries;
        }
        Ok(found)
    }

    /// One file's entry set, checked: its stream, its name, its hash.
    fn file_set(&mut self, set: &[u8]) -> Result<(ExEntry, u16), Error> {
        let file = &set[..ENTRY];
        let stream = &set[ENTRY..2 * ENTRY];
        if stream[0] != TYPE_STREAM {
            return Err(Error::Corrupt("a file's entry is not followed by its stream entry"));
        }
        let length = usize::from(stream[3]);
        let names = length.div_ceil(NAME_PER_ENTRY);
        let secondaries = set.len() / ENTRY - 1;
        if length == 0 || 1 + names > secondaries {
            return Err(Error::Corrupt("a file's name is longer than its name entries, or empty"));
        }
        let mut units = Vec::with_capacity(length);
        for n in 0..names {
            let name = &set[(2 + n) * ENTRY..(3 + n) * ENTRY];
            if name[0] != TYPE_NAME {
                return Err(Error::Corrupt("a file's stream entry is not followed by its name entries"));
            }
            for c in 0..NAME_PER_ENTRY {
                if units.len() < length {
                    units.push(u16_at(name, 2 + 2 * c));
                }
            }
        }
        // What follows the name: benign entries (a vendor's) are passed
        // over; a critical one would change how the file is read.
        for extra in (2 + names)..=secondaries {
            let kind = set[extra * ENTRY];
            if kind & IN_USE == 0 || kind & SECONDARY == 0 {
                return Err(Error::Corrupt("a file's entry set holds an entry that is not one of its own"));
            }
            if kind & BENIGN == 0 {
                return Err(Error::Corrupt("a file has a critical entry of a kind this reader does not know"));
            }
        }
        let hash = u16_at(stream, 4);
        if name_hash(&self.upcased(&units)) != hash {
            return Err(Error::Corrupt("a file's name is not what its name hash says"));
        }
        if units.contains(&0) || units.contains(&u16::from(b'/')) {
            return Err(Error::Corrupt("a file's name holds a character no name may"));
        }
        let flags = stream[1];
        let attributes = u16_at(file, 4);
        let directory = attributes & ATTR_DIRECTORY != 0;
        let stream = Stream {
            first: u32_at(stream, 20),
            length: u64_at(stream, 24),
            valid: u64_at(stream, 8),
            contiguous: flags & NO_FAT_CHAIN != 0,
        };
        if stream.length > 0 && flags & ALLOCATION_POSSIBLE == 0 {
            return Err(Error::Corrupt("a file has a length and no clusters"));
        }
        if stream.valid > stream.length {
            return Err(Error::Corrupt("a file's written length is past its length"));
        }
        if directory && (stream.length > DIRECTORY_MAX || stream.length % self.cluster_bytes() != 0) {
            return Err(Error::Corrupt("a directory's length is not a whole number of clusters up to 256 MiB"));
        }
        self.check_stream(&stream)?;
        let name = char::decode_utf16(units.iter().copied()).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect();
        let modified = timestamp(u32_at(file, 12), file[21], file[23]);
        let entry = ExEntry {
            name,
            directory,
            read_only: attributes & ATTR_READ_ONLY != 0,
            size: stream.length,
            modified,
            units,
            stream,
            set: set.to_vec(),
            place: None,
        };
        Ok((entry, hash))
    }

    /// The bytes of the directory at `stream`: its length, or - the root
    /// - its whole chain.
    fn directory_bytes(&mut self, stream: &Stream) -> Result<Vec<u8>, Error> {
        if stream.length == 0 {
            return Ok(Vec::new());
        }
        let length = match stream.length {
            ROOT => self.chain_length(stream.first)?,
            length => length,
        };
        let mut bytes = vec![0; length as usize];
        let stream = Stream { length, valid: length, ..*stream };
        self.read_stream(&stream, 0, &mut bytes, true)?;
        Ok(bytes)
    }

    /// The bytes of the chain from `first`, to its end.
    fn chain_length(&mut self, first: u32) -> Result<u64, Error> {
        let mut clusters = 1u64;
        let mut cluster = first;
        loop {
            let next = self.next(cluster)?;
            if next == END_OF_CHAIN {
                break;
            }
            cluster = self.checked_cluster(next)?;
            clusters += 1;
            if clusters << self.cluster_shift > DIRECTORY_MAX || clusters > u64::from(self.clusters) {
                return Err(Error::Corrupt("the root directory's chain loops, or is longer than 256 MiB"));
            }
        }
        Ok(clusters << self.cluster_shift)
    }

    // ---- clusters -------------------------------------------------------

    /// A stream's clusters, as far as they can be told without following
    /// a chain: in the volume, and as many as its length needs.
    fn check_stream(&self, stream: &Stream) -> Result<(), Error> {
        if stream.length == 0 {
            return Ok(());
        }
        self.checked_cluster(stream.first)?;
        let clusters = stream.length.div_ceil(self.cluster_bytes());
        if clusters > u64::from(self.clusters) {
            return Err(Error::Corrupt("a file is longer than the volume"));
        }
        if stream.contiguous && u64::from(stream.first) + clusters - 1 > u64::from(self.clusters) + 1 {
            return Err(Error::Corrupt("a file's clusters run past the volume's end"));
        }
        Ok(())
    }

    fn checked_cluster(&self, cluster: u32) -> Result<u32, Error> {
        if cluster == BAD_CLUSTER {
            return Err(Error::Corrupt("a chain runs into a cluster marked bad"));
        }
        if cluster < FIRST_CLUSTER || cluster - FIRST_CLUSTER >= self.clusters {
            return Err(Error::Corrupt("a cluster number is outside the volume"));
        }
        Ok(cluster)
    }

    /// The table's entry for `cluster`: the next in its chain.
    fn next(&mut self, cluster: u32) -> Result<u32, Error> {
        let at = self.fat_start + 4 * u64::from(cluster);
        let sector = at / SECTOR as u64;
        let offset = (at % SECTOR as u64) as usize;
        if self.fat_cache.as_ref().is_none_or(|(s, _)| *s != sector) {
            let mut block = [0u8; SECTOR];
            self.device.read(sector, &mut block)?;
            self.fat_cache = Some((sector, block));
        }
        let (_, block) = self.fat_cache.as_ref().expect("read just now");
        Ok(u32_at(block, offset))
    }

    /// Whether the bitmap says `cluster` is used.
    fn allocated(&mut self, cluster: u32) -> Result<bool, Error> {
        let bit = u64::from(cluster - FIRST_CLUSTER);
        let byte = bit / 8;
        if let Some(bytes) = &self.bitmap_bytes {
            return Ok(bytes[byte as usize] & (1 << (bit % 8)) != 0);
        }
        let index = byte / SECTOR as u64;
        if self.bitmap_cache.as_ref().is_none_or(|(i, _)| *i != index) {
            let mut block = [0u8; SECTOR];
            let bitmap = self.bitmap;
            let n = (bitmap.length - index * SECTOR as u64).min(SECTOR as u64) as usize;
            self.read_stream(&bitmap, index * SECTOR as u64, &mut block[..n], false)?;
            self.bitmap_cache = Some((index, block));
        }
        let (_, block) = self.bitmap_cache.as_ref().expect("read just now");
        Ok(block[(byte % SECTOR as u64) as usize] & (1 << (bit % 8)) != 0)
    }

    /// The cluster at `index` (from 0) of the stream.
    fn cluster_at(&mut self, stream: &Stream, index: u64) -> Result<u32, Error> {
        if stream.contiguous {
            // (`check_stream` saw the whole run is in the volume.)
            return Ok(stream.first + index as u32);
        }
        let (mut at, mut cluster) = match self.position {
            Some((first, at, cluster)) if first == stream.first && at <= index => (at, cluster),
            _ => (0, self.checked_cluster(stream.first)?),
        };
        while at < index {
            let next = self.next(cluster)?;
            if next == END_OF_CHAIN {
                return Err(Error::Corrupt("a chain ends before its file does"));
            }
            cluster = self.checked_cluster(next)?;
            at += 1;
        }
        self.position = Some((stream.first, at, cluster));
        Ok(cluster)
    }

    /// Bytes of the stream from `offset`: how many. Past its written
    /// length it reads zeros. `owned`: each cluster read must be one the
    /// bitmap says is used (not while the bitmap itself is read).
    fn read_stream(&mut self, stream: &Stream, offset: u64, out: &mut [u8], owned: bool) -> Result<usize, Error> {
        if offset >= stream.length {
            return Ok(0);
        }
        let total = (stream.length - offset).min(out.len() as u64) as usize;
        let mask = self.cluster_bytes() - 1;
        let mut done = 0;
        while done < total {
            let at = offset + done as u64;
            let left = total - done;
            if at >= stream.valid {
                out[done..total].fill(0);
                break;
            }
            let within = at & mask;
            let n = ((self.cluster_bytes() - within).min(stream.valid - at) as usize).min(left);
            let cluster = self.cluster_at(stream, at >> self.cluster_shift)?;
            // (Not before the mount has found the bitmap.)
            if owned && self.bitmap.length > 0 && !self.allocated(cluster)? {
                return Err(Error::Corrupt("a file's cluster is one the bitmap says is free"));
            }
            let place = self.heap_start + (u64::from(cluster - FIRST_CLUSTER) << self.cluster_shift) + within;
            self.read_bytes(place, &mut out[done..done + n])?;
            done += n;
        }
        Ok(total)
    }

    /// Bytes of the device from byte `at`.
    fn read_bytes(&mut self, mut at: u64, mut out: &mut [u8]) -> Result<(), Error> {
        while !out.is_empty() {
            let sector = at / SECTOR as u64;
            let offset = (at % SECTOR as u64) as usize;
            if offset == 0 && out.len() >= SECTOR {
                let whole = out.len() / SECTOR * SECTOR;
                self.device.read(sector, &mut out[..whole])?;
                at += whole as u64;
                out = &mut out[whole..];
                continue;
            }
            let mut block = [0u8; SECTOR];
            self.device.read(sector, &mut block)?;
            let n = (SECTOR - offset).min(out.len());
            out[..n].copy_from_slice(&block[offset..offset + n]);
            at += n as u64;
            out = &mut out[n..];
        }
        Ok(())
    }
}

fn no_clock() -> u64 {
    0
}

/// The main boot region, or its `backup` (the twelve sectors after it,
/// wherever the sector size, which it says, puts them), checked.
fn read_boot<D: Sectors>(device: &mut D, backup: bool) -> Result<Boot, Error> {
    if !backup {
        return read_boot_at(device, 0, None);
    }
    let mut last = Error::NotFat("no exFAT boot sector");
    for shift in 9..=12 {
        match read_boot_at(device, BOOT_REGION << (shift - 9), Some(shift)) {
            Ok(boot) => return Ok(boot),
            Err(error) => last = error,
        }
    }
    Err(last)
}

/// The boot region from device sector `start`; `shift`, the sector size
/// it must say (a backup's place depends on it).
fn read_boot_at<D: Sectors>(device: &mut D, start: u64, shift: Option<u32>) -> Result<Boot, Error> {
    let mut first = [0u8; SECTOR];
    if device.sectors() < start + 1 {
        return Err(Error::NotFat("the volume is too small for a boot sector"));
    }
    device.read(start, &mut first)?;
    if !is_exfat(&first) {
        return Err(Error::NotFat("no exFAT boot sector"));
    }
    if shift.is_some_and(|shift| u32::from(first[108]) != shift) {
        return Err(Error::Corrupt("the backup boot sector is not where its sector size puts it"));
    }
    if first[0..3] != [0xEB, 0x76, 0x90] || first[11..64].iter().any(|&b| b != 0) || first[510..512] != [0x55, 0xAA] {
        return Err(Error::Corrupt("the boot sector is not an exFAT one: its jump, its zeros or its signature"));
    }
    let sector_shift = u32::from(first[108]);
    let cluster_shift = u32::from(first[109]);
    if !(9..=12).contains(&sector_shift) || sector_shift + cluster_shift > 25 {
        return Err(Error::Corrupt("the boot sector's sector or cluster size is not one exFAT has"));
    }
    if first[105] != 1 {
        return Err(Error::Corrupt("the volume is of an exFAT revision this reader does not know"));
    }
    // The region in the volume's sectors, which may be bigger.
    let per = 1u64 << (sector_shift - 9);
    let region_bytes = (BOOT_REGION << sector_shift) as usize;
    let mut region = vec![0u8; region_bytes];
    if device.sectors() < start + BOOT_REGION * per {
        return Err(Error::Corrupt("the volume is too small for its boot region"));
    }
    device.read(start, &mut region)?;
    let sector = 1usize << sector_shift;
    let sum = boot_checksum(&region[..CHECKSUM_SECTOR as usize * sector]);
    let sums = &region[CHECKSUM_SECTOR as usize * sector..];
    if sums.chunks_exact(4).any(|word| u32_at(word, 0) != sum) {
        return Err(Error::Corrupt("the boot region is not what its checksum says"));
    }
    let boot = &region[..SECTOR];
    let length = u64_at(boot, 72);
    let fat_offset = u32_at(boot, 80);
    let fat_length = u32_at(boot, 84);
    let heap_offset = u32_at(boot, 88);
    let clusters = u32_at(boot, 92);
    let root = u32_at(boot, 96);
    let fats = boot[110];
    if fats != 1 && fats != 2 {
        return Err(Error::Corrupt("the volume has neither one table nor two"));
    }
    let table_sectors = (u64::from(clusters) + 2).div_ceil(1 << (sector_shift - 2));
    if fat_offset < 24
        || u64::from(fat_length) < table_sectors
        || u64::from(heap_offset) < u64::from(fat_offset) + u64::from(fat_length) * u64::from(fats)
        || clusters == 0
        || clusters > CLUSTERS_MAX
        || u64::from(heap_offset) + (u64::from(clusters) << cluster_shift) > length
    {
        return Err(Error::Corrupt("the boot sector's table, heap and cluster count do not fit together"));
    }
    if length.checked_mul(per).is_none_or(|sectors| sectors > device.sectors()) {
        return Err(Error::Corrupt("the volume is longer than its device"));
    }
    if root < FIRST_CLUSTER || root - FIRST_CLUSTER >= clusters {
        return Err(Error::Corrupt("the root directory's cluster is outside the volume"));
    }
    let flags = u16_at(boot, 106);
    let active = if fats == 2 && flags & ACTIVE_FAT != 0 { fat_offset + fat_length } else { fat_offset };
    Ok(Boot {
        cluster_shift: sector_shift + cluster_shift,
        fat_start: u64::from(active) << sector_shift,
        heap_start: u64::from(heap_offset) << sector_shift,
        clusters,
        root,
        serial: u32_at(boot, 100),
        flags,
        fats,
    })
}

/// The up-case table, from its compressed form: 0xFFFF and a count is
/// that many units mapped to themselves.
fn expand_upcase(bytes: &[u8]) -> Result<Vec<u16>, Error> {
    let mut table: Vec<u16> = Vec::new();
    let mut units = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    while let Some(unit) = units.next() {
        // (The last unit's own mapping, 0xFFFF to itself, as mkfs.exfat
        // and Windows write it, is no run: nothing could follow it.)
        if unit == 0xFFFF && table.len() != 0xFFFF {
            let count = units.next().ok_or(Error::Corrupt("the up-case table ends in the middle of a run"))?;
            for _ in 0..count {
                let next = table.len() as u16;
                table.push(next);
                if table.len() > 65536 {
                    return Err(Error::Corrupt("the up-case table maps more than every code unit"));
                }
            }
        } else {
            table.push(unit);
        }
        if table.len() > 65536 {
            return Err(Error::Corrupt("the up-case table maps more than every code unit"));
        }
    }
    Ok(table)
}

/// An exFAT timestamp - FAT's date and time, with hundredths and the
/// offset from UTC - as seconds since 1970.
fn timestamp(stamp: u32, ten_ms: u8, offset: u8) -> u64 {
    let local = fat_to_unix((stamp >> 16) as u16, stamp as u16) + u64::from(ten_ms.min(199) / 100);
    if offset & 0x80 == 0 {
        return local;
    }
    // Seven bits, signed, in quarter hours east of UTC.
    let quarters = i64::from(((offset << 1) as i8) >> 1);
    (local as i64 - quarters * 15 * 60).max(0) as u64
}
