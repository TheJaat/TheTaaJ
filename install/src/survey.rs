//! What is on a disk now (the installer's step 2 and its summary): its
//! table, each partition's size, kind and name, and the file system
//! found in it - so that a person sees what they are about to erase.
//!
//! Read from the disk's sectors only (`read`: a sector's number and room
//! for it, false if it could not be read), any bytes at all: a disk can
//! hold anything, and the survey is made before the person has chosen
//! it. Nothing here writes. A file system is told by its own marks - the
//! TaajFS superblock's magic (and its features: encrypted, user slots),
//! FAT's, exFAT's and NTFS's boot sectors, ext2/3/4's superblock magic,
//! Linux swap's signature, LUKS's and BitLocker's headers - never by the
//! table's type alone, which says what was meant, not what is there.

use alloc::string::String;
use alloc::vec::Vec;

use taajfs::partition::{self, Table, ESP_GUID, ESP_TYPE};

use crate::SECTOR;

/// A file system, as its marks say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fs {
    /// TaajFS; its volume id if it has one (version 20, volid-1): the
    /// running system's is never installed over (review round 1, S3).
    TaajFs { encrypted: bool, id: Option<[u8; 16]> },
    Fat,
    ExFat,
    Ntfs,
    /// ext2, ext3 or ext4 (Linux's).
    Ext,
    LinuxSwap,
    /// A LUKS header: Linux's encrypted disk.
    Luks,
    /// BitLocker: Windows' encrypted disk.
    BitLocker,
    /// Data of no kind known here.
    Unknown,
    /// Its first sectors all zero.
    Empty,
}

impl Fs {
    pub fn text(self) -> &'static str {
        match self {
            Fs::TaajFs { encrypted: true, .. } => "TaajFS, encrypted",
            Fs::TaajFs { encrypted: false, .. } => "TaajFS",
            Fs::Fat => "FAT",
            Fs::ExFat => "exFAT",
            Fs::Ntfs => "NTFS (Windows)",
            Fs::Ext => "ext4 (Linux)",
            Fs::LinuxSwap => "Linux swap",
            Fs::Luks => "LUKS, encrypted (Linux)",
            Fs::BitLocker => "BitLocker, encrypted (Windows)",
            Fs::Unknown => "data of an unknown kind",
            Fs::Empty => "empty",
        }
    }
}

/// A partition found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub first: u64,
    pub count: u64,
    /// What the table calls it, when that says more than its contents:
    /// "EFI system partition", "Microsoft reserved", "BIOS boot".
    pub role: Option<&'static str>,
    pub fs: Fs,
    /// Its GPT name, if any (printable characters only, 36 at most).
    pub name: String,
}

/// The table a disk has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableKind {
    /// A GPT; `primary` false: only its copy at the end was whole.
    Gpt { primary: bool },
    Mbr,
    None,
}

/// What is on a disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Survey {
    pub table: TableKind,
    pub parts: Vec<Part>,
    /// With no table: a file system that fills the disk, from sector 0.
    pub whole: Option<Fs>,
    /// Its first and last MiB are all zeros (and it has no table).
    pub blank: bool,
    /// Sectors that could not be read while looking.
    pub unreadable: bool,
}

/// The sectors looked at for a blank disk, at each end: 1 MiB.
pub const BLANK_SECTORS: u64 = 2048;

const MS_RESERVED_GUID: [u8; 16] = [0x16, 0xE3, 0xC9, 0xE3, 0x5C, 0x0B, 0xB8, 0x4D, 0x81, 0x7D, 0xF9, 0x2D, 0xF0, 0x02, 0x15, 0xAE];
const BIOS_BOOT_GUID: [u8; 16] = *b"Hah!IdontNeedEFI";

/// What is on a disk of `sectors`.
pub fn survey(sectors: u64, read: &mut dyn FnMut(u64, &mut [u8; SECTOR]) -> bool) -> Survey {
    let mut unreadable = false;
    let mut reading = |lba: u64, out: &mut [u8; SECTOR]| {
        let done = lba < sectors && read(lba, out);
        if !done {
            unreadable = true;
            out.fill(0);
        }
        done
    };
    let (table, parts) = match partition::table(sectors, &mut reading) {
        Table::Gpt { entries, primary } => {
            let parts = entries
                .into_iter()
                .map(|entry| {
                    let role = match entry.kind {
                        ESP_GUID => Some("EFI system partition"),
                        MS_RESERVED_GUID => Some("Microsoft reserved"),
                        BIOS_BOOT_GUID => Some("BIOS boot"),
                        _ => None,
                    };
                    let fs = match entry.kind {
                        // Reserved and BIOS boot partitions hold no files.
                        MS_RESERVED_GUID | BIOS_BOOT_GUID => Fs::Unknown,
                        _ => fs_at(entry.first, entry.count, &mut reading),
                    };
                    Part { first: entry.first, count: entry.count, role, fs, name: printable(&entry.name) }
                })
                .collect();
            (TableKind::Gpt { primary }, parts)
        }
        Table::Mbr(entries) => {
            let parts = entries
                .into_iter()
                .map(|entry| {
                    let role = match entry.kind {
                        ESP_TYPE => Some("EFI system partition"),
                        0x05 | 0x0F | 0x85 => Some("extended partition"),
                        _ => None,
                    };
                    let fs = match entry.kind {
                        // An extended partition's start is another table.
                        0x05 | 0x0F | 0x85 => Fs::Unknown,
                        _ => fs_at(entry.first, entry.count, &mut reading),
                    };
                    Part { first: entry.first, count: entry.count, role, fs, name: String::new() }
                })
                .collect();
            (TableKind::Mbr, parts)
        }
        Table::None => (TableKind::None, Vec::new()),
    };
    let whole = match table {
        TableKind::None => Some(fs_at(0, sectors, &mut reading)).filter(|fs| *fs != Fs::Empty && *fs != Fs::Unknown),
        _ => None,
    };
    let blank = table == TableKind::None && whole.is_none() && zeros(0, sectors.min(BLANK_SECTORS), &mut reading) && zeros(sectors.saturating_sub(BLANK_SECTORS), sectors, &mut reading);
    Survey { table, parts, whole, blank, unreadable }
}

/// Whether sectors `from` to `to` (not included) are all zeros.
fn zeros(from: u64, to: u64, read: &mut dyn FnMut(u64, &mut [u8; SECTOR]) -> bool) -> bool {
    let mut sector = [0u8; SECTOR];
    (from..to).all(|lba| read(lba, &mut sector) && sector.iter().all(|&b| b == 0))
}

/// The file system whose first sector is `first`, in `count` sectors.
fn fs_at(first: u64, count: u64, read: &mut dyn FnMut(u64, &mut [u8; SECTOR]) -> bool) -> Fs {
    let mut head = [[0u8; SECTOR]; 8];
    for (n, sector) in head.iter_mut().enumerate() {
        if (n as u64) < count {
            let _ = read(first + n as u64, sector);
        }
    }
    let s0 = &head[0];
    let magic = u32::from_le_bytes([s0[0], s0[1], s0[2], s0[3]]);
    if magic == taajfs::format::MAGIC {
        let features = u32::from_le_bytes([s0[28], s0[29], s0[30], s0[31]]);
        let id = taajfs::format::Superblock::parse(s0).volume_id();
        return Fs::TaajFs { encrypted: features & taajfs::format::FEATURE_ENCRYPTED != 0, id };
    }
    if &s0[..6] == b"LUKS\xba\xbe" {
        return Fs::Luks;
    }
    if &s0[3..11] == b"-FVE-FS-" {
        return Fs::BitLocker;
    }
    if &s0[3..11] == b"EXFAT   " {
        return Fs::ExFat;
    }
    if &s0[3..11] == b"NTFS    " {
        return Fs::Ntfs;
    }
    let boot_record = s0[510] == 0x55 && s0[511] == 0xAA;
    if boot_record && (&s0[54..59] == b"FAT12" || &s0[54..59] == b"FAT16" || &s0[82..87] == b"FAT32" || &s0[54..57] == b"FAT") {
        return Fs::Fat;
    }
    // ext2/3/4: the superblock at byte 1024, its magic 0xEF53 at 56.
    if head[2][56] == 0x53 && head[2][57] == 0xEF {
        return Fs::Ext;
    }
    // Linux swap: "SWAPSPACE2" at the end of its first 4 KiB page.
    if &head[7][SECTOR - 10..] == b"SWAPSPACE2" {
        return Fs::LinuxSwap;
    }
    if head.iter().all(|sector| sector.iter().all(|&b| b == 0)) {
        return Fs::Empty;
    }
    Fs::Unknown
}

/// A GPT name made safe to show: control characters dropped, 36 at most.
fn printable(name: &str) -> String {
    name.chars().filter(|c| !c.is_control() && *c != char::REPLACEMENT_CHARACTER).take(36).collect()
}

impl Survey {
    /// What is on the disk, a line each, as the installer shows it.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if self.blank {
            lines.push(String::from("Blank: no partitions, nothing written at its start or end."));
        } else {
            match self.table {
                TableKind::Gpt { primary: true } => lines.push(String::from("A GPT partition table.")),
                TableKind::Gpt { primary: false } => lines.push(String::from("A GPT partition table (its first copy damaged).")),
                TableKind::Mbr => lines.push(String::from("An MBR partition table.")),
                TableKind::None => match self.whole {
                    Some(fs) => lines.push(alloc::format!("No partitions: {} fills the disk.", fs.text())),
                    None => lines.push(String::from("No partition table; data of an unknown kind.")),
                },
            }
        }
        if matches!(self.table, TableKind::Gpt { .. } | TableKind::Mbr) && self.parts.is_empty() {
            lines.push(String::from("No partitions in it."));
        }
        for (n, part) in self.parts.iter().enumerate() {
            let mut line = alloc::format!("{}. {}", n + 1, crate::size_text(part.count));
            if let Some(role) = part.role {
                line.push_str(", ");
                line.push_str(role);
            }
            if !(part.role.is_some() && part.fs == Fs::Unknown) {
                line.push_str(", ");
                line.push_str(part.fs.text());
            }
            if !part.name.is_empty() {
                line.push_str(&alloc::format!(", \"{}\"", part.name));
            }
            lines.push(line);
        }
        if self.unreadable {
            lines.push(String::from("Some of it could not be read."));
        }
        lines
    }

    /// Whether anything is there that someone may want: not blank, and
    /// not only empty partitions.
    pub fn holds_data(&self) -> bool {
        !self.blank && (self.whole.is_some() || self.table == TableKind::None || self.parts.iter().any(|p| p.fs != Fs::Empty))
    }

    /// The volume ids of every TaajFS on it (S3: the running system's is
    /// refused).
    pub fn volume_ids(&self) -> Vec<[u8; 16]> {
        self.whole.iter().chain(self.parts.iter().map(|p| &p.fs)).filter_map(|fs| if let Fs::TaajFs { id: Some(id), .. } = fs { Some(*id) } else { None }).collect()
    }

    /// Where each partition found starts, and how far its first 64 KiB
    /// reach within it (B1: the erase zeroes them - a boot sector or
    /// superblock past the first MiB would otherwise survive inside the
    /// new TaajFS, and something that mounted it before could take it
    /// for the same volume).
    pub fn heads(&self) -> Vec<(u64, u64)> {
        self.parts.iter().map(|p| (p.first, p.count.min(HEAD_SECTORS))).collect()
    }
}

/// A partition's start the erase zeroes: 64 KiB.
pub const HEAD_SECTORS: u64 = 128;

impl Survey {
    /// Whether the disk holds a TaajFS whose volume id is `id`.
    pub fn holds_volume(&self, id: &[u8; 16]) -> bool {
        self.volume_ids().iter().any(|v| v == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use taajfs::partition::{gpt_table, Partition, BASIC_DATA_GUID, LINUX_GUID, TAAJFS_GUID};

    const LINUX_SWAP_GUID: [u8; 16] = [0x6D, 0xFD, 0x57, 0x06, 0xAB, 0xA4, 0xC4, 0x43, 0x84, 0xE5, 0x09, 0x33, 0xC8, 0x4B, 0x4F, 0x4F];

    fn on(disk: &[[u8; SECTOR]]) -> Survey {
        survey(disk.len() as u64, &mut |lba, out| match disk.get(lba as usize) {
            Some(sector) => {
                *out = *sector;
                true
            }
            None => false,
        })
    }

    fn gpt(disk: &mut [[u8; SECTOR]], partitions: &[([u8; 16], u64, u64, &str)]) {
        let length = disk.len() as u64;
        let partitions: Vec<_> = partitions.iter().map(|&(kind, first, count, name)| Partition { kind, guid: [2; 16], first, count, name }).collect();
        for (lba, sector) in gpt_table(length, [1; 16], &partitions).unwrap() {
            disk[lba as usize] = sector;
        }
    }

    fn fat(sector: &mut [u8; SECTOR]) {
        sector[0] = 0xEB;
        sector[54..62].copy_from_slice(b"FAT16   ");
        sector[510] = 0x55;
        sector[511] = 0xAA;
    }

    fn taajfs(sector: &mut [u8; SECTOR], encrypted: bool) {
        sector[..4].copy_from_slice(&taajfs::format::MAGIC.to_le_bytes());
        if encrypted {
            sector[28..32].copy_from_slice(&taajfs::format::FEATURE_ENCRYPTED.to_le_bytes());
        }
    }

    #[test]
    fn a_blank_disk() {
        let disk = vec![[0u8; SECTOR]; 8192];
        let s = on(&disk);
        assert!(s.blank && !s.holds_data() && !s.unreadable);
        assert_eq!(s.lines(), ["Blank: no partitions, nothing written at its start or end."]);
        // A byte in its last MiB: not blank, and unknown.
        let mut disk = disk;
        disk[8000][7] = 1;
        let s = on(&disk);
        assert!(!s.blank && s.holds_data());
        assert_eq!(s.lines(), ["No partition table; data of an unknown kind."]);
    }

    #[test]
    fn an_installed_taajthe_disk_and_a_windows_one() {
        let mut disk = vec![[0u8; SECTOR]; 16384];
        gpt(&mut disk, &[(ESP_GUID, 2048, 4096, "EFI system partition"), (TAAJFS_GUID, 6144, 8192, "TaajFS")]);
        fat(&mut disk[2048]);
        taajfs(&mut disk[6144], true);
        let s = on(&disk);
        assert_eq!(s.table, TableKind::Gpt { primary: true });
        assert_eq!(s.lines(), ["A GPT partition table.", "1. 2 MiB, EFI system partition, FAT, \"EFI system partition\"", "2. 4 MiB, TaajFS, encrypted, \"TaajFS\""]);
        // Windows: EFI, reserved, C: (NTFS), a recovery one (NTFS too),
        // a BitLocker D:.
        let mut disk = vec![[0u8; SECTOR]; 16384];
        gpt(&mut disk, &[(ESP_GUID, 2048, 200, "EFI system partition"), (MS_RESERVED_GUID, 2248, 32, "Microsoft reserved partition"), (BASIC_DATA_GUID, 2280, 8000, "Basic data partition"), (BASIC_DATA_GUID, 10280, 2000, "")]);
        disk[2280][3..11].copy_from_slice(b"NTFS    ");
        disk[10280][3..11].copy_from_slice(b"-FVE-FS-");
        let s = on(&disk);
        assert_eq!(s.parts.iter().map(|p| p.fs).collect::<Vec<_>>(), [Fs::Empty, Fs::Unknown, Fs::Ntfs, Fs::BitLocker]);
        assert_eq!(s.lines()[2], "2. 16 KiB, Microsoft reserved, \"Microsoft reserved partition\"");
        assert!(s.holds_data());
    }

    /// S3: a TaajFS's volume id read from its superblock - a real one,
    /// made and given an id by taajfs - and the partitions' heads.
    #[test]
    fn a_volume_s_id_is_found_and_each_partition_s_head() {
        let mut device = taajfs::MemDevice::new(64);
        taajfs::format_volume17(&mut device, 64).unwrap();
        let mut volume = taajfs::Volume::mount(device).unwrap();
        volume.set_volume_id([9; 16]).unwrap();
        let mut block = [0u8; taajfs::format::BLOCK_SIZE];
        taajfs::BlockDevice::read_block(volume.device_mut(), taajfs::format::SUPER_A, &mut block).unwrap();
        let mut disk = vec![[0u8; SECTOR]; 16384];
        gpt(&mut disk, &[(ESP_GUID, 2048, 4096, "EFI system partition"), (TAAJFS_GUID, 6144, 100, "TaajFS")]);
        disk[6144].copy_from_slice(&block[..SECTOR]);
        let s = on(&disk);
        assert_eq!(s.parts[1].fs, Fs::TaajFs { encrypted: false, id: Some([9; 16]) });
        assert!(s.holds_volume(&[9; 16]) && !s.holds_volume(&[8; 16]));
        assert_eq!(s.heads(), [(2048, HEAD_SECTORS), (6144, 100)]);
        // Without the volume-id feature (a version-17 volume's): none,
        // whatever the bytes where an id would be.
        disk[6144][28..32].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(on(&disk).volume_ids(), Vec::<[u8; 16]>::new());
    }

    #[test]
    fn mbr_sticks_and_whole_disk_volumes() {
        // A stick as shops sell it: one FAT32 partition by MBR.
        let mut disk = vec![[0u8; SECTOR]; 8192];
        disk[0][446 + 4] = 0x0C;
        disk[0][446 + 8..446 + 12].copy_from_slice(&2048u32.to_le_bytes());
        disk[0][446 + 12..446 + 16].copy_from_slice(&6144u32.to_le_bytes());
        disk[0][510] = 0x55;
        disk[0][511] = 0xAA;
        disk[2048][82..87].copy_from_slice(b"FAT32");
        disk[2048][510] = 0x55;
        disk[2048][511] = 0xAA;
        let s = on(&disk);
        assert_eq!((s.table, s.parts.len(), s.parts[0].fs), (TableKind::Mbr, 1, Fs::Fat));
        // A FAT volume that fills the disk: its boot sector's code is not
        // taken for entries.
        let mut disk = vec![[0u8; SECTOR]; 8192];
        fat(&mut disk[0]);
        for (n, b) in disk[0][446..510].iter_mut().enumerate() {
            *b = n as u8 | 0x21;
        }
        let s = on(&disk);
        assert_eq!((s.table, s.whole), (TableKind::None, Some(Fs::Fat)));
        // TheTaaJ's run disk: TaajFS from sector 0.
        let mut disk = vec![[0u8; SECTOR]; 8192];
        taajfs(&mut disk[0], false);
        assert_eq!(on(&disk).lines(), ["No partitions: TaajFS fills the disk."]);
        // Linux: ext4 and swap.
        let mut disk = vec![[0u8; SECTOR]; 16384];
        gpt(&mut disk, &[(LINUX_GUID, 2048, 4096, "root"), (LINUX_SWAP_GUID, 6144, 4096, "swap")]);
        disk[2048 + 2][56] = 0x53;
        disk[2048 + 2][57] = 0xEF;
        disk[6144 + 7][SECTOR - 10..].copy_from_slice(b"SWAPSPACE2");
        assert_eq!(on(&disk).parts.iter().map(|p| p.fs).collect::<Vec<_>>(), [Fs::Ext, Fs::LinuxSwap]);
    }

    #[test]
    fn a_disk_that_cannot_be_read_says_so() {
        let s = survey(8192, &mut |_, _| false);
        assert!(s.unreadable && !s.blank);
        assert!(s.lines().last().unwrap().contains("could not be read"));
    }

    #[test]
    fn any_bytes_give_a_survey_never_a_panic() {
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..1500 {
            let mut disk = vec![[0u8; SECTOR]; 4096 + (round % 7)];
            if round % 3 == 0 {
                gpt(&mut disk, &[(ESP_GUID, 2048, 100, "e"), (TAAJFS_GUID, 2148, 1000, "t")]);
            }
            for _ in 0..1 + next() % 40 {
                let length = disk.len();
                let lba = match next() % 3 {
                    0 => next() as usize % 40,
                    1 => length - 1 - next() as usize % 40,
                    _ => next() as usize % length,
                };
                disk[lba][next() as usize % SECTOR] = next() as u8;
            }
            if round % 2 == 0 {
                disk[0][510] = 0x55;
                disk[0][511] = 0xAA;
            }
            let s = on(&disk);
            assert!(s.parts.iter().all(|p| p.count > 0 && p.first + p.count <= disk.len() as u64 && p.name.chars().count() <= 36));
            assert!(!s.lines().is_empty());
        }
    }
}
