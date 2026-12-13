//! Linux's ext4 (TheTaaJ J119), read and written - and ext2 and ext3,
//! which it grew from, read: the file system of Linux's disks and many
//! of its sticks.
//!
//! What is read:
//!
//! - **the superblock** (at byte 1024), its features, and - with
//!   metadata_csum - its CRC32C;
//! - **block groups**: their descriptors, of 32 bytes or (64bit) more,
//!   and with meta_bg wherever they are; each checked against its CRC32C
//!   (metadata_csum) or CRC16 (gdt_csum);
//! - **inodes**, each checked against its checksum: mode, owner and group
//!   (32 bits), size, links, times to the nanosecond (`time.rs`);
//! - **a file's blocks** (`map.rs`): an extent tree of any depth (each
//!   node block checked), or the old direct and indirect blocks; data
//!   kept in the inode itself (inline_data), with its continuation in
//!   the inode's extended attributes;
//! - **directories** (`dir.rs`): linear, inline, or hashed (htree,
//!   dir_index): their entries checked block by block, each block
//!   against its checksum; a name found through the hash index - by the
//!   volume's own hash (half-MD4, TEA or the legacy one, signed or not,
//!   with its seed) - as Linux does;
//! - **symbolic links**, fast (in the inode) and slow (in a block).
//!
//! - **the journal** (`journal.rs`, ext4-2), when the volume was not
//!   unmounted cleanly (`needs_recovery`): replayed in memory, into an
//!   overlay every read looks in first, and the volume left read only;
//! - **extended attributes** (`xattr.rs`), in the inode and its block.
//!
//! What is written (ext4-3 to ext4-5), on a clean ext4 volume whose every
//! feature is known (`write.rs`, `read_only_because` says why not): each
//! change one jbd2 transaction, as Linux's data=ordered - files' bytes
//! and sizes (`change.rs`, `extent.rs`); names made, removed, renamed and
//! linked, hashed directories split and deepened (`names.rs`); symbolic
//! links, modes, owners, times (`attrs.rs`); files removed while open,
//! in the orphan file or list (`orphan.rs`); extended attributes
//! (`xattr.rs`).
//!
//! What is refused, with its reason, rather than read wrong: an
//! incompatible feature this crate does not know (by its name); a
//! journal that cannot be replayed (damaged where no transaction ends,
//! or a replay of more than 64 MiB); a journal on another device. A checksum that fails names its block.
//! Every number read from the disk is checked before it is used as a
//! size, a place or a count: a damaged volume gives an error that says
//! what, never a panic, and never an allocation bigger than what it
//! claims to need of a volume that big.
//!
//! Core and alloc only, and no unsafe: the same code serves TheTaaJ's
//! /mnt (fileserver's Ext4Store) and runs on the host
//! (`examples/ext4tool.rs`, `tools/ext4-check.sh`).

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod crc;
mod dir;
mod journal;
mod map;
mod time;
mod write;
mod extent;
mod change;
mod names;
mod attrs;
mod orphan;
mod xattr;
pub use xattr::{Attribute, USER_ATTRIBUTES};

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

pub use crc::{crc16, crc32c};
pub use dir::{hash_name, Entry};
pub use journal::OVERLAY_MOST;
pub use time::Time;

/// Where a volume's bytes come from.
pub trait Device {
    /// How many bytes there are.
    fn size(&self) -> u64;
    /// `out.len()` bytes from byte `offset`.
    fn read(&mut self, offset: u64, out: &mut [u8]) -> Result<(), DeviceError>;
    /// `data` written at byte `offset` (ext4-3). A device that cannot be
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

/// Why the device could not do what was asked.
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
    /// Not a symbolic link (asked for its target).
    NotLink,
    /// A name no ext4 directory can hold: empty, longer than 255 bytes,
    /// or with a '/' or a NUL in it.
    Name,
    Device(DeviceError),
    /// No ext4 volume here (no magic number).
    NotExt4(&'static str),
    /// A feature this crate does not read, by its name: what it holds
    /// would be read wrong.
    Unsupported(&'static str),
    /// The journal holds changes not yet written where they belong
    /// (needs_recovery), and it cannot be replayed: why.
    Journal(&'static str),
    /// The journal to replay is on another device (its UUID), which is
    /// not read here.
    ExternalJournal([u8; 16]),
    /// What is on the disk makes no sense.
    Corrupt(&'static str),
    /// A checksum that does not hold: of what, and in which block.
    Checksum(&'static str, u64),
    /// Not written: the volume is read only, and why (ext4-3).
    ReadOnly(&'static str),
    /// A change this crate does not make, by what it is about.
    NotWritten(&'static str),
    /// No free block or inode for it.
    Full,
    /// The name is there already.
    Exists,
    /// A directory with names in it.
    NotEmpty,
    /// A directory moved into itself, or below it.
    IntoItself,
    /// No room for it where it must be kept: a file's extended attributes
    /// (its inode's space and one block) are full (ext4-5).
    TooBig,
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
            Error::NotLink => f.write_str("not a symbolic link"),
            Error::Name => f.write_str("a name ext4 cannot have"),
            Error::Device(error) => write!(f, "device: {error}"),
            Error::NotExt4(why) => write!(f, "not an ext4 volume: {why}"),
            Error::Unsupported(feature) => write!(f, "it uses the feature {feature}, which is not read here"),
            Error::Journal(why) => write!(f, "its journal needs replaying and cannot be: {why}"),
            Error::ExternalJournal(uuid) => {
                f.write_str("its journal needs replaying and is on another device (UUID ")?;
                for (n, byte) in uuid.iter().enumerate() {
                    if [4, 6, 8, 10].contains(&n) {
                        f.write_str("-")?;
                    }
                    write!(f, "{byte:02x}")?;
                }
                f.write_str("), which is not read here")
            }
            Error::Corrupt(what) => write!(f, "damaged: {what}"),
            Error::Checksum(what, block) => write!(f, "damaged: {what} is not what its checksum says (block {block})"),
            Error::ReadOnly(why) => write!(f, "read only: {why}"),
            Error::NotWritten(what) => write!(f, "not written here: {what}"),
            Error::Full => f.write_str("no free space"),
            Error::Exists => f.write_str("the name is there already"),
            Error::NotEmpty => f.write_str("the directory is not empty"),
            Error::IntoItself => f.write_str("a directory cannot move into itself"),
            Error::TooBig => f.write_str("no room left in the file's extended attributes"),
        }
    }
}

// ---- the superblock's features ------------------------------------------

/// The incompatible features: what a reader must know, or read wrong.
/// Each known one, by its name, and whether it is read here.
const INCOMPAT: [(u32, &str, bool); 17] = [
    (0x0001, "compression", false),
    (0x0002, "filetype", true),
    (0x0004, "needs_recovery", true),
    (0x0008, "journal_dev", false),
    (0x0010, "meta_bg", true),
    (0x0040, "extent", true),
    (0x0080, "64bit", true),
    (0x0100, "mmp", true),
    (0x0200, "flex_bg", true),
    // Extended attributes in inodes of their own: only attributes, which
    // are not read here.
    (0x0400, "ea_inode", true),
    (0x1000, "dirdata", false),
    (0x2000, "metadata_csum_seed", true),
    (0x4000, "large_dir", true),
    (0x8000, "inline_data", true),
    (0x10000, "encrypt", false),
    (0x20000, "casefold", false),
    // (The last: a name for the bits no ext4 knows.)
    (0, "an incompatible feature no ext4 has", false),
];

const INCOMPAT_RECOVER: u32 = 0x0004;
const INCOMPAT_JOURNAL_DEV: u32 = 0x0008;
const INCOMPAT_META_BG: u32 = 0x0010;
const INCOMPAT_64BIT: u32 = 0x0080;
const INCOMPAT_CSUM_SEED: u32 = 0x2000;
const INCOMPAT_LARGEDIR: u32 = 0x4000;
const INCOMPAT_INLINE_DATA: u32 = 0x8000;

const RO_COMPAT_HUGE_FILE: u32 = 0x0008;
const RO_COMPAT_GDT_CSUM: u32 = 0x0010;
const RO_COMPAT_METADATA_CSUM: u32 = 0x0400;

const COMPAT_HAS_JOURNAL: u32 = 0x0004;
const COMPAT_DIR_INDEX: u32 = 0x0020;

const MAGIC: u16 = 0xEF53;
/// The superblock's place, and its size.
const SUPERBLOCK: u64 = 1024;
const SUPERBLOCK_SIZE: usize = 1024;
/// The superblock's own checksum: at its end, over all before it.
const SUPERBLOCK_CHECKSUM: usize = 0x3FC;
/// s_state: cleanly unmounted; errors found.
const STATE_VALID: u16 = 0x0001;
const STATE_ERRORS: u16 = 0x0002;
/// s_flags: the directory hash is of unsigned bytes.
const FLAG_UNSIGNED_HASH: u32 = 0x0002;
/// The root directory's inode.
pub const ROOT: u32 = 2;

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// What a file is, by its mode's type bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Directory,
    Symlink,
    /// A device, a pipe or a socket: a name with no bytes to read.
    Special,
}

impl Kind {
    fn of_mode(mode: u16) -> Kind {
        match mode & 0xF000 {
            0x8000 => Kind::File,
            0x4000 => Kind::Directory,
            0xA000 => Kind::Symlink,
            _ => Kind::Special,
        }
    }
}

/// What an inode says of its file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stat {
    pub inode: u32,
    pub kind: Kind,
    /// The permission bits and the type, as Linux's st_mode.
    pub mode: u16,
    pub owner: u32,
    pub group: u32,
    pub size: u64,
    pub links: u16,
    pub accessed: Time,
    pub modified: Time,
    /// When the inode last changed (ctime).
    pub changed: Time,
    /// When it was made, if the inode keeps it.
    pub created: Option<Time>,
}

/// A group's descriptor, what of it is read.
#[derive(Clone, Copy, Debug)]
struct Group {
    inode_table: u64,
    /// Inodes at the end of the table never used (gdt_csum's
    /// itable_unused): not read.
    unused_inodes: u32,
    /// The table was never initialized (INODE_UNINIT).
    uninit: bool,
}

/// A mounted ext4 volume.
pub struct Ext4<D: Device> {
    device: D,
    block_shift: u32,
    blocks: u64,
    first_data_block: u64,
    blocks_per_group: u64,
    inodes_per_group: u32,
    inodes: u32,
    groups: u32,
    inode_size: usize,
    desc_size: usize,
    first_meta_bg: u32,
    incompat: u32,
    ro_compat: u32,
    compat: u32,
    /// The seed every metadata checksum starts from (metadata_csum), or
    /// None.
    csum_seed: Option<u32>,
    uuid: [u8; 16],
    label: String,
    hash_seed: [u32; 4],
    hash_version: u8,
    unsigned_hash: bool,
    state: u16,
    free_blocks: u64,
    free_inodes: u32,
    /// The last block of descriptors read: its number and bytes.
    desc_cache: Option<(u64, Vec<u8>)>,
    /// The last extent or indirect block read, for files read in order.
    map_cache: Option<(u64, Vec<u8>)>,
    /// The journal's replay (ext4-2): blocks as it would write them, read
    /// in place of the disk's. Empty if nothing was replayed.
    overlay: BTreeMap<u64, Vec<u8>>,
    /// How many transactions were replayed, if the journal was.
    replayed: Option<u32>,
    /// Blocks changed by the transaction being made (ext4-3): read in
    /// place of the disk's, written through the journal at its commit.
    pending: BTreeMap<u64, Vec<u8>>,
    /// Blocks freed by the transaction being made: not given out again
    /// until it is written (their old owner is theirs until then).
    freed_now: alloc::collections::BTreeSet<u64>,
    /// Why nothing is written, or None (ext4-3).
    read_only_because: Option<&'static str>,
    /// Where the time comes from: nanoseconds since 1970.
    clock: Option<fn() -> u64>,
    /// The volume's last write (s_wtime): the time of what is made
    /// with no clock.
    written_at: u32,
    /// The incompatible features at mount, before a replay's: for why it
    /// is read only.
    mounted_recovering: bool,
    /// Files removed while open, kept on the orphan list (ext4-4): their
    /// inodes, read though they have no links.
    orphans: BTreeSet<u32>,
}

impl<D: Device> Ext4<D> {
    /// The ext4 volume on `device`, checked as far as a mount can. One
    /// not cleanly unmounted (needs_recovery) is read as its journal's
    /// replay leaves it, the replay kept in memory.
    pub fn mount(device: D) -> Result<Ext4<D>, Error> {
        Self::mount_bounded(device, OVERLAY_MOST)
    }

    /// As `mount`, a journal's replay of more than `most` bytes refused
    /// (`mount`'s is `OVERLAY_MOST`, 64 MiB).
    pub fn mount_bounded(device: D, most: u64) -> Result<Ext4<D>, Error> {
        let mut volume = Self::open(device, BTreeMap::new())?;
        if volume.incompat & INCOMPAT_RECOVER != 0 {
            let number = u32_at(&volume.superblock()?, 0xE0);
            if number == 0 {
                let sb = volume.superblock()?;
                return Err(Error::ExternalJournal(sb[0xD0..0xE0].try_into().expect("16 bytes")));
            }
            let replay = volume.replay(number, most)?;
            // Again, through the replay: the superblock and the group
            // descriptors may be in it.
            volume = Self::open(volume.device, replay.blocks)?;
            volume.replayed = Some(replay.transactions);
            volume.mounted_recovering = true;
        }
        // The root must be a directory, read and checked.
        if volume.stat(ROOT)?.kind != Kind::Directory {
            return Err(Error::Corrupt("the root's inode is not a directory"));
        }
        volume.decide_writable();
        Ok(volume)
    }

    /// The superblock's bytes, as read (through the overlay).
    fn superblock(&mut self) -> Result<Vec<u8>, Error> {
        let mut sb = vec![0u8; SUPERBLOCK_SIZE];
        let block = SUPERBLOCK >> self.block_shift;
        self.read_block_part(block, (SUPERBLOCK - (block << self.block_shift)) as usize, &mut sb)?;
        Ok(sb)
    }

    /// The volume on `device`, its blocks in `overlay` read in place of
    /// the device's: checked as far as its superblock goes.
    fn open(mut device: D, overlay: BTreeMap<u64, Vec<u8>>) -> Result<Ext4<D>, Error> {
        if device.size() < SUPERBLOCK + SUPERBLOCK_SIZE as u64 {
            return Err(Error::NotExt4("the device is too small for a superblock"));
        }
        let mut sb = vec![0u8; SUPERBLOCK_SIZE];
        device.read(SUPERBLOCK, &mut sb)?;
        if u16_at(&sb, 0x38) == MAGIC && u32_at(&sb, 0x18) <= 6 {
            // The replay's superblock, if it has one.
            let shift = 10 + u32_at(&sb, 0x18);
            let block = SUPERBLOCK >> shift;
            if let Some(bytes) = overlay.get(&block) {
                let within = (SUPERBLOCK - (block << shift)) as usize;
                sb.copy_from_slice(&bytes[within..within + SUPERBLOCK_SIZE]);
            }
        }
        if u16_at(&sb, 0x38) != MAGIC {
            return Err(Error::NotExt4("no ext2/3/4 magic number in its superblock"));
        }
        let incompat = u32_at(&sb, 0x60);
        let ro_compat = u32_at(&sb, 0x64);
        let compat = u32_at(&sb, 0x5C);
        // The checksum first: a damaged superblock's features mean nothing.
        let csum = ro_compat & RO_COMPAT_METADATA_CSUM != 0;
        if csum {
            if sb[0x175] != 1 {
                return Err(Error::Unsupported("a metadata checksum other than CRC32C"));
            }
            if crc32c(!0, &sb[..SUPERBLOCK_CHECKSUM]) != u32_at(&sb, SUPERBLOCK_CHECKSUM) {
                return Err(Error::Checksum("the superblock", SUPERBLOCK >> 10));
            }
        }
        for &(bit, name, read) in &INCOMPAT[..INCOMPAT.len() - 1] {
            if incompat & bit != 0 && !read {
                return Err(Error::Unsupported(name));
            }
        }
        let known = INCOMPAT.iter().fold(0, |all, &(bit, _, _)| all | bit);
        if incompat & !known != 0 {
            return Err(Error::Unsupported(INCOMPAT[INCOMPAT.len() - 1].1));
        }
        let _ = INCOMPAT_JOURNAL_DEV;
        let rev = u32_at(&sb, 0x4C);
        if rev > 1 {
            return Err(Error::Unsupported("a revision of ext2 after 1"));
        }
        let log_block = u32_at(&sb, 0x18);
        if log_block > 6 {
            return Err(Error::Corrupt("the superblock's block size is past 64 KiB"));
        }
        let block_shift = 10 + log_block;
        let wide = incompat & INCOMPAT_64BIT != 0;
        let blocks = u64::from(u32_at(&sb, 0x4)) | if wide { u64::from(u32_at(&sb, 0x150)) << 32 } else { 0 };
        let free_blocks = u64::from(u32_at(&sb, 0xC)) | if wide { u64::from(u32_at(&sb, 0x158)) << 32 } else { 0 };
        let first_data_block = u64::from(u32_at(&sb, 0x14));
        let blocks_per_group = u64::from(u32_at(&sb, 0x20));
        let inodes_per_group = u32_at(&sb, 0x28);
        let inodes = u32_at(&sb, 0x0);
        let bits = 8u64 << block_shift;
        if blocks == 0 || blocks.checked_shl(block_shift).is_none_or(|bytes| bytes > device.size() || bytes >> block_shift != blocks) {
            return Err(Error::Corrupt("the volume is longer than its device"));
        }
        if first_data_block >= blocks || first_data_block > 1 {
            return Err(Error::Corrupt("the superblock's first data block is not one ext4 has"));
        }
        // (With bigalloc a group's blocks are a group's clusters, each of
        // several blocks: as many as a block's bits, times that.)
        let cluster_ratio = 1u64 << u32_at(&sb, 0x1C).saturating_sub(log_block).min(16);
        if blocks_per_group == 0 || blocks_per_group > bits * cluster_ratio || inodes_per_group == 0 || u64::from(inodes_per_group) > bits {
            return Err(Error::Corrupt("a group's blocks or inodes are more than its bitmaps can count"));
        }
        let groups = (blocks - first_data_block).div_ceil(blocks_per_group);
        if u64::from(inodes) != groups * u64::from(inodes_per_group) {
            return Err(Error::Corrupt("the inode count is not the groups' inodes"));
        }
        let groups = groups as u32;
        let inode_size = if rev == 0 { 128 } else { usize::from(u16_at(&sb, 0x58)) };
        if !inode_size.is_power_of_two() || inode_size < 128 || inode_size > 1 << block_shift {
            return Err(Error::Corrupt("the inode size is not one ext4 has"));
        }
        let desc_size = if wide { usize::from(u16_at(&sb, 0xFE)) } else { 32 };
        if wide && (desc_size < 64 || desc_size > 1024 || !desc_size.is_power_of_two()) {
            return Err(Error::Corrupt("the group descriptors' size is not one ext4 has"));
        }
        let uuid: [u8; 16] = sb[0x68..0x78].try_into().expect("16 bytes");
        let csum_seed = if !csum {
            None
        } else if incompat & INCOMPAT_CSUM_SEED != 0 {
            Some(u32_at(&sb, 0x270))
        } else {
            Some(crc32c(!0, &uuid))
        };
        let name = &sb[0x78..0x88];
        let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
        let label = String::from_utf8_lossy(&name[..end]).into_owned();
        let hash_seed = [u32_at(&sb, 0xEC), u32_at(&sb, 0xF0), u32_at(&sb, 0xF4), u32_at(&sb, 0xF8)];
        let volume = Ext4 {
            device,
            block_shift,
            blocks,
            first_data_block,
            blocks_per_group,
            inodes_per_group,
            inodes,
            groups,
            inode_size,
            desc_size,
            first_meta_bg: u32_at(&sb, 0x104),
            incompat,
            ro_compat,
            compat,
            csum_seed,
            uuid,
            label,
            hash_seed,
            hash_version: sb[0xFC],
            unsigned_hash: u32_at(&sb, 0x160) & FLAG_UNSIGNED_HASH != 0,
            state: u16_at(&sb, 0x3A),
            free_blocks,
            free_inodes: u32_at(&sb, 0x10),
            desc_cache: None,
            map_cache: None,
            overlay,
            replayed: None,
            pending: BTreeMap::new(),
            freed_now: alloc::collections::BTreeSet::new(),
            read_only_because: None,
            clock: None,
            written_at: u32_at(&sb, 0x30),
            mounted_recovering: false,
            orphans: BTreeSet::new(),
        };
        Ok(volume)
    }

    // ---- what the volume says of itself ----------------------------------

    /// Its label ("" if it has none).
    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn uuid(&self) -> [u8; 16] {
        self.uuid
    }

    pub fn block_size(&self) -> u64 {
        1 << self.block_shift
    }

    pub fn blocks(&self) -> u64 {
        self.blocks
    }

    /// Free blocks and inodes, as the superblock counts them.
    pub fn free_blocks(&self) -> u64 {
        self.free_blocks.min(self.blocks)
    }

    pub fn free_inodes(&self) -> u32 {
        self.free_inodes.min(self.inodes)
    }

    /// Whether it was cleanly unmounted. (One that was not, but whose
    /// journal needs nothing replayed - or that has none - is read; what
    /// it holds may be partly written.)
    pub fn clean(&self) -> bool {
        self.state & STATE_VALID != 0
    }

    /// Whether the kernel found errors in it, which e2fsck has not mended.
    pub fn has_errors(&self) -> bool {
        self.state & STATE_ERRORS != 0
    }

    /// How many of its journal's transactions were replayed (in memory),
    /// if it was not cleanly unmounted and so its journal was; None if
    /// nothing needed replaying.
    pub fn replayed(&self) -> Option<u32> {
        self.replayed
    }

    /// Whether it has a journal (ext3's and ext4's).
    pub fn journaled(&self) -> bool {
        self.compat & COMPAT_HAS_JOURNAL != 0
    }

    /// Whether its metadata carries checksums (metadata_csum).
    pub fn checksummed(&self) -> bool {
        self.csum_seed.is_some()
    }

    pub fn into_device(self) -> D {
        self.device
    }

    // ---- paths ------------------------------------------------------------

    /// The inode `path` names ("" or "/" the root), following no
    /// symbolic link: one on the way is NotDirectory, as a file would be.
    pub fn lookup(&mut self, path: &str) -> Result<u32, Error> {
        let mut inode = ROOT;
        for name in path.split('/').filter(|n| !n.is_empty()) {
            inode = self.find_in(inode, name.as_bytes())?;
        }
        Ok(inode)
    }

    /// What `path` names.
    pub fn stat_path(&mut self, path: &str) -> Result<Stat, Error> {
        let inode = self.lookup(path)?;
        self.stat(inode)
    }

    // ---- blocks and groups ------------------------------------------------

    /// Bytes of block `block` from `within` into `out`.
    fn read_block_part(&mut self, block: u64, within: usize, out: &mut [u8]) -> Result<(), Error> {
        if block >= self.blocks || within + out.len() > 1 << self.block_shift {
            return Err(Error::Corrupt("a block number is outside the volume"));
        }
        if let Some(bytes) = self.pending.get(&block).or_else(|| self.overlay.get(&block)) {
            out.copy_from_slice(&bytes[within..within + out.len()]);
            return Ok(());
        }
        self.device.read((block << self.block_shift) + within as u64, out)?;
        Ok(())
    }

    fn read_block(&mut self, block: u64) -> Result<Vec<u8>, Error> {
        let mut bytes = vec![0u8; 1 << self.block_shift];
        self.read_block_part(block, 0, &mut bytes)?;
        Ok(bytes)
    }

    fn has_super(&self, group: u32) -> bool {
        // sparse_super: only groups 0, 1 and powers of 3, 5 and 7 keep a
        // copy (ro_compat 0x1); without it, all of them.
        if self.ro_compat & 0x1 == 0 || group <= 1 {
            return true;
        }
        [3u32, 5, 7].iter().any(|&base| {
            let mut n = base;
            while n < group {
                n = match n.checked_mul(base) {
                    Some(n) => n,
                    None => return false,
                };
            }
            n == group
        })
    }

    /// Where group `group`'s descriptor is: its block, and its place in it.
    pub(crate) fn desc_place(&self, group: u32) -> (u64, usize) {
        let per_block = (1u32 << self.block_shift) / self.desc_size as u32;
        let index = group / per_block;
        let block = if self.incompat & INCOMPAT_META_BG != 0 && index >= self.first_meta_bg {
            // meta_bg: a block of descriptors in the first group of its
            // own run of groups, after the superblock's copy if it has one.
            let first = index * per_block;
            self.first_data_block + u64::from(first) * self.blocks_per_group + u64::from(self.has_super(first))
        } else {
            self.first_data_block + 1 + u64::from(index)
        };
        (block, (group % per_block) as usize * self.desc_size)
    }

    /// The block group `group`'s descriptor, checked.
    fn group(&mut self, group: u32) -> Result<Group, Error> {
        if group >= self.groups {
            return Err(Error::Corrupt("an inode's group is past the volume's"));
        }
        let (block, at) = self.desc_place(group);
        if self.desc_cache.as_ref().is_none_or(|(b, _)| *b != block) {
            let bytes = self.read_block(block)?;
            self.desc_cache = Some((block, bytes));
        }
        let (_, bytes) = self.desc_cache.as_ref().expect("read just now");
        let d = &bytes[at..at + self.desc_size];
        let stored = u16_at(d, 0x1E);
        if let Some(seed) = self.csum_seed {
            let mut sum = crc32c(seed, &group.to_le_bytes());
            sum = crc32c(sum, &d[..0x1E]);
            sum = crc32c(sum, &[0, 0]);
            sum = crc32c(sum, &d[0x20..]);
            if sum as u16 != stored {
                return Err(Error::Checksum("a group descriptor", block));
            }
        } else if self.ro_compat & RO_COMPAT_GDT_CSUM != 0 {
            let mut sum = crc16(!0, &self.uuid);
            sum = crc16(sum, &group.to_le_bytes());
            sum = crc16(sum, &d[..0x1E]);
            if self.desc_size > 0x20 {
                sum = crc16(sum, &d[0x20..]);
            }
            if sum != stored {
                return Err(Error::Checksum("a group descriptor", block));
            }
        }
        let wide = self.desc_size >= 64;
        let inode_table = u64::from(u32_at(d, 0x8)) | if wide { u64::from(u32_at(d, 0x28)) << 32 } else { 0 };
        let checked = self.csum_seed.is_some() || self.ro_compat & RO_COMPAT_GDT_CSUM != 0;
        let unused_inodes = if checked { u32::from(u16_at(d, 0x1C)) | if wide { u32::from(u16_at(d, 0x32)) << 16 } else { 0 } } else { 0 };
        let uninit = checked && u16_at(d, 0x12) & 0x1 != 0;
        let table_blocks = (u64::from(self.inodes_per_group) * self.inode_size as u64).div_ceil(1 << self.block_shift);
        if inode_table.checked_add(table_blocks).is_none_or(|end| end > self.blocks) || inode_table == 0 {
            return Err(Error::Corrupt("a group's inode table is outside the volume"));
        }
        Ok(Group { inode_table, unused_inodes: unused_inodes.min(self.inodes_per_group), uninit })
    }

    /// The seed of an inode's checksums: the volume's, its number and its
    /// generation.
    fn inode_seed(&self, inode: u32, generation: u32) -> Option<u32> {
        self.csum_seed.map(|seed| crc32c(crc32c(seed, &inode.to_le_bytes()), &generation.to_le_bytes()))
    }
}

/// An inode as read: its bytes (all of the inode size) and number.
#[derive(Clone, Debug)]
pub(crate) struct Inode {
    pub(crate) number: u32,
    pub(crate) raw: Vec<u8>,
}

const INODE_FLAG_INDEX: u32 = 0x1000;
const INODE_FLAG_HUGE_FILE: u32 = 0x40000;
const INODE_FLAG_EXTENTS: u32 = 0x80000;
const INODE_FLAG_EA_INODE: u32 = 0x200000;
const INODE_FLAG_INLINE_DATA: u32 = 0x1000_0000;
/// The 60 bytes of i_block: block numbers, an extent tree's root, inline
/// data or a fast link's target.
const I_BLOCK: usize = 0x28;
const I_BLOCK_SIZE: usize = 60;
/// The first 128 bytes, ext2's whole inode; past them i_extra_isize says
/// how many more are fields, and extended attributes follow.
const GOOD_OLD_INODE: usize = 128;

impl Inode {
    pub(crate) fn mode(&self) -> u16 {
        u16_at(&self.raw, 0)
    }

    pub(crate) fn kind(&self) -> Kind {
        Kind::of_mode(self.mode())
    }

    pub(crate) fn flags(&self) -> u32 {
        u32_at(&self.raw, 0x20)
    }

    pub(crate) fn size(&self) -> u64 {
        u64::from(u32_at(&self.raw, 0x4)) | u64::from(u32_at(&self.raw, 0x6C)) << 32
    }

    pub(crate) fn generation(&self) -> u32 {
        u32_at(&self.raw, 0x64)
    }

    pub(crate) fn i_block(&self) -> &[u8] {
        &self.raw[I_BLOCK..I_BLOCK + I_BLOCK_SIZE]
    }

    pub(crate) fn inline(&self) -> bool {
        self.flags() & INODE_FLAG_INLINE_DATA != 0
    }

    pub(crate) fn extents(&self) -> bool {
        self.flags() & INODE_FLAG_EXTENTS != 0
    }

    pub(crate) fn indexed(&self) -> bool {
        self.flags() & INODE_FLAG_INDEX != 0
    }

    /// i_extra_isize: how many bytes past the first 128 are fields.
    fn extra(&self) -> usize {
        if self.raw.len() <= GOOD_OLD_INODE {
            return 0;
        }
        usize::from(u16_at(&self.raw, 0x80))
    }

    /// Whether the field at `offset` (past the first 128 bytes) is there.
    fn has(&self, offset: usize, size: usize) -> bool {
        self.raw.len() > GOOD_OLD_INODE && offset + size <= GOOD_OLD_INODE + self.extra()
    }

    /// 512-byte sectors its blocks take (i_blocks), counted as Linux does.
    fn sectors(&self, huge_files: bool, block_shift: u32) -> u64 {
        let count = u64::from(u32_at(&self.raw, 0x1C)) | u64::from(u16_at(&self.raw, 0x74)) << 32;
        if huge_files && self.flags() & INODE_FLAG_HUGE_FILE != 0 {
            count << (block_shift - 9)
        } else {
            count
        }
    }

    /// The block of its extended attributes, if it has one.
    fn xattr_block(&self) -> u64 {
        u64::from(u32_at(&self.raw, 0x68)) | u64::from(u16_at(&self.raw, 0x76)) << 32
    }

    /// The value of the extended attribute in the inode's own space with
    /// index `index` and `name`, if there is one (inline_data's
    /// "system.data").
    pub(crate) fn inline_attribute(&self, index: u8, name: &[u8]) -> Result<Option<&[u8]>, Error> {
        let start = GOOD_OLD_INODE + self.extra();
        if self.raw.len() < start + 4 || u32_at(&self.raw, start) != 0xEA02_0000 {
            return Ok(None);
        }
        let entries = start + 4;
        let end = self.raw.len();
        let mut at = entries;
        while at + 16 <= end && u32_at(&self.raw, at) != 0 {
            let name_len = usize::from(self.raw[at]);
            let entry_index = self.raw[at + 1];
            let value_at = usize::from(u16_at(&self.raw, at + 2));
            let value_inode = u32_at(&self.raw, at + 4);
            let value_size = u32_at(&self.raw, at + 8) as usize;
            let next = at + ((16 + name_len + 3) & !3);
            if next > end {
                return Err(Error::Corrupt("an inode's extended attribute runs past its end"));
            }
            if entry_index == index && &self.raw[at + 16..at + 16 + name_len] == name {
                if value_inode != 0 {
                    return Err(Error::Unsupported("ea_inode"));
                }
                let from = entries + value_at;
                return match from.checked_add(value_size).filter(|&to| to <= end) {
                    Some(to) => Ok(Some(&self.raw[from..to])),
                    None => Err(Error::Corrupt("an inode's extended attribute's value is past its end")),
                };
            }
            at = next;
        }
        Ok(None)
    }
}

impl<D: Device> Ext4<D> {
    /// Inode `number`, read and checked.
    pub(crate) fn inode(&mut self, number: u32) -> Result<Inode, Error> {
        if number == 0 || number > self.inodes {
            return Err(Error::Corrupt("an inode number is outside the volume"));
        }
        let group_index = (number - 1) / self.inodes_per_group;
        let index = (number - 1) % self.inodes_per_group;
        let group = self.group(group_index)?;
        if group.uninit || index >= self.inodes_per_group - group.unused_inodes {
            return Err(Error::Corrupt("a directory names an inode never used"));
        }
        let at = u64::from(index) * self.inode_size as u64;
        let block = group.inode_table + (at >> self.block_shift);
        let mut raw = vec![0u8; self.inode_size];
        self.read_block_part(block, (at & ((1 << self.block_shift) - 1)) as usize, &mut raw)?;
        let inode = Inode { number, raw };
        if inode.raw.len() > GOOD_OLD_INODE && GOOD_OLD_INODE + inode.extra() > inode.raw.len() {
            return Err(Error::Corrupt("an inode's extra fields are past its end"));
        }
        if let Some(seed) = self.inode_seed(number, inode.generation()) {
            let raw = &inode.raw;
            let mut sum = crc32c(seed, &raw[..0x7C]);
            sum = crc32c(sum, &[0, 0]);
            sum = crc32c(sum, &raw[0x7E..GOOD_OLD_INODE]);
            let mut stored = u32::from(u16_at(raw, 0x7C));
            let mut mask = 0xFFFF;
            if raw.len() > GOOD_OLD_INODE {
                sum = crc32c(sum, &raw[GOOD_OLD_INODE..0x82]);
                let mut rest = 0x82;
                if inode.has(0x82, 2) {
                    sum = crc32c(sum, &[0, 0]);
                    stored |= u32::from(u16_at(raw, 0x82)) << 16;
                    mask = 0xFFFF_FFFF;
                    rest = 0x84;
                }
                sum = crc32c(sum, &raw[rest..]);
            }
            if sum & mask != stored {
                return Err(Error::Checksum("an inode", block));
            }
        }
        if u16_at(&inode.raw, 0x1A) == 0 && !self.orphans.contains(&number) {
            return Err(Error::Corrupt("a directory names an inode with no links: a free one"));
        }
        Ok(inode)
    }

    /// What inode `number` says of its file.
    pub fn stat(&mut self, number: u32) -> Result<Stat, Error> {
        let inode = self.inode(number)?;
        let raw = &inode.raw;
        let time = |at: usize, extra: usize| Time::from_inode(u32_at(raw, at), if inode.has(extra, 4) { Some(u32_at(raw, extra)) } else { None });
        let created = if inode.has(0x90, 4) { Some(time(0x90, 0x94)) } else { None };
        Ok(Stat {
            inode: number,
            kind: inode.kind(),
            mode: inode.mode(),
            owner: u32::from(u16_at(raw, 0x2)) | u32::from(u16_at(raw, 0x78)) << 16,
            group: u32::from(u16_at(raw, 0x18)) | u32::from(u16_at(raw, 0x7A)) << 16,
            size: inode.size(),
            links: u16_at(raw, 0x1A),
            accessed: time(0x8, 0x8C),
            modified: time(0x10, 0x88),
            changed: time(0xC, 0x84),
            created,
        })
    }

    /// Bytes of the file `number` from `offset` into `out`: how many (0
    /// at its end). Holes, and extents allocated but not yet written,
    /// read as zeros.
    pub fn read(&mut self, number: u32, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        let inode = self.inode(number)?;
        match inode.kind() {
            Kind::Directory => return Err(Error::IsDirectory),
            Kind::File | Kind::Symlink => {}
            Kind::Special => return Ok(0),
        }
        self.read_inode(&inode, offset, out)
    }

    /// The target of the symbolic link `number`.
    pub fn read_link(&mut self, number: u32) -> Result<Vec<u8>, Error> {
        let inode = self.inode(number)?;
        if inode.kind() != Kind::Symlink {
            return Err(Error::NotLink);
        }
        let size = inode.size();
        if size == 0 || size >= 1 << self.block_shift {
            return Err(Error::Corrupt("a symbolic link's target is empty, or longer than a block"));
        }
        let size = size as usize;
        // Fast: the target in i_block itself - a link with no blocks (but
        // an extended attribute block's) and no inline data.
        let huge = self.ro_compat & RO_COMPAT_HUGE_FILE != 0;
        let attribute_sectors = if inode.xattr_block() != 0 { 1u64 << (self.block_shift - 9) } else { 0 };
        let fast = if inode.flags() & INODE_FLAG_EA_INODE != 0 {
            size < I_BLOCK_SIZE
        } else {
            !inode.inline() && inode.sectors(huge, self.block_shift).saturating_sub(attribute_sectors) == 0
        };
        if fast {
            if size >= I_BLOCK_SIZE {
                return Err(Error::Corrupt("a fast symbolic link is longer than its inode holds"));
            }
            return Ok(inode.i_block()[..size].to_vec());
        }
        let mut target = vec![0u8; size];
        let n = self.read_inode(&inode, 0, &mut target)?;
        target.truncate(n);
        Ok(target)
    }

    /// The same as `read`, of an inode read already.
    fn read_inode(&mut self, inode: &Inode, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        let size = inode.size();
        if offset >= size {
            return Ok(0);
        }
        let total = (size - offset).min(out.len() as u64) as usize;
        if inode.inline() {
            if self.incompat & INCOMPAT_INLINE_DATA == 0 {
                return Err(Error::Corrupt("an inode's data is inline on a volume without inline_data"));
            }
            let first = &inode.i_block()[..];
            let rest = inode.inline_attribute(7, b"data")?.unwrap_or(&[]);
            if size > (first.len() + rest.len()) as u64 {
                return Err(Error::Corrupt("an inline file is longer than its inode holds"));
            }
            for (n, byte) in out[..total].iter_mut().enumerate() {
                let at = offset as usize + n;
                *byte = if at < first.len() { first[at] } else { rest[at - first.len()] };
            }
            return Ok(total);
        }
        let shift = self.block_shift;
        let mask = (1u64 << shift) - 1;
        let mut done = 0;
        while done < total {
            let at = offset + done as u64;
            let within = (at & mask) as usize;
            let n = ((1usize << shift) - within).min(total - done);
            match self.map(inode, at >> shift)? {
                Some(block) => self.read_block_part(block, within, &mut out[done..done + n])?,
                None => out[done..done + n].fill(0),
            }
            done += n;
        }
        Ok(total)
    }

    /// Whether directories here may be hashed (dir_index), and a hashed
    /// one may be three levels deep (large_dir).
    pub(crate) fn dir_index(&self) -> (bool, bool) {
        (self.compat & COMPAT_DIR_INDEX != 0, self.incompat & INCOMPAT_LARGEDIR != 0)
    }
}

#[cfg(test)]
mod tests;
