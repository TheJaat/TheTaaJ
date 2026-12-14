//! The names sticks are served under (K78's rest): every stick but the
//! system's disk is a disk of its own, registered as `usb.disk`, then
//! `usb.disk.2`, `usb.disk.3`, ... - each with a channel that may write
//! and one that only reads, as `disk` and `disk.look` are.
//!
//! A name is held by a stick (its USB slot) while it is in. Pulled out,
//! the stick gives its name back: what was asked of it and not yet
//! answered is answered "nothing in the drive", its channels are closed
//! (a client's later requests fail at once, never wait) and the name is
//! withdrawn. Put back - in any port - it is given the lowest name free,
//! as a new stick is. Kept here, apart from the driver, so the rules are
//! tested on the host.

/// Names at once: one stick in each of usbstorage's places but the
/// system disk's.
pub const NAMES: usize = 7;

/// The name with number `n` (0: `usb.disk`, 1: `usb.disk.2`, ...).
pub const fn name(n: usize) -> &'static str {
    match n {
        0 => "usb.disk",
        1 => "usb.disk.2",
        2 => "usb.disk.3",
        3 => "usb.disk.4",
        4 => "usb.disk.5",
        5 => "usb.disk.6",
        _ => "usb.disk.7",
    }
}

/// The read-only channel's name beside it: `usb.disk.look`, ...
pub const fn look_name(n: usize) -> &'static str {
    match n {
        0 => "usb.disk.look",
        1 => "usb.disk.2.look",
        2 => "usb.disk.3.look",
        3 => "usb.disk.4.look",
        4 => "usb.disk.5.look",
        5 => "usb.disk.6.look",
        _ => "usb.disk.7.look",
    }
}

/// Which stick (by USB slot) holds which name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Names {
    held: [Option<u8>; NAMES],
}

impl Names {
    pub const fn new() -> Names {
        Names { held: [None; NAMES] }
    }

    /// A name for the stick in `slot`: the lowest free one, or the one it
    /// already has. None when all are held.
    pub fn give(&mut self, slot: u8) -> Option<usize> {
        if let Some(n) = self.of(slot) {
            return Some(n);
        }
        let n = self.held.iter().position(Option::is_none)?;
        self.held[n] = Some(slot);
        Some(n)
    }

    /// The stick in `slot` is gone: its name, now free, if it had one.
    pub fn take_back(&mut self, slot: u8) -> Option<usize> {
        let n = self.of(slot)?;
        self.held[n] = None;
        Some(n)
    }

    /// The name the stick in `slot` holds.
    pub fn of(&self, slot: u8) -> Option<usize> {
        self.held.iter().position(|&s| s == Some(slot))
    }

    /// Every name given up at once (usb started again: every slot it had
    /// handed out is gone).
    pub fn clear(&mut self) -> impl Iterator<Item = usize> + '_ {
        self.held.iter_mut().enumerate().filter_map(|(n, held)| held.take().map(|_| n))
    }
}

/// What tells one stick from another, for finding the system's disk
/// again (after usbstorage or usb starts again, or the stick is put
/// back) - never the order sticks are found in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    pub vendor: u16,
    pub product: u16,
    /// The unit serial number (SCSI VPD 0x80), if it has one.
    pub serial: [u8; crate::storage::SERIAL_MAX],
    pub serial_length: u8,
    /// Where it is: its root port and route - what tells sticks apart
    /// when they have no serial number.
    pub port: u8,
    pub route: u32,
}

impl Identity {
    pub fn has_serial(&self) -> bool {
        self.serial_length > 0
    }

    /// The same stick: the same make and serial number - or, for sticks
    /// without one, the same make in the same place.
    pub fn same_stick(&self, other: &Identity) -> bool {
        if (self.vendor, self.product) != (other.vendor, other.product) || self.has_serial() != other.has_serial() {
            return false;
        }
        if self.has_serial() {
            self.serial[..usize::from(self.serial_length)] == other.serial[..usize::from(other.serial_length)]
        } else {
            (self.port, self.route) == (other.port, other.route)
        }
    }
}

/// Which stick is the system's disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// This one (its index among those given).
    Stick(usize),
    /// None: no stick is it (or none is in).
    Nothing,
    /// None: more than one could be, and choosing one would be by order
    /// - which could make the wrong stick the system's disk.
    Ambiguous,
}

/// The system's disk among `sticks` (None: an empty place). `wanted`:
/// the stick that was it before (this boot), if one was. A stick
/// matching `wanted`, if exactly one does; with no `wanted`, the only
/// stick, if there is only one. Two that match, or several and nothing
/// to tell them by: none, said as ambiguous.
pub fn choose(sticks: &[Option<Identity>], wanted: Option<&Identity>) -> Choice {
    let mut found = None;
    for (n, stick) in sticks.iter().enumerate() {
        let Some(stick) = stick else { continue };
        if wanted.is_some_and(|w| !w.same_stick(stick)) {
            continue;
        }
        if found.is_some() {
            return Choice::Ambiguous;
        }
        found = Some(n);
    }
    found.map_or(Choice::Nothing, Choice::Stick)
}

/// The disk the system booted from, as the loaders read it off the disk
/// (TheBootloader's bootdisk.h) and the kernel hands it on: the MBR's
/// disk signature, or GPT's disk GUID. The first way to find the
/// system's stick: what is written on it, not what it is or where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BootDisk {
    pub kind: u8,
    pub length: u8,
    pub id: [u8; 16],
}

/// As the kernel's abi says them (`BOOT_DISK_*`; this crate has no
/// dependencies - usbstorage checks they agree when it is built).
pub const BOOT_DISK_SIZE: usize = 18;
pub const BOOT_DISK_MBR: u8 = 1;
pub const BOOT_DISK_GPT: u8 = 2;

/// The MBR's disk signature: bytes 440-443 of sector 0.
const MBR_SIGNATURE: usize = 440;
/// GPT's disk GUID, in its header (sector 1).
const GPT_GUID: usize = 512 + 56;

impl BootDisk {
    /// As init lends it (`BOOT_DISK_SIZE` bytes): None if the
    /// loader knew none, or it makes no sense.
    pub fn from_bytes(bytes: &[u8]) -> Option<BootDisk> {
        let &[kind, length, ref id @ ..] = bytes.get(..BOOT_DISK_SIZE)? else { return None };
        let fits = matches!((kind, length), (BOOT_DISK_MBR, 4) | (BOOT_DISK_GPT, 16));
        let mut disk = BootDisk { kind, length, id: [0; 16] };
        disk.id[..usize::from(length).min(16)].copy_from_slice(&id[..usize::from(length).min(16)]);
        (fits && disk.id != [0; 16]).then_some(disk)
    }

    /// The identity written on a disk, from its first two 512-byte
    /// sectors, read as the loaders read it: a protective MBR (an entry
    /// of type 0xEE) and "EFI PART" in sector 1 - its GUID; else the
    /// MBR's signature. None without 55 AA, or an identity of zeroes.
    pub fn of_disk(start: &[u8]) -> Option<BootDisk> {
        if start.len() < 1024 || start[510..512] != [0x55, 0xAA] {
            return None;
        }
        let protective = (0..4).any(|entry| start[446 + 16 * entry + 4] == 0xEE);
        let (kind, at, length) = if protective {
            if &start[512..520] != b"EFI PART" {
                return None;
            }
            (BOOT_DISK_GPT, GPT_GUID, 16)
        } else {
            (BOOT_DISK_MBR, MBR_SIGNATURE, 4)
        };
        let mut disk = BootDisk { kind, length: length as u8, id: [0; 16] };
        disk.id[..length].copy_from_slice(&start[at..at + length]);
        (disk.id != [0; 16]).then_some(disk)
    }

    /// The same, for a disk that may be the one booted from: `boot`
    /// itself when one of the disk's GPT partitions bears its GUID.
    ///
    /// A UEFI loader knows the partition it was loaded from by the
    /// firmware's device path, and that names the partition's own GUID
    /// where a GPT disk is meant to be named by the disk's (boot-stick-1):
    /// compared with the disk's alone, a disk installed under UEFI was
    /// never the one booted from. Both are unique, so either tells; and
    /// an installed disk keeps the loader it was installed with. Where
    /// the entries are, and how many are looked through, as in
    /// `volume::find`.
    pub fn of_disk_or_partition(start: &[u8], boot: Option<&BootDisk>, read: &mut dyn FnMut(u64) -> Option<[u8; 512]>) -> Option<BootDisk> {
        let disk = BootDisk::of_disk(start);
        match boot {
            Some(boot) if boot.kind == BOOT_DISK_GPT && disk.is_some_and(|d| d.kind == BOOT_DISK_GPT) && disk != Some(*boot) => {
                let entry = volume::gpt_entry(start, read, |e| e[..16] != [0; 16] && e[16..32] == boot.id);
                entry.map_or(disk, |_| Some(*boot))
            }
            _ => disk,
        }
    }
}

/// The TaajFS volume id (usb-volid-1; TaajFS version 20, volid-1): 16
/// bytes in the volume's own superblock, kept wherever the volume is
/// copied or moved. Read as the loaders read it (TheBootloader's
/// bootdisk.h, `BootDiskVolumeId`), from the first sector of each of the
/// volume's two superblock slots - block 0, and block 1 eight sectors
/// on:
///
/// ```text
///  0  magic 0x5346414A          4  version >= 20
///  8  block size 4096          16  generation
/// 28  features: 0x10, an id    72  the id, 16 bytes
/// 88  CRC-32 (zlib's) of bytes 0-87
/// ```
///
/// A slot whose CRC does not hold is not trusted; of two that hold, the
/// higher generation's. No dependency on `taajfs`: only what the format
/// promises the loaders, which this must agree with byte for byte.
pub mod volume {
    pub const MAGIC: u32 = 0x5346_414A;
    pub const VERSION: u32 = 20;
    pub const BLOCK_SIZE: u32 = 4096;
    pub const FEATURE: u32 = 0x10;
    pub const ID_AT: usize = 72;
    pub const CHECK_AT: usize = 88;
    /// Slot 1's first sector, counted from the volume's first.
    pub const SLOT1_SECTOR: u64 = BLOCK_SIZE as u64 / 512;

    fn le32(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    }

    /// zlib's CRC-32 (IEEE, reflected), a bit at a time: 88 bytes, twice.
    pub fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }

    /// One slot's id and generation, if it has an id that holds.
    pub fn of_slot(sector: &[u8]) -> Option<([u8; 16], u32)> {
        if sector.len() < CHECK_AT + 4
            || le32(sector, 0) != MAGIC
            || le32(sector, 4) < VERSION
            || le32(sector, 8) != BLOCK_SIZE
            || le32(sector, 28) & FEATURE == 0
            || crc32(&sector[..CHECK_AT]) != le32(sector, CHECK_AT)
        {
            return None;
        }
        let id: [u8; 16] = sector[ID_AT..ID_AT + 16].try_into().ok()?;
        (id != [0; 16]).then_some((id, le32(sector, 16)))
    }

    /// TaajFS's MBR partition type, and its GPT type GUID as stored
    /// (63269D6B-DB35-4854-9CD8-787AF848B87B; taajfs's partition.rs).
    pub const MBR_TYPE: u8 = 0x7F;
    pub const GPT_TYPE: [u8; 16] = [0x6b, 0x9d, 0x26, 0x63, 0x35, 0xdb, 0x54, 0x48, 0x9c, 0xd8, 0x78, 0x7a, 0xf8, 0x48, 0xb8, 0x7b];
    /// The most GPT entries looked through.
    pub const GPT_ENTRIES_MAX: u32 = 128;

    fn le64(bytes: &[u8], at: usize) -> u64 {
        u64::from(le32(bytes, at)) | u64::from(le32(bytes, at + 4)) << 32
    }

    /// Where on a disk its TaajFS volume starts, as the loaders find it
    /// (bootdisk.h's `BootDiskFindVolume`): sector 0 when the disk is one
    /// volume, an MBR's 0x7F entry, or a GPT's TaajFS entry - the
    /// entries read through `read` (None: unreadable). A partition too
    /// small for two slots is passed over. The GPT's CRCs are not
    /// checked: a wrong start finds only slots whose CRC fails.
    pub fn find(start: &[u8], read: &mut dyn FnMut(u64) -> Option<[u8; 512]>) -> Option<u64> {
        let (sector0, sector1) = (start.get(..512)?, start.get(512..1024));
        if le32(sector0, 0) == MAGIC {
            return Some(0);
        }
        if sector0[510..512] != [0x55, 0xAA] {
            return None;
        }
        let entries = || (0..4).map(|n| &sector0[446 + 16 * n..446 + 16 * (n + 1)]);
        if !entries().any(|e| e[4] == 0xEE) {
            return entries().find_map(|e| {
                let (first, count) = (le32(e, 8), le32(e, 12));
                (e[4] == MBR_TYPE && first > 0 && u64::from(count) > SLOT1_SECTOR).then_some(u64::from(first))
            });
        }
        sector1?;
        let entry = gpt_entry(start, read, |e| {
            let (first, last) = (le64(e, 32), le64(e, 40));
            e[..16] == GPT_TYPE && first > 0 && last > first + SLOT1_SECTOR
        })?;
        Some(le64(&entry, 32))
    }

    /// The first of a GPT's entries that `is_it` says yes to (its first
    /// 128 bytes), from the disk's first two sectors; None without a GPT,
    /// or when an entry before it cannot be read.
    pub(super) fn gpt_entry(start: &[u8], read: &mut dyn FnMut(u64) -> Option<[u8; 512]>, is_it: impl Fn(&[u8]) -> bool) -> Option<[u8; 128]> {
        let header = start.get(512..1024)?;
        if &header[..8] != b"EFI PART" {
            return None;
        }
        let (at, count, size) = (le64(header, 72), le32(header, 80).min(GPT_ENTRIES_MAX), le32(header, 84) as usize);
        if at < 2 || !matches!(size, 128 | 256 | 512) {
            return None;
        }
        let per = 512 / size;
        let mut sector = [0u8; 512];
        for n in 0..count as usize {
            if n % per == 0 {
                sector = read(at.checked_add((n / per) as u64)?)?;
            }
            let entry = &sector[(n % per) * size..(n % per + 1) * size];
            if is_it(entry) {
                return entry[..128].try_into().ok();
            }
        }
        None
    }

    /// A disk's TaajFS volume id, from its first two sectors and what
    /// `read` reads: its volume found, its slots read.
    pub fn of_disk(start: &[u8], read: &mut dyn FnMut(u64) -> Option<[u8; 512]>) -> Option<[u8; 16]> {
        let first = find(start, read)?;
        let slot0 = read(first);
        let slot1 = read(first + SLOT1_SECTOR);
        id(slot0.as_ref().map(|s| &s[..]), slot1.as_ref().map(|s| &s[..]))
    }

    /// The volume id in the boot record init lends (`abi::BOOT_RECORD_SIZE`
    /// bytes: the disk's 18, then a length byte and 16 bytes). None when
    /// the record stops before it (a kernel of before), its length is not
    /// 16, or it is all zero.
    pub fn of_record(record: &[u8]) -> Option<[u8; 16]> {
        let at = super::BOOT_DISK_SIZE;
        let id: [u8; 16] = record.get(at + 1..at + 17)?.try_into().ok()?;
        (record[at] == 16 && id != [0; 16]).then_some(id)
    }

    /// The volume's id from its two slots' first sectors (None: not read).
    pub fn id(slot0: Option<&[u8]>, slot1: Option<&[u8]>) -> Option<[u8; 16]> {
        match (slot0.and_then(of_slot), slot1.and_then(of_slot)) {
            (Some((a, g0)), Some((b, g1))) => Some(if g0 >= g1 { a } else { b }),
            (Some((a, _)), None) => Some(a),
            (None, Some((b, _))) => Some(b),
            (None, None) => None,
        }
    }
}

/// The system's disk among sticks by what is written on them: `read[n]`
/// is None for an empty place, `Some(None)` for a stick whose first
/// sectors could not be read or bear no identity - never chosen by it -
/// and `Some(Some(id))` for one that bears `id`. One bearing the boot
/// disk's: it. None: `Nothing` (it is not in, or not yet). Two (a copy
/// made with dd bears the same): `Ambiguous` - then the caller falls
/// back to `choose` among them, and says so.
/// The first step (usb-volid-1): the system's stick by the TaajFS volume
/// id the loader read. `volumes[n]` as `choose_by_boot_disk`'s `read`.
/// One stick bearing it: it. Several (copies not yet given ids of their
/// own by `tfstool clone-id`): `keep` only those, for the next steps to
/// tell apart. None: every stick bearing *another* volume id is not
/// kept - the system's volume is not on it, whatever its disk identity
/// says - and those whose id could not be read go on to the disk
/// identity. None is returned unless one stick is chosen.
pub fn choose_by_volume(volumes: &[Option<Option<[u8; 16]>>], boot: &[u8; 16], keep: &mut [bool]) -> Option<usize> {
    let bearing = |v: &Option<Option<[u8; 16]>>| *v == Some(Some(*boot));
    let count = volumes.iter().filter(|v| bearing(v)).count();
    if count == 1 {
        return volumes.iter().position(bearing);
    }
    for (n, v) in volumes.iter().enumerate() {
        if count > 1 {
            keep[n] &= bearing(v);
        } else if matches!(v, Some(Some(_))) {
            keep[n] = false;
        }
    }
    None
}

pub fn choose_by_boot_disk(read: &[Option<Option<BootDisk>>], boot: &BootDisk) -> Choice {
    let mut found = None;
    for (n, stick) in read.iter().enumerate() {
        if *stick != Some(Some(*boot)) {
            continue;
        }
        if found.is_some() {
            return Choice::Ambiguous;
        }
        found = Some(n);
    }
    found.map_or(Choice::Nothing, Choice::Stick)
}

/// What init found when it asked an internal disk - one with a driver of
/// its own, not a stick - whether it is the one booted from (K1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Internal {
    /// It could not be asked yet (its interrupt is not routed).
    NotAsked,
    /// It did not answer: no disk on its controller, or a broken one.
    Silent,
    /// What is written on it: its identity, whether it holds a TaajFS
    /// volume, and that volume's id.
    Read { disk: Option<BootDisk>, taajfs: bool, volume: Option<[u8; 16]> },
}

impl Internal {
    /// What is written on a disk, its sectors read by `read` (None:
    /// unreadable) as the loaders read the boot disk's, `boot`.
    pub fn of(boot: Option<&BootDisk>, read: &mut dyn FnMut(u64) -> Option<[u8; 512]>) -> Internal {
        let Some(sector0) = read(0) else { return Internal::Silent };
        let mut start = [0u8; 1024];
        start[..512].copy_from_slice(&sector0);
        if let Some(sector1) = read(1) {
            start[512..].copy_from_slice(&sector1);
        }
        Internal::Read {
            disk: BootDisk::of_disk_or_partition(&start, boot, read),
            taajfs: volume::find(&start, read).is_some(),
            volume: volume::of_disk(&start, read),
        }
    }

    /// It is the one booted from, and no other disk can be it more: it
    /// bears the boot volume's id (None: not known) and the boot disk's
    /// identity. The disks after it need not be asked.
    pub fn is_surely(&self, boot: Option<&BootDisk>, id: Option<&[u8; 16]>) -> bool {
        matches!(self, Internal::Read { disk: Some(disk), volume: Some(volume), .. } if Some(disk) == boot && Some(volume) == id)
    }
}

/// Where the system's disk is (`choose_system`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    /// The internal disk with this number.
    Disk(usize),
    /// None of them: the stick booted from, which usbstorage finds.
    Stick,
    /// Nothing tells: the first one, as always before.
    First,
}

/// The system's disk, by what the loader read on the disk it booted
/// from. A PC started from a stick has a disk of its own inside, and
/// "the first disk found" took that one: its files (none, or another
/// system's) instead of the stick's, and nowhere to install to.
///
/// The TaajFS volume's id tells for certain, where the loader read one:
/// the disk bearing it, else the stick. Without one (a volume of before
/// version 20, a boot disk with no TaajFS) the disk's identity does;
/// if no disk bears that, a disk with a TaajFS volume stays the system's
/// - booted with a loader from elsewhere - and only then is it the
/// stick. A disk that could not be asked may be the one: `First`.
pub fn choose_system(disks: &[Internal], boot: Option<&BootDisk>, id: Option<&[u8; 16]>) -> System {
    if boot.is_none() && id.is_none() {
        return System::First;
    }
    let on_boot_disk = |d: &Internal| matches!(d, Internal::Read { disk: Some(disk), .. } if Some(disk) == boot);
    let bears_id = |d: &Internal| matches!(d, Internal::Read { volume: Some(volume), .. } if Some(volume) == id);
    let found = if id.is_some() {
        // Two with the volume (a copy made with dd): the one that is the
        // boot disk too, else the first.
        disks.iter().position(|d| d.is_surely(boot, id)).or_else(|| disks.iter().position(bears_id))
    } else {
        disks.iter().position(on_boot_disk)
    };
    if let Some(n) = found {
        return System::Disk(n);
    }
    let unsure = |d: &Internal| match d {
        Internal::NotAsked => true,
        Internal::Silent => false,
        Internal::Read { taajfs, .. } => id.is_none() && *taajfs,
    };
    if disks.iter().any(unsure) { System::First } else { System::Stick }
}

/// What usbstorage tells init about a stick's names (K78): init alone
/// registers names, so the driver asks it. On their own channel, which
/// only usbstorage holds the sending end of:
///
///   [PUBLISH] [n]     + two handles: the sending ends of the stick's
///                       channel that may write (`name(n)`) and the one
///                       that only reads (`look_name(n)`)
///   [WITHDRAW] [n]    the stick is gone: both names withdrawn
///
/// `n` is the name's number (0 for `usb.disk`): init registers only
/// these names, so the driver can name nothing else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Publication {
    Publish(usize),
    Withdraw(usize),
}

const PUBLISH: u8 = 1;
const WITHDRAW: u8 = 2;

impl Publication {
    pub fn encode(&self) -> [u8; 2] {
        match *self {
            Publication::Publish(n) => [PUBLISH, n as u8],
            Publication::Withdraw(n) => [WITHDRAW, n as u8],
        }
    }

    /// The message in `bytes` with `handles` handles: None if it is not
    /// one - a number past the names, the wrong count of handles.
    pub fn decode(bytes: &[u8], handles: usize) -> Option<Publication> {
        let &[kind, n] = bytes else { return None };
        let n = usize::from(n);
        if n >= NAMES {
            return None;
        }
        match (kind, handles) {
            (PUBLISH, 2) => Some(Publication::Publish(n)),
            (WITHDRAW, 0) => Some(Publication::Withdraw(n)),
            _ => None,
        }
    }
}
