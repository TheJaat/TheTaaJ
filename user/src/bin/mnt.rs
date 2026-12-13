//! mnt - a second file service (TheTaaJ J67): the FAT volume on a disk
//! besides the system's, for /mnt. A disk that is one FAT volume
//! throughout (as sticks and SD cards are made), or a FAT partition on
//! it (MBR's or GPT's), through the file protocol every file service
//! speaks (J61), on `fileserver`'s FatStore (J68) - or an exFAT volume,
//! as sticks and cards of more than 32 GiB come, on its ExFatStore
//! (J119). The volume's boot sector says which. An exFAT volume is read
//! only when the disk is (a stick's lock switch), or when its dirty flag
//! was set when it was mounted (cut off while it was written): it says
//! so, and why. Or Linux's ext4 (or ext2, or ext3), read only, on its
//! Ext4Store: a whole disk, or a Linux partition (MBR type 0x83, or GPT's
//! Linux filesystem type), told by its superblock's magic number. Or
//! Windows' NTFS, on its NtfsStore: told by its boot sector's name
//! ("NTFS    "), in a partition of the type it shares with exFAT (0x07)
//! or GPT's basic data. One Windows left hibernated, or with its log not
//! clean, is not mounted, and mnt says why; one marked dirty is mounted
//! read only (ntfs-2), and so is one on a read-only disk. Otherwise its
//! files are written: in place, grown, cut, made and removed.
//!
//! Its startup handles are fs's:
//!
//!   0  the channel requests arrive on
//!   1  the channel read-only requests arrive on, if given
//!   2  the channel to the registry, on which it asks for the other
//!      disks: "install.disk", "install.disk.2", "install.disk.3" (K76)
//!   3, 4  its record of the requests it died serving, and where it
//!      leaves its clients' channels (K148, K146), as fs's
//!   5  the channel to the file service (K184): where the key of an
//!      encrypted volume is kept
//!
//! The first of those disks with a FAT, exFAT, ext4 or NTFS volume, or
//! an encrypted TaajFS one whose key is in /etc/mnt/key, is mounted.
//! With none it
//! serves an empty directory that cannot be changed, so that /mnt is
//! there and says so.
//!
//! Started by init as the service "mnt" (user/services/mnt.service), and
//! mounted at /mnt in the namespace of every program given it
//! (taaj::file_service).

#![no_std]
#![no_main]

extern crate alloc;

use fat::{DeviceError, Sectors};
use fileserver::protocol::{Kind, Status};
use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use fileserver::mounts::{mount_name, Mounted, Mounts, Sticks, SLOTS};
use fileserver::{DiskStore, ExFatStore, Ext4Store, FatStore, NtfsStore, Store};
use taaj::disk::{Disk, DiskError, Region, Window};
use taaj::files::Files;
use taaj::sealed::{unwrap, TaajCrypto};
use taajfs::seal::{OpenError, Sealed};
use taajfs::Cache;
use taaj::services::{ServiceError, Services};
use taaj::{println, Handle};

// The request loop, shared with fs and dev.
#[path = "common/serve.rs"]
mod serve;

taaj::program!(main);

const SECTOR: usize = abi::block::SECTOR;

/// The volume's sectors: from sector `start` of the disk, `sectors` of
/// them, through a window of shared memory - as many at a time as the
/// window holds.
struct DiskSectors {
    disk: Disk,
    window: Window,
    start: u64,
    sectors: u64,
    /// The volume's boot sector as it was mounted. The installer may
    /// write the same disk (it is "install.disk"): before each write the
    /// boot sector is read again, and if it is not this one the volume
    /// has been replaced, and nothing more is written - what mnt knows
    /// of the volume would land on whatever is there now.
    boot: [u8; SECTOR],
}

impl DiskSectors {
    fn place(&self, first: u64, count: usize) -> Result<u64, DeviceError> {
        match first.checked_add(count as u64) {
            Some(end) if end <= self.sectors => Ok(self.start + first),
            _ => Err(DeviceError::new("past the end of the volume")),
        }
    }
}

impl Sectors for DiskSectors {
    fn sectors(&self) -> u64 {
        self.sectors
    }

    fn read(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        let per = (self.window.sectors() as usize).max(1);
        for (n, part) in buffer.chunks_mut(per * SECTOR).enumerate() {
            let count = part.len() / SECTOR;
            let at = self.place(first + (n * per) as u64, count)?;
            self.disk.read_many(&mut self.window, at, count as u32).map_err(|_| DeviceError::new("disk read"))?;
            part.copy_from_slice(&self.window.bytes()[..part.len()]);
        }
        Ok(())
    }

    fn write(&mut self, first: u64, buffer: &[u8]) -> Result<(), DeviceError> {
        let mut boot = [0u8; SECTOR];
        if self.disk.read(self.start, &mut boot).is_err() || boot != self.boot {
            println!("[mnt] the volume on the disk is not the one mounted (installed over?): nothing written");
            return Err(DeviceError::new("the volume was replaced"));
        }
        let per = (self.window.sectors() as usize).max(1);
        for (n, part) in buffer.chunks(per * SECTOR).enumerate() {
            let count = part.len() / SECTOR;
            let at = self.place(first + (n * per) as u64, count)?;
            self.window.bytes()[..part.len()].copy_from_slice(part);
            self.disk.write_many(&mut self.window, at, count as u32).map_err(|_| DeviceError::new("disk write"))?;
        }
        // The boot sector written by the volume itself: that one is the
        // volume's from now on.
        if first == 0 && buffer.len() >= SECTOR {
            self.boot.copy_from_slice(&buffer[..SECTOR]);
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DeviceError> {
        self.disk.flush().map_err(|_| DeviceError::new("disk flush"))
    }
}

/// No volume: an empty directory, which nothing can change.
struct Nothing;

impl Store for Nothing {
    fn list(&mut self, directory: &str, _from: usize, _each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
        if directory.is_empty() { Ok(()) } else { Err(Status::NotFound) }
    }

    fn stat(&mut self, path: &str) -> Result<(Kind, u64), Status> {
        if path.is_empty() { Ok((Kind::Directory, 0)) } else { Err(Status::NotFound) }
    }

    fn read_only(&self) -> bool {
        true
    }

    fn stamp(&mut self, path: &str) -> Result<u64, Status> {
        if path.is_empty() { Ok(0) } else { Err(Status::NotFound) }
    }

    fn touch(&mut self, _: &str) -> Result<(), Status> {
        Err(Status::ReadOnly)
    }

    fn make_directory(&mut self, _: &str) -> Result<(), Status> {
        Err(Status::ReadOnly)
    }

    fn read(&mut self, _: &str, _: u64, _: &mut [u8]) -> Result<usize, Status> {
        Err(Status::NotFound)
    }

    fn write(&mut self, _: &str, _: u64, _: &[u8]) -> Result<u64, Status> {
        Err(Status::ReadOnly)
    }

    fn truncate(&mut self, _: &str, _: u64) -> Result<(), Status> {
        Err(Status::ReadOnly)
    }

    fn remove(&mut self, _: &str) -> Result<(), Status> {
        Err(Status::ReadOnly)
    }

    fn rename(&mut self, _: &str, _: &str) -> Result<(), Status> {
        Err(Status::ReadOnly)
    }
}

/// The ntfs crate reads bytes too: as the ext4 crate's.
impl ntfs::Device for DiskSectors {
    fn size(&self) -> u64 {
        self.sectors * SECTOR as u64
    }

    fn read(&mut self, offset: u64, out: &mut [u8]) -> Result<(), ntfs::DeviceError> {
        ext4::Device::read(self, offset, out).map_err(|e| ntfs::DeviceError(e.0))
    }

    /// Bytes written anywhere (ntfs-2): the sectors they fall in, read
    /// first where they are not written whole.
    fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), ntfs::DeviceError> {
        let first = offset / SECTOR as u64;
        let skip = (offset % SECTOR as u64) as usize;
        if skip == 0 && data.len() % SECTOR == 0 {
            return Sectors::write(self, first, data).map_err(|_| ntfs::DeviceError("disk write"));
        }
        let count = (skip + data.len()).div_ceil(SECTOR);
        let mut whole = alloc::vec![0u8; count * SECTOR];
        Sectors::read(self, first, &mut whole).map_err(|_| ntfs::DeviceError("disk read"))?;
        whole[skip..skip + data.len()].copy_from_slice(data);
        Sectors::write(self, first, &whole).map_err(|_| ntfs::DeviceError("disk write"))
    }

    fn flush(&mut self) -> Result<(), ntfs::DeviceError> {
        Sectors::flush(self).map_err(|_| ntfs::DeviceError("disk flush"))
    }
}

/// Whether a boot sector is NTFS's: its name at bytes 3 to 10.
fn is_ntfs(boot: &[u8]) -> bool {
    &boot[3..11] == b"NTFS    "
}

/// The ext4 crate reads bytes, from anywhere: the sectors they are in,
/// read whole.
impl ext4::Device for DiskSectors {
    fn size(&self) -> u64 {
        self.sectors * SECTOR as u64
    }

    fn read(&mut self, offset: u64, out: &mut [u8]) -> Result<(), ext4::DeviceError> {
        let first = offset / SECTOR as u64;
        let skip = (offset % SECTOR as u64) as usize;
        let count = (skip + out.len()).div_ceil(SECTOR);
        if skip == 0 && out.len() % SECTOR == 0 {
            return Sectors::read(self, first, out).map_err(|_| ext4::DeviceError("disk read"));
        }
        let mut whole = alloc::vec![0u8; count * SECTOR];
        Sectors::read(self, first, &mut whole).map_err(|_| ext4::DeviceError("disk read"))?;
        out.copy_from_slice(&whole[skip..skip + out.len()]);
        Ok(())
    }
}

/// Whether the 512 bytes at byte 1024 of a volume - the first half of an
/// ext2/3/4 superblock - hold its magic number.
fn is_ext4(superblock: &[u8; SECTOR]) -> bool {
    superblock[0x38] == 0x53 && superblock[0x39] == 0xEF
}

/// The volume on disk `name` (its channel `handle`), served at `at`:
/// the store, and whether it is only to be read. `stick`: a USB stick
/// (TaajFS looked for too, and a medium only to be read - `look_only`,
/// or its write-protect switch - mounted read only, FAT too); else one of
/// the other disks the installer may write, as since J67. None if there
/// is no volume this knows, said why.
/// Where the key of an encrypted volume is, and its options.
const KEY_FILE: &str = "etc/mnt/key";
const OPTIONS_FILE: &str = "etc/mnt/options";

/// The blocks mnt's cache of an encrypted volume holds: 2 MiB.
const CACHE_BLOCKS: usize = (2 << 20) / taajfs::format::BLOCK_SIZE;

/// Whether sectors `start`.. of `disk` hold an encrypted TaajFS volume
/// (K184): its superblock says so, in the clear (no key needed).
fn is_sealed(disk: &Disk, start: u64) -> bool {
    let mut first = [0u8; SECTOR];
    let per = (taajfs::format::BLOCK_SIZE / SECTOR) as u64;
    (0..2u64).any(|slot| {
        disk.read(start + slot * per, &mut first).is_ok() && {
            // The superblock is its block's first sector.
            let mut block = taajfs::format::empty_block();
            block[..SECTOR].copy_from_slice(&first);
            taajfs::format::Superblock::block_is_valid(&block)
                && taajfs::format::Superblock::parse(&block).features() & taajfs::format::FEATURE_ENCRYPTED != 0
        }
    })
}

/// The encrypted TaajFS volume (K184) at sectors `start`.. of `disk`,
/// mounted at `at` if its key is in /etc/mnt/key.
#[allow(clippy::too_many_arguments)]
fn mount_sealed(name: &str, disk: Disk, window: Window, start: u64, sectors: u64, at: &str, read_only: bool, files: Option<&Files>) -> Option<(Box<dyn Store>, bool)> {
    let Some(files) = files else {
        println!("[mnt] {name} holds an encrypted TaajFS volume, and mnt was given no file service to find its key: not mounted");
        return None;
    };
    let mut key = Vec::new();
    if files.read(KEY_FILE, |piece| key.extend_from_slice(piece)).is_err() {
        println!("[mnt] {name} holds an encrypted TaajFS volume: no key in /{KEY_FILE}, not mounted");
        return None;
    }
    let Ok(key) = <[u8; 32]>::try_from(key.as_slice()) else {
        println!("[mnt] /{KEY_FILE} is not a key of 32 bytes: {name}'s encrypted volume not mounted");
        return None;
    };
    let mut options = Vec::new();
    let _ = files.read(OPTIONS_FILE, |piece| options.extend_from_slice(piece));
    let trim = options.split(|&b| b == b'\n' || b == b' ' || b == b',').any(|word| word == b"trim");
    let mut region = Region::new(disk, window, start, sectors);
    let discards = region.discard_info().is_some();
    let mut sealed = match Sealed::open(region, TaajCrypto, |_, id, wrapped| unwrap(&key, id, wrapped)) {
        Ok(sealed) => sealed,
        Err(OpenError::WrongKey(names)) => {
            println!("[mnt] {name}: the key in /{KEY_FILE} opens none of the encrypted volume's key slots ({}): not mounted", names.join(", "));
            return None;
        }
        Err(error) => {
            println!("[mnt] {name}: the encrypted volume cannot be opened ({error:?}): not mounted");
            return None;
        }
    };
    sealed.allow_discards(trim);
    match DiskStore::mount(Cache::new(sealed, CACHE_BLOCKS)) {
        Ok(mut store) => {
            store.set_clock(taaj::realtime_ns);
            let told = trim && discards;
            if told {
                store.set_discard(true);
            }
            println!(
                "[mnt] ready: {name}'s encrypted TaajFS at sectors {start} to {}, {} blocks, TRIM {}, at {at}{}",
                start + sectors - 1,
                store.total_blocks(),
                if told { "on" } else if trim { "asked for, but the disk takes no discards" } else { "off" },
                if read_only { ", read only" } else { "" }
            );
            Some((Box::new(store), read_only))
        }
        Err(error) => {
            println!("[mnt] {name}: the encrypted volume did not mount: {error}");
            None
        }
    }
}

fn open(name: &str, handle: Handle, at: &str, stick: bool, look_only: bool, files: Option<&Files>) -> Option<(Box<dyn Store>, bool)> {
    let disk = Disk::new(handle);
    let (sectors, protected) = match disk.info() {
        Ok(info) => info,
        // No such disk: its channel is closed (init's way of saying so).
        Err(_) => return None,
    };
    let read_only = protected || look_only;
    // A disk that is one volume throughout (as many sticks are made) has
    // its boot sector at sector 0; else a partition, if any.
    let mut sector0 = [0u8; SECTOR];
    if disk.read(0, &mut sector0).is_err() {
        println!("[mnt] cannot read {name}: not mounted");
        return None;
    }
    let mut sector2 = [0u8; SECTOR];
    let whole_ext4 = sectors > 2 && disk.read(2, &mut sector2).is_ok() && is_ext4(&sector2);
    let known = fat::boot::layout(&sector0, sectors).is_ok() || fat::exfat::is_exfat(&sector0) || is_ntfs(&sector0) || whole_ext4;
    let found = if known {
        Some((0, sectors))
    } else {
        let fat = taajfs::partition::find_fat(sectors, &mut |lba, out| disk.read(lba, out).is_ok());
        fat.or_else(|| taajfs::partition::find_linux(sectors, &mut |lba, out| disk.read(lba, out).is_ok()))
    };
    let window = match Window::new(abi::block::SECTORS_MAX) {
        Ok(window) => window,
        Err(error) => {
            println!("[mnt] no memory to share with {name}'s driver ({error:?}): not mounted");
            return None;
        }
    };
    let Some((start, count)) = found else {
        // TaajFS, whole or in its partition: an encrypted volume (K184),
        // or a stick of TheTaaJ's own.
        let (start, count) = taajfs::partition::find_volume(sectors, &mut |lba, out| disk.read(lba, out).is_ok()).unwrap_or((0, sectors));
        if is_sealed(&disk, start) {
            return mount_sealed(name, disk, window, start, count, at, read_only, files);
        }
        if !stick {
            return None;
        }
        return match DiskStore::mount(Region::new(disk, window, start, count)) {
            Ok(mut store) => {
                store.set_clock(taaj::realtime_ns);
                println!("[mnt] ready: {name}'s TaajFS at sectors {start} to {}, at {at}{}", start + count - 1, if read_only { ", read only" } else { "" });
                Some((Box::new(store), read_only))
            }
            Err(_) => {
                println!("[mnt] {name}: no FAT, exFAT, ext4, NTFS or TaajFS volume on it: not mounted");
                None
            }
        };
    };
    let mut boot = [0u8; SECTOR];
    if disk.read(start, &mut boot).is_err() {
        println!("[mnt] cannot read {name}: not mounted");
        return None;
    }
    let last = start + count - 1;
    let device = DiskSectors { disk, window, start, sectors: count, boot };
    let refused = |error: &dyn core::fmt::Display| println!("[mnt] {name}, sectors {start} to {last}: {error}: not mounted");
    if fat::exfat::is_exfat(&boot) {
        return match ExFatStore::mount(device, !read_only) {
            Ok(mut store) => {
                store.set_clock(taaj::realtime_ns);
                println!("[mnt] ready: {name}'s exFAT at sectors {start} to {last}, {} of {} KiB free, at {at}", store.free_bytes() / 1024, store.total_bytes() / 1024);
                if let Some(why) = store.read_only_because() {
                    println!("[mnt] {name}'s exFAT volume is read only: {why}");
                }
                let read_only = store.read_only_because().is_some();
                Some((Box::new(store), read_only))
            }
            Err(error) => {
                refused(&error);
                None
            }
        };
    }
    if is_ntfs(&boot) {
        return match NtfsStore::mount(device, !read_only) {
            Ok(mut store) => {
                store.set_clock(taaj::realtime_ns);
                println!("[mnt] ready: {name}'s NTFS at sectors {start} to {last}, {} of {} KiB free, at {at}", store.free_bytes() / 1024, store.total_bytes() / 1024);
                if let Some(why) = store.read_only_because() {
                    println!("[mnt] {name}'s NTFS volume is read only: {why}");
                }
                let read_only = store.read_only_because().is_some();
                Some((Box::new(store), read_only))
            }
            Err(error) => {
                refused(&error);
                None
            }
        };
    }
    let mut superblock = [0u8; SECTOR];
    if count > 2 && device.disk.read(start + 2, &mut superblock).is_ok() && is_ext4(&superblock) {
        return match Ext4Store::mount(device) {
            Ok(store) => {
                println!("[mnt] ready: {name}'s ext4 at sectors {start} to {last}, {} of {} KiB free, at {at}, read only", store.free_bytes() / 1024, store.total_bytes() / 1024);
                if let Some(transactions) = store.replayed() {
                    let s = if transactions == 1 { "" } else { "s" };
                    println!("[mnt] {name}'s ext4 volume was not unmounted cleanly: its journal ({transactions} transaction{s}) replayed in memory, read only");
                } else if !store.clean() {
                    println!("[mnt] {name}'s ext4 volume was not unmounted cleanly (its journal needs nothing replayed): what it holds may be partly written");
                }
                if store.has_errors() {
                    println!("[mnt] {name}'s ext4 volume has errors Linux found and e2fsck has not mended");
                }
                Some((Box::new(store), true))
            }
            Err(error) => {
                refused(&error);
                None
            }
        };
    }
    if read_only && !stick {
        println!("[mnt] {name} is read-only: not mounted (FAT is mounted only to be written)");
        return None;
    }
    match FatStore::mount(device) {
        Ok(mut store) => {
            store.set_clock(taaj::realtime_ns);
            println!(
                "[mnt] ready: {name}'s {:?} at sectors {start} to {last}, {} of {} KiB free, at {at}{}",
                store.kind(),
                store.free_bytes() / 1024,
                store.total_bytes() / 1024,
                if read_only { ", read only" } else { "" }
            );
            Some((Box::new(store), read_only))
        }
        Err(error) => {
            refused(&error);
            None
        }
    }
}

/// usbstorage's name for the stick in `slot`: `usb.disk`, `usb.disk.2`...
fn stick_name(slot: usize) -> String {
    if slot == 0 { String::from("usb.disk") } else { format!("usb.disk.{}", slot + 1) }
}

/// The sticks, found in the registry when asked for (K78's rest,
/// mnt-usb-1). A name not found is no stick there, quietly. Each stick's
/// channel is kept while it is mounted, or - for a stick with no volume
/// mnt knows - while it is in, so that it is not looked at again until it
/// is taken out.
struct UsbSticks {
    services: Option<Services>,
    /// When each empty slot was last looked for by a listing (ticks):
    /// a listing looks at most once a second, as each look the registry
    /// does not find, it logs.
    looked: [Option<u64>; SLOTS],
    mounted: [Option<Handle>; SLOTS],
    unknown: [Option<Handle>; SLOTS],
    /// The file service: an encrypted stick's key (K184).
    files: Option<Files>,
}

/// Whether the stick behind `handle` is there: its driver answers, and
/// says there is something in the drive. ("Nothing in the drive", or a
/// channel closed - the stick pulled out - is no.)
fn in_drive(handle: Handle) -> bool {
    !matches!(
        Disk::new(handle).info(),
        Err(DiskError::Refused(abi::block::NO_MEDIUM)) | Err(DiskError::Unreachable(taaj::Error::PeerClosed))
    )
}

impl Sticks for UsbSticks {
    fn arrive(&mut self, slot: usize, listing: bool) -> Option<Mounted> {
        if let Some(handle) = self.unknown[slot] {
            if in_drive(handle) {
                return None;
            }
            let _ = taaj::close(handle);
            self.unknown[slot] = None;
        }
        let now = taaj::ticks();
        if listing && self.looked[slot].is_some_and(|then| now.saturating_sub(then) < abi::TICKS_PER_SECOND) {
            return None;
        }
        self.looked[slot] = Some(now);
        let services = self.services.as_ref()?;
        let name = stick_name(slot);
        let look = format!("{name}.look");
        // The name that may write; else the one that only reads.
        let (handle, which, look_only) = match services.lookup(&name) {
            Ok(handle) => (handle, name, false),
            Err(ServiceError::NotFound) => match services.lookup(&look) {
                Ok(handle) => (handle, look, true),
                Err(ServiceError::NotFound) => return None,
                Err(error) => {
                    println!("[mnt] cannot ask for {look}: {}", error.describe());
                    return None;
                }
            },
            Err(error) => {
                println!("[mnt] cannot ask for {name}: {}", error.describe());
                return None;
            }
        };
        let at = format!("/mnt/{}", mount_name(slot));
        match open(&which, handle, &at, true, look_only, self.files.as_ref()) {
            Some((volume, read_only)) => {
                self.mounted[slot] = Some(handle);
                Some(Mounted { volume, read_only })
            }
            None => {
                self.unknown[slot] = Some(handle);
                None
            }
        }
    }

    fn present(&mut self, slot: usize) -> bool {
        self.mounted[slot].is_some_and(in_drive)
    }

    fn left(&mut self, slot: usize) {
        if let Some(handle) = self.mounted[slot].take() {
            let _ = taaj::close(handle);
        }
        println!("[mnt] {}: nothing in the drive - /mnt/{} gone", stick_name(slot), mount_name(slot));
    }
}

fn main() -> i64 {
    let Some(requests) = taaj::startup_handle(0) else {
        println!("[mnt] started without a request channel");
        return 1;
    };
    let look = taaj::startup_handle(1);
    // (Started with no registry - its third handle then its record of
    // the requests it died serving, a page - it has no disks.)
    let registry = taaj::startup_handle(2).filter(|&handle| taaj::memory_size(handle).is_err());
    let services = registry.map(Services::new);
    let files = taaj::startup_handle(5).map(Files::new);
    // The other disks', at /mnt itself: the first with a volume, looked
    // for once (they are there from the boot, or not at all).
    let mut base: Option<Box<dyn Store>> = None;
    if let Some(services) = &services {
        for name in ["install.disk", "install.disk.2", "install.disk.3"] {
            match services.lookup(name) {
                Ok(disk) => {
                    base = open(name, disk, "/mnt", false, false, files.as_ref()).map(|(store, _)| store);
                    if base.is_some() {
                        break;
                    }
                }
                Err(ServiceError::NotFound) => {}
                Err(error) => println!("[mnt] cannot ask for {name}: {}", error.describe()),
            }
        }
    }
    let base = base.unwrap_or_else(|| {
        println!("[mnt] no FAT, exFAT, ext4 or NTFS volume, nor encrypted TaajFS one with its key, on another disk: /mnt is empty but for USB sticks");
        Box::new(Nothing)
    });
    // USB sticks, at /mnt/usb, /mnt/usb.2 ...: looked for as they are
    // asked for (mnt is a service; there is no "each run" to look in).
    let sticks = UsbSticks { services, looked: [None; SLOTS], mounted: [None; SLOTS], unknown: [None; SLOTS], files };
    let mut mounts = Mounts::new(base, sticks);
    serve::serve("mnt", &mut mounts, requests, look)
}
