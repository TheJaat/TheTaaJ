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
//! Windows' NTFS, read only, on its NtfsStore: told by its boot sector's
//! name ("NTFS    "), in a partition of the type it shares with exFAT
//! (0x07) or GPT's basic data. One Windows left hibernated, or with its
//! log not clean, is not mounted, and mnt says why.
//!
//! Its startup handles are fs's:
//!
//!   0  the channel requests arrive on
//!   1  the channel read-only requests arrive on, if given
//!   2  the channel to the registry, on which it asks for the other
//!      disks: "install.disk", "install.disk.2", "install.disk.3" (K76)
//!   3, 4  its record of the requests it died serving, and where it
//!      leaves its clients' channels (K148, K146), as fs's
//!
//! The first of those disks with a FAT, exFAT, ext4 or NTFS volume is
//! mounted. With none it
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
use fileserver::{ExFatStore, Ext4Store, FatStore, NtfsStore, Store};
use taaj::disk::{Disk, Window};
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

/// What was mounted: FAT, read and written, or exFAT, read only.
enum Volume {
    Fat(FatStore<DiskSectors>),
    ExFat(ExFatStore<DiskSectors>),
    Ext4(Ext4Store<DiskSectors>),
    Ntfs(NtfsStore<DiskSectors>),
}

/// The ntfs crate reads bytes too: as the ext4 crate's.
impl ntfs::Device for DiskSectors {
    fn size(&self) -> u64 {
        self.sectors * SECTOR as u64
    }

    fn read(&mut self, offset: u64, out: &mut [u8]) -> Result<(), ntfs::DeviceError> {
        ext4::Device::read(self, offset, out).map_err(|e| ntfs::DeviceError(e.0))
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

/// The FAT or exFAT volume on disk `name`, if there is one.
fn mount(name: &str, disk: Handle) -> Option<Volume> {
    let disk = Disk::new(disk);
    let (sectors, read_only) = match disk.info() {
        Ok(info) => info,
        // No such disk: its channel is closed (init's way of saying so).
        Err(_) => return None,
    };
    // A disk that is one volume throughout (as many sticks are made) has
    // its boot sector at sector 0; else a FAT or exFAT partition, if any.
    let mut sector0 = [0u8; SECTOR];
    if disk.read(0, &mut sector0).is_err() {
        println!("[mnt] cannot read {name}: not mounted");
        return None;
    }
    let mut sector2 = [0u8; SECTOR];
    let whole_ext4 = sectors > 2 && disk.read(2, &mut sector2).is_ok() && is_ext4(&sector2);
    let (start, count) = if fat::boot::layout(&sector0, sectors).is_ok() || fat::exfat::is_exfat(&sector0) || is_ntfs(&sector0) || whole_ext4 {
        (0, sectors)
    } else {
        let fat = taajfs::partition::find_fat(sectors, &mut |lba, out| disk.read(lba, out).is_ok());
        match fat.or_else(|| taajfs::partition::find_linux(sectors, &mut |lba, out| disk.read(lba, out).is_ok())) {
            Some(found) => found,
            None => return None,
        }
    };
    let window = match Window::new(abi::block::SECTORS_MAX) {
        Ok(window) => window,
        Err(error) => {
            println!("[mnt] no memory to share with {name}'s driver ({error:?}): not mounted");
            return None;
        }
    };
    let mut boot = [0u8; SECTOR];
    if disk.read(start, &mut boot).is_err() {
        println!("[mnt] cannot read {name}: not mounted");
        return None;
    }
    let device = DiskSectors { disk, window, start, sectors: count, boot };
    if fat::exfat::is_exfat(&boot) {
        return match ExFatStore::mount(device, !read_only) {
            Ok(mut store) => {
                store.set_clock(taaj::realtime_ns);
                println!(
                    "[mnt] ready: {name}'s exFAT at sectors {start} to {}, {} of {} KiB free, at /mnt",
                    start + count - 1,
                    store.free_bytes() / 1024,
                    store.total_bytes() / 1024
                );
                if let Some(why) = store.read_only_because() {
                    println!("[mnt] {name}'s exFAT volume is read only: {why}");
                }
                Some(Volume::ExFat(store))
            }
            Err(error) => {
                println!("[mnt] {name}, sectors {start} to {}: {error}: not mounted", start + count - 1);
                None
            }
        };
    }
    if is_ntfs(&boot) {
        return match NtfsStore::mount(device) {
            Ok(mut store) => {
                println!(
                    "[mnt] ready: {name}'s NTFS at sectors {start} to {}, {} of {} KiB free, at /mnt, read only",
                    start + count - 1,
                    store.free_bytes() / 1024,
                    store.total_bytes() / 1024
                );
                if store.dirty() {
                    println!("[mnt] {name}'s NTFS volume is marked dirty: Windows wants chkdsk run on it");
                }
                Some(Volume::Ntfs(store))
            }
            Err(error) => {
                println!("[mnt] {name}, sectors {start} to {}: {error}: not mounted", start + count - 1);
                None
            }
        };
    }
    let mut superblock = [0u8; SECTOR];
    if count > 2 && device.disk.read(start + 2, &mut superblock).is_ok() && is_ext4(&superblock) {
        return match Ext4Store::mount(device) {
            Ok(store) => {
                println!(
                    "[mnt] ready: {name}'s ext4 at sectors {start} to {}, {} of {} KiB free, at /mnt, read only",
                    start + count - 1,
                    store.free_bytes() / 1024,
                    store.total_bytes() / 1024
                );
                if !store.clean() {
                    println!("[mnt] {name}'s ext4 volume was not unmounted cleanly (its journal needs nothing replayed): what it holds may be partly written");
                }
                if store.has_errors() {
                    println!("[mnt] {name}'s ext4 volume has errors Linux found and e2fsck has not mended");
                }
                Some(Volume::Ext4(store))
            }
            Err(error) => {
                println!("[mnt] {name}, sectors {start} to {}: {error}: not mounted", start + count - 1);
                None
            }
        };
    }
    if read_only {
        println!("[mnt] {name} is read-only: not mounted (FAT is mounted only to be written)");
        return None;
    }
    match FatStore::mount(device) {
        Ok(mut store) => {
            store.set_clock(taaj::realtime_ns);
            println!(
                "[mnt] ready: {name}'s {:?} at sectors {start} to {}, {} of {} KiB free, at /mnt",
                store.kind(),
                start + count - 1,
                store.free_bytes() / 1024,
                store.total_bytes() / 1024
            );
            Some(Volume::Fat(store))
        }
        Err(error) => {
            println!("[mnt] {name}, sectors {start} to {}: {error}: not mounted", start + count - 1);
            None
        }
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
    let mut store = None;
    if let Some(registry) = registry {
        let services = Services::new(registry);
        for name in ["install.disk", "install.disk.2", "install.disk.3"] {
            match services.lookup(name) {
                Ok(disk) => {
                    store = mount(name, disk);
                    if store.is_some() {
                        break;
                    }
                }
                Err(ServiceError::NotFound) => {}
                Err(error) => println!("[mnt] cannot ask for {name}: {}", error.describe()),
            }
        }
    }
    match store {
        Some(Volume::Fat(mut store)) => serve::serve("mnt", &mut store, requests, look),
        Some(Volume::ExFat(mut store)) => serve::serve("mnt", &mut store, requests, look),
        Some(Volume::Ext4(mut store)) => serve::serve("mnt", &mut store, requests, look),
        Some(Volume::Ntfs(mut store)) => serve::serve("mnt", &mut store, requests, look),
        None => {
            println!("[mnt] no FAT, exFAT, ext4 or NTFS volume on another disk: /mnt is empty");
            serve::serve("mnt", &mut Nothing, requests, look)
        }
    }
}
