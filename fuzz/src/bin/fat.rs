//! FAT12, FAT16, FAT32 and exFAT (fat/src/): a USB stick or an SD card
//! is whatever its last writer made it - another system's, a damaged
//! one, or one made to break a reader. Raw images are too big for a
//! fuzzer to find a valid volume in, so each input changes a valid one:
//! a volume of the kind the first byte picks, made once with a few files
//! and directories, then edits from the input - (sector, offset, byte),
//! five bytes each - then mounted and walked (every entry listed, found
//! and read), written to (a file, a directory, a rename, a truncate, a
//! remove), and mounted again and walked.
//!
//! The disk is copy-on-write over the volume as made: an input pays for
//! the sectors it and the writes change, not for a 70 MB FAT32.
#![no_main]
use std::collections::BTreeMap;
use std::sync::OnceLock;

use fat::exfat::make::{bytes, dir, file, Builder, Layout};
use fat::{format, DeviceError, ExFat, Kind, MemDisk, Sectors, Volume, SECTOR};

/// The volume as made, and the input's and the writes' sectors over it.
struct Overlay {
    base: &'static [u8],
    changed: BTreeMap<u64, [u8; SECTOR]>,
}

impl Overlay {
    fn sector(&self, n: u64) -> [u8; SECTOR] {
        match self.changed.get(&n) {
            Some(sector) => *sector,
            None => {
                let start = n as usize * SECTOR;
                self.base[start..start + SECTOR].try_into().unwrap()
            }
        }
    }
}

impl Sectors for Overlay {
    fn sectors(&self) -> u64 {
        (self.base.len() / SECTOR) as u64
    }

    fn read(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        let count = (buffer.len() / SECTOR) as u64;
        if first.checked_add(count).is_none_or(|end| end > self.sectors()) {
            return Err(DeviceError::new("read past the end"));
        }
        for (n, out) in buffer.chunks_mut(SECTOR).enumerate() {
            out.copy_from_slice(&self.sector(first + n as u64));
        }
        Ok(())
    }

    fn write(&mut self, first: u64, buffer: &[u8]) -> Result<(), DeviceError> {
        let count = (buffer.len() / SECTOR) as u64;
        if first.checked_add(count).is_none_or(|end| end > self.sectors()) {
            return Err(DeviceError::new("write past the end"));
        }
        for (n, data) in buffer.chunks(SECTOR).enumerate() {
            self.changed.insert(first + n as u64, data.try_into().unwrap());
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }
}

fn clock() -> u64 {
    // 2024-02-29 12:34:56 UTC.
    1_709_210_096 * 1_000_000_000
}

/// A FAT volume of `kind` on `sectors`, with what a stick has: names
/// long and short, a file over several clusters, a directory two deep.
fn made(sectors: u64, kind: Kind) -> &'static [u8] {
    let mut disk = MemDisk::new(sectors);
    format(&mut disk, Some(kind), 0x1234, "FUZZ").expect("format");
    let mut volume = Volume::mount(disk).expect("mount");
    volume.set_clock(clock);
    volume.write("README.TXT", 0, b"a stick\n").expect("write");
    volume.write("A long file name.text", 0, &bytes(9000, 1)).expect("write");
    volume.make_directory("Photos").expect("mkdir");
    volume.make_directory("Photos/2024 trip").expect("mkdir");
    volume.write("Photos/2024 trip/img_0001.jpg", 0, &bytes(3000, 2)).expect("write");
    volume.write("Photos/notes", 0, b"x").expect("write");
    Vec::leak(volume.into_device().bytes)
}

fn exfat() -> &'static [u8] {
    let root = vec![
        file("small.txt", b"hello, exFAT".to_vec(), Layout::Contiguous),
        file("chained", bytes(9000, 2), Layout::Chained),
        file("fragmented", bytes(13000, 3), Layout::Fragmented),
        dir("Photos", vec![file("img.jpg", bytes(3000, 4), Layout::Chained), dir("deeper", vec![file("x", b"x".to_vec(), Layout::Contiguous)])]),
    ];
    Vec::leak(Builder::new(9, 1, 400).image(&root))
}

static BASES: OnceLock<[&'static [u8]; 4]> = OnceLock::new();

fn bases() -> &'static [&'static [u8]; 4] {
    BASES.get_or_init(|| [made(4000, Kind::Fat12), made(40_000, Kind::Fat16), made(140_000, Kind::Fat32), exfat()])
}

/// The input's edits into the overlay: (sector u16, offset u16, byte),
/// sectors taken mostly from the first 4096 - boot sectors, tables,
/// root directories - where a volume's structure is.
fn edit(disk: &mut Overlay, edits: &[u8]) {
    let sectors = disk.sectors();
    for e in edits.chunks_exact(5).take(256) {
        let sector = u64::from(u16::from_le_bytes([e[0], e[1]])) % sectors;
        let offset = usize::from(u16::from_le_bytes([e[2], e[3]])) % SECTOR;
        let mut s = disk.sector(sector);
        s[offset] = e[4];
        disk.changed.insert(sector, s);
    }
}

const READ_MAX: usize = 64 * 1024;

fn walk_fat(volume: &mut Volume<Overlay>, path: &str, depth: u32, out: &mut [u8]) {
    let Ok(entries) = volume.list(path) else { return };
    for entry in entries.into_iter().take(64) {
        let full = if path.is_empty() { entry.name.clone() } else { format!("{path}/{}", entry.name) };
        let _ = entry.modified();
        if volume.find(&full).is_err() {
            continue;
        }
        if entry.directory {
            if depth < 4 {
                walk_fat(volume, &full, depth + 1, out);
            }
        } else {
            let _ = volume.read(&full, 0, out);
            let _ = volume.read(&full, u64::from(entry.size.saturating_sub(10)), &mut out[..100]);
        }
    }
}

fn walk_exfat(volume: &mut ExFat<Overlay>, path: &str, depth: u32, out: &mut [u8]) {
    let Ok(entries) = volume.list(path) else { return };
    for entry in entries.into_iter().take(64) {
        let full = if path.is_empty() { entry.name.clone() } else { format!("{path}/{}", entry.name) };
        if volume.find(&full).is_err() {
            continue;
        }
        if entry.directory {
            if depth < 4 {
                walk_exfat(volume, &full, depth + 1, out);
            }
        } else {
            let _ = volume.read(&full, 0, out);
            let _ = volume.read(&full, entry.size.saturating_sub(10), &mut out[..100]);
        }
    }
}

fn fat(disk: Overlay, out: &mut [u8]) {
    let Ok(mut volume) = Volume::mount(disk) else { return };
    volume.set_clock(clock);
    let _ = volume.kind();
    let _ = volume.free_clusters();
    walk_fat(&mut volume, "", 0, out);
    // Writes on what may be damaged: refused or done, never a panic.
    let _ = volume.write("new file.txt", 0, &out[..5000]);
    let _ = volume.write("README.TXT", 3, b"edited");
    let _ = volume.make_directory("Photos/new dir");
    let _ = volume.rename("A long file name.text", "Photos/moved.text");
    let _ = volume.truncate("Photos/moved.text", 100);
    let _ = volume.remove("Photos/notes");
    let _ = volume.touch("README.TXT");
    let _ = volume.free_clusters();
    let disk = volume.into_device();
    let Ok(mut again) = Volume::mount(disk) else { return };
    walk_fat(&mut again, "", 0, out);
}

fn exfat_run(disk: Overlay, out: &mut [u8]) {
    let Ok(mut volume) = ExFat::mount(disk) else { return };
    volume.set_clock(clock);
    let _ = (volume.label().len(), volume.serial(), volume.dirty(), volume.cluster_bytes(), volume.clusters());
    let _ = volume.free_clusters();
    walk_exfat(&mut volume, "", 0, out);
    if volume.writable() {
        let _ = volume.write("new file.txt", 0, &out[..5000]);
        let _ = volume.write("small.txt", 3, b"edited");
        let _ = volume.make_directory("Photos/new dir");
        let _ = volume.rename("chained", "Photos/moved");
        let _ = volume.truncate("Photos/moved", 100);
        let _ = volume.remove("fragmented");
        let _ = volume.touch("small.txt");
        let _ = volume.flush();
    }
    let disk = volume.into_device();
    let Ok(mut again) = ExFat::mount(disk) else { return };
    walk_exfat(&mut again, "", 0, out);
}

fuzz::fuzz_target!(|data: &[u8]| {
    let Some((&which, edits)) = data.split_first() else { return 0 };
    let which = usize::from(which % 4);
    let mut disk = Overlay { base: bases()[which], changed: BTreeMap::new() };
    edit(&mut disk, edits);
    let mut out = vec![0u8; READ_MAX];
    if which == 3 {
        exfat_run(disk, &mut out);
    } else {
        fat(disk, &mut out);
    }
});
