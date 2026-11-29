//! mnt - a second file service (TheTaaJ J67): the FAT volume on the disk,
//! for /mnt. A FAT partition - an EFI system partition, a USB stick made
//! elsewhere - or a disk that is one FAT volume throughout, through the
//! file protocol every file service speaks (J61), on `fileserver`'s
//! FatStore (J68).
//!
//! Its startup handles are fs's:
//!
//!   0  the channel requests arrive on
//!   1  the channel read-only requests arrive on, if given
//!   2  the channel to the registry, on which it asks for "disk"
//!
//! With no FAT volume there - or no disk - it serves an empty directory
//! that cannot be changed, so that /mnt is there and says so.
//!
//! Started by init as the service "mnt", and mounted at /mnt in the
//! namespace of every program given it (taaj::file_service): J67's.

#![no_std]
#![no_main]

extern crate alloc;

use fat::{DeviceError, Sectors};
use fileserver::protocol::{Kind, Status};
use fileserver::{FatStore, Store};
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
        let per = (self.window.sectors() as usize).max(1);
        for (n, part) in buffer.chunks(per * SECTOR).enumerate() {
            let count = part.len() / SECTOR;
            let at = self.place(first + (n * per) as u64, count)?;
            self.window.bytes()[..part.len()].copy_from_slice(part);
            self.disk.write_many(&mut self.window, at, count as u32).map_err(|_| DeviceError::new("disk write"))?;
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

/// The FAT volume on the disk, if there is one.
fn mount(disk: Handle) -> Option<FatStore<DiskSectors>> {
    let disk = Disk::new(disk);
    let sectors = match disk.info() {
        Ok((sectors, false)) => sectors,
        Ok((_, true)) => {
            println!("[mnt] the disk is read-only: nothing at /mnt");
            return None;
        }
        Err(error) => {
            println!("[mnt] no disk ({}): nothing at /mnt", error.describe());
            return None;
        }
    };
    // A disk that is one FAT volume throughout (as many sticks are made)
    // has its boot sector at sector 0; else a FAT partition, if any.
    let mut sector0 = [0u8; SECTOR];
    if disk.read(0, &mut sector0).is_err() {
        println!("[mnt] cannot read the disk: nothing at /mnt");
        return None;
    }
    let (start, count) = if fat::boot::layout(&sector0, sectors).is_ok() {
        (0, sectors)
    } else {
        match taajfs::partition::find_fat(sectors, &mut |lba, out| disk.read(lba, out).is_ok()) {
            Some(found) => found,
            None => {
                println!("[mnt] no FAT volume on the disk: nothing at /mnt");
                return None;
            }
        }
    };
    let window = match Window::new(abi::block::SECTORS_MAX) {
        Ok(window) => window,
        Err(error) => {
            println!("[mnt] no memory to share with the disk driver ({error:?}): nothing at /mnt");
            return None;
        }
    };
    match FatStore::mount(DiskSectors { disk, window, start, sectors: count }) {
        Ok(mut store) => {
            store.set_clock(taaj::realtime_ns);
            println!(
                "[mnt] ready: {:?} at sectors {start} to {}, {} of {} KiB free",
                store.kind(),
                start + count - 1,
                store.free_bytes() / 1024,
                store.total_bytes() / 1024
            );
            Some(store)
        }
        Err(error) => {
            println!("[mnt] sectors {start} to {}: {error}: nothing at /mnt", start + count - 1);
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
    let disk = match taaj::startup_handle(2).map(|registry| Services::new(registry).lookup("disk")) {
        Some(Ok(disk)) => Some(disk),
        Some(Err(ServiceError::NotFound)) | None => None,
        Some(Err(error)) => {
            println!("[mnt] cannot ask for the disk: {}", error.describe());
            return 1;
        }
    };
    match disk.and_then(mount) {
        Some(mut store) => serve::serve("mnt", &mut store, requests, look),
        None => serve::serve("mnt", &mut Nothing, requests, look),
    }
}
