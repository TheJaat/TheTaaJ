//! A mounted FAT volume: paths, files and directories, read and changed.
//!
//! Paths are names joined by '/', "" the root. Every change is written
//! before it returns, in this order: the data, then the table, then the
//! directory entry that makes it seen. So a power cut midway leaves
//! clusters the table holds that no file has (lost, as FAT's checkers
//! say, and mend), not a file with clusters that are free or another's.
//! Removing goes the other way: the entry first, then its clusters
//! freed.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use crate::boot::{self, Kind, Layout};
use crate::device::{DeviceError, Sectors, SECTOR};
use crate::name;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    NotFound,
    Exists,
    NotDirectory,
    IsDirectory,
    NotEmpty,
    /// No cluster free, or no room in a FAT12 or FAT16 root directory.
    Full,
    /// A file of 4 GiB or more: FAT's sizes are 32 bits.
    TooBig,
    /// A name FAT cannot have.
    Name,
    /// A directory moved into itself.
    IntoItself,
    Device(DeviceError),
    /// What is on the disk makes no sense: a chain that loops or leaves
    /// the volume, say.
    Corrupt(&'static str),
    /// No FAT volume here.
    NotFat(&'static str),
    /// A volume that is not written: exFAT's with two tables (TexFAT),
    /// or one mounted from its backup boot region.
    ReadOnly,
}

impl From<DeviceError> for Error {
    fn from(error: DeviceError) -> Error {
        Error::Device(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotFound => f.write_str("not found"),
            Error::Exists => f.write_str("already exists"),
            Error::NotDirectory => f.write_str("not a directory"),
            Error::IsDirectory => f.write_str("is a directory"),
            Error::NotEmpty => f.write_str("directory not empty"),
            Error::Full => f.write_str("no room left"),
            Error::TooBig => f.write_str("too big for FAT"),
            Error::Name => f.write_str("a name FAT cannot have"),
            Error::IntoItself => f.write_str("a directory cannot go into itself"),
            Error::Device(error) => write!(f, "device: {error}"),
            Error::Corrupt(what) => write!(f, "damaged: {what}"),
            Error::NotFat(why) => write!(f, "not a FAT volume: {why}"),
            Error::ReadOnly => f.write_str("the volume is not written"),
        }
    }
}

const ATTR_READ_ONLY: u8 = 0x01;
const ATTR_VOLUME: u8 = 0x08;
const ATTR_DIRECTORY: u8 = 0x10;
const ATTR_ARCHIVE: u8 = 0x20;
const ATTR_LONG: u8 = 0x0F;
const DELETED: u8 = 0xE5;
/// A directory's most entries: 65536, as every FAT has it.
const DIR_SLOTS_MAX: usize = 65536;
/// FAT sectors kept in memory.
const FAT_CACHE: usize = 64;

/// A directory: FAT12 and FAT16's fixed root, or clusters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dir {
    Root,
    Chain(u32),
}

/// A name found in a directory.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub directory: bool,
    pub size: u32,
    pub first_cluster: u32,
    /// When it last changed: FAT's date and time (2-second steps).
    pub date: u16,
    pub time: u16,
    pub read_only: bool,
    short: [u8; 11],
    /// The raw short entry.
    raw: [u8; 32],
    /// Where its entries are: the first (a long name's first, or the
    /// short one) and the short one, as slot numbers in the directory.
    first_slot: usize,
    slot: usize,
}

impl Entry {
    /// When it last changed, in seconds since 1970 (UTC).
    pub fn modified(&self) -> u64 {
        fat_to_unix(self.date, self.time)
    }
}

/// A FAT date and time as seconds since 1970.
pub(crate) fn fat_to_unix(date: u16, time: u16) -> u64 {
    let year = 1980 + i64::from(date >> 9);
    let month = i64::from((date >> 5) & 0x0F).clamp(1, 12);
    let day = i64::from(date & 0x1F).max(1);
    let (y, m) = if month <= 2 { (year - 1, month + 9) } else { (year, month - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let seconds = i64::from(time >> 11) * 3600 + i64::from((time >> 5) & 0x3F) * 60 + i64::from(time & 0x1F) * 2;
    (days * 86_400 + seconds).max(0) as u64
}

/// Seconds since 1970 as a FAT date and time: from 1980 to 2107, the
/// years FAT has.
pub fn unix_to_fat(seconds: u64) -> (u16, u16) {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    if year < 1980 {
        return (1 << 5 | 1, 0);
    }
    if year > 2107 {
        return (127 << 9 | 12 << 5 | 31, 23 << 11 | 59 << 5 | 29);
    }
    let date = ((year - 1980) as u16) << 9 | (month as u16) << 5 | day as u16;
    let time = ((rest / 3600) as u16) << 11 | (((rest / 60) % 60) as u16) << 5 | ((rest % 60) / 2) as u16;
    (date, time)
}

fn no_clock() -> u64 {
    0
}

pub struct Volume<D: Sectors> {
    device: D,
    layout: Layout,
    /// FAT sectors read (by their number in a FAT), and whether each
    /// was changed since the table was last written.
    fat_cache: BTreeMap<u64, (Vec<u8>, bool)>,
    /// Where to look for a free cluster first.
    next_free: u32,
    /// Free clusters, when known.
    free: Option<u32>,
    /// FSInfo's free count was right at mount, so it is kept right.
    keep_fsinfo: bool,
    /// The time, in nanoseconds since 1970.
    clock: fn() -> u64,
    /// The last chain walked: (first cluster, index, cluster), so reading
    /// a file from start to end does not walk its chain again each time.
    walked: Option<(u32, u32, u32)>,
    /// New names in small letters get a short name with NT's case flags,
    /// not a long name (`set_case_flags`).
    case_flags: bool,
}

impl<D: Sectors> Volume<D> {
    pub fn mount(mut device: D) -> Result<Volume<D>, Error> {
        let mut sector0 = [0u8; SECTOR];
        device.read(0, &mut sector0)?;
        let layout = boot::layout(&sector0, device.sectors()).map_err(Error::NotFat)?;
        let mut volume = Volume {
            device,
            layout,
            fat_cache: BTreeMap::new(),
            next_free: 2,
            free: None,
            keep_fsinfo: false,
            clock: no_clock,
            walked: None,
            case_flags: false,
        };
        if let Some(at) = layout.fsinfo {
            let mut info = vec![0u8; layout.sector_size as usize];
            volume.read_sectors(at, &mut info)?;
            let word = |at: usize| u32::from_le_bytes([info[at], info[at + 1], info[at + 2], info[at + 3]]);
            if word(0) == 0x4161_5252 && word(484) == 0x6141_7272 {
                let (free, next) = (word(488), word(492));
                if free <= layout.clusters {
                    volume.free = Some(free);
                    volume.keep_fsinfo = true;
                }
                if (2..layout.clusters + 2).contains(&next) {
                    volume.next_free = next;
                }
            }
        }
        Ok(volume)
    }

    /// Where the time comes from: nanoseconds since 1970.
    pub fn set_clock(&mut self, clock: fn() -> u64) {
        self.clock = clock;
    }

    /// Names that are short names but for small letters ("kernel.elf")
    /// written as mtools and Windows write them: the short name, with
    /// byte 12's case flags, and no long name. Off by default: then such
    /// a name gets a long name, which every reader understands (the case
    /// flags are Windows NT's, read by Linux and by this crate too). On
    /// for tools/esptool (selfbuild-6), whose EFI partitions must be the
    /// host's mkfs.fat and mcopy's, byte for byte.
    pub fn set_case_flags(&mut self, on: bool) {
        self.case_flags = on;
    }

    pub fn kind(&self) -> Kind {
        self.layout.kind
    }

    pub fn cluster_bytes(&self) -> u32 {
        self.layout.cluster_bytes()
    }

    pub fn clusters(&self) -> u32 {
        self.layout.clusters
    }

    /// Free clusters: counted from the table if FSInfo did not say.
    pub fn free_clusters(&mut self) -> Result<u32, Error> {
        if let Some(free) = self.free {
            return Ok(free);
        }
        let mut free = 0;
        for cluster in 2..self.layout.clusters + 2 {
            if self.fat_get(cluster)? == 0 {
                free += 1;
            }
        }
        self.free = Some(free);
        Ok(free)
    }

    pub fn into_device(self) -> D {
        self.device
    }

    // ---- Sectors ----

    fn scale(&self) -> u64 {
        u64::from(self.layout.sector_size) / SECTOR as u64
    }

    fn read_sectors(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), Error> {
        let scale = self.scale();
        Ok(self.device.read(first * scale, buffer)?)
    }

    fn write_sectors(&mut self, first: u64, buffer: &[u8]) -> Result<(), Error> {
        let scale = self.scale();
        Ok(self.device.write(first * scale, buffer)?)
    }

    // ---- The table ----

    fn fat_sector(&mut self, index: u64) -> Result<&mut (Vec<u8>, bool), Error> {
        if !self.fat_cache.contains_key(&index) {
            if self.fat_cache.len() >= FAT_CACHE {
                // Keep the changed ones; drop a clean one.
                if let Some(&clean) = self.fat_cache.iter().find(|(_, (_, dirty))| !dirty).map(|(k, _)| k) {
                    self.fat_cache.remove(&clean);
                } else {
                    self.write_fat()?;
                    self.fat_cache.clear();
                }
            }
            let mut sector = vec![0u8; self.layout.sector_size as usize];
            let at = self.layout.fat_start + u64::from(self.layout.active_fat) * self.layout.fat_sectors + index;
            self.read_sectors(at, &mut sector)?;
            self.fat_cache.insert(index, (sector, false));
        }
        Ok(self.fat_cache.get_mut(&index).unwrap())
    }

    fn fat_byte(&mut self, offset: u64) -> Result<u8, Error> {
        let size = u64::from(self.layout.sector_size);
        Ok(self.fat_sector(offset / size)?.0[(offset % size) as usize])
    }

    fn set_fat_byte(&mut self, offset: u64, value: u8) -> Result<(), Error> {
        let size = u64::from(self.layout.sector_size);
        let sector = self.fat_sector(offset / size)?;
        sector.0[(offset % size) as usize] = value;
        sector.1 = true;
        Ok(())
    }

    /// The table's entry for `cluster`.
    fn fat_get(&mut self, cluster: u32) -> Result<u32, Error> {
        let c = u64::from(cluster);
        Ok(match self.layout.kind {
            Kind::Fat12 => {
                let at = c + c / 2;
                let pair = u32::from(self.fat_byte(at)?) | u32::from(self.fat_byte(at + 1)?) << 8;
                if cluster & 1 == 1 { pair >> 4 } else { pair & 0xFFF }
            }
            Kind::Fat16 => u32::from(self.fat_byte(c * 2)?) | u32::from(self.fat_byte(c * 2 + 1)?) << 8,
            Kind::Fat32 => {
                let mut v = 0;
                for n in 0..4 {
                    v |= u32::from(self.fat_byte(c * 4 + n)?) << (8 * n);
                }
                v & 0x0FFF_FFFF
            }
        })
    }

    fn fat_set(&mut self, cluster: u32, value: u32) -> Result<(), Error> {
        let c = u64::from(cluster);
        match self.layout.kind {
            Kind::Fat12 => {
                let at = c + c / 2;
                let low = self.fat_byte(at)?;
                let high = self.fat_byte(at + 1)?;
                let pair = u16::from(low) | u16::from(high) << 8;
                let value = value as u16 & 0xFFF;
                let pair = if cluster & 1 == 1 { (pair & 0x000F) | value << 4 } else { (pair & 0xF000) | value };
                self.set_fat_byte(at, pair as u8)?;
                self.set_fat_byte(at + 1, (pair >> 8) as u8)?;
            }
            Kind::Fat16 => {
                self.set_fat_byte(c * 2, value as u8)?;
                self.set_fat_byte(c * 2 + 1, (value >> 8) as u8)?;
            }
            Kind::Fat32 => {
                // The top four bits are reserved: kept as they are.
                let top = self.fat_byte(c * 4 + 3)? & 0xF0;
                let value = value & 0x0FFF_FFFF;
                self.set_fat_byte(c * 4, value as u8)?;
                self.set_fat_byte(c * 4 + 1, (value >> 8) as u8)?;
                self.set_fat_byte(c * 4 + 2, (value >> 16) as u8)?;
                self.set_fat_byte(c * 4 + 3, top | (value >> 24) as u8)?;
            }
        }
        Ok(())
    }

    /// Writes the changed FAT sectors, to every copy of the table.
    fn write_fat(&mut self) -> Result<(), Error> {
        let dirty: Vec<u64> = self.fat_cache.iter().filter(|(_, (_, d))| *d).map(|(k, _)| *k).collect();
        for index in dirty {
            let data = self.fat_cache[&index].0.clone();
            let copies: Vec<u32> = if self.layout.mirrored { (0..self.layout.fats).collect() } else { vec![self.layout.active_fat] };
            for copy in copies {
                let at = self.layout.fat_start + u64::from(copy) * self.layout.fat_sectors + index;
                self.write_sectors(at, &data)?;
            }
            self.fat_cache.get_mut(&index).unwrap().1 = false;
        }
        Ok(())
    }

    /// FSInfo's free count and where to look next, if it is kept.
    fn write_fsinfo(&mut self) -> Result<(), Error> {
        let (Some(at), true, Some(free)) = (self.layout.fsinfo, self.keep_fsinfo, self.free) else { return Ok(()) };
        let mut info = vec![0u8; self.layout.sector_size as usize];
        self.read_sectors(at, &mut info)?;
        info[488..492].copy_from_slice(&free.to_le_bytes());
        info[492..496].copy_from_slice(&self.next_free.to_le_bytes());
        self.write_sectors(at, &info)
    }

    /// The end of a change: the table, FSInfo, and the disk's cache.
    fn finish(&mut self) -> Result<(), Error> {
        self.write_fat()?;
        self.write_fsinfo()?;
        Ok(self.device.flush()?)
    }

    fn valid_cluster(&self, cluster: u32) -> bool {
        (2..self.layout.clusters + 2).contains(&cluster)
    }

    /// The cluster after `cluster` in its chain; None at its end.
    fn next(&mut self, cluster: u32) -> Result<Option<u32>, Error> {
        let value = self.fat_get(cluster)?;
        if value >= self.layout.kind.end_of_chain() {
            return Ok(None);
        }
        if !self.valid_cluster(value) {
            return Err(Error::Corrupt("a chain that leaves the volume"));
        }
        Ok(Some(value))
    }

    /// Every cluster of a chain.
    fn chain(&mut self, first: u32) -> Result<Vec<u32>, Error> {
        let mut clusters = Vec::new();
        if first == 0 {
            return Ok(clusters);
        }
        if !self.valid_cluster(first) {
            return Err(Error::Corrupt("a first cluster outside the volume"));
        }
        let mut at = first;
        loop {
            clusters.push(at);
            if clusters.len() > self.layout.clusters as usize {
                return Err(Error::Corrupt("a chain that goes round"));
            }
            match self.next(at)? {
                Some(next) => at = next,
                None => return Ok(clusters),
            }
        }
    }

    /// The `index`th cluster of the chain from `first`.
    fn nth_cluster(&mut self, first: u32, index: u32) -> Result<u32, Error> {
        // The first cluster is the directory entry's, as written: checked
        // as `chain` checks it (fat-fuzz-1: 0 or 1 underflowed
        // `cluster_sector`, and one past the end read outside the data).
        if !self.valid_cluster(first) {
            return Err(Error::Corrupt("a first cluster outside the volume"));
        }
        let (mut at, mut cluster) = match self.walked {
            Some((f, i, c)) if f == first && i <= index => (i, c),
            _ => (0, first),
        };
        while at < index {
            cluster = self.next(cluster)?.ok_or(Error::Corrupt("a chain shorter than its file"))?;
            at += 1;
        }
        self.walked = Some((first, index, cluster));
        Ok(cluster)
    }

    /// A free cluster, marked the last of a chain.
    fn allocate(&mut self) -> Result<u32, Error> {
        let count = self.layout.clusters;
        let start = if self.valid_cluster(self.next_free) { self.next_free } else { 2 };
        for n in 0..count {
            let cluster = 2 + (start - 2 + n) % count;
            if self.fat_get(cluster)? == 0 {
                let end = self.layout.kind.end_mark();
                self.fat_set(cluster, end)?;
                self.next_free = if cluster + 1 < count + 2 { cluster + 1 } else { 2 };
                if let Some(free) = self.free.as_mut() {
                    *free = free.saturating_sub(1);
                }
                return Ok(cluster);
            }
        }
        Err(Error::Full)
    }

    /// Frees a chain from `first` on.
    fn free_chain(&mut self, first: u32) -> Result<(), Error> {
        for cluster in self.chain(first)? {
            self.fat_set(cluster, 0)?;
            if let Some(free) = self.free.as_mut() {
                *free += 1;
            }
        }
        self.walked = None;
        Ok(())
    }

    /// A chain of `count` new clusters after `last` (0: a new chain), the
    /// first of them returned. Each is filled with zeros if `zero`.
    fn extend(&mut self, last: u32, count: u32, zero: bool) -> Result<u32, Error> {
        let mut first = 0;
        let mut previous = last;
        let mut made = Vec::new();
        for _ in 0..count {
            let cluster = match self.allocate() {
                Ok(cluster) => cluster,
                Err(error) => {
                    // Give back what was taken.
                    for &c in &made {
                        self.fat_set(c, 0)?;
                        if let Some(free) = self.free.as_mut() {
                            *free += 1;
                        }
                    }
                    if last != 0 && !made.is_empty() {
                        let end = self.layout.kind.end_mark();
                        self.fat_set(last, end)?;
                    }
                    return Err(error);
                }
            };
            made.push(cluster);
            if zero {
                let zeros = vec![0u8; self.layout.cluster_bytes() as usize];
                let at = self.layout.cluster_sector(cluster);
                self.write_sectors(at, &zeros)?;
            }
            if previous != 0 {
                self.fat_set(previous, cluster)?;
            }
            if first == 0 {
                first = cluster;
            }
            previous = cluster;
        }
        Ok(first)
    }

    // ---- Directories ----

    fn root(&self) -> Dir {
        if self.layout.kind == Kind::Fat32 { Dir::Chain(self.layout.root_cluster) } else { Dir::Root }
    }

    /// The directory's bytes, all of them; and its clusters.
    fn dir_bytes(&mut self, dir: Dir) -> Result<(Vec<u8>, Vec<u32>), Error> {
        match dir {
            Dir::Root => {
                let mut bytes = vec![0u8; (self.layout.root_sectors * u64::from(self.layout.sector_size)) as usize];
                let start = self.layout.root_start;
                self.read_sectors(start, &mut bytes)?;
                bytes.truncate(self.layout.root_entries as usize * 32);
                Ok((bytes, Vec::new()))
            }
            Dir::Chain(first) => {
                let clusters = self.chain(first)?;
                let size = self.layout.cluster_bytes() as usize;
                if clusters.len() * size / 32 > DIR_SLOTS_MAX {
                    return Err(Error::Corrupt("a directory bigger than FAT allows"));
                }
                let mut bytes = vec![0u8; clusters.len() * size];
                for (n, &cluster) in clusters.iter().enumerate() {
                    let at = self.layout.cluster_sector(cluster);
                    self.read_sectors(at, &mut bytes[n * size..(n + 1) * size])?;
                }
                Ok((bytes, clusters))
            }
        }
    }

    /// Writes entries `first`.. of a directory whose clusters are
    /// `clusters`: `bytes` is theirs, 32 for each.
    fn write_slots(&mut self, dir: Dir, clusters: &[u32], first: usize, bytes: &[u8]) -> Result<(), Error> {
        let sector_size = self.layout.sector_size as usize;
        let mut done = 0;
        while done < bytes.len() {
            let offset = (first * 32) + done;
            let sector = match dir {
                Dir::Root => self.layout.root_start + (offset / sector_size) as u64,
                Dir::Chain(_) => {
                    let cluster_bytes = self.layout.cluster_bytes() as usize;
                    let cluster = clusters[offset / cluster_bytes];
                    self.layout.cluster_sector(cluster) + ((offset % cluster_bytes) / sector_size) as u64
                }
            };
            let within = offset % sector_size;
            let n = (sector_size - within).min(bytes.len() - done);
            let mut buffer = vec![0u8; sector_size];
            self.read_sectors(sector, &mut buffer)?;
            buffer[within..within + n].copy_from_slice(&bytes[done..done + n]);
            self.write_sectors(sector, &buffer)?;
            done += n;
        }
        Ok(())
    }

    /// The names in a directory, as found ("." and ".." and the volume's
    /// label left out).
    fn entries(&mut self, dir: Dir) -> Result<Vec<Entry>, Error> {
        let (bytes, _) = self.dir_bytes(dir)?;
        Ok(parse_entries(&bytes))
    }

    /// The directory a path names.
    fn dir_at(&mut self, path: &str) -> Result<Dir, Error> {
        if path.is_empty() {
            return Ok(self.root());
        }
        let entry = self.find(path)?;
        if !entry.directory {
            return Err(Error::NotDirectory);
        }
        Ok(self.dir_of(&entry))
    }

    fn dir_of(&self, entry: &Entry) -> Dir {
        if entry.first_cluster == 0 { self.root() } else { Dir::Chain(entry.first_cluster) }
    }

    /// What a path names, and the directory it is in.
    fn locate(&mut self, path: &str) -> Result<(Dir, Entry), Error> {
        if path.is_empty() {
            return Err(Error::NotFound);
        }
        let mut dir = self.root();
        let mut names = path.split('/').peekable();
        loop {
            let wanted = names.next().ok_or(Error::NotFound)?;
            let entry = self.entries(dir)?.into_iter().find(|e| name::same(&e.name, wanted)).ok_or(Error::NotFound)?;
            if names.peek().is_none() {
                return Ok((dir, entry));
            }
            if !entry.directory {
                return Err(Error::NotDirectory);
            }
            dir = self.dir_of(&entry);
        }
    }

    /// What a path names ("" is the root, a directory).
    pub fn find(&mut self, path: &str) -> Result<Entry, Error> {
        if path.is_empty() {
            let mut raw = [0u8; 32];
            raw[11] = ATTR_DIRECTORY;
            let first = if self.layout.kind == Kind::Fat32 { self.layout.root_cluster } else { 0 };
            return Ok(Entry {
                name: String::new(),
                directory: true,
                size: 0,
                first_cluster: first,
                date: 0,
                time: 0,
                read_only: false,
                short: [b' '; 11],
                raw,
                first_slot: 0,
                slot: 0,
            });
        }
        Ok(self.locate(path)?.1)
    }

    /// The names in the directory at `path`.
    pub fn list(&mut self, path: &str) -> Result<Vec<Entry>, Error> {
        let dir = self.dir_at(path)?;
        self.entries(dir)
    }

    /// Room for `count` entries together in a directory: the first's
    /// slot. A directory of clusters grows if it must.
    fn room(&mut self, dir: Dir, count: usize) -> Result<(usize, Vec<u32>), Error> {
        let (bytes, mut clusters) = self.dir_bytes(dir)?;
        let slots = bytes.len() / 32;
        let mut run = 0;
        for slot in 0..slots {
            let first = bytes[slot * 32];
            if first == 0 {
                // The end: every slot from here is free - and so are the
                // deleted ones just before it.
                if run + (slots - slot) >= count {
                    return Ok((slot - run, clusters));
                }
                run += slots - slot;
                break;
            }
            if first == DELETED {
                run += 1;
                if run == count {
                    return Ok((slot + 1 - count, clusters));
                }
            } else {
                run = 0;
            }
        }
        let Dir::Chain(_) = dir else { return Err(Error::Full) };
        // More clusters, filled with zeros (free slots, and the end).
        let per_cluster = self.layout.cluster_bytes() as usize / 32;
        let more = (count - run).div_ceil(per_cluster);
        if slots + more * per_cluster > DIR_SLOTS_MAX {
            return Err(Error::Full);
        }
        let last = *clusters.last().unwrap();
        self.extend(last, more as u32, true)?;
        self.write_fat()?;
        let mut at = last;
        for _ in 0..more {
            at = self.next(at)?.ok_or(Error::Corrupt("a directory's new cluster lost"))?;
            clusters.push(at);
        }
        Ok((slots - run, clusters))
    }

    /// The entries of a name in a directory: its long name's (if it
    /// needs one) and its short one, made of `raw` (attributes, times,
    /// cluster, size).
    fn name_entries(&mut self, dir: Dir, wanted: &str, raw: &[u8; 32]) -> Result<Vec<u8>, Error> {
        if !name::valid_long(wanted) {
            return Err(Error::Name);
        }
        let existing = self.entries(dir)?;
        let taken = |short: &[u8; 11]| existing.iter().any(|e| &e.short == short);
        let cased = if self.case_flags { name::cased_short(wanted) } else { None };
        let (short, long, flags) = match (name::exact_short(wanted), cased) {
            (Some(short), _) if !taken(&short) => (short, false, 0),
            (_, Some((short, flags))) if !taken(&short) => (short, false, flags),
            // A short name with nothing lost (fat-short-1): no "~1".
            _ if name::lossless_short(wanted).is_some_and(|short| !taken(&short)) => (name::lossless_short(wanted).expect("just made"), true, 0),
            _ => {
                let (base, ext) = name::short_basis(wanted);
                let short = (1..1_000_000)
                    .map(|n| name::numbered(&base, &ext, n))
                    .find(|short| !taken(short))
                    .ok_or(Error::Full)?;
                (short, true, 0)
            }
        };
        let mut bytes = Vec::new();
        if long {
            let units = name::utf16(wanted);
            let count = units.len().div_ceil(13);
            let sum = name::checksum(&short);
            for n in (1..=count).rev() {
                let mut e = [0u8; 32];
                e[0] = n as u8 | if n == count { 0x40 } else { 0 };
                e[11] = ATTR_LONG;
                e[13] = sum;
                let places = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
                for (k, &place) in places.iter().enumerate() {
                    let index = (n - 1) * 13 + k;
                    let unit = match index.cmp(&units.len()) {
                        core::cmp::Ordering::Less => units[index],
                        core::cmp::Ordering::Equal => 0,
                        core::cmp::Ordering::Greater => 0xFFFF,
                    };
                    e[place..place + 2].copy_from_slice(&unit.to_le_bytes());
                }
                bytes.extend_from_slice(&e);
            }
        }
        let mut e = *raw;
        e[..11].copy_from_slice(&short);
        if e[0] == DELETED {
            e[0] = 0x05;
        }
        // NT's case flags only when asked for and no long name says the
        // case (set_case_flags); else none.
        e[12] = flags;
        bytes.extend_from_slice(&e);
        Ok(bytes)
    }

    /// Puts a name in a directory; returns where its short entry is.
    fn add_name(&mut self, dir: Dir, wanted: &str, raw: &[u8; 32]) -> Result<usize, Error> {
        let bytes = self.name_entries(dir, wanted, raw)?;
        let count = bytes.len() / 32;
        let (first, clusters) = self.room(dir, count)?;
        self.write_slots(dir, &clusters, first, &bytes)?;
        Ok(first + count - 1)
    }

    /// Marks an entry's slots deleted.
    fn remove_name(&mut self, dir: Dir, entry: &Entry) -> Result<(), Error> {
        let (bytes, clusters) = self.dir_bytes(dir)?;
        let mut slots = bytes[entry.first_slot * 32..(entry.slot + 1) * 32].to_vec();
        for slot in slots.chunks_mut(32) {
            slot[0] = DELETED;
        }
        self.write_slots(dir, &clusters, entry.first_slot, &slots)
    }

    /// Rewrites an entry's short entry.
    fn rewrite(&mut self, dir: Dir, entry: &Entry) -> Result<(), Error> {
        let (_, clusters) = self.dir_bytes(dir)?;
        self.write_slots(dir, &clusters, entry.slot, &entry.raw)
    }

    fn now(&self) -> (u16, u16) {
        unix_to_fat((self.clock)() / 1_000_000_000)
    }

    /// A short entry's bytes for something new.
    fn new_raw(&self, attributes: u8, first_cluster: u32, size: u32) -> [u8; 32] {
        let mut e = [0u8; 32];
        e[11] = attributes;
        let (date, time) = self.now();
        e[14..16].copy_from_slice(&time.to_le_bytes());
        e[16..18].copy_from_slice(&date.to_le_bytes());
        e[18..20].copy_from_slice(&date.to_le_bytes());
        e[22..24].copy_from_slice(&time.to_le_bytes());
        e[24..26].copy_from_slice(&date.to_le_bytes());
        set_cluster(&mut e, first_cluster);
        e[28..32].copy_from_slice(&size.to_le_bytes());
        e
    }

    fn split(path: &str) -> (&str, &str) {
        match path.rfind('/') {
            Some(at) => (&path[..at], &path[at + 1..]),
            None => ("", path),
        }
    }

    // ---- Files ----

    /// Bytes of a file from `offset`; how many.
    pub fn read(&mut self, path: &str, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        let entry = self.find(path)?;
        if entry.directory {
            return Err(Error::IsDirectory);
        }
        let size = u64::from(entry.size);
        if offset >= size || out.is_empty() {
            return Ok(0);
        }
        let want = out.len().min((size - offset) as usize);
        self.read_data(entry.first_cluster, offset, &mut out[..want])?;
        Ok(want)
    }

    fn read_data(&mut self, first: u32, offset: u64, out: &mut [u8]) -> Result<(), Error> {
        let cluster_bytes = u64::from(self.layout.cluster_bytes());
        let sector_size = u64::from(self.layout.sector_size);
        let mut done = 0usize;
        while done < out.len() {
            let at = offset + done as u64;
            let cluster = self.nth_cluster(first, (at / cluster_bytes) as u32)?;
            let within = at % cluster_bytes;
            let n = ((cluster_bytes - within) as usize).min(out.len() - done);
            // Whole sectors straight in; the edges through a sector.
            let first_sector = self.layout.cluster_sector(cluster) + within / sector_size;
            if within % sector_size == 0 && n as u64 % sector_size == 0 {
                self.read_sectors(first_sector, &mut out[done..done + n])?;
            } else {
                let sectors = (within % sector_size + n as u64).div_ceil(sector_size);
                let mut buffer = vec![0u8; (sectors * sector_size) as usize];
                self.read_sectors(first_sector, &mut buffer)?;
                let skip = (within % sector_size) as usize;
                out[done..done + n].copy_from_slice(&buffer[skip..skip + n]);
            }
            done += n;
        }
        Ok(())
    }

    fn write_data(&mut self, first: u32, offset: u64, data: &[u8]) -> Result<(), Error> {
        let cluster_bytes = u64::from(self.layout.cluster_bytes());
        let sector_size = u64::from(self.layout.sector_size);
        let mut done = 0usize;
        while done < data.len() {
            let at = offset + done as u64;
            let cluster = self.nth_cluster(first, (at / cluster_bytes) as u32)?;
            let within = at % cluster_bytes;
            let n = ((cluster_bytes - within) as usize).min(data.len() - done);
            let first_sector = self.layout.cluster_sector(cluster) + within / sector_size;
            if within % sector_size == 0 && n as u64 % sector_size == 0 {
                self.write_sectors(first_sector, &data[done..done + n])?;
            } else {
                let sectors = (within % sector_size + n as u64).div_ceil(sector_size);
                let mut buffer = vec![0u8; (sectors * sector_size) as usize];
                self.read_sectors(first_sector, &mut buffer)?;
                let skip = (within % sector_size) as usize;
                buffer[skip..skip + n].copy_from_slice(&data[done..done + n]);
                self.write_sectors(first_sector, &buffer)?;
            }
            done += n;
        }
        Ok(())
    }

    /// Makes a file's chain long enough for `size` bytes; returns its
    /// first cluster (new if it had none).
    fn grow_chain(&mut self, first: u32, have: u64, size: u64) -> Result<u32, Error> {
        let cluster_bytes = u64::from(self.layout.cluster_bytes());
        let have_clusters = have.div_ceil(cluster_bytes) as u32;
        let need = size.div_ceil(cluster_bytes) as u32;
        if need <= have_clusters {
            return Ok(first);
        }
        if first == 0 {
            return self.extend(0, need, false);
        }
        let last = self.nth_cluster(first, have_clusters - 1)?;
        // A chain longer than its file's size (a crash before) is used.
        if let Some(_more) = self.next(last)? {
            return Err(Error::Corrupt("a chain longer than its file"));
        }
        self.extend(last, need - have_clusters, false)?;
        Ok(first)
    }

    /// Writes `data` at `offset` into the file `path`, made if it is not
    /// there, the gap before it (if any) zeros; returns its new size.
    pub fn write(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<u32, Error> {
        let end = offset + data.len() as u64;
        if end > u64::from(u32::MAX) {
            return Err(Error::TooBig);
        }
        let (parent, wanted) = Self::split(path);
        let dir = self.dir_at(parent)?;
        let found = match self.locate(path) {
            Ok((_, entry)) => Some(entry),
            Err(Error::NotFound) => None,
            Err(error) => return Err(error),
        };
        if found.is_none() && !name::valid_long(wanted) {
            return Err(Error::Name);
        }
        let (first, size) = match &found {
            Some(entry) if entry.directory => return Err(Error::IsDirectory),
            Some(entry) => (entry.first_cluster, u64::from(entry.size)),
            None => (0, 0),
        };
        let new_size = size.max(end);
        let first = match self.grow_chain(first, size, new_size) {
            Ok(first) => first,
            Err(error) => {
                self.fat_cache_discard();
                return Err(error);
            }
        };
        if offset > size {
            self.zero(first, size, offset)?;
        }
        self.write_data(first, offset, data)?;
        // The table, then the entry.
        self.write_fat()?;
        let (date, time) = self.now();
        match found {
            Some(mut entry) => {
                set_cluster(&mut entry.raw, first);
                entry.raw[28..32].copy_from_slice(&(new_size as u32).to_le_bytes());
                entry.raw[22..24].copy_from_slice(&time.to_le_bytes());
                entry.raw[24..26].copy_from_slice(&date.to_le_bytes());
                entry.raw[18..20].copy_from_slice(&date.to_le_bytes());
                entry.raw[11] |= ATTR_ARCHIVE;
                self.rewrite(dir, &entry)?;
            }
            None => {
                let raw = self.new_raw(ATTR_ARCHIVE, first, new_size as u32);
                if let Err(error) = self.add_name(dir, wanted, &raw) {
                    // No room for its name: its clusters back.
                    if first != 0 {
                        self.free_chain(first)?;
                    }
                    self.finish()?;
                    return Err(error);
                }
            }
        }
        self.finish()?;
        Ok(new_size as u32)
    }

    /// Changes not written are forgotten: the table is read again.
    fn fat_cache_discard(&mut self) {
        self.fat_cache.clear();
        self.free = None;
        self.walked = None;
    }

    /// Zeros from `from` to `to` in a file's clusters.
    fn zero(&mut self, first: u32, from: u64, to: u64) -> Result<(), Error> {
        let zeros = vec![0u8; 64 * 1024];
        let mut at = from;
        while at < to {
            let n = ((to - at) as usize).min(zeros.len());
            self.write_data(first, at, &zeros[..n])?;
            at += n as u64;
        }
        Ok(())
    }

    /// Sets a file's size, made if it is not there.
    pub fn truncate(&mut self, path: &str, length: u64) -> Result<(), Error> {
        if length > u64::from(u32::MAX) {
            return Err(Error::TooBig);
        }
        let entry = match self.locate(path) {
            Ok((_, entry)) => entry,
            Err(Error::NotFound) => {
                self.write(path, length, &[])?;
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        if entry.directory {
            return Err(Error::IsDirectory);
        }
        let size = u64::from(entry.size);
        if length >= size {
            if length > size {
                self.write(path, length, &[])?;
            }
            return Ok(());
        }
        // Shorter: the entry first, then the clusters past the new end.
        let (dir, mut entry) = self.locate(path)?;
        let cluster_bytes = u64::from(self.layout.cluster_bytes());
        let keep = length.div_ceil(cluster_bytes) as u32;
        let first = entry.first_cluster;
        let (date, time) = self.now();
        entry.raw[28..32].copy_from_slice(&(length as u32).to_le_bytes());
        entry.raw[22..24].copy_from_slice(&time.to_le_bytes());
        entry.raw[24..26].copy_from_slice(&date.to_le_bytes());
        entry.raw[11] |= ATTR_ARCHIVE;
        if keep == 0 {
            set_cluster(&mut entry.raw, 0);
        }
        self.rewrite(dir, &entry)?;
        if first != 0 {
            if keep == 0 {
                self.free_chain(first)?;
            } else {
                let last = self.nth_cluster(first, keep - 1)?;
                if let Some(rest) = self.next(last)? {
                    let end = self.layout.kind.end_mark();
                    self.fat_set(last, end)?;
                    self.free_chain(rest)?;
                }
            }
        }
        self.walked = None;
        self.finish()
    }

    /// Marks a file or directory changed now.
    pub fn touch(&mut self, path: &str) -> Result<(), Error> {
        let (dir, mut entry) = self.locate(path)?;
        let (date, time) = self.now();
        entry.raw[22..24].copy_from_slice(&time.to_le_bytes());
        entry.raw[24..26].copy_from_slice(&date.to_le_bytes());
        self.rewrite(dir, &entry)?;
        self.finish()
    }

    /// Makes an empty directory.
    pub fn make_directory(&mut self, path: &str) -> Result<(), Error> {
        let (parent, wanted) = Self::split(path);
        let dir = self.dir_at(parent)?;
        match self.locate(path) {
            Ok(_) => return Err(Error::Exists),
            Err(Error::NotFound) => {}
            Err(error) => return Err(error),
        }
        if !name::valid_long(wanted) {
            return Err(Error::Name);
        }
        let cluster = self.extend(0, 1, true)?;
        // "." and "..": itself, and its parent (0 for the root).
        let parent_cluster = match dir {
            Dir::Root => 0,
            Dir::Chain(c) if c == self.layout.root_cluster && self.layout.kind == Kind::Fat32 => 0,
            Dir::Chain(c) => c,
        };
        let mut dots = [0u8; 64];
        let mut dot = self.new_raw(ATTR_DIRECTORY, cluster, 0);
        dot[..11].copy_from_slice(b".          ");
        let mut dotdot = self.new_raw(ATTR_DIRECTORY, parent_cluster, 0);
        dotdot[..11].copy_from_slice(b"..         ");
        dots[..32].copy_from_slice(&dot);
        dots[32..].copy_from_slice(&dotdot);
        let at = self.layout.cluster_sector(cluster);
        let mut first = vec![0u8; self.layout.sector_size as usize];
        first[..64].copy_from_slice(&dots);
        self.write_sectors(at, &first)?;
        self.write_fat()?;
        let raw = self.new_raw(ATTR_DIRECTORY, cluster, 0);
        if let Err(error) = self.add_name(dir, wanted, &raw) {
            self.free_chain(cluster)?;
            self.finish()?;
            return Err(error);
        }
        self.finish()
    }

    /// Removes a file, or a directory with nothing in it.
    pub fn remove(&mut self, path: &str) -> Result<(), Error> {
        let (dir, entry) = self.locate(path)?;
        if entry.directory && !self.entries(self.dir_of(&entry))?.is_empty() {
            return Err(Error::NotEmpty);
        }
        self.remove_name(dir, &entry)?;
        if entry.first_cluster != 0 {
            self.free_chain(entry.first_cluster)?;
        }
        self.finish()
    }

    /// Gives what `from` names the path `to` instead. `to` must name
    /// nothing (but `from` itself, in another case), in a directory that
    /// is there, and not be inside `from`.
    pub fn rename(&mut self, from: &str, to: &str) -> Result<(), Error> {
        let (from_dir, entry) = self.locate(from)?;
        let (to_parent, wanted) = Self::split(to);
        let to_dir = self.dir_at(to_parent)?;
        match self.locate(to) {
            Ok((dir, other)) if dir == from_dir && other.slot == entry.slot => {}
            Ok(_) => return Err(Error::Exists),
            Err(Error::NotFound) => {}
            Err(error) => return Err(error),
        }
        if !name::valid_long(wanted) {
            return Err(Error::Name);
        }
        if entry.directory {
            // Not into itself: no directory on the way to `to` is it.
            let mut path = to_parent;
            loop {
                let here = self.dir_at(path)?;
                if here == Dir::Chain(entry.first_cluster) {
                    return Err(Error::IntoItself);
                }
                if path.is_empty() {
                    break;
                }
                path = Self::split(path).0;
            }
        }
        // The new name first, then the old one gone: a cut between leaves
        // two names for one file, which fsck mends, not none.
        let raw = entry.raw;
        if from_dir == to_dir {
            // Its old slots must not be taken for the new name.
            self.remove_name(from_dir, &entry)?;
            if let Err(error) = self.add_name(to_dir, wanted, &raw) {
                // Put the old name back.
                let (bytes, clusters) = self.dir_bytes(from_dir)?;
                let mut slots = bytes[entry.first_slot * 32..(entry.slot + 1) * 32].to_vec();
                let short = entry.short;
                let count = slots.len() / 32;
                for (n, slot) in slots.chunks_mut(32).enumerate() {
                    slot[0] = if n + 1 == count { if short[0] == DELETED { 0x05 } else { short[0] } } else { original_first_byte(n, count) };
                }
                self.write_slots(from_dir, &clusters, entry.first_slot, &slots)?;
                self.finish()?;
                return Err(error);
            }
        } else {
            self.add_name(to_dir, wanted, &raw)?;
            self.remove_name(from_dir, &entry)?;
            if entry.directory && entry.first_cluster != 0 {
                // Its ".." is its new parent now.
                let parent_cluster = match to_dir {
                    Dir::Root => 0,
                    Dir::Chain(c) if self.layout.kind == Kind::Fat32 && c == self.layout.root_cluster => 0,
                    Dir::Chain(c) => c,
                };
                let moved = Dir::Chain(entry.first_cluster);
                let (bytes, clusters) = self.dir_bytes(moved)?;
                if bytes.len() >= 64 && &bytes[32..34] == b".." {
                    let mut dotdot = [0u8; 32];
                    dotdot.copy_from_slice(&bytes[32..64]);
                    set_cluster(&mut dotdot, parent_cluster);
                    self.write_slots(moved, &clusters, 1, &dotdot)?;
                }
            }
        }
        self.finish()
    }
}

/// The first byte of a long-name entry: its order, the last (first
/// written) marked 0x40.
fn original_first_byte(n: usize, count: usize) -> u8 {
    let long_entries = count - 1;
    let order = (long_entries - n) as u8;
    if n == 0 { order | 0x40 } else { order }
}

fn set_cluster(e: &mut [u8; 32], cluster: u32) {
    e[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
    e[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
}

/// The entries in a directory's bytes.
fn parse_entries(bytes: &[u8]) -> Vec<Entry> {
    let mut entries = Vec::new();
    // A long name being read: its units, its checksum, the order next
    // expected, and its first slot.
    let mut long: Option<(Vec<u16>, u8, u8, usize)> = None;
    for (slot, e) in bytes.chunks_exact(32).enumerate() {
        if e[0] == 0 {
            break;
        }
        if e[0] == DELETED {
            long = None;
            continue;
        }
        let attributes = e[11];
        if attributes & 0x3F == ATTR_LONG {
            let order = e[0] & 0x1F;
            let sum = e[13];
            let mut units = [0u16; 13];
            for (k, &place) in [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30].iter().enumerate() {
                units[k] = u16::from_le_bytes([e[place], e[place + 1]]);
            }
            if e[0] & 0x40 != 0 {
                if order == 0 {
                    long = None;
                    continue;
                }
                let mut all = vec![0xFFFFu16; order as usize * 13];
                all[(order as usize - 1) * 13..order as usize * 13].copy_from_slice(&units);
                long = Some((all, sum, order, slot));
            } else {
                match long.as_mut() {
                    Some((all, s, expected, _)) if *s == sum && order + 1 == *expected && order >= 1 => {
                        all[(order as usize - 1) * 13..order as usize * 13].copy_from_slice(&units);
                        *expected = order;
                    }
                    _ => long = None,
                }
            }
            continue;
        }
        let mut raw = [0u8; 32];
        raw.copy_from_slice(e);
        let mut short = [0u8; 11];
        short.copy_from_slice(&e[..11]);
        let taken = long.take();
        if attributes & ATTR_VOLUME != 0 || e[0] == b'.' {
            continue;
        }
        let (name, first_slot) = match taken {
            Some((units, sum, 1, first)) if sum == name::checksum(&short) => {
                let end = units.iter().position(|&u| u == 0 || u == 0xFFFF).unwrap_or(units.len());
                (name::from_utf16(&units[..end]), first)
            }
            _ => (name::short_text(&short, e[12]), slot),
        };
        let cluster = u32::from(u16::from_le_bytes([e[20], e[21]])) << 16 | u32::from(u16::from_le_bytes([e[26], e[27]]));
        entries.push(Entry {
            name,
            directory: attributes & ATTR_DIRECTORY != 0,
            size: u32::from_le_bytes([e[28], e[29], e[30], e[31]]),
            first_cluster: cluster,
            date: u16::from_le_bytes([e[24], e[25]]),
            time: u16::from_le_bytes([e[22], e[23]]),
            read_only: attributes & ATTR_READ_ONLY != 0,
            short,
            raw,
            first_slot,
            slot,
        });
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boot::format;
    use crate::device::MemDisk;

    fn clock() -> u64 {
        // 2024-02-29 12:34:56 UTC.
        1_709_210_096 * 1_000_000_000
    }

    fn volume(sectors: u64, kind: Kind) -> Volume<MemDisk> {
        let mut disk = MemDisk::new(sectors);
        format(&mut disk, Some(kind), 0x1234, "TEST").unwrap();
        let mut volume = Volume::mount(disk).unwrap();
        volume.set_clock(clock);
        volume
    }

    fn kinds() -> [Volume<MemDisk>; 3] {
        [volume(4000, Kind::Fat12), volume(40_000, Kind::Fat16), volume(140_000, Kind::Fat32)]
    }

    fn names(volume: &mut Volume<MemDisk>, path: &str) -> Vec<String> {
        let mut names: Vec<String> = volume.list(path).unwrap().into_iter().map(|e| e.name).collect();
        names.sort();
        names
    }

    fn contents(volume: &mut Volume<MemDisk>, path: &str) -> Vec<u8> {
        let size = volume.find(path).unwrap().size as usize;
        let mut out = vec![0u8; size + 10];
        let n = volume.read(path, 0, &mut out).unwrap();
        out.truncate(n);
        out
    }

    #[test]
    fn long_names_of_64_to_255_units_are_made_read_moved_and_removed() {
        for mut v in kinds() {
            v.make_directory("d").unwrap();
            for (n, unit) in [(64, "a"), (65, "b"), (200, "c"), (255, "d"), (255, "é")] {
                let name = unit.repeat(n);
                assert_eq!(name.encode_utf16().count(), n);
                v.write(&name, 0, name.as_bytes()).unwrap();
                assert!(names(&mut v, "").contains(&name), "{n} {unit}");
                assert_eq!(contents(&mut v, &name), name.as_bytes());
                // In other letters (FAT: ASCII ones), and moved into a directory under
                // another long name.
                assert_eq!(v.find(&name.to_ascii_uppercase()).unwrap().size as usize, name.len());
                let moved = format!("d/{}", "z".repeat(n));
                v.rename(&name, &moved).unwrap();
                assert_eq!(contents(&mut v, &moved), name.as_bytes());
                v.remove(&moved).unwrap();
                assert!(names(&mut v, "d").is_empty());
            }
            // 256 units: no FAT name holds them.
            assert_eq!(v.write(&"e".repeat(256), 0, b"x"), Err(Error::Name));
            // What was used is free again.
            let mut again = Volume::mount(v.into_device()).unwrap();
            assert_eq!(names(&mut again, ""), ["d"]);
        }
    }

    #[test]
    fn names_are_one_name_in_any_case_as_windows_has_them() {
        for mut v in kinds() {
            v.write("Ä.TXT", 0, b"umlaut").unwrap();
            // The same name, in small letters past ASCII: the same file.
            assert_eq!(contents(&mut v, "ä.txt"), b"umlaut");
            v.write("ä.txt", 6, b"!").unwrap();
            assert_eq!(names(&mut v, ""), ["Ä.TXT"], "one file, not two");
            assert_eq!(v.make_directory("ä.TXT"), Err(Error::Exists));
            // Greek and Cyrillic.
            v.make_directory("Ωμέγα").unwrap();
            v.write("ΩΜΈΓΑ/привет", 0, b"hi").unwrap();
            assert_eq!(contents(&mut v, "ωμέγα/ПРИВЕТ"), b"hi");
            assert_eq!(v.make_directory("ΩΜΈΓΑ"), Err(Error::Exists));
            // ß has no capital of one unit: not SS.
            v.write("straße", 0, b"1").unwrap();
            v.write("STRASSE", 0, b"2").unwrap();
            assert_eq!(contents(&mut v, "STRAßE"), b"1");
            // A rename that changes only the case keeps the file, as the
            // new name.
            v.rename("Ä.TXT", "ä.txt").unwrap();
            assert_eq!(names(&mut v, "").iter().filter(|n| same_name(n, "ä.txt")).count(), 1);
            assert!(names(&mut v, "").contains(&String::from("ä.txt")));
            assert_eq!(contents(&mut v, "Ä.txt"), b"umlaut!");
            // Onto another file of that name in other letters: Exists.
            v.write("other", 0, b"o").unwrap();
            assert_eq!(v.rename("other", "Ä.TXT"), Err(Error::Exists));
            let mut again = Volume::mount(v.into_device()).unwrap();
            assert_eq!(contents(&mut again, "ä.TXT"), b"umlaut!");
        }
    }

    #[test]
    fn short_names_past_ascii_are_windows_own() {
        for mut v in kinds() {
            let root = v.root();
            v.write("äpfel.txt", 0, b"apples").unwrap();
            v.write("Readme.Txt", 0, b"r").unwrap();
            v.write("ölgemälde schön.jpeg", 0, b"oil").unwrap();
            v.write("Ψ.txt", 0, b"psi").unwrap();
            let shorts: Vec<([u8; 11], String)> = v.entries(root).unwrap().into_iter().map(|e| (e.short, e.name)).collect();
            let short_of = |name: &str| shorts.iter().find(|(_, n)| n == name).unwrap().0;
            // Unique and 8.3 in capitals: itself, with no "~1".
            assert_eq!(&short_of("äpfel.txt"), b"\x8EPFEL   TXT");
            assert_eq!(&short_of("Readme.Txt"), b"README  TXT");
            // Longer: cut, numbered, still in 437.
            assert_eq!(&short_of("ölgemälde schön.jpeg"), b"\x99LGEM\x8E~1JPE");
            // Not in 437: an underscore, numbered.
            assert_eq!(&short_of("Ψ.txt"), b"_~1     TXT");
            // The long names are read, as before.
            assert_eq!(contents(&mut v, "ÄPFEL.TXT"), b"apples");
        }
    }

    fn same_name(a: &str, b: &str) -> bool {
        name::same(a, b)
    }

    #[test]
    fn dates() {
        assert_eq!(fat_to_unix(unix_to_fat(1_709_210_096).0, unix_to_fat(1_709_210_096).1), 1_709_210_096);
        assert_eq!(unix_to_fat(315_532_800), (1 << 5 | 1, 0)); // 1980-01-01
        assert_eq!(unix_to_fat(0), (1 << 5 | 1, 0));
        let (date, time) = unix_to_fat(1_709_210_096);
        assert_eq!((date >> 9, (date >> 5) & 15, date & 31), (44, 2, 29));
        assert_eq!((time >> 11, (time >> 5) & 63, (time & 31) * 2), (12, 34, 56));
    }

    #[test]
    fn files_written_and_read() {
        for mut v in kinds() {
            let kind = v.kind();
            assert_eq!(v.write("hello.txt", 0, b"hello").unwrap(), 5, "{kind:?}");
            assert_eq!(contents(&mut v, "hello.txt"), b"hello");
            assert_eq!(contents(&mut v, "HELLO.TXT"), b"hello", "any case");
            // Past the end: zeros between.
            let cluster = v.cluster_bytes() as u64;
            v.write("hello.txt", cluster * 2 + 3, b"far").unwrap();
            let all = contents(&mut v, "hello.txt");
            assert_eq!(all.len() as u64, cluster * 2 + 6);
            assert!(all[5..all.len() - 3].iter().all(|&b| b == 0));
            assert_eq!(&all[all.len() - 3..], b"far");
            // Over the middle, across clusters.
            let big: Vec<u8> = (0..cluster as usize * 3).map(|n| (n * 7 % 251) as u8).collect();
            v.write("big", 0, &big).unwrap();
            v.write("big", cluster - 2, b"XXXX").unwrap();
            let mut want = big.clone();
            want[cluster as usize - 2..cluster as usize + 2].copy_from_slice(b"XXXX");
            assert_eq!(contents(&mut v, "big"), want);
            let mut part = [0u8; 10];
            assert_eq!(v.read("big", cluster - 5, &mut part).unwrap(), 10);
            assert_eq!(&part[..], &want[cluster as usize - 5..cluster as usize + 5]);
            assert_eq!(v.read("big", 1 << 30, &mut part).unwrap(), 0);
            assert_eq!(names(&mut v, ""), ["big", "hello.txt"]);
        }
    }

    #[test]
    fn long_and_short_names() {
        for mut v in kinds() {
            v.write("Read Me.txt", 0, b"1").unwrap();
            v.write("Read Me Too.txt", 0, b"2").unwrap();
            v.write("README.TXT", 0, b"3").unwrap();
            v.write("ünïcødé and a very long name indeed, past thirteen characters.data", 0, b"4").unwrap();
            assert_eq!(
                names(&mut v, ""),
                ["README.TXT", "Read Me Too.txt", "Read Me.txt", "ünïcødé and a very long name indeed, past thirteen characters.data"]
            );
            let shorts: Vec<[u8; 11]> = v.list("").unwrap().iter().map(|e| e.short).collect();
            assert!(shorts.contains(b"README~1TXT") && shorts.contains(b"README~2TXT") && shorts.contains(b"README  TXT"));
            assert_eq!(contents(&mut v, "read me too.TXT"), b"2");
            assert_eq!(v.write("a/b", 0, b"x"), Err(Error::NotFound));
            assert_eq!(v.write("bad:name", 0, b"x"), Err(Error::Name));
            assert_eq!(v.write("dot.", 0, b"x"), Err(Error::Name));
        }
    }

    #[test]
    fn directories() {
        for mut v in kinds() {
            v.make_directory("dir").unwrap();
            v.make_directory("dir/sub").unwrap();
            assert_eq!(v.make_directory("DIR"), Err(Error::Exists));
            v.write("dir/sub/file", 0, b"deep").unwrap();
            assert_eq!(contents(&mut v, "dir/sub/file"), b"deep");
            assert_eq!(names(&mut v, "dir"), ["sub"]);
            assert_eq!(v.remove("dir"), Err(Error::NotEmpty));
            assert_eq!(v.list("dir/sub/file").unwrap_err(), Error::NotDirectory);
            assert_eq!(v.read("dir", 0, &mut [0; 4]), Err(Error::IsDirectory));
            // Many names: the directory grows past its first cluster.
            for n in 0..200 {
                v.write(&format!("dir/a file with a long name {n}"), 0, &[n as u8]).unwrap();
            }
            assert_eq!(v.list("dir").unwrap().len(), 201);
            assert_eq!(contents(&mut v, "dir/a file with a long name 150"), [150]);
            for n in 0..200 {
                v.remove(&format!("dir/a file with a long name {n}")).unwrap();
            }
            v.remove("dir/sub/file").unwrap();
            v.remove("dir/sub").unwrap();
            v.remove("dir").unwrap();
            assert!(names(&mut v, "").is_empty());
        }
    }

    #[test]
    fn space_is_given_back() {
        for mut v in kinds() {
            let free = v.free_clusters().unwrap();
            let data = vec![7u8; v.cluster_bytes() as usize * 5 + 1];
            v.write("f", 0, &data).unwrap();
            v.make_directory("d").unwrap();
            assert_eq!(v.free_clusters().unwrap(), free - 7);
            v.truncate("f", 10).unwrap();
            assert_eq!(v.free_clusters().unwrap(), free - 2);
            assert_eq!(contents(&mut v, "f"), &data[..10]);
            v.truncate("f", 0).unwrap();
            assert_eq!(v.find("f").unwrap().first_cluster, 0);
            v.truncate("f", 3).unwrap();
            assert_eq!(contents(&mut v, "f"), [0, 0, 0]);
            v.remove("f").unwrap();
            v.remove("d").unwrap();
            assert_eq!(v.free_clusters().unwrap(), free);
            // Counted from the table again, the same.
            let disk = v.into_device();
            let mut again = Volume::mount(disk).unwrap();
            again.free = None;
            assert_eq!(again.free_clusters().unwrap(), free);
        }
    }

    #[test]
    fn full() {
        let mut v = volume(4000, Kind::Fat12);
        let free = v.free_clusters().unwrap();
        let too_big = vec![1u8; (free as usize + 1) * v.cluster_bytes() as usize];
        assert_eq!(v.write("huge", 0, &too_big), Err(Error::Full));
        assert_eq!(v.free_clusters().unwrap(), free, "nothing kept of it");
        assert!(v.find("huge").is_err());
        // FAT12's root holds 512 entries, and no more: the label is one.
        let mut made = 0;
        while v.write(&format!("F{made}"), 0, b"").is_ok() {
            made += 1;
        }
        assert_eq!(made, 511);
        assert_eq!(v.make_directory("one more"), Err(Error::Full));
    }

    #[test]
    fn renames() {
        for mut v in kinds() {
            v.write("a.txt", 0, b"A").unwrap();
            v.make_directory("d").unwrap();
            v.make_directory("d/e").unwrap();
            v.write("d/e/inner", 0, b"I").unwrap();
            v.rename("a.txt", "A Longer Name.txt").unwrap();
            assert_eq!(contents(&mut v, "a longer name.txt"), b"A");
            v.rename("A Longer Name.txt", "d/moved").unwrap();
            assert_eq!(contents(&mut v, "d/moved"), b"A");
            assert_eq!(names(&mut v, ""), ["d"]);
            v.rename("d/moved", "d/MOVED").unwrap();
            assert_eq!(names(&mut v, "d"), ["MOVED", "e"]);
            assert_eq!(v.rename("d/MOVED", "d/e"), Err(Error::Exists));
            assert_eq!(v.rename("d", "d/e/d"), Err(Error::IntoItself));
            // A directory moved: its ".." follows.
            v.rename("d/e", "e").unwrap();
            assert_eq!(contents(&mut v, "e/inner"), b"I");
            let e = v.find("e").unwrap();
            let (bytes, _) = v.dir_bytes(Dir::Chain(e.first_cluster)).unwrap();
            assert_eq!(u16::from_le_bytes([bytes[32 + 26], bytes[32 + 27]]), 0, "the root is 0");
            v.rename("e", "d/e2").unwrap();
            let d = v.find("d").unwrap().first_cluster;
            let e = v.find("d/e2").unwrap();
            let (bytes, _) = v.dir_bytes(Dir::Chain(e.first_cluster)).unwrap();
            assert_eq!(u32::from(u16::from_le_bytes([bytes[32 + 26], bytes[32 + 27]])), d & 0xFFFF);
        }
    }

    #[test]
    fn times_and_touch() {
        let mut v = volume(4000, Kind::Fat12);
        v.write("t", 0, b"x").unwrap();
        assert_eq!(v.find("t").unwrap().modified(), 1_709_210_096);
        v.set_clock(|| 1_709_300_000 * 1_000_000_000);
        v.touch("t").unwrap();
        assert_eq!(v.find("t").unwrap().modified(), 1_709_300_000);
        assert_eq!(v.touch("nothing"), Err(Error::NotFound));
    }

    #[test]
    fn case_flags_when_asked_for_and_long_names_otherwise() {
        for flags in [false, true] {
            let mut v = volume(40_000, Kind::Fat16);
            v.set_case_flags(flags);
            v.make_directory("kernel").unwrap();
            v.write("kernel/kernel.elf", 0, b"elf").unwrap();
            v.write("kernel/kernel.elf.sig", 0, b"sig").unwrap();
            v.write("kernel/Mixed.txt", 0, b"mixed").unwrap();
            assert_eq!(names(&mut v, "kernel"), ["Mixed.txt", "kernel.elf", "kernel.elf.sig"]);
            assert_eq!(contents(&mut v, "KERNEL/KERNEL.ELF"), b"elf");
            let elf = v.find("kernel/kernel.elf").unwrap();
            // A long name takes the slot before the short one.
            assert_eq!(elf.first_slot == elf.slot, flags, "case flags {flags}");
            assert_eq!(elf.raw[12], if flags { 0x18 } else { 0 });
            assert_eq!(v.find("kernel").unwrap().raw[12], if flags { 0x08 } else { 0 });
            let sig = v.find("kernel/kernel.elf.sig").unwrap();
            assert!(sig.first_slot < sig.slot, "kernel.elf.sig is no short name either way");
            // A rename to a name in capitals drops the flags.
            v.rename("kernel/kernel.elf", "kernel/KERNEL.ELF").unwrap();
            assert_eq!(v.find("kernel/kernel.elf").unwrap().raw[12], 0);
            assert_eq!(names(&mut v, "kernel"), ["KERNEL.ELF", "Mixed.txt", "kernel.elf.sig"]);
        }
    }

    #[test]
    fn a_power_cut_leaves_no_file_with_wrong_data() {
        // At every point a write can stop, the file afterwards is either
        // not there, or there with its old or new contents and size.
        for cut in 0..40 {
            let mut v = volume(4000, Kind::Fat12);
            v.write("keep", 0, b"old contents").unwrap();
            let mut disk = v.into_device();
            disk.writes_left = Some(cut);
            let mut v = Volume::mount(disk).unwrap();
            let _ = v.write("keep", 0, &vec![b'n'; 3000]);
            let _ = v.write("new", 0, &vec![b'm'; 3000]);
            let mut disk = v.into_device();
            disk.writes_left = None;
            let mut v = Volume::mount(disk).unwrap();
            let keep = contents(&mut v, "keep");
            assert!(keep == b"old contents" || keep == vec![b'n'; 3000] || (keep.len() == 12 && keep.iter().all(|&b| b == b'n')), "cut {cut}: {keep:?}");
            if let Ok(entry) = v.find("new") {
                assert!(entry.size == 3000 && contents(&mut v, "new") == vec![b'm'; 3000], "cut {cut}");
            }
        }
    }

    #[test]
    fn a_file_whose_first_cluster_is_outside_the_volume_is_corrupt_not_a_panic() {
        // fat-fuzz-1: a directory entry's first cluster of 0 or 1 (with a
        // size) underflowed `cluster_sector`; one past the last cluster
        // read outside the data area.
        for bad in [0u16, 1, 0xFF0] {
            let mut v = volume(4000, Kind::Fat12);
            v.write("A", 0, b"0123456789").unwrap();
            let root = v.layout.root_start as usize * SECTOR;
            let mut disk = v.into_device();
            let at = (0..16).map(|n| root + n * 32).find(|&at| &disk.bytes[at..at + 11] == b"A          ").expect("its entry");
            disk.bytes[at + 26..at + 28].copy_from_slice(&bad.to_le_bytes());
            let mut v = Volume::mount(disk).unwrap();
            let mut out = [0u8; 10];
            assert!(matches!(v.read("A", 0, &mut out), Err(Error::Corrupt(_))), "first cluster {bad}");
            assert!(matches!(v.write("A", 2, b"xy"), Err(Error::Corrupt(_))), "first cluster {bad}");
        }
    }
}
