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
