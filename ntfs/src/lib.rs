//! Windows' NTFS (TheTaaJ J119): the file system of Windows' own disks,
//! and of the sticks and external disks people carry from it. Read, and
//! since ntfs-2 written in part (`write.rs`, `create.rs`): files changed
//! in place, grown and shrunk, made and removed in a directory there.
//!
//! NTFS keeps everything in files - its table of files ($MFT) too - and
//! everything about a file in **attributes** of a 1 KiB record in that
//! table: its names ($FILE_NAME, one per link), its times
//! ($STANDARD_INFORMATION), its bytes ($DATA: in the record itself
//! (resident), or in runs of clusters (non-resident)), a directory's
//! index ($INDEX_ROOT, $INDEX_ALLOCATION). What is read here:
//!
//! - **the boot sector**: sector and cluster sizes, where $MFT is, how
//!   big its records and index blocks are;
//! - **records** (`record.rs`), each checked by its update sequence (the
//!   last two bytes of each 512-byte stride, saved aside, so that a write
//!   cut in the middle shows); their attributes, and those an attribute
//!   list puts in other records;
//! - **a file's bytes** (`data.rs`): run lists, sparse runs (zeros),
//!   what is past the initialized size (zeros), and LZNT1-compressed
//!   units, decompressed with every length and offset checked;
//! - **directories** (`index.rs`): the B+ tree of an index root and its
//!   index blocks (each with its own update sequence), in order for a
//!   listing; for a lookup, down the tree comparing names as NTFS does,
//!   through the volume's own $UpCase table. DOS 8.3 names are hidden;
//!   a file's other names are its hard links;
//! - **times** and attributes from $STANDARD_INFORMATION;
//! - **links**: Windows' symbolic links and junctions (reparse points) and
//!   ntfs-3g's Interix ones, shown as links where the target is a plain
//!   relative path; any other reparse point is listed, and opening it is
//!   an error that says so.
//!
//! What is refused, with the reason: a volume Windows left hibernated, or
//! shut down with fast startup (hiberfil.sys says so) - what the disk
//! holds is not what Windows last wrote; one whose log ($LogFile) holds
//! changes not yet replayed. A volume only marked dirty (chkdsk wanted)
//! is read, and says so. Encrypted files are listed; opening one is an
//! error. Every size, offset and count read from the disk is checked
//! before it is used: damage is an error that says what, never a panic,
//! never an allocation bigger than the volume could need.
//!
//! Written only when the volume is clean (not marked dirty) and its log
//! empty: no log records are written, and the writes go in an order a
//! cut leaves mountable (see `write.rs`).
//!
//! Core and alloc only, no unsafe: the same code serves TheTaaJ's /mnt
//! (fileserver's NtfsStore) and runs on the host (`examples/ntfstool.rs`,
//! `tools/ntfs-check.sh`).

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod create;
mod data;
mod index;
mod lznt1;
mod record;
mod tree;
mod write;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

pub use index::Entry;
pub use lznt1::decompress_chunk;
pub use tree::Shape;
use record::{Attribute, Record};

/// Where a volume's bytes come from.
pub trait Device {
    fn size(&self) -> u64;
    /// `out.len()` bytes from byte `offset`.
    fn read(&mut self, offset: u64, out: &mut [u8]) -> Result<(), DeviceError>;
    /// `data` written at byte `offset` (ntfs-2). A device that cannot be
    /// written keeps this: every write refused.
    fn write(&mut self, _offset: u64, _data: &[u8]) -> Result<(), DeviceError> {
        Err(DeviceError("the device is read-only"))
    }
    /// Everything written so far on the medium, before what is written
    /// next.
    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceError(pub &'static str);

impl fmt::Display for DeviceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// A volume in memory, for tests and tools.
pub struct MemDevice(pub Vec<u8>);

impl Device for MemDevice {
    fn size(&self) -> u64 {
        self.0.len() as u64
    }

    fn read(&mut self, offset: u64, out: &mut [u8]) -> Result<(), DeviceError> {
        let start = usize::try_from(offset).map_err(|_| DeviceError("read past the end"))?;
        let part = start.checked_add(out.len()).and_then(|end| self.0.get(start..end)).ok_or(DeviceError("read past the end"))?;
        out.copy_from_slice(part);
        Ok(())
    }

    fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), DeviceError> {
        let start = usize::try_from(offset).map_err(|_| DeviceError("write past the end"))?;
        let part = start.checked_add(data.len()).and_then(|end| self.0.get_mut(start..end)).ok_or(DeviceError("write past the end"))?;
        part.copy_from_slice(data);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    NotFound,
    NotDirectory,
    IsDirectory,
    /// Not a link (asked for its target).
    NotLink,
    /// A name no NTFS directory can hold.
    Name,
    Device(DeviceError),
    /// No NTFS volume here.
    NotNtfs(&'static str),
    /// Something this crate does not read, by what it is: an encrypted
    /// file, a reparse point that is not a plain link, a version.
    Unsupported(&'static str),
    /// Windows is hibernated on it, or was shut down with fast startup:
    /// what the disk holds is not what Windows last wrote.
    Hibernated,
    /// Its log holds changes not yet replayed: Windows was not shut down
    /// cleanly.
    Unclean,
    /// What is on the disk makes no sense.
    Corrupt(&'static str),
    /// A record or index block whose update sequence does not hold (a
    /// write cut in the middle, or damage): what, and at which byte of
    /// the volume.
    Torn(&'static str, u64),
    /// Nothing is written to this volume: why (ntfs-2).
    ReadOnly(&'static str),
    /// A change this crate does not make, by what it is about: refused,
    /// and nothing written.
    NotWritten(&'static str),
    /// No free clusters, or no free record, for it.
    Full,
    /// A name that is there already (in any case).
    Exists,
    /// A directory with names in it, asked to be removed.
    NotEmpty,
    /// A directory asked to move into itself.
    IntoItself,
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
            Error::NotDirectory => f.write_str("not a directory"),
            Error::IsDirectory => f.write_str("is a directory"),
            Error::NotLink => f.write_str("not a link"),
            Error::Name => f.write_str("a name NTFS cannot have"),
            Error::Device(error) => write!(f, "device: {error}"),
            Error::NotNtfs(why) => write!(f, "not an NTFS volume: {why}"),
            Error::Unsupported(what) => write!(f, "{what}: not read here"),
            Error::Hibernated => f.write_str("Windows is hibernated on it, or was shut down with fast startup: start Windows and shut it down fully"),
            Error::Unclean => f.write_str("Windows was not shut down cleanly: its log holds changes not yet made; start Windows, or run chkdsk"),
            Error::Corrupt(what) => write!(f, "damaged: {what}"),
            Error::Torn(what, at) => write!(f, "damaged: {what} at byte {at} is not whole (its update sequence fails)"),
            Error::ReadOnly(why) => write!(f, "not written: {why}"),
            Error::NotWritten(what) => write!(f, "{what}: not written here"),
            Error::Full => f.write_str("no free space"),
            Error::Exists => f.write_str("already exists"),
            Error::NotEmpty => f.write_str("not empty"),
            Error::IntoItself => f.write_str("a directory cannot move into itself"),
        }
    }
}

// ---- the system's files, by record number ---------------------------------

const MFT: u64 = 0;
const LOGFILE: u64 = 2;
const VOLUME: u64 = 3;
/// The root directory's record.
pub const ROOT: u64 = 5;
const BITMAP: u64 = 6;
const UPCASE: u64 = 10;
/// Records below this are the system's (and reserved): not listed.
const FIRST_USER: u64 = 16;

// ---- attribute types --------------------------------------------------------

const AT_STANDARD_INFORMATION: u32 = 0x10;
const AT_ATTRIBUTE_LIST: u32 = 0x20;
const AT_FILE_NAME: u32 = 0x30;
const AT_VOLUME_NAME: u32 = 0x60;
const AT_VOLUME_INFORMATION: u32 = 0x70;
const AT_DATA: u32 = 0x80;
const AT_INDEX_ROOT: u32 = 0x90;
const AT_INDEX_ALLOCATION: u32 = 0xA0;
const AT_BITMAP: u32 = 0xB0;
const AT_REPARSE_POINT: u32 = 0xC0;

// File attributes ($STANDARD_INFORMATION, $FILE_NAME).
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x0004;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
const FILE_ATTRIBUTE_COMPRESSED: u32 = 0x0800;
const FILE_ATTRIBUTE_ENCRYPTED: u32 = 0x4000;
/// $VOLUME_INFORMATION's flag: chkdsk wanted.
const VOLUME_DIRTY: u16 = 0x0001;

/// The largest record or index block this reads (NTFS's are 1 and 4 KiB).
const RECORD_MAX: usize = 64 << 10;
/// The largest cluster (2 MiB, Windows' largest).
const CLUSTER_MAX: u64 = 2 << 20;

pub(crate) fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

pub(crate) fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

pub(crate) fn u64_at(b: &[u8], at: usize) -> u64 {
    let mut x = [0u8; 8];
    x.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(x)
}

/// A file reference's record number (its low 48 bits).
pub(crate) fn record_of(reference: u64) -> u64 {
    reference & 0xFFFF_FFFF_FFFF
}

/// NTFS's time - 100-nanosecond steps since 1601 - as nanoseconds since
/// 1970 (0 for a time before it).
pub fn time_ns(ntfs: u64) -> u64 {
    const EPOCH: u64 = 116_444_736_000_000_000;
    ntfs.saturating_sub(EPOCH).saturating_mul(100)
}

/// What a name is, as listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Directory,
    /// A link with a plain relative target (`read_link`).
    Symlink,
    /// A reparse point that is not a plain link: opening it is
    /// Unsupported.
    Reparse,
}

/// What a file's records say of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stat {
    pub record: u64,
    pub kind: Kind,
    /// Bytes of its unnamed $DATA (0 for a directory).
    pub size: u64,
    /// Its names that are not DOS 8.3 names: its hard links.
    pub links: u16,
    /// Nanoseconds since 1970.
    pub created: u64,
    pub modified: u64,
    /// When its record last changed.
    pub changed: u64,
    pub accessed: u64,
    /// Windows' file attributes (read-only, hidden, system, ...).
    pub attributes: u32,
    pub compressed: bool,
    pub sparse: bool,
    pub encrypted: bool,
}

/// A mounted NTFS volume.
pub struct Ntfs<D: Device> {
    device: D,
    cluster_shift: u32,
    clusters: u64,
    record_size: usize,
    index_block_size: usize,
    serial: u64,
    label: String,
    dirty: bool,
    version: (u8, u8),
    /// $MFT's own runs: (first vcn, clusters, lcn or None for sparse).
    mft_runs: Vec<data::Run>,
    /// $UpCase: each UTF-16 unit's capital.
    upcase: Vec<u16>,
    /// The last compression unit decompressed: (record, unit, bytes).
    unit_cache: Option<(u64, u64, Vec<u8>)>,
    /// Marked dirty when mounted: nothing is written (ntfs-2).
    dirty_at_mount: bool,
    /// Where times come from, if anywhere.
    clock: Option<fn() -> u64>,
}

impl<D: Device> Ntfs<D> {
    /// The NTFS volume on `device`, checked as far as a mount can - and
    /// refused if Windows is hibernated on it or its log is not clean.
    pub fn mount(mut device: D) -> Result<Ntfs<D>, Error> {
        if device.size() < 512 {
            return Err(Error::NotNtfs("the device is too small for a boot sector"));
        }
        let mut boot = [0u8; 512];
        device.read(0, &mut boot)?;
        if &boot[3..11] != b"NTFS    " {
            return Err(Error::NotNtfs("no NTFS boot sector"));
        }
        if boot[510..512] != [0x55, 0xAA] {
            return Err(Error::Corrupt("the boot sector has no signature"));
        }
        let sector = u64::from(u16_at(&boot, 0x0B));
        if !sector.is_power_of_two() || !(256..=4096).contains(&sector) {
            return Err(Error::Corrupt("the boot sector's sector size is not one NTFS has"));
        }
        let per = boot[0x0D];
        // Sectors per cluster: as it is, or (from 0x80) a power of two.
        let cluster = if per <= 0x80 { sector * u64::from(per) } else { sector << (256 - u32::from(per)).min(31) };
        if cluster == 0 || !cluster.is_power_of_two() || cluster > CLUSTER_MAX {
            return Err(Error::Corrupt("the boot sector's cluster size is not one NTFS has"));
        }
        let cluster_shift = cluster.trailing_zeros();
        let sectors = u64_at(&boot, 0x28);
        let clusters = sectors.saturating_mul(sector) >> cluster_shift;
        if clusters == 0 || sectors.checked_mul(sector).is_none_or(|bytes| bytes > device.size()) {
            return Err(Error::Corrupt("the volume is longer than its device"));
        }
        let size_of = |raw: u8| -> Option<usize> {
            let n = raw as i8;
            let bytes = if n > 0 { (n as u64).checked_mul(cluster)? } else { 1u64.checked_shl(u32::from(n.unsigned_abs()))? };
            (bytes >= 512 && bytes <= RECORD_MAX as u64 && bytes.is_power_of_two()).then_some(bytes as usize)
        };
        let record_size = size_of(boot[0x40]).ok_or(Error::Corrupt("the boot sector's record size is not one NTFS has"))?;
        let index_block_size = size_of(boot[0x44]).ok_or(Error::Corrupt("the boot sector's index block size is not one NTFS has"))?;
        let mft_lcn = u64_at(&boot, 0x30);
        if mft_lcn >= clusters {
            return Err(Error::Corrupt("$MFT is outside the volume"));
        }
        let mut volume = Ntfs {
            device,
            cluster_shift,
            clusters,
            record_size,
            index_block_size,
            serial: u64_at(&boot, 0x48),
            label: String::new(),
            dirty: false,
            version: (0, 0),
            mft_runs: vec![data::Run { vcn: 0, length: (record_size as u64).div_ceil(cluster).max(1), lcn: Some(mft_lcn) }],
            upcase: Vec::new(),
            unit_cache: None,
            dirty_at_mount: false,
            clock: None,
        };
        // $MFT's own record, read where the boot sector says, gives the
        // runs of the rest of it.
        let mft = volume.record(MFT)?;
        let runs = volume.data_runs(&mft, AT_DATA, &[])?;
        if runs.is_empty() {
            return Err(Error::Corrupt("$MFT has no runs"));
        }
        volume.mft_runs = runs;
        // $Volume: the version, the dirty flag, the label.
        let vol = volume.record(VOLUME)?;
        let attributes = volume.attributes(&vol)?;
        let info = attributes.iter().find(|a| a.kind == AT_VOLUME_INFORMATION).ok_or(Error::Corrupt("$Volume has no version"))?;
        let info = info.resident().ok_or(Error::Corrupt("$Volume's version is not in its record"))?;
        if info.len() < 12 {
            return Err(Error::Corrupt("$Volume's version is too short"));
        }
        volume.version = (info[8], info[9]);
        if volume.version.0 != 3 {
            return Err(Error::Unsupported("an NTFS version other than 3.0 and 3.1"));
        }
        volume.dirty = u16_at(info, 10) & VOLUME_DIRTY != 0;
        volume.dirty_at_mount = volume.dirty;
        if let Some(name) = attributes.iter().find(|a| a.kind == AT_VOLUME_NAME).and_then(|a| a.resident()) {
            let units: Vec<u16> = name.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            volume.label = char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect();
        }
        // $UpCase, for names.
        let upcase = volume.record(UPCASE)?;
        let size = volume.data_size(&upcase)?;
        if size != 2 * 65536 {
            return Err(Error::Corrupt("$UpCase is not 65536 units"));
        }
        let mut table = vec![0u8; size as usize];
        volume.read_record_data(&upcase, 0, &mut table)?;
        volume.upcase = table.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        // Refused: a log with changes not made, a hibernated Windows.
        if !volume.log_clean()? {
            return Err(Error::Unclean);
        }
        if volume.hibernated()? {
            return Err(Error::Hibernated);
        }
        if volume.stat(ROOT)?.kind != Kind::Directory {
            return Err(Error::Corrupt("the root's record is not a directory"));
        }
        Ok(volume)
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// Whether $Volume is marked dirty: chkdsk is wanted. (Read all the
    /// same, when its log holds nothing not made.)
    pub fn dirty(&self) -> bool {
        self.dirty
    }

    /// NTFS's version: (3, 0) for Windows 2000's, (3, 1) since.
    pub fn version(&self) -> (u8, u8) {
        self.version
    }

    pub fn cluster_size(&self) -> u64 {
        1 << self.cluster_shift
    }

    pub fn clusters(&self) -> u64 {
        self.clusters
    }

    pub fn into_device(self) -> D {
        self.device
    }

    /// Free clusters, as $Bitmap counts them.
    pub fn free_clusters(&mut self) -> Result<u64, Error> {
        let bitmap = self.record(BITMAP)?;
        let bytes = self.clusters.div_ceil(8);
        let mut used = 0u64;
        let mut chunk = vec![0u8; 4096];
        let mut at = 0;
        while at < bytes {
            let n = (bytes - at).min(chunk.len() as u64) as usize;
            let got = self.read_record_data(&bitmap, at, &mut chunk[..n])?;
            if got < n {
                return Err(Error::Corrupt("$Bitmap is shorter than the volume"));
            }
            for (i, byte) in chunk[..n].iter().enumerate() {
                let first = (at + i as u64) * 8;
                let real = (self.clusters - first).min(8) as u32;
                let mask = if real == 8 { 0xFF } else { (1u16 << real) as u8 - 1 };
                used += u64::from((byte & mask).count_ones());
            }
            at += n as u64;
        }
        Ok(self.clusters - used)
    }

    /// Whether $LogFile holds nothing not yet made: emptied (all 0xFF, as
    /// mkntfs and ntfsfix leave it), or its restart area says the volume
    /// is clean, or no client is using it.
    fn log_clean(&mut self) -> Result<bool, Error> {
        let log = self.record(LOGFILE)?;
        let mut page = vec![0u8; 4096];
        let n = self.read_record_data(&log, 0, &mut page)?;
        if n < 512 {
            return Err(Error::Corrupt("$LogFile is too short for a restart page"));
        }
        let page = &mut page[..n];
        if page.iter().all(|&b| b == 0xFF) {
            return Ok(true);
        }
        if &page[..4] != b"RSTR" {
            // "CHKD" (chkdsk stopped in it), or damage: not clean.
            return Ok(false);
        }
        let system_page = u32_at(page, 0x10) as usize;
        if !(512..=page.len()).contains(&system_page) || !system_page.is_power_of_two() {
            return Ok(false);
        }
        if record::fixup(&mut page[..system_page]).is_err() {
            return Ok(false);
        }
        let area = usize::from(u16_at(page, 0x18));
        if area + 16 > system_page {
            return Ok(false);
        }
        let in_use = u16_at(page, area + 0xC);
        let flags = u16_at(page, area + 0xE);
        Ok(in_use == 0xFFFF || flags & 0x0002 != 0)
    }

    /// Whether hiberfil.sys in the root says Windows is hibernated (or
    /// was shut down with fast startup): "hibr" or "HIBR" at its start.
    fn hibernated(&mut self) -> Result<bool, Error> {
        let name: Vec<u16> = "hiberfil.sys".encode_utf16().collect();
        let Some(record) = self.find_in(ROOT, &name)? else { return Ok(false) };
        let file = self.record(record)?;
        let mut head = [0u8; 4];
        let n = self.read_record_data(&file, 0, &mut head)?;
        Ok(n == 4 && (&head == b"hibr" || &head == b"HIBR"))
    }

    // ---- paths --------------------------------------------------------------

    /// The record `path` names ("" the root), following no link: one on
    /// the way is NotDirectory, as a file would be.
    pub fn lookup(&mut self, path: &str) -> Result<u64, Error> {
        let mut record = ROOT;
        for name in path.split('/').filter(|n| !n.is_empty()) {
            let units: Vec<u16> = name.encode_utf16().collect();
            if units.len() > 255 || name == "." || name == ".." {
                return Err(Error::Name);
            }
            if self.stat(record)?.kind != Kind::Directory {
                return Err(Error::NotDirectory);
            }
            record = self.find_in(record, &units)?.ok_or(Error::NotFound)?;
        }
        Ok(record)
    }

    pub fn stat_path(&mut self, path: &str) -> Result<Stat, Error> {
        let record = self.lookup(path)?;
        self.stat(record)
    }

    /// What record `number`'s attributes say of its file.
    pub fn stat(&mut self, number: u64) -> Result<Stat, Error> {
        let record = self.record(number)?;
        if record.base != 0 {
            return Err(Error::Corrupt("a directory names a record that is another's extension"));
        }
        let attributes = self.attributes(&record)?;
        let info = attributes.iter().find(|a| a.kind == AT_STANDARD_INFORMATION).and_then(|a| a.resident());
        let info = info.filter(|i| i.len() >= 0x24).ok_or(Error::Corrupt("a file has no standard information"))?;
        let file_attributes = u32_at(info, 0x20);
        let links = attributes
            .iter()
            .filter(|a| a.kind == AT_FILE_NAME)
            .filter_map(|a| a.resident())
            .filter(|v| v.len() > 0x41 && v[0x41] != index::NAMESPACE_DOS)
            .count() as u16;
        let data = attributes.iter().find(|a| a.kind == AT_DATA && a.name.is_empty());
        let directory = record.directory;
        // A reparse point first: a junction is a directory record too.
        let kind = match self.link_kind(&record, &attributes, file_attributes)? {
            Kind::File if directory => Kind::Directory,
            kind => kind,
        };
        let size = if kind == Kind::Directory { 0 } else { data.map_or(0, |d| d.size()) };
        Ok(Stat {
            record: number,
            kind,
            size,
            links,
            created: time_ns(u64_at(info, 0)),
            modified: time_ns(u64_at(info, 8)),
            changed: time_ns(u64_at(info, 0x10)),
            accessed: time_ns(u64_at(info, 0x18)),
            attributes: file_attributes,
            compressed: file_attributes & FILE_ATTRIBUTE_COMPRESSED != 0 || data.is_some_and(|d| d.compressed()),
            sparse: data.is_some_and(|d| d.sparse()),
            encrypted: file_attributes & FILE_ATTRIBUTE_ENCRYPTED != 0 || data.is_some_and(|d| d.encrypted()),
        })
    }

    /// Bytes of record `number`'s file from `offset` into `out`: how many
    /// (0 at its end).
    pub fn read(&mut self, number: u64, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        let stat = self.stat(number)?;
        match stat.kind {
            Kind::Directory => return Err(Error::IsDirectory),
            Kind::Reparse => return Err(Error::Unsupported("a reparse point that is not a plain link")),
            Kind::File | Kind::Symlink => {}
        }
        if stat.encrypted {
            return Err(Error::Unsupported("an encrypted file"));
        }
        let record = self.record(number)?;
        self.read_record_data(&record, offset, out)
    }

    /// The target of the link `number`, as a path with '/'.
    pub fn read_link(&mut self, number: u64) -> Result<Vec<u8>, Error> {
        let record = self.record(number)?;
        let attributes = self.attributes(&record)?;
        let info = attributes.iter().find(|a| a.kind == AT_STANDARD_INFORMATION).and_then(|a| a.resident()).filter(|i| i.len() >= 0x24);
        let file_attributes = info.map_or(0, |i| u32_at(i, 0x20));
        match self.link_target(&record, &attributes, file_attributes)? {
            Some(Ok(target)) => Ok(target),
            Some(Err(_)) => Err(Error::Unsupported("a reparse point that is not a plain link")),
            None => Err(Error::NotLink),
        }
    }

    fn link_kind(&mut self, record: &Record, attributes: &[Attribute], file_attributes: u32) -> Result<Kind, Error> {
        Ok(match self.link_target(record, attributes, file_attributes)? {
            Some(Ok(_)) => Kind::Symlink,
            Some(Err(())) => Kind::Reparse,
            None => Kind::File,
        })
    }

    /// The file's link target, if it is a link: Ok(a plain relative
    /// target), Err(()) for a reparse point that is not one. Windows'
    /// symbolic links and junctions are reparse points; ntfs-3g's own
    /// (Interix) links are system files whose data is "IntxLNK\1" and the
    /// target in UTF-16.
    fn link_target(&mut self, record: &Record, attributes: &[Attribute], file_attributes: u32) -> Result<Option<Result<Vec<u8>, ()>>, Error> {
        if let Some(reparse) = attributes.iter().find(|a| a.kind == AT_REPARSE_POINT) {
            let value = match reparse.resident() {
                Some(v) => v.to_vec(),
                None => return Ok(Some(Err(()))),
            };
            return Ok(Some(index::reparse_target(&value).ok_or(())));
        }
        if file_attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Ok(Some(Err(())));
        }
        if file_attributes & FILE_ATTRIBUTE_SYSTEM != 0 && !record.directory {
            let size = attributes.iter().find(|a| a.kind == AT_DATA && a.name.is_empty()).map_or(0, |d| d.size());
            if (10..=8 + 2 * 4096).contains(&size) && size % 2 == 0 {
                let mut bytes = vec![0u8; size as usize];
                let n = self.read_record_data(record, 0, &mut bytes)?;
                if n == bytes.len() && &bytes[..8] == b"IntxLNK\x01" {
                    let units: Vec<u16> = bytes[8..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                    let target: String = char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect();
                    return Ok(Some(if target.starts_with('/') || target.is_empty() { Err(()) } else { Ok(target.into_bytes()) }));
                }
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests;
