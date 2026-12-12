//! mnt - a second file service (TheTaaJ J67): the FAT volume on a disk
//! besides the system's, for /mnt. A disk that is one FAT volume
//! throughout (as sticks and SD cards are made), or a FAT partition on
//! it (MBR's or GPT's), through the file protocol every file service
//! speaks (J61), on `fileserver`'s FatStore (J68).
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
//!   5  the channel to the file service (K184): where the key of an
//!      encrypted volume is kept
//!
//! The first of those disks with a FAT volume is mounted. With none it
//! serves an empty directory that cannot be changed, so that /mnt is
//! there and says so.
//!
//! An encrypted TaajFS volume (K184, version 21) is mounted too, with
//! the key in /etc/mnt/key (32 bytes, the key its slot was wrapped
//! under: `tfstool --key-file`). /etc/mnt/options may say `trim`: then
//! the blocks it frees are told to a disk that takes discards, which
//! shows which blocks are free (off by default on an encrypted volume).
//! Without the key it is not mounted, and mnt says why.
//!
//! Started by init as the service "mnt" (user/services/mnt.service), and
//! mounted at /mnt in the namespace of every program given it
//! (taaj::file_service).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use fat::{DeviceError, Sectors};
use fileserver::protocol::{Kind, Status};
use fileserver::{DiskStore, FatStore, Store};
use taaj::disk::{Disk, Region, Window};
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

/// A volume mnt serves.
enum Mounted {
    Fat(FatStore<DiskSectors>),
    Sealed(DiskStore<Cache<Sealed<Region, TaajCrypto>>>),
}

/// Where the key of an encrypted volume is, and its options.
const KEY_FILE: &str = "etc/mnt/key";
const OPTIONS_FILE: &str = "etc/mnt/options";

/// The blocks mnt's cache of an encrypted volume holds: 2 MiB.
const CACHE_BLOCKS: usize = (2 << 20) / taajfs::format::BLOCK_SIZE;

/// The encrypted TaajFS volume (K184) at sectors `start`.. of `disk`,
/// if there is one and its key is in /etc/mnt/key.
fn mount_sealed(name: &str, disk: Disk, start: u64, sectors: u64, files: Option<&Files>) -> Option<Mounted> {
    // Its superblock says it is one (in the clear: no key needed).
    let mut first = [0u8; SECTOR];
    let per = (taajfs::format::BLOCK_SIZE / SECTOR) as u64;
    let encrypted = (0..2u64).any(|slot| {
        disk.read(start + slot * per, &mut first).is_ok() && {
            // The superblock is its block's first sector.
            let mut block = taajfs::format::empty_block();
            block[..SECTOR].copy_from_slice(&first);
            taajfs::format::Superblock::block_is_valid(&block)
                && taajfs::format::Superblock::parse(&block).features() & taajfs::format::FEATURE_ENCRYPTED != 0
        }
    });
    if !encrypted {
        return None;
    }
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
    let window = Window::new(abi::block::SECTORS_MAX).ok()?;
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
                "[mnt] ready: {name}'s encrypted TaajFS at sectors {start} to {}, {} blocks, TRIM {}, at /mnt",
                start + sectors - 1,
                store.total_blocks(),
                if told { "on" } else if trim { "asked for, but the disk takes no discards" } else { "off" }
            );
            Some(Mounted::Sealed(store))
        }
        Err(error) => {
            println!("[mnt] {name}: the encrypted volume did not mount: {error}");
            None
        }
    }
}

/// The FAT volume on disk `name`, if there is one; else an encrypted
/// TaajFS volume whose key mnt has.
fn mount(name: &str, disk: Handle, files: Option<&Files>) -> Option<Mounted> {
    let disk = Disk::new(disk);
    let sectors = match disk.info() {
        Ok((sectors, false)) => sectors,
        Ok((_, true)) => {
            println!("[mnt] {name} is read-only: not mounted");
            return None;
        }
        // No such disk: its channel is closed (init's way of saying so).
        Err(_) => return None,
    };
    // A disk that is one FAT volume throughout (as many sticks are made)
    // has its boot sector at sector 0; else a FAT partition, if any.
    let mut sector0 = [0u8; SECTOR];
    if disk.read(0, &mut sector0).is_err() {
        println!("[mnt] cannot read {name}: not mounted");
        return None;
    }
    let (start, count) = if fat::boot::layout(&sector0, sectors).is_ok() {
        (0, sectors)
    } else {
        match taajfs::partition::find_fat(sectors, &mut |lba, out| disk.read(lba, out).is_ok()) {
            Some(found) => found,
            None => {
                // An encrypted TaajFS volume: the whole disk, or a TaajFS
                // partition on it.
                let (first, count) = taajfs::partition::find_volume(sectors, &mut |lba, out| disk.read(lba, out).is_ok()).unwrap_or((0, sectors));
                return mount_sealed(name, disk, first, count, files);
            }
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
    match FatStore::mount(DiskSectors { disk, window, start, sectors: count, boot }) {
        Ok(mut store) => {
            store.set_clock(taaj::realtime_ns);
            println!(
                "[mnt] ready: {name}'s {:?} at sectors {start} to {}, {} of {} KiB free, at /mnt",
                store.kind(),
                start + count - 1,
                store.free_bytes() / 1024,
                store.total_bytes() / 1024
            );
            Some(Mounted::Fat(store))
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
    // The file service (K184: an encrypted volume's key), the sixth.
    let files = taaj::startup_handle(5).map(Files::new);
    let mut store = None;
    if let Some(registry) = registry {
        let services = Services::new(registry);
        for name in ["install.disk", "install.disk.2", "install.disk.3"] {
            match services.lookup(name) {
                Ok(disk) => {
                    store = mount(name, disk, files.as_ref());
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
        Some(Mounted::Fat(mut store)) => serve::serve("mnt", &mut store, requests, look),
        Some(Mounted::Sealed(mut store)) => serve::serve("mnt", &mut store, requests, look),
        None => {
            println!("[mnt] no FAT volume, nor encrypted TaajFS one with its key, on another disk: /mnt is empty");
            serve::serve("mnt", &mut Nothing, requests, look)
        }
    }
}
