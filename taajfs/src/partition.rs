//! Where on a disk the TaajFS volume is: at its start, or in a
//! partition.
//!
//! A disk TheTaaJ made for itself (the run disk, the test disks) is one
//! TaajFS volume from sector 0. A USB stick made to boot from cannot
//! be: its first sector is the master boot record the BIOS runs, and it
//! holds the boot image (an ISO 9660 file system) and the EFI system
//! partition too. So the volume goes in a partition of its own, and the
//! MBR's partition table says where:
//!
//! ```text
//!   sector 0, bytes 446..510: four entries of 16 bytes
//!     +0  bootable flag (0x80) or 0
//!     +4  type: 0x7F for TaajFS ("for experimental operating systems")
//!     +8  first sector (u32, little-endian)
//!     +12 sector count (u32)
//!   bytes 510, 511: 0x55 0xAA, "this is a boot record"
//! ```
//!
//! A disk partitioned with a GUID partition table (GPT, K11), as a PC's
//! own disk is today, starts with an MBR too - a "protective" one, one
//! entry of type 0xEE covering the disk, so that tools which know only
//! MBRs see it full. The table itself is in sector 1, and a copy at the
//! disk's last sector:
//!
//! ```text
//!   the header (92 bytes): "EFI PART", the revision, its own size, its
//!     CRC32 (computed with that field zero), where it is and where the
//!     other copy is, the sectors partitions may use, the disk's GUID,
//!     where its entries are, how many and how big, and their CRC32
//!   each entry (128 bytes): the partition's type GUID, its own GUID,
//!     its first and last sector (the last included), attributes, and a
//!     name in UTF-16
//! ```
//!
//! TaajFS's type is a GUID of its own (`TAAJFS_GUID`), made at random,
//! as each system names its own. The table is believed only when both
//! CRCs say it is whole; a damaged primary is passed over for the copy,
//! as the UEFI specification says.

use alloc::vec::Vec;

/// The MBR partition type TaajFS volumes are given.
pub const TAAJFS_TYPE: u8 = 0x7F;

/// Bytes in a sector, as the MBR counts them.
pub const SECTOR: usize = 512;

/// TaajFS's partition type in a GUID partition table:
/// 63269D6B-DB35-4854-9CD8-787AF848B87B (a random, version-4 GUID made
/// for it), as it is stored: the first three fields little-endian.
pub const TAAJFS_GUID: [u8; 16] = [
    0x6b, 0x9d, 0x26, 0x63, 0x35, 0xdb, 0x54, 0x48, 0x9c, 0xd8, 0x78, 0x7a, 0xf8, 0x48, 0xb8, 0x7b,
];
/// The same, as tools write it (sgdisk's `-t 1:...`).
pub const TAAJFS_GUID_TEXT: &str = "63269D6B-DB35-4854-9CD8-787AF848B87B";

/// An EFI system partition's type (C12A7328-F81F-11D2-BA4B-00A0C93EC93B),
/// as it is stored: where UEFI firmware looks for a loader, and where an
/// installed TheTaaJ keeps its loader and kernels (K134).
pub const ESP_GUID: [u8; 16] = [
    0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b,
];

/// One partition of a table `gpt_table` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Partition<'a> {
    /// Its type: `TAAJFS_GUID`, `ESP_GUID`.
    pub kind: [u8; 16],
    /// Its own GUID.
    pub guid: [u8; 16],
    pub first: u64,
    pub count: u64,
    /// Its name, for partitioning tools (at most 36 UTF-16 units).
    pub name: &'a str,
}

/// An EFI system partition's type in an MBR (a USB stick's).
pub const ESP_TYPE: u8 = 0xEF;

/// The MBR type of a GPT disk's one protective entry.
pub const PROTECTIVE_TYPE: u8 = 0xEE;

/// Where `make` and tfstool put a TaajFS partition on a GPT disk they
/// make: 1 MiB in, as partitioning tools align them.
pub const GPT_FIRST: u64 = 2048;

/// The entries a table has room for (the size every tool uses), and
/// the sectors they take: 128 of 128 bytes, 32 sectors.
const GPT_ENTRIES: u32 = 128;
const GPT_ENTRY_SIZE: u32 = 128;
const GPT_ENTRY_SECTORS: u64 = (GPT_ENTRIES * GPT_ENTRY_SIZE) as u64 / SECTOR as u64;

/// The most a table read from a disk may say its entries take: what a
/// disk claims is not believed past this (4 MiB of entries is 32768 of
/// them, far more than any tool makes).
const GPT_ENTRIES_MAX_BYTES: u64 = 4 << 20;

/// The CRC32 every GPT field is checked with (IEEE 802.3, reflected,
/// as zlib's): `crc32_update(0xFFFF_FFFF, ...)`, then inverted.
fn crc32_update(mut crc: u32, bytes: &[u8]) -> u32 {
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    crc
}

/// The CRC32 of `bytes`.
pub fn crc32(bytes: &[u8]) -> u32 {
    !crc32_update(0xFFFF_FFFF, bytes)
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from(u32_at(bytes, at)) | u64::from(u32_at(bytes, at + 4)) << 32
}

/// Where on a disk of `disk_sectors` sectors the TaajFS volume is, read
/// through `read` (a sector's number and room for it; false if it could
/// not be read): (first sector, sector count) of the partition holding
/// it - an MBR partition of type 0x7F, or a GPT partition of type
/// TAAJFS_GUID - or None, and then the volume is the whole disk.
pub fn find_volume(disk_sectors: u64, read: &mut dyn FnMut(u64, &mut [u8; SECTOR]) -> bool) -> Option<(u64, u64)> {
    find_partition(disk_sectors, TAAJFS_TYPE, TAAJFS_GUID, read)
}

/// The EFI system partition (K132: where the kernels and their state
/// are): an MBR partition of type 0xEF, or a GPT one of `ESP_GUID`.
pub fn find_esp(disk_sectors: u64, read: &mut dyn FnMut(u64, &mut [u8; SECTOR]) -> bool) -> Option<(u64, u64)> {
    find_partition(disk_sectors, ESP_TYPE, ESP_GUID, read)
}

/// The MBR types a partition of somebody's files may have: FAT12, FAT16
/// (small and big), FAT32 (by CHS and by LBA), FAT16 by LBA; exFAT's
/// (J119), 0x07, which it shares with NTFS; and Linux's. The caller tells
/// them apart by what is in them.
pub const DATA_TYPES: [u8; 8] = [0x01, 0x04, 0x06, 0x0B, 0x0C, 0x0E, EXFAT_TYPE, LINUX_TYPE];

/// The MBR type of an exFAT partition (and of NTFS's, and once HPFS's).
pub const EXFAT_TYPE: u8 = 0x07;

/// GPT's "basic data" partition, EBD0A0A2-B9E5-4433-87C0-68B6B72699C7:
/// what Windows and most tools give a FAT (or NTFS, or exFAT) partition.
pub const BASIC_DATA_GUID: [u8; 16] = [0xA2, 0xA0, 0xD0, 0xEB, 0xE5, 0xB9, 0x33, 0x44, 0x87, 0xC0, 0x68, 0xB6, 0xB7, 0x26, 0x99, 0xC7];

/// Where somebody's files may be on a disk made elsewhere (J67, J119):
/// its partitions of DATA_TYPES, or of GPT's basic data and Linux types,
/// the biggest first (mnt-disks-1). What is in one the caller finds out,
/// and goes on to the next if it cannot read it: a Windows disk may have
/// a small "System Reserved" partition before the files', or an encrypted
/// one. Not the EFI system partition, which nearly every PC's disk starts
/// with and which holds only boot loaders: `find_esp` is for a disk with
/// nothing else. None at all for a disk that is one volume throughout:
/// the caller looks at sector 0 itself first.
pub fn find_data(disk_sectors: u64, read: &mut dyn FnMut(u64, &mut [u8; SECTOR]) -> bool) -> Vec<(u64, u64)> {
    let mut found = partitions_of(disk_sectors, &DATA_TYPES, &[BASIC_DATA_GUID, LINUX_GUID], read);
    found.sort_by_key(|&(_, count)| core::cmp::Reverse(count));
    found
}

/// Linux's MBR type for its file systems (ext2, ext3, ext4 and others).
pub const LINUX_TYPE: u8 = 0x83;

/// GPT's "Linux filesystem data" type, 0FC63DAF-8483-4772-8E79-3D69D8477DE4.
pub const LINUX_GUID: [u8; 16] = [0xAF, 0x3D, 0xC6, 0x0F, 0x83, 0x84, 0x72, 0x47, 0x8E, 0x79, 0x3D, 0x69, 0xD8, 0x47, 0x7D, 0xE4];

/// The first partition of MBR type `mbr_type`, or of GPT type `gpt_type`
/// (the MBR's own entries first): (first sector, sector count).
pub fn find_partition(disk_sectors: u64, mbr_type: u8, gpt_type: [u8; 16], read: &mut dyn FnMut(u64, &mut [u8; SECTOR]) -> bool) -> Option<(u64, u64)> {
    partitions_of(disk_sectors, &[mbr_type], &[gpt_type], read).first().copied()
}

/// The most partitions taken from one table: more than any disk made for
/// files has, and a bound on what a table made to be long costs.
const PARTITIONS_MAX: usize = 32;

/// The partitions of one of `mbr_types` in an MBR, or if it has none
/// those of `gpt_types` in a GPT (the primary table, or its copy if the
/// primary is damaged), in the table's order: (first sector, sector
/// count).
fn partitions_of(disk_sectors: u64, mbr_types: &[u8], gpt_types: &[[u8; 16]], read: &mut dyn FnMut(u64, &mut [u8; SECTOR]) -> bool) -> Vec<(u64, u64)> {
    let mut sector0 = [0u8; SECTOR];
    if !read(0, &mut sector0) {
        return Vec::new();
    }
    let found: Vec<_> = mbr_partitions(&sector0, disk_sectors, mbr_types).collect();
    if !found.is_empty() {
        return found;
    }
    if !protective(&sector0) || disk_sectors < 3 {
        return Vec::new();
    }
    // The primary table, or - if it is damaged - the copy at the end.
    let wanted = |kind: &[u8; 16]| gpt_types.contains(kind);
    let entries = gpt_entries(1, disk_sectors, read, &wanted, PARTITIONS_MAX).or_else(|| gpt_entries(disk_sectors - 1, disk_sectors, read, &wanted, PARTITIONS_MAX)).unwrap_or_default();
    entries.iter().map(|entry| (entry.first, entry.count)).collect()
}

/// Whether sector 0 is a GPT disk's protective MBR: a boot record with an
/// entry of type 0xEE.
fn protective(sector0: &[u8; SECTOR]) -> bool {
    sector0[510] == 0x55 && sector0[511] == 0xAA && (0..4).any(|n| sector0[446 + 16 * n + 4] == PROTECTIVE_TYPE)
}

/// A GPT entry in use: its type, where it lies, and its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GptEntry {
    pub kind: [u8; 16],
    pub first: u64,
    pub count: u64,
    /// Its name, UTF-16 read up to the first NUL (a character that is not
    /// one taken as U+FFFD).
    pub name: alloc::string::String,
}

/// An MBR entry in use: its type and where it lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MbrEntry {
    pub kind: u8,
    pub first: u64,
    pub count: u64,
}

/// What table a disk has, with every entry (the installer's survey, K12):
/// a GPT - the primary, or its copy if the primary is damaged - an MBR, or
/// none. Only entries that lie on the disk, where the table lets
/// partitions be (a GPT's usable sectors), are kept; at most
/// GPT_ENTRIES_LISTED of a GPT.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Table {
    Gpt { entries: Vec<GptEntry>, primary: bool },
    Mbr(Vec<MbrEntry>),
    /// No table: a blank disk, or one volume from sector 0.
    None,
}

/// The most entries of a GPT `table` keeps: the entries every tool makes.
pub const GPT_ENTRIES_LISTED: usize = GPT_ENTRIES as usize;

/// The table of a disk of `disk_sectors` sectors: see `Table`. A GPT's
/// protective MBR whose tables are both damaged is `Gpt` with no entries,
/// `primary` false. An MBR with no entry in use, or the boot sector of a
/// volume that fills the disk (a FAT stick's: its bytes where entries
/// would be are code), is `None` when no entry both has a type and fits.
pub fn table(disk_sectors: u64, read: &mut dyn FnMut(u64, &mut [u8; SECTOR]) -> bool) -> Table {
    let mut sector0 = [0u8; SECTOR];
    if !read(0, &mut sector0) {
        return Table::None;
    }
    if protective(&sector0) && disk_sectors >= 3 {
        let any = |kind: &[u8; 16]| *kind != [0; 16];
        if let Some(entries) = gpt_entries(1, disk_sectors, read, &any, GPT_ENTRIES_LISTED) {
            return Table::Gpt { entries, primary: true };
        }
        let entries = gpt_entries(disk_sectors - 1, disk_sectors, read, &any, GPT_ENTRIES_LISTED).unwrap_or_default();
        return Table::Gpt { entries, primary: false };
    }
    if sector0[510] != 0x55 || sector0[511] != 0xAA {
        return Table::None;
    }
    let entries: Vec<MbrEntry> = (0..4)
        .filter_map(|n| {
            let entry = &sector0[446 + 16 * n..446 + 16 * (n + 1)];
            let first = u64::from(u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]));
            let count = u64::from(u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]));
            let boot = entry[0] == 0 || entry[0] == 0x80;
            let fits = first > 0 && count > 0 && first.checked_add(count).is_some_and(|end| end <= disk_sectors);
            (entry[4] != 0 && boot && fits).then_some(MbrEntry { kind: entry[4], first, count })
        })
        .collect();
    if entries.is_empty() {
        Table::None
    } else {
        Table::Mbr(entries)
    }
}

/// The GPT whose header is in sector `lba`: None if it is not a whole,
/// consistent table; Some(its entries of the types `wanted` takes that
/// lie where partitions may, the first `most` of them), in the table's
/// order.
fn gpt_entries(lba: u64, disk_sectors: u64, read: &mut dyn FnMut(u64, &mut [u8; SECTOR]) -> bool, wanted: &dyn Fn(&[u8; 16]) -> bool, most: usize) -> Option<Vec<GptEntry>> {
    let mut header = [0u8; SECTOR];
    if !read(lba, &mut header) || &header[..8] != b"EFI PART" {
        return None;
    }
    let size = u32_at(&header, 12) as usize;
    if !(92..=SECTOR).contains(&size) {
        return None;
    }
    let stored = u32_at(&header, 16);
    let mut copy = header;
    copy[16..20].fill(0);
    if crc32(&copy[..size]) != stored || u64_at(&header, 24) != lba {
        return None;
    }
    let (first_usable, last_usable) = (u64_at(&header, 40), u64_at(&header, 48));
    let entries_lba = u64_at(&header, 72);
    let (count, entry_size) = (u64::from(u32_at(&header, 80)), u64::from(u32_at(&header, 84)));
    let entries_crc = u32_at(&header, 88);
    let bytes = count.checked_mul(entry_size)?;
    if first_usable > last_usable
        || last_usable >= disk_sectors
        || entry_size < 128
        || entry_size % 8 != 0
        || bytes == 0
        || bytes > GPT_ENTRIES_MAX_BYTES
        || entries_lba < 2
    {
        return None;
    }
    let sectors = bytes.div_ceil(SECTOR as u64);
    if entries_lba.checked_add(sectors)? > disk_sectors {
        return None;
    }
    // The entries, a sector at a time: their CRC over exactly `bytes`,
    // and those wanted that lie where partitions may.
    let mut crc = 0xFFFF_FFFF;
    let mut found = Vec::new();
    let mut entry = [0u8; 512];
    let mut filled = 0usize;
    let mut sector = [0u8; SECTOR];
    for n in 0..sectors {
        if !read(entries_lba + n, &mut sector) {
            return None;
        }
        let take = (bytes - n * SECTOR as u64).min(SECTOR as u64) as usize;
        crc = crc32_update(crc, &sector[..take]);
        // Entries may be bigger than a sector's share: gather each one.
        for &byte in &sector[..take] {
            if filled < entry.len() {
                entry[filled] = byte;
            }
            filled += 1;
            if filled as u64 == entry_size {
                let kind: [u8; 16] = entry[..16].try_into().expect("16 bytes");
                if found.len() < most && wanted(&kind) {
                    let (first, last) = (u64_at(&entry, 32), u64_at(&entry, 40));
                    if first >= first_usable && first <= last && last <= last_usable {
                        found.push(GptEntry { kind, first, count: last - first + 1, name: utf16_name(&entry[56..128]) });
                    }
                }
                filled = 0;
            }
        }
    }
    (!crc == entries_crc).then_some(found)
}

/// A GPT entry's name: UTF-16LE to the first NUL.
fn utf16_name(bytes: &[u8]) -> alloc::string::String {
    let units = bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).take_while(|&unit| unit != 0);
    char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
}

/// The sectors that make a disk of `disk_sectors` sectors a GPT disk with
/// one TaajFS partition, from `first` for `count` sectors: the protective
/// MBR, both headers and both copies of the entries - everything but the
/// partition's own contents. `disk` and `partition` are their GUIDs.
/// None if the partition does not fit between the two tables.
pub fn gpt_sectors(disk_sectors: u64, first: u64, count: u64, disk: [u8; 16], partition: [u8; 16]) -> Option<alloc::vec::Vec<(u64, [u8; SECTOR])>> {
    gpt_table(disk_sectors, disk, &[Partition { kind: TAAJFS_GUID, guid: partition, first, count, name: "TaajFS" }])
}

/// The same with any partitions, in this order (K12's installer: the
/// EFI system partition, then TaajFS). None if one is empty, does not
/// fit between the two tables, overlaps another, or has a name too long
/// - or if there are none, or more than a table holds.
pub fn gpt_table(disk_sectors: u64, disk: [u8; 16], partitions: &[Partition<'_>]) -> Option<alloc::vec::Vec<(u64, [u8; SECTOR])>> {
    let first_usable = 2 + GPT_ENTRY_SECTORS;
    let last_usable = disk_sectors.checked_sub(2 + GPT_ENTRY_SECTORS)?;
    if partitions.is_empty() || partitions.len() > GPT_ENTRIES as usize {
        return None;
    }
    for (n, p) in partitions.iter().enumerate() {
        let last = p.first.checked_add(p.count)?.checked_sub(1)?;
        if p.count == 0 || p.first < first_usable || last > last_usable || p.name.encode_utf16().count() > 36 {
            return None;
        }
        let apart = |q: &Partition<'_>| last < q.first || q.first + q.count - 1 < p.first;
        if !partitions[..n].iter().all(apart) {
            return None;
        }
    }
    let mut out = alloc::vec::Vec::new();

    // The protective MBR: one entry, type 0xEE, from sector 1 to the end
    // (or as far as 32 bits reach), its CHS fields as the spec gives.
    let mut mbr = [0u8; SECTOR];
    let entry = &mut mbr[446..462];
    entry[1..4].copy_from_slice(&[0x00, 0x02, 0x00]);
    entry[4] = PROTECTIVE_TYPE;
    entry[5..8].copy_from_slice(&[0xFF, 0xFF, 0xFF]);
    entry[8..12].copy_from_slice(&1u32.to_le_bytes());
    entry[12..16].copy_from_slice(&u32::try_from(disk_sectors - 1).unwrap_or(u32::MAX).to_le_bytes());
    mbr[510] = 0x55;
    mbr[511] = 0xAA;
    out.push((0, mbr));

    // The entries given, then empty ones to 128.
    let mut entries = alloc::vec![0u8; (GPT_ENTRIES * GPT_ENTRY_SIZE) as usize];
    for (p, entry) in partitions.iter().zip(entries.chunks_mut(GPT_ENTRY_SIZE as usize)) {
        entry[..16].copy_from_slice(&p.kind);
        entry[16..32].copy_from_slice(&p.guid);
        entry[32..40].copy_from_slice(&p.first.to_le_bytes());
        entry[40..48].copy_from_slice(&(p.first + p.count - 1).to_le_bytes());
        for (n, unit) in p.name.encode_utf16().enumerate() {
            entry[56 + 2 * n..58 + 2 * n].copy_from_slice(&unit.to_le_bytes());
        }
    }
    let entries_crc = crc32(&entries);

    // The two headers: each says where it is and where the other is.
    let header = |mine: u64, other: u64, entries_lba: u64| {
        let mut h = [0u8; SECTOR];
        h[..8].copy_from_slice(b"EFI PART");
        h[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        h[12..16].copy_from_slice(&92u32.to_le_bytes());
        h[24..32].copy_from_slice(&mine.to_le_bytes());
        h[32..40].copy_from_slice(&other.to_le_bytes());
        h[40..48].copy_from_slice(&first_usable.to_le_bytes());
        h[48..56].copy_from_slice(&last_usable.to_le_bytes());
        h[56..72].copy_from_slice(&disk);
        h[72..80].copy_from_slice(&entries_lba.to_le_bytes());
        h[80..84].copy_from_slice(&GPT_ENTRIES.to_le_bytes());
        h[84..88].copy_from_slice(&GPT_ENTRY_SIZE.to_le_bytes());
        h[88..92].copy_from_slice(&entries_crc.to_le_bytes());
        let crc = crc32(&h[..92]);
        h[16..20].copy_from_slice(&crc.to_le_bytes());
        h
    };
    let last_sector = disk_sectors - 1;
    let backup_entries = last_sector - GPT_ENTRY_SECTORS;
    out.push((1, header(1, last_sector, 2)));
    for (n, chunk) in entries.chunks(SECTOR).enumerate() {
        let mut sector = [0u8; SECTOR];
        sector.copy_from_slice(chunk);
        out.push((2 + n as u64, sector));
        out.push((backup_entries + n as u64, sector));
    }
    out.push((last_sector, header(last_sector, 1, backup_entries)));
    Some(out)
}

/// The first TaajFS partition in a master boot record (sector 0):
/// (first sector, sector count). None when sector 0 is not an MBR, or
/// lists no partition of type 0x7F, or lists one that does not fit on a
/// disk of `disk_sectors` sectors.
pub fn find_taajfs(sector0: &[u8; SECTOR], disk_sectors: u64) -> Option<(u64, u64)> {
    mbr_partitions(sector0, disk_sectors, &[TAAJFS_TYPE]).next()
}

/// The partitions in an MBR (sector 0) of one of `types` that fit on a
/// disk of `disk_sectors` sectors.
fn mbr_partitions<'a>(sector0: &'a [u8; SECTOR], disk_sectors: u64, types: &'a [u8]) -> impl Iterator<Item = (u64, u64)> + 'a {
    let entries = if sector0[510] == 0x55 && sector0[511] == 0xAA { 0..4 } else { 0..0 };
    entries.filter_map(move |n| {
        let entry = &sector0[446 + 16 * n..446 + 16 * (n + 1)];
        let first = u64::from(u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]));
        let count = u64::from(u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]));
        let fits = first > 0 && count > 0 && first + count <= disk_sectors;
        (types.contains(&entry[4]) && fits).then_some((first, count))
    })
}

/// Where an installed disk's BIOS boot code goes (K134's BIOS half): the
/// disk's stage1 (`diskboot.bin`, 2 KiB) right after the GPT's entries,
/// and stage2 after it - in the gap a GPT leaves before its first
/// partition at GPT_FIRST (a MiB, of which stage2 takes some 30 KiB).
pub const BIOS_STAGE1: u64 = 2 + GPT_ENTRY_SECTORS;
pub const BIOS_STAGE2: u64 = BIOS_STAGE1 + 4;

/// Makes a GPT disk boot by BIOS too: `mbr`'s code (mbr.bin) put into
/// the protective MBR `mbr_sector` (gpt_table's sector 0: its partition
/// entry and signature stay), told that stage1 is at BIOS_STAGE1; and
/// the sectors to write - `stage1` (diskboot.bin) there, told where
/// stage2 is and how long, and `stage2`. None if they are not what they
/// should be, or stage2 does not fit before `first_partition`.
pub fn bios_boot(
    mbr_sector: &mut [u8; SECTOR],
    first_partition: u64,
    mbr: &[u8],
    stage1: &[u8],
    stage2: &[u8],
) -> Option<alloc::vec::Vec<(u64, alloc::vec::Vec<u8>)>> {
    // mbr.bin: one sector, its code before 0x1B0 (where it reads stage1's
    // sector from). diskboot.bin: 2 KiB, starting with a short jump over
    // its two fields.
    if mbr.len() != SECTOR || mbr[510..] != [0x55, 0xAA] || stage1.len() != 2048 || stage1[0] != 0xEB {
        return None;
    }
    let stage2_sectors = stage2.len().div_ceil(SECTOR) as u64;
    if stage2.is_empty() || stage2_sectors > u64::from(u16::MAX) || BIOS_STAGE2 + stage2_sectors > first_partition {
        return None;
    }
    mbr_sector[..0x1B0].copy_from_slice(&mbr[..0x1B0]);
    mbr_sector[0x1B0..0x1B8].copy_from_slice(&BIOS_STAGE1.to_le_bytes());
    let mut first = stage1.to_vec();
    first[3..11].copy_from_slice(&BIOS_STAGE2.to_le_bytes());
    first[11..13].copy_from_slice(&(stage2_sectors as u16).to_le_bytes());
    let mut second = stage2.to_vec();
    second.resize(stage2_sectors as usize * SECTOR, 0);
    Some(alloc::vec![(BIOS_STAGE1, first), (BIOS_STAGE2, second)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mbr(entries: &[(u8, u32, u32)]) -> [u8; SECTOR] {
        let mut s = [0u8; SECTOR];
        for (n, &(kind, first, count)) in entries.iter().enumerate() {
            let e = &mut s[446 + 16 * n..446 + 16 * (n + 1)];
            e[4] = kind;
            e[8..12].copy_from_slice(&first.to_le_bytes());
            e[12..16].copy_from_slice(&count.to_le_bytes());
        }
        s[510] = 0x55;
        s[511] = 0xAA;
        s
    }

    #[test]
    fn the_stick_layout_is_found() {
        // As xorriso lays out build/stick64.img: the ISO, the EFI
        // system partition, TaajFS.
        let s = mbr(&[(0x17, 64, 4032), (0xEF, 4096, 8192), (TAAJFS_TYPE, 12288, 32768)]);
        assert_eq!(find_taajfs(&s, 12288 + 32768), Some((12288, 32768)));
        // And its EFI system partition (K132).
        let found = find_esp(12288 + 32768, &mut |lba, out| {
            *out = if lba == 0 { s } else { [0; SECTOR] };
            true
        });
        assert_eq!(found, Some((4096, 8192)));
    }

    #[test]
    fn anything_else_is_not() {
        // No signature: a TaajFS volume from sector 0, or nothing.
        let mut s = mbr(&[(TAAJFS_TYPE, 2048, 2048)]);
        s[511] = 0;
        assert_eq!(find_taajfs(&s, 1 << 20), None);
        // No 0x7F entry; a GPT's protective MBR.
        assert_eq!(find_taajfs(&mbr(&[(0x0C, 2048, 2048)]), 1 << 20), None);
        assert_eq!(find_taajfs(&mbr(&[(0xEE, 1, u32::MAX)]), 1 << 20), None);
        // One past the end of the disk, one at sector 0, an empty one.
        assert_eq!(find_taajfs(&mbr(&[(TAAJFS_TYPE, 2048, 2048)]), 4095), None);
        assert_eq!(find_taajfs(&mbr(&[(TAAJFS_TYPE, 0, 2048)]), 1 << 20), None);
        assert_eq!(find_taajfs(&mbr(&[(TAAJFS_TYPE, 2048, 0)]), 1 << 20), None);
        // The first that fits wins.
        let s = mbr(&[(TAAJFS_TYPE, 1 << 30, 8), (TAAJFS_TYPE, 100, 8)]);
        assert_eq!(find_taajfs(&s, 1 << 20), Some((100, 8)));
    }

    // ---- GPT (K11) ------------------------------------------------------

    #[test]
    fn crc32_is_the_one_everyone_uses() {
        // The standard check value of CRC-32/ISO-HDLC (zlib's crc32).
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    /// A disk in memory, made a GPT disk with one TaajFS partition.
    fn gpt_disk(sectors: u64, first: u64, count: u64) -> Vec<[u8; SECTOR]> {
        let mut disk = vec![[0u8; SECTOR]; sectors as usize];
        for (lba, sector) in gpt_sectors(sectors, first, count, [1; 16], [2; 16]).unwrap() {
            disk[lba as usize] = sector;
        }
        disk
    }

    fn find_on(disk: &[[u8; SECTOR]]) -> Option<(u64, u64)> {
        find_volume(disk.len() as u64, &mut |lba, out| match disk.get(lba as usize) {
            Some(sector) => {
                *out = *sector;
                true
            }
            None => false,
        })
    }

    fn data_on(disk: &[[u8; SECTOR]]) -> Vec<(u64, u64)> {
        find_data(disk.len() as u64, &mut |lba, out| match disk.get(lba as usize) {
            Some(sector) => {
                *out = *sector;
                true
            }
            None => false,
        })
    }

    /// A GPT disk of 8192 sectors with these partitions: (type, first,
    /// count).
    fn gpt_of(partitions: &[([u8; 16], u64, u64)]) -> Vec<[u8; SECTOR]> {
        let mut disk = vec![[0u8; SECTOR]; 8192];
        let partitions: Vec<_> = partitions.iter().map(|&(kind, first, count)| Partition { kind, guid: [2; 16], first, count, name: "a" }).collect();
        for (lba, sector) in gpt_table(8192, [1; 16], &partitions).unwrap() {
            disk[lba as usize] = sector;
        }
        disk
    }

    #[test]
    fn data_partitions_are_found_and_taajfs_is_not_taken_for_one() {
        // An MBR with a FAT32 (LBA) partition and a TaajFS one.
        let mut disk = vec![[0u8; SECTOR]; 4096];
        disk[0] = mbr(&[(0x0C, 2048, 1024), (TAAJFS_TYPE, 3072, 1024)]);
        assert_eq!(data_on(&disk), [(2048, 1024)]);
        assert_eq!(find_on(&disk), Some((3072, 1024)), "TaajFS's finder still finds its own");
        // Every type, one at a time; and some that are not.
        for kind in DATA_TYPES {
            disk[0] = mbr(&[(kind, 100, 200)]);
            assert_eq!(data_on(&disk), [(100, 200)], "type {kind:#x}");
        }
        for kind in [ESP_TYPE, TAAJFS_TYPE, 0x82, 0x05, 0] {
            disk[0] = mbr(&[(kind, 100, 200)]);
            assert_eq!(data_on(&disk), [], "type {kind:#x}");
        }
        // One past the disk's end is not believed, the others are.
        disk[0] = mbr(&[(0x0C, 4000, 1000), (0x83, 100, 200)]);
        assert_eq!(data_on(&disk), [(100, 200)]);
        // No table at all.
        assert_eq!(data_on(&vec![[0u8; SECTOR]; 4096]), []);
        // A TaajFS GPT disk has none, nor one with only an EFI partition.
        assert_eq!(data_on(&gpt_disk(8192, 2048, 4096)), []);
        assert_eq!(data_on(&gpt_of(&[(ESP_GUID, 2048, 4096)])), []);
        let disk = gpt_of(&[(BASIC_DATA_GUID, 2048, 4096)]);
        assert_eq!((data_on(&disk), find_on(&disk)), (vec![(2048, 4096)], None));
    }

    #[test]
    fn a_pc_s_data_partitions_come_biggest_first_and_its_efi_one_never() {
        // Windows by GPT: EFI, Microsoft's reserved one, C:, D:.
        let reserved = [0x16, 0xE3, 0xC9, 0xE3, 0x5C, 0x0B, 0xB8, 0x4D, 0x81, 0x7D, 0xF9, 0x2D, 0xF0, 0x02, 0x15, 0xAE];
        let disk = gpt_of(&[(ESP_GUID, 2048, 1000), (reserved, 3048, 100), (BASIC_DATA_GUID, 3148, 1500), (BASIC_DATA_GUID, 4648, 2000)]);
        assert_eq!(data_on(&disk), [(4648, 2000), (3148, 1500)]);
        // By MBR: "System Reserved", then the files; and Linux beside.
        let mut disk = vec![[0u8; SECTOR]; 8192];
        disk[0] = mbr(&[(EXFAT_TYPE, 100, 200), (EXFAT_TYPE, 300, 4000), (LINUX_TYPE, 4300, 3000)]);
        assert_eq!(data_on(&disk), [(300, 4000), (4300, 3000), (100, 200)]);
        // Linux by GPT; two of a size stay in the table's order.
        let disk = gpt_of(&[(ESP_GUID, 2048, 100), (LINUX_GUID, 3000, 500), (BASIC_DATA_GUID, 4000, 500)]);
        assert_eq!(data_on(&disk), [(3000, 500), (4000, 500)]);
        // As sgdisk prints Linux's type.
        let g = LINUX_GUID;
        let text = alloc::format!("{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}", g[3], g[2], g[1], g[0], g[5], g[4], g[7], g[6]);
        assert_eq!(text, "0FC63DAF-8483-4772");
    }

    fn table_of(disk: &[[u8; SECTOR]]) -> Table {
        table(disk.len() as u64, &mut |lba, out| match disk.get(lba as usize) {
            Some(sector) => {
                *out = *sector;
                true
            }
            None => false,
        })
    }

    #[test]
    fn a_disk_s_whole_table_is_read_for_the_installer() {
        // A GPT: every entry, any type, with its name.
        let reserved = [0x16, 0xE3, 0xC9, 0xE3, 0x5C, 0x0B, 0xB8, 0x4D, 0x81, 0x7D, 0xF9, 0x2D, 0xF0, 0x02, 0x15, 0xAE];
        let mut disk = gpt_of(&[(ESP_GUID, 2048, 1000), (reserved, 3048, 100), (BASIC_DATA_GUID, 3148, 1500)]);
        let Table::Gpt { entries, primary: true } = table_of(&disk) else { panic!("{:?}", table_of(&disk)) };
        assert_eq!(entries.iter().map(|e| (e.kind, e.first, e.count)).collect::<Vec<_>>(), [(ESP_GUID, 2048, 1000), (reserved, 3048, 100), (BASIC_DATA_GUID, 3148, 1500)]);
        assert!(entries.iter().all(|e| e.name == "a"));
        // The primary damaged: the copy, said so.
        disk[1][40] ^= 1;
        let Table::Gpt { entries, primary: false } = table_of(&disk) else { panic!() };
        assert_eq!(entries.len(), 3);
        // Both damaged: a GPT disk with nothing readable.
        let last = disk.len() - 1;
        disk[last][40] ^= 1;
        assert_eq!(table_of(&disk), Table::Gpt { entries: Vec::new(), primary: false });
        // An MBR's entries in use; an empty one, one past the disk's end
        // and one whose boot flag is neither 0 nor 0x80 left out.
        let mut disk = vec![[0u8; SECTOR]; 8192];
        disk[0] = mbr(&[(EXFAT_TYPE, 100, 200), (0, 300, 10), (LINUX_TYPE, 8000, 500), (0x0C, 400, 100)]);
        disk[0][446 + 48] = 0x13;
        assert_eq!(table_of(&disk), Table::Mbr(vec![MbrEntry { kind: EXFAT_TYPE, first: 100, count: 200 }]));
        // A blank disk; a boot record with no entry in use.
        let mut disk = vec![[0u8; SECTOR]; 8192];
        assert_eq!(table_of(&disk), Table::None);
        disk[0] = mbr(&[]);
        assert_eq!(table_of(&disk), Table::None);
        // A disk that cannot be read.
        assert_eq!(table(8192, &mut |_, _| false), Table::None);
    }

    #[test]
    fn any_sectors_give_a_table_never_a_panic() {
        // Fuzzed: random bytes in the first sectors and the last, a GPT's
        // header kept plausible half the time.
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..2000 {
            let mut disk = gpt_of(&[(ESP_GUID, 2048, 1000), (BASIC_DATA_GUID, 3148, 1500)]);
            let changes = 1 + next() % 8;
            for _ in 0..changes {
                let lba = match next() % 4 { 0 => 0, 1 => 1, 2 => 2 + next() as usize % 32, _ => disk.len() - 1 - next() as usize % 33 };
                let at = next() as usize % SECTOR;
                disk[lba][at] = next() as u8;
            }
            if round % 2 == 0 {
                disk[0][510] = 0x55;
                disk[0][511] = 0xAA;
            }
            let length = disk.len() as u64;
            let found = table_of(&disk);
            if let Table::Gpt { entries, .. } = &found {
                assert!(entries.iter().all(|e| e.count > 0 && e.first + e.count <= length));
            }
            if let Table::Mbr(entries) = &found {
                assert!(entries.iter().all(|e| e.count > 0 && e.first + e.count <= length));
            }
        }
    }

    #[test]
    fn a_table_of_very_many_partitions_is_read_to_a_bound() {
        let many: Vec<_> = (0..100).map(|n| (BASIC_DATA_GUID, 2048 + n * 10, 10)).collect();
        let found = data_on(&gpt_of(&many));
        assert_eq!(found.len(), PARTITIONS_MAX);
        assert_eq!(found[0], (2048, 10));
    }

    #[test]
    fn the_guids_are_the_ones_every_tool_writes() {
        // As sgdisk prints them: the first three fields little-endian.
        fn text(g: &[u8; 16]) -> alloc::string::String {
            alloc::format!(
                "{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
                g[3], g[2], g[1], g[0], g[5], g[4], g[7], g[6], g[8], g[9], g[10], g[11], g[12], g[13], g[14], g[15]
            )
        }
        assert_eq!(text(&ESP_GUID), "C12A7328-F81F-11D2-BA4B-00A0C93EC93B");
        assert_eq!(text(&BASIC_DATA_GUID), "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7");
        assert_eq!(text(&TAAJFS_GUID), TAAJFS_GUID_TEXT);
    }

    /// Re-seals a header after a test changed it, as a tool that wrote it
    /// so would: its CRC made right again.
    fn reseal(header: &mut [u8; SECTOR]) {
        header[16..20].fill(0);
        let crc = crc32(&header[..92]);
        header[16..20].copy_from_slice(&crc.to_le_bytes());
    }

    #[test]
    fn a_gpt_partition_is_found() {
        let disk = gpt_disk(1 << 16, GPT_FIRST, 8192);
        assert_eq!(find_on(&disk), Some((GPT_FIRST, 8192)));
        // Its MBR is a protective one: no 0x7F entry there.
        assert_eq!(find_taajfs(&disk[0], 1 << 16), None);
        assert_eq!(disk[0][446 + 4], PROTECTIVE_TYPE);
    }

    #[test]
    fn a_damaged_primary_table_is_passed_over_for_the_copy() {
        let sectors = 1 << 16;
        // The header's CRC wrong.
        let mut disk = gpt_disk(sectors, GPT_FIRST, 8192);
        disk[1][40] ^= 1;
        assert_eq!(find_on(&disk), Some((GPT_FIRST, 8192)));
        // The header whole but its entries changed: their CRC is wrong.
        let mut disk = gpt_disk(sectors, GPT_FIRST, 8192);
        disk[2][32] ^= 1;
        assert_eq!(find_on(&disk), Some((GPT_FIRST, 8192)));
        // Both copies damaged: no table at all.
        disk[(sectors - 1) as usize][40] ^= 1;
        assert_eq!(find_on(&disk), None);
        // The copy alone gone: the primary is enough.
        let mut disk = gpt_disk(sectors, GPT_FIRST, 8192);
        disk[(sectors - 1) as usize] = [0; SECTOR];
        assert_eq!(find_on(&disk), Some((GPT_FIRST, 8192)));
    }

    #[test]
    fn only_a_whole_sensible_table_is_believed() {
        let sectors = 1 << 16;
        // No protective MBR: not a GPT disk, whatever sector 1 holds.
        let mut disk = gpt_disk(sectors, GPT_FIRST, 8192);
        disk[0][446 + 4] = 0x0C;
        assert_eq!(find_on(&disk), None);
        // Another type of partition: the disk has no TaajFS partition.
        let mut disk = gpt_disk(sectors, GPT_FIRST, 8192);
        for lba in [2, sectors - 33] {
            disk[lba as usize][0] ^= 1;
        }
        let crc = crc32(&disk[2..34].concat());
        for lba in [1, sectors - 1] {
            disk[lba as usize][88..92].copy_from_slice(&crc.to_le_bytes());
            reseal(&mut disk[lba as usize]);
        }
        assert_eq!(find_on(&disk), None);
        // A header that claims entries past the disk, or a million of
        // them, or entries too small: not believed, nothing read.
        for (at, value) in [(72usize, sectors), (80, 1 << 20), (84, 64)] {
            let mut disk = gpt_disk(sectors, GPT_FIRST, 8192);
            for lba in [1, sectors - 1] {
                let header = &mut disk[lba as usize];
                if at == 72 {
                    header[at..at + 8].copy_from_slice(&value.to_le_bytes());
                } else {
                    header[at..at + 4].copy_from_slice(&(value as u32).to_le_bytes());
                }
                reseal(header);
            }
            assert_eq!(find_on(&disk), None, "field at {at}");
        }
        // A disk that cannot be read past sector 0.
        let disk = gpt_disk(sectors, GPT_FIRST, 8192);
        let found = find_volume(sectors, &mut |lba, out| {
            *out = disk[lba as usize];
            lba == 0
        });
        assert_eq!(found, None);
    }

    #[test]
    fn a_partition_outside_the_usable_sectors_is_not_used() {
        let sectors = 1 << 16;
        assert!(gpt_sectors(sectors, 33, 100, [1; 16], [2; 16]).is_none(), "over the primary table");
        assert!(gpt_sectors(sectors, GPT_FIRST, sectors, [1; 16], [2; 16]).is_none(), "over the copy");
        assert!(gpt_sectors(sectors, GPT_FIRST, 0, [1; 16], [2; 16]).is_none(), "empty");
        // Written by another tool, past the last usable sector: refused.
        let mut disk = gpt_disk(sectors, GPT_FIRST, 8192);
        let last = (sectors - 1).to_le_bytes();
        for lba in [2, sectors - 33] {
            disk[lba as usize][40..48].copy_from_slice(&last);
        }
        let crc = crc32(&disk[2..34].concat());
        for lba in [1, sectors - 1] {
            disk[lba as usize][88..92].copy_from_slice(&crc.to_le_bytes());
            reseal(&mut disk[lba as usize]);
        }
        assert_eq!(find_on(&disk), None);
    }

    #[test]
    fn an_installed_disk_has_its_efi_partition_then_taajfs() {
        // As K12's installer lays a disk out: 32 MiB of EFI system
        // partition at 1 MiB, TaajFS after it to the end.
        let sectors = 1 << 17;
        let esp = Partition { kind: ESP_GUID, guid: [3; 16], first: GPT_FIRST, count: 65536, name: "EFI system partition" };
        let taajfs = Partition { kind: TAAJFS_GUID, guid: [4; 16], first: GPT_FIRST + 65536, count: sectors - 34 - (GPT_FIRST + 65536), name: "TaajFS" };
        let mut disk = vec![[0u8; SECTOR]; sectors as usize];
        for (lba, sector) in gpt_table(sectors, [1; 16], &[esp, taajfs]).unwrap() {
            disk[lba as usize] = sector;
        }
        // TaajFS is found though it is the second entry, and the EFI
        // partition by its own type (K132).
        assert_eq!(find_on(&disk), Some((taajfs.first, taajfs.count)));
        let esp_found = find_esp(sectors, &mut |lba, out| {
            *out = disk[lba as usize];
            true
        });
        assert_eq!(esp_found, Some((esp.first, esp.count)));
        // The first entry is the EFI partition's, by its type and place.
        assert_eq!(disk[2][..16], ESP_GUID);
        assert_eq!(u64_at(&disk[2], 32), GPT_FIRST);
        assert_eq!(u64_at(&disk[2], 40), GPT_FIRST + 65535);
        // Both copies of the entries, and the copy alone is enough.
        let mut copy_only = disk.clone();
        copy_only[1] = [0; SECTOR];
        assert_eq!(find_on(&copy_only), Some((taajfs.first, taajfs.count)));
    }

    #[test]
    fn partitions_that_overlap_or_do_not_fit_make_no_table() {
        let sectors = 1 << 16;
        let p = |first, count| Partition { kind: TAAJFS_GUID, guid: [2; 16], first, count, name: "x" };
        assert!(gpt_table(sectors, [1; 16], &[p(2048, 100), p(2147, 10)]).is_none(), "one sector shared");
        assert!(gpt_table(sectors, [1; 16], &[p(4096, 100), p(2048, 2049)]).is_none(), "the second before, reaching into the first");
        assert!(gpt_table(sectors, [1; 16], &[p(2048, 100), p(2148, 10)]).is_some(), "end to end");
        assert!(gpt_table(sectors, [1; 16], &[]).is_none());
        let long = Partition { name: "a name of thirty-seven characters, too", ..p(2048, 10) };
        assert!(gpt_table(sectors, [1; 16], &[long]).is_none());
        // gpt_sectors is the one-partition case, unchanged.
        assert_eq!(gpt_sectors(sectors, 2048, 100, [1; 16], [2; 16]), gpt_table(sectors, [1; 16], &[Partition { name: "TaajFS", ..p(2048, 100) }]));
    }

    #[test]
    fn an_mbr_partition_is_still_found_first() {
        let mut disk = vec![[0u8; SECTOR]; 1 << 12];
        disk[0] = mbr(&[(TAAJFS_TYPE, 2048, 1024)]);
        assert_eq!(find_on(&disk), Some((2048, 1024)));
        // And a disk with no table at all is the volume itself.
        let blank = vec![[0u8; SECTOR]; 1 << 12];
        assert_eq!(find_on(&blank), None);
    }

    #[test]
    fn a_gpt_disk_is_made_to_boot_by_bios_too() {
        let table = gpt_table(1 << 16, [1; 16], &[Partition { kind: ESP_GUID, guid: [2; 16], first: GPT_FIRST, count: 2048, name: "EFI system partition" }]).unwrap();
        let mut mbr_sector = table[0].1;
        let mut mbr = [0x90u8; SECTOR];
        mbr[510] = 0x55;
        mbr[511] = 0xAA;
        let mut stage1 = alloc::vec![0u8; 2048];
        stage1[0] = 0xEB;
        let stage2 = alloc::vec![7u8; 1000];
        let writes = bios_boot(&mut mbr_sector, GPT_FIRST, &mbr, &stage1, &stage2).unwrap();
        // The code, and where stage1 is; the protective entry and signature kept.
        assert_eq!(mbr_sector[..0x1B0], mbr[..0x1B0]);
        assert_eq!(mbr_sector[0x1B0..0x1B8], BIOS_STAGE1.to_le_bytes());
        assert_eq!(mbr_sector[446..], table[0].1[446..]);
        // stage1 told where stage2 is (after it) and how long (2 sectors).
        assert_eq!(writes[0].0, 34);
        assert_eq!(writes[0].1[3..11], 38u64.to_le_bytes());
        assert_eq!(writes[0].1[11..13], 2u16.to_le_bytes());
        assert_eq!((writes[1].0, writes[1].1.len()), (38, 1024));
        // What is not boot code, or does not fit before the partition.
        assert!(bios_boot(&mut mbr_sector, GPT_FIRST, &mbr[..511], &stage1, &stage2).is_none());
        assert!(bios_boot(&mut mbr_sector, GPT_FIRST, &mbr, &stage1[..2047], &stage2).is_none());
        assert!(bios_boot(&mut mbr_sector, GPT_FIRST, &mbr, &stage1, &[]).is_none());
        assert!(bios_boot(&mut mbr_sector, 39, &mbr, &stage1, &stage2).is_none());
        assert!(bios_boot(&mut mbr_sector, 40, &mbr, &stage1, &stage2).is_some());
        assert!(bios_boot(&mut mbr_sector, GPT_FIRST, &mbr, &stage1, &alloc::vec![0; 1 << 20]).is_none());
    }
}
