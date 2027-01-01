//! The boot sector: the BIOS parameter block, which says what kind of
//! FAT a volume is and where its parts are; and `format`.
//!
//! ```text
//!   reserved sectors   the boot sector first (and on FAT32 the FSInfo
//!                      sector and a copy of the boot sector)
//!   FATs               the table, usually twice: for each cluster, the
//!                      next of its file, or free, or the last
//!   root directory     FAT12 and FAT16 only: a fixed number of entries
//!   data               clusters, numbered from 2
//! ```
//!
//! The kind is decided by the number of clusters alone, as Microsoft's
//! specification says: fewer than 4085 is FAT12, fewer than 65525
//! FAT16, more FAT32.

use crate::device::{DeviceError, Sectors, SECTOR};
use alloc::vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Fat12,
    Fat16,
    Fat32,
}

impl Kind {
    /// A table entry's value from here on means "the last cluster".
    pub fn end_of_chain(self) -> u32 {
        match self {
            Kind::Fat12 => 0xFF8,
            Kind::Fat16 => 0xFFF8,
            Kind::Fat32 => 0x0FFF_FFF8,
        }
    }

    /// What is written for "the last cluster".
    pub fn end_mark(self) -> u32 {
        match self {
            Kind::Fat12 => 0xFFF,
            Kind::Fat16 => 0xFFFF,
            Kind::Fat32 => 0x0FFF_FFFF,
        }
    }

    /// A bad cluster's mark.
    pub fn bad(self) -> u32 {
        self.end_of_chain() - 1
    }
}

/// Where everything is, in the volume's own sectors.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub kind: Kind,
    /// Bytes in the volume's sector: 512, 1024, 2048 or 4096.
    pub sector_size: u32,
    pub cluster_sectors: u32,
    pub fat_start: u64,
    pub fat_sectors: u64,
    pub fats: u32,
    /// The FAT that is read: the first, unless FAT32's flags say the
    /// copies are not kept the same and name another.
    pub active_fat: u32,
    /// Whether every copy of the FAT is written.
    pub mirrored: bool,
    /// FAT12 and FAT16: the root directory's place and size.
    pub root_start: u64,
    pub root_sectors: u64,
    pub root_entries: u32,
    /// FAT32: the root directory's first cluster.
    pub root_cluster: u32,
    pub fsinfo: Option<u64>,
    pub data_start: u64,
    /// Data clusters: they are numbered 2 to clusters + 1.
    pub clusters: u32,
    pub total_sectors: u64,
}

impl Layout {
    pub fn cluster_bytes(&self) -> u32 {
        self.sector_size * self.cluster_sectors
    }

    /// The first sector of a data cluster.
    pub fn cluster_sector(&self, cluster: u32) -> u64 {
        self.data_start + u64::from(cluster - 2) * u64::from(self.cluster_sectors)
    }
}

fn u16_at(b: &[u8], at: usize) -> u32 {
    u32::from(u16::from_le_bytes([b[at], b[at + 1]]))
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// Reads the boot sector's parameters. Err if this is no FAT volume, or
/// one that does not fit on a device of `device_sectors`.
pub fn layout(sector0: &[u8; SECTOR], device_sectors: u64) -> Result<Layout, &'static str> {
    let b = sector0;
    if b[510] != 0x55 || b[511] != 0xAA {
        return Err("no boot sector signature");
    }
    if b[0] != 0xEB && b[0] != 0xE9 {
        return Err("no jump at the boot sector's start");
    }
    let sector_size = u16_at(b, 11);
    if !matches!(sector_size, 512 | 1024 | 2048 | 4096) {
        return Err("a sector size FAT does not have");
    }
    let cluster_sectors = u32::from(b[13]);
    if cluster_sectors == 0 || !cluster_sectors.is_power_of_two() || cluster_sectors * sector_size > 64 * 1024 {
        return Err("a cluster size FAT does not have");
    }
    let reserved = u64::from(u16_at(b, 14));
    let fats = u32::from(b[16]);
    let root_entries = u16_at(b, 17);
    let total16 = u16_at(b, 19);
    let fat16_size = u16_at(b, 22);
    let total32 = u32_at(b, 32);
    if reserved == 0 || fats == 0 {
        return Err("no reserved sectors, or no FAT");
    }
    let total_sectors = u64::from(if total16 != 0 { total16 } else { total32 });
    let fat_sectors = u64::from(if fat16_size != 0 { fat16_size } else { u32_at(b, 36) });
    if fat_sectors == 0 || total_sectors == 0 {
        return Err("no FAT size or no size");
    }
    let root_sectors = (u64::from(root_entries) * 32).div_ceil(u64::from(sector_size));
    let fat_start = reserved;
    let root_start = fat_start + u64::from(fats) * fat_sectors;
    let data_start = root_start + root_sectors;
    if data_start >= total_sectors {
        return Err("no room for data");
    }
    let clusters = (total_sectors - data_start) / u64::from(cluster_sectors);
    let kind = if clusters < 4085 {
        Kind::Fat12
    } else if clusters < 65525 {
        Kind::Fat16
    } else {
        Kind::Fat32
    };
    if clusters > 0x0FFF_FFF5 {
        return Err("more clusters than FAT32 can number");
    }
    let clusters = clusters as u32;
    // The FAT must have an entry for every cluster.
    let entry_bits: u64 = match kind {
        Kind::Fat12 => 12,
        Kind::Fat16 => 16,
        Kind::Fat32 => 32,
    };
    if (u64::from(clusters) + 2) * entry_bits > fat_sectors * u64::from(sector_size) * 8 {
        return Err("a FAT too small for its clusters");
    }
    let scale = u64::from(sector_size) / SECTOR as u64;
    if total_sectors * scale > device_sectors {
        return Err("a volume bigger than its disk");
    }
    let (root_cluster, fsinfo, mirrored, active_fat) = if kind == Kind::Fat32 {
        if fat16_size != 0 || root_entries != 0 {
            return Err("FAT32 with FAT16's fields");
        }
        let flags = u16_at(b, 40);
        let root_cluster = u32_at(b, 44);
        if root_cluster < 2 || root_cluster >= clusters + 2 {
            return Err("a root directory outside the volume");
        }
        let fsinfo = u16_at(b, 48);
        let fsinfo = (fsinfo != 0 && fsinfo != 0xFFFF && u64::from(fsinfo) < reserved).then_some(u64::from(fsinfo));
        let mirrored = flags & 0x80 == 0;
        let active = if mirrored { 0 } else { flags & 0x0F };
        if active >= fats {
            return Err("an active FAT that is not there");
        }
        (root_cluster, fsinfo, mirrored, active)
    } else {
        if root_entries == 0 {
            return Err("FAT12 or FAT16 with no root directory");
        }
        (0, None, true, 0)
    };
    Ok(Layout {
        kind,
        sector_size,
        cluster_sectors,
        fat_start,
        fat_sectors,
        fats,
        active_fat,
        mirrored,
        root_start,
        root_sectors,
        root_entries,
        root_cluster,
        fsinfo,
        data_start,
        clusters,
        total_sectors,
    })
}

/// Makes a new, empty FAT volume on all of `device`: FAT12 up to 4 MiB,
/// FAT16 up to 512 MiB, FAT32 above, unless `kind` says which; clusters
/// as big as they must be for that kind, and two FATs, as mkfs.fat
/// makes them. `serial` is the volume's serial number, `label` its name
/// (up to 11 characters, "NO NAME" if empty).
pub fn format<D: Sectors>(device: &mut D, kind: Option<Kind>, serial: u32, label: &str) -> Result<Kind, DeviceError> {
    let total = device.sectors().min(u64::from(u32::MAX));
    if total < 64 {
        return Err(DeviceError::new("too small for a FAT volume"));
    }
    let kind = kind.unwrap_or(if total <= 8 * 1024 {
        Kind::Fat12
    } else if total <= 1024 * 1024 {
        Kind::Fat16
    } else {
        Kind::Fat32
    });
    let (reserved, root_entries): (u64, u64) = match kind {
        Kind::Fat32 => (32, 0),
        _ => (1, 512),
    };
    let fats = 2u64;
    let root_sectors = root_entries * 32 / SECTOR as u64;
    let bits: u64 = match kind {
        Kind::Fat12 => 12,
        Kind::Fat16 => 16,
        Kind::Fat32 => 32,
    };
    // The smallest clusters that keep the count under the kind's limit
    // (FAT32: Microsoft's sizes, and at least 65525 clusters).
    let (low, high): (u64, u64) = match kind {
        Kind::Fat12 => (1, 4084),
        Kind::Fat16 => (4085, 65524),
        Kind::Fat32 => (65525, 0x0FFF_FFF5),
    };
    let mut chosen = None;
    let start = if kind == Kind::Fat32 {
        match total {
            t if t <= 16 * 1024 * 1024 => 8,
            t if t <= 32 * 1024 * 1024 => 16,
            t if t <= 64 * 1024 * 1024 => 32,
            _ => 64,
        }
    } else {
        1
    };
    let mut candidates = [1u64, 2, 4, 8, 16, 32, 64, 128];
    if kind == Kind::Fat32 {
        // Biggest first down from Microsoft's size, so small volumes
        // still get enough clusters.
        candidates.reverse();
    }
    for &cluster_sectors in candidates.iter().filter(|&&c| if kind == Kind::Fat32 { c <= start } else { c >= start }) {
        // The FAT's size and the clusters it covers depend on each other:
        // grow the FAT until it covers them.
        let mut fat_sectors = 1u64;
        loop {
            let data = total.saturating_sub(reserved + fats * fat_sectors + root_sectors);
            let clusters = data / cluster_sectors;
            let needed = ((clusters + 2) * bits).div_ceil(8).div_ceil(SECTOR as u64);
            if needed <= fat_sectors {
                if clusters >= low && clusters <= high {
                    chosen = Some((cluster_sectors, fat_sectors, clusters));
                }
                break;
            }
            fat_sectors = needed;
        }
        if chosen.is_some() {
            break;
        }
    }
    let Some((cluster_sectors, fat_sectors, clusters)) = chosen else {
        return Err(DeviceError::new("no cluster size gives that kind of FAT this size"));
    };

    // The boot sector.
    let mut boot = [0u8; SECTOR];
    boot[0] = 0xEB;
    boot[1] = if kind == Kind::Fat32 { 0x58 } else { 0x3C };
    boot[2] = 0x90;
    boot[3..11].copy_from_slice(b"TheTaaJ ");
    boot[11..13].copy_from_slice(&(SECTOR as u16).to_le_bytes());
    boot[13] = cluster_sectors as u8;
    boot[14..16].copy_from_slice(&(reserved as u16).to_le_bytes());
    boot[16] = fats as u8;
    boot[17..19].copy_from_slice(&(root_entries as u16).to_le_bytes());
    if total < 0x10000 && kind != Kind::Fat32 {
        boot[19..21].copy_from_slice(&(total as u16).to_le_bytes());
    } else {
        boot[32..36].copy_from_slice(&(total as u32).to_le_bytes());
    }
    boot[21] = 0xF8; // a fixed disk
    if kind != Kind::Fat32 {
        boot[22..24].copy_from_slice(&(fat_sectors as u16).to_le_bytes());
    }
    boot[24..26].copy_from_slice(&63u16.to_le_bytes());
    boot[26..28].copy_from_slice(&255u16.to_le_bytes());
    let mut name = [b' '; 11];
    let label = if label.is_empty() { "NO NAME" } else { label };
    for (n, c) in label.bytes().take(11).enumerate() {
        name[n] = c.to_ascii_uppercase();
    }
    let extended = if kind == Kind::Fat32 {
        boot[36..40].copy_from_slice(&(fat_sectors as u32).to_le_bytes());
        boot[44..48].copy_from_slice(&2u32.to_le_bytes()); // the root: cluster 2
        boot[48..50].copy_from_slice(&1u16.to_le_bytes()); // FSInfo
        boot[50..52].copy_from_slice(&6u16.to_le_bytes()); // the boot sector's copy
        64
    } else {
        36
    };
    boot[extended] = 0x80; // the drive
    boot[extended + 2] = 0x29; // the fields after are there
    boot[extended + 3..extended + 7].copy_from_slice(&serial.to_le_bytes());
    boot[extended + 7..extended + 18].copy_from_slice(&name);
    boot[extended + 18..extended + 26].copy_from_slice(match kind {
        Kind::Fat12 => b"FAT12   ",
        Kind::Fat16 => b"FAT16   ",
        Kind::Fat32 => b"FAT32   ",
    });
    // Code that says the disk is not for booting: int 0x10 prints, then
    // it waits for a key and reboots, as mkfs.fat's does.
    let code_at = extended + 26;
    let message = b"This is not a bootable disk.\r\n";
    let code: [u8; 18] = [
        0x0E, 0x1F, // push cs; pop ds
        0xBE, 0, 0, // mov si, message (filled below)
        0xAC, // lodsb
        0x22, 0xC0, // and al, al
        0x74, 0x0B, // jz key
        0x56, // push si
        0xB4, 0x0E, // mov ah, 0x0e
        0xBB, 0x07, 0x00, // mov bx, 7
        0xCD, 0x10, // int 0x10
    ];
    let tail: [u8; 9] = [
        0x5E, // pop si
        0xEB, 0xF0, // jmp lodsb
        0x32, 0xE4, // xor ah, ah
        0xCD, 0x16, // int 0x16
        0xCD, 0x19, // int 0x19
    ];
    let message_at = code_at + code.len() + tail.len();
    boot[code_at..code_at + code.len()].copy_from_slice(&code);
    boot[code_at + 3..code_at + 5].copy_from_slice(&((0x7C00 + message_at) as u16).to_le_bytes());
    boot[code_at + code.len()..message_at].copy_from_slice(&tail);
    boot[message_at..message_at + message.len()].copy_from_slice(message);
    // The jump goes to the code.
    boot[1] = (code_at - 2) as u8;
    boot[510] = 0x55;
    boot[511] = 0xAA;

    // Everything up to the data (and FAT32's root cluster) cleared.
    let clear_to = reserved + fats * fat_sectors + root_sectors + if kind == Kind::Fat32 { cluster_sectors } else { 0 };
    let zeros = vec![0u8; 64 * SECTOR];
    let mut at = 0;
    while at < clear_to {
        let n = (clear_to - at).min(64);
        device.write(at, &zeros[..n as usize * SECTOR])?;
        at += n;
    }
    device.write(0, &boot)?;
    if kind == Kind::Fat32 {
        let mut info = [0u8; SECTOR];
        info[0..4].copy_from_slice(&0x4161_5252u32.to_le_bytes());
        info[484..488].copy_from_slice(&0x6141_7272u32.to_le_bytes());
        info[488..492].copy_from_slice(&((clusters - 1) as u32).to_le_bytes()); // all but the root's
        info[492..496].copy_from_slice(&3u32.to_le_bytes());
        info[508..512].copy_from_slice(&0xAA55_0000u32.to_le_bytes());
        device.write(1, &info)?;
        device.write(6, &boot)?;
        device.write(7, &info)?;
    }
    // A label is in the root directory too, as its first entry: fsck.fat
    // wants both or neither.
    if name != *b"NO NAME    " {
        let mut entry = [0u8; SECTOR];
        entry[..11].copy_from_slice(&name);
        entry[11] = 0x08;
        let root = reserved + fats * fat_sectors;
        device.write(root, &entry)?;
    }
    // The table's first entries: the media byte, "clean", and FAT32's
    // root directory, one cluster long.
    let mut first = [0u8; SECTOR];
    match kind {
        Kind::Fat12 => first[..3].copy_from_slice(&[0xF8, 0xFF, 0xFF]),
        Kind::Fat16 => first[..4].copy_from_slice(&[0xF8, 0xFF, 0xFF, 0xFF]),
        Kind::Fat32 => {
            first[..4].copy_from_slice(&0x0FFF_FFF8u32.to_le_bytes());
            first[4..8].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes());
            first[8..12].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes());
        }
    }
    for n in 0..fats {
        device.write(reserved + n * fat_sectors, &first)?;
    }
    device.flush()?;
    Ok(kind)
}

/// The smallest and biggest volumes `format_as_mkfs_fat` makes: 16 and
/// 128 MiB, in sectors - FAT16 with clusters of 4 sectors, where
/// dosfstools' choices were measured (selfbuild-6) and are the few
/// below. The EFI partitions of TheTaaJ's images are 32 MiB (the PC's
/// and AArch64's); the installer's, 64 MiB, is made by `format`.
pub const MKFS_FAT_SECTORS: (u64, u64) = (32 * 1024, 256 * 1024);

/// Makes a new FAT16 volume on all of `device` as dosfstools' mkfs.fat
/// (4.2) makes one in an image file - `mkfs.fat -C -n LABEL IMAGE KIB` -
/// byte for byte, for TheTaaJ to make the EFI partitions of its own
/// images (tools/esptool, selfbuild-6). `serial` is the volume id
/// (mkfs.fat takes SOURCE_DATE_EPOCH's seconds), `stamp` the label
/// entry's FAT date and time (the same moment, UTC). Only sizes in
/// MKFS_FAT_SECTORS; `format` makes any size, in TheTaaJ's own layout.
///
/// What mkfs.fat chooses, for these sizes: 4 sectors a cluster, two
/// FATs, 512 root entries; the FAT as long as its count of clusters
/// needs, rounded up to whole clusters, and the reserved sectors (1)
/// rounded up to a cluster too, so the data starts on a cluster; the
/// volume's size whole tracks (any sectors past the last left out); for an
/// image file (no disk to ask) 32 sectors a track and 2 heads up to 16
/// MiB, 4 to 32, 8 to 128; its OEM name, and its boot code and message.
pub fn format_as_mkfs_fat<D: Sectors>(device: &mut D, serial: u32, label: &str, stamp: (u16, u16)) -> Result<Kind, DeviceError> {
    let total = device.sectors();
    if total < MKFS_FAT_SECTORS.0 || total > MKFS_FAT_SECTORS.1 {
        return Err(DeviceError::new("mkfs.fat's layout is known here for 16 to 128 MiB only"));
    }
    // The heads of its made-up geometry by the image's size; then whole
    // tracks of 32 sectors: what is past the last is left out, as
    // mkfs.fat leaves it.
    let heads: u16 = match total {
        t if t <= 32 * 1024 => 2,
        t if t <= 64 * 1024 => 4,
        _ => 8,
    };
    let total = total / 32 * 32;
    let sector = SECTOR as u64;
    let (cluster, fats, root_entries) = (4u64, 2u64, 512u64);
    let align = |sectors: u64| sectors.div_ceil(cluster) * cluster;
    let reserved = align(1);
    let root_sectors = align(root_entries * 32 / sector);
    // dosfstools' setup_tables for FAT16: clusters as the space allows,
    // the FAT's length for them, aligned; then the clusters it leaves.
    let data = total - reserved - root_sectors;
    let first_guess = (data * sector + fats * 4) / (cluster * sector + fats * 2);
    let fat_sectors = align(((first_guess + 2) * 2).div_ceil(sector));
    let clusters = (data - fats * fat_sectors) / cluster;
    if !(4085..=65524).contains(&clusters) {
        return Err(DeviceError::new("not a FAT16 size"));
    }
    // The label as given, as mkfs.fat keeps it (small letters too).
    if label.is_empty() || label.len() > 11 || !label.bytes().all(|c| c.is_ascii_graphic() || c == b' ') {
        return Err(DeviceError::new("a label is 1 to 11 ASCII characters"));
    }
    let mut name = [b' '; 11];
    name[..label.len()].copy_from_slice(label.as_bytes());

    let mut boot = [0u8; SECTOR];
    boot[..3].copy_from_slice(&[0xEB, 0x3C, 0x90]);
    boot[3..11].copy_from_slice(b"mkfs.fat");
    boot[11..13].copy_from_slice(&(SECTOR as u16).to_le_bytes());
    boot[13] = cluster as u8;
    boot[14..16].copy_from_slice(&(reserved as u16).to_le_bytes());
    boot[16] = fats as u8;
    boot[17..19].copy_from_slice(&(root_entries as u16).to_le_bytes());
    if total < 0x10000 {
        boot[19..21].copy_from_slice(&(total as u16).to_le_bytes());
    } else {
        boot[32..36].copy_from_slice(&(total as u32).to_le_bytes());
    }
    boot[21] = 0xF8;
    boot[22..24].copy_from_slice(&(fat_sectors as u16).to_le_bytes());
    boot[24..26].copy_from_slice(&32u16.to_le_bytes());
    boot[26..28].copy_from_slice(&heads.to_le_bytes());
    boot[36] = 0x80;
    boot[38] = 0x29;
    boot[39..43].copy_from_slice(&serial.to_le_bytes());
    boot[43..54].copy_from_slice(&name);
    boot[54..62].copy_from_slice(b"FAT16   ");
    // mkfs.fat's code: prints the message by int 0x10, waits for a key
    // (int 0x16), reboots (int 0x19); its bytes as it writes them.
    let code: [u8; 29] = [
        0x0E, 0x1F, 0xBE, 0x5B, 0x7C, 0xAC, 0x22, 0xC0, 0x74, 0x0B, 0x56, 0xB4, 0x0E, 0xBB, 0x07, 0x00, 0xCD, 0x10, 0x5E, 0xEB, 0xF0,
        0x32, 0xE4, 0xCD, 0x16, 0xCD, 0x19, 0xEB, 0xFE,
    ];
    let message = b"This is not a bootable disk.  Please insert a bootable floppy and\r\npress any key to try again ... \r\n";
    boot[62..62 + code.len()].copy_from_slice(&code);
    boot[62 + code.len()..62 + code.len() + message.len()].copy_from_slice(message);
    boot[510] = 0x55;
    boot[511] = 0xAA;

    let clear_to = reserved + fats * fat_sectors + root_sectors;
    let zeros = vec![0u8; 64 * SECTOR];
    let mut at = 0;
    while at < clear_to {
        let n = (clear_to - at).min(64);
        device.write(at, &zeros[..n as usize * SECTOR])?;
        at += n;
    }
    device.write(0, &boot)?;
    let mut first = [0u8; SECTOR];
    first[..4].copy_from_slice(&[0xF8, 0xFF, 0xFF, 0xFF]);
    for n in 0..fats {
        device.write(reserved + n * fat_sectors, &first)?;
    }
    // The label, first in the root directory, dated: created, accessed
    // and written at `stamp`.
    {
        let (date, time) = stamp;
        let mut entry = [0u8; SECTOR];
        entry[..11].copy_from_slice(&name);
        entry[11] = 0x08;
        entry[14..16].copy_from_slice(&time.to_le_bytes());
        entry[16..18].copy_from_slice(&date.to_le_bytes());
        entry[18..20].copy_from_slice(&date.to_le_bytes());
        entry[22..24].copy_from_slice(&time.to_le_bytes());
        entry[24..26].copy_from_slice(&date.to_le_bytes());
        device.write(reserved + fats * fat_sectors, &entry)?;
    }
    device.flush()?;
    Ok(Kind::Fat16)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::MemDisk;

    fn sector0(disk: &mut MemDisk) -> [u8; SECTOR] {
        let mut s = [0u8; SECTOR];
        disk.read(0, &mut s).unwrap();
        s
    }

    #[test]
    fn format_makes_each_kind_by_size() {
        for (sectors, kind) in [(4096u64, Kind::Fat12), (64 * 1024, Kind::Fat16), (1100 * 1024, Kind::Fat32)] {
            let mut disk = MemDisk::new(sectors);
            assert_eq!(format(&mut disk, None, 1, "").unwrap(), kind);
            let layout = layout(&sector0(&mut disk), sectors).unwrap();
            assert_eq!(layout.kind, kind, "{sectors} sectors");
            assert!(layout.data_start + u64::from(layout.clusters) * u64::from(layout.cluster_sectors) <= sectors);
        }
    }

    #[test]
    fn format_makes_the_kind_asked_for() {
        let mut disk = MemDisk::new(140 * 1024);
        assert_eq!(format(&mut disk, Some(Kind::Fat32), 1, "").unwrap(), Kind::Fat32);
        let layout = layout(&sector0(&mut disk), 140 * 1024).unwrap();
        assert_eq!(layout.kind, Kind::Fat32);
        assert_eq!(layout.root_cluster, 2);
        assert_eq!(layout.fsinfo, Some(1));
        let mut disk = MemDisk::new(2048);
        assert!(format(&mut disk, Some(Kind::Fat32), 1, "").is_err(), "too few clusters for FAT32");
    }

    #[test]
    fn format_as_mkfs_fat_writes_what_mkfs_fat_wrote() {
        // `SOURCE_DATE_EPOCH=1797929671 mkfs.fat -C -n TAAJESP x 16384`
        // (dosfstools 4.2): its boot sector's fields and the label's
        // entry, as it wrote them (selfbuild-6; the whole image compared
        // with mkfs.fat's for 251 sizes from 16 to 128 MiB then).
        let epoch = 1_797_929_671u64;
        let mut disk = MemDisk::new(32 * 1024);
        assert_eq!(format_as_mkfs_fat(&mut disk, epoch as u32, "TAAJESP", crate::volume::unix_to_fat(epoch)), Ok(Kind::Fat16));
        let fields: [u8; 62] = [
            0xEB, 0x3C, 0x90, 0x6D, 0x6B, 0x66, 0x73, 0x2E, 0x66, 0x61, 0x74, 0x00, 0x02, 0x04, 0x04, 0x00, 0x02, 0x00, 0x02, 0x00, 0x80,
            0xF8, 0x20, 0x00, 0x20, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x00, 0x29, 0xC7, 0x3A, 0x2A,
            0x6B, 0x54, 0x41, 0x41, 0x4A, 0x45, 0x53, 0x50, 0x20, 0x20, 0x20, 0x20, 0x46, 0x41, 0x54, 0x31, 0x36, 0x20, 0x20, 0x20,
        ];
        assert_eq!(disk.bytes[..62], fields);
        assert_eq!(&disk.bytes[510..512], &[0x55, 0xAA]);
        let label: [u8; 32] = [
            0x54, 0x41, 0x41, 0x4A, 0x45, 0x53, 0x50, 0x20, 0x20, 0x20, 0x20, 0x08, 0x00, 0x00, 0xCF, 0x46, 0x96, 0x5D, 0x96, 0x5D, 0x00,
            0x00, 0xCF, 0x46, 0x96, 0x5D, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];
        assert_eq!(disk.bytes[68 * SECTOR..68 * SECTOR + 32], label);
        let layout = layout(&sector0(&mut disk), 32 * 1024).unwrap();
        assert_eq!((layout.kind, layout.clusters, layout.data_start), (Kind::Fat16, 8167, 100));
        // Outside the sizes it knows, and with no label, it refuses.
        for sectors in [MKFS_FAT_SECTORS.0 - 1, MKFS_FAT_SECTORS.1 + 1] {
            assert!(format_as_mkfs_fat(&mut MemDisk::new(sectors), 1, "TAAJESP", (0, 0)).is_err(), "{sectors}");
        }
        assert!(format_as_mkfs_fat(&mut MemDisk::new(32 * 1024), 1, "", (0, 0)).is_err());
    }

    #[test]
    fn layout_refuses_what_is_not_fat() {
        let mut s = [0u8; SECTOR];
        assert!(layout(&s, 100).is_err());
        s[510] = 0x55;
        s[511] = 0xAA;
        assert!(layout(&s, 100).is_err());
        let mut disk = MemDisk::new(4096);
        format(&mut disk, None, 1, "").unwrap();
        assert!(layout(&sector0(&mut disk), 4000).is_err(), "bigger than its disk");
    }
}
