//! `install [--erase-target]`: TheTaaJ put on the machine's second disk,
//! to boot from it (K12), its loader and kernel where K134 says they
//! live - on an EFI system partition.
//!
//! What the disk becomes:
//!
//! ```text
//!   a GPT (K11), two partitions:
//!     1  EFI system partition, 32 MiB at 1 MiB, FAT:
//!          \EFI\BOOT\BOOTX64.EFI   the loader (the path firmware starts)
//!          \kernel\kernel.elf      the kernel, which the loader reads
//!          \kernel\menu.cfg        the boot menu, if /boot has one
//!          \kernel\boot.state      which kernel boots: A, good (K132)
//!     2  TaajFS, the rest: every file of the running system
//! ```
//!
//! The loader and the kernel come from `/boot` on the running system's
//! files (`make` puts them there on an installer's disk): a system
//! started from a CD cannot read the CD.
//!
//! Without `--erase-target` it says what it would do and writes nothing.
//! With it, everything on the second disk is lost: there is no asking
//! twice, so that a script (and a test) can run it.
//!
//! The second disk is the one init calls "install.disk" (the first disk
//! it found is the system's). Everything is written with the libraries
//! the system itself uses - `taajfs`, `fat` - through `taaj::disk`'s
//! `Region`, a partition seen as a device.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use fileserver::protocol::Kind;
use taaj::disk::{Disk, Region, Window};
use taaj::files::Files;
use taaj::{eprintln, println};
use taajfs::partition::{gpt_table, Partition, ESP_GUID, GPT_FIRST, TAAJFS_GUID};

taaj::program!(main);

const SECTOR: u64 = abi::block::SECTOR as u64;
/// The EFI system partition: 32 MiB. The kernel is 3 MiB today; room
/// for it and a few more (an old one kept, K134's updates).
const ESP_SECTORS: u64 = 32 << 20 >> 9;
/// TaajFS's least: 16 MiB.
const TAAJFS_SECTORS_MIN: u64 = 16 << 20 >> 9;
/// The copy of the table at the disk's end: its 32 sectors of entries
/// and its header, and the last usable sector before them.
const GPT_TAIL: u64 = 33;
/// TaajFS's blocks, in sectors.
const BLOCK_SECTORS: u64 = taajfs::format::BLOCK_SIZE as u64 / SECTOR;

/// What goes on the EFI system partition: from /boot, to where. The
/// menu is optional (a loader without one boots the kernel).
const BOOT_FILES: [(&str, &str, bool); 3] = [
    ("boot/BOOTX64.EFI", "EFI/BOOT/BOOTX64.EFI", true),
    ("boot/kernel.elf", "kernel/kernel.elf", true),
    ("boot/menu.cfg", "kernel/menu.cfg", false),
];

struct Layout {
    sectors: u64,
    esp: (u64, u64),
    taajfs: (u64, u64),
}

impl Layout {
    fn of(sectors: u64) -> Option<Layout> {
        let esp = (GPT_FIRST, ESP_SECTORS);
        let first = GPT_FIRST + ESP_SECTORS;
        // To the last usable sector, in whole TaajFS blocks - or as
        // many as a TaajFS volume holds (4 GiB until J75): the rest of a
        // bigger disk is left free, outside any partition.
        let blocks = (sectors.checked_sub(GPT_TAIL + 1 + first)? / BLOCK_SECTORS).min(u64::from(taajfs::format::MAX_BLOCKS));
        let count = blocks * BLOCK_SECTORS;
        (count >= TAAJFS_SECTORS_MIN).then_some(Layout { sectors, esp, taajfs: (first, count) })
    }
}

fn mib(sectors: u64) -> u64 {
    sectors * SECTOR >> 20
}

fn read_file(files: &Files, path: &str) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    files.read(path, |piece| data.extend_from_slice(piece)).map_err(|e| alloc::format!("{path}: {}", e.describe()))?;
    Ok(data)
}

/// Every directory and file under `directory` on the running system,
/// in an order a copy can follow: each directory before what is in it.
fn walk(files: &Files, directory: &str, out: &mut Vec<(String, Kind)>) -> Result<(), String> {
    let mut here = Vec::new();
    files
        .list(directory, |name, kind, _| here.push((String::from(name), kind)))
        .map_err(|e| alloc::format!("/{directory}: {}", e.describe()))?;
    for (name, kind) in here {
        let path = if directory.is_empty() { name } else { alloc::format!("{directory}/{name}") };
        out.push((path.clone(), kind));
        if kind == Kind::Directory {
            walk(files, &path, out)?;
        }
    }
    Ok(())
}

fn window() -> Result<Window, String> {
    Window::new(abi::block::SECTORS_MAX).map_err(|e| alloc::format!("no memory to share with the disk driver ({e:?})"))
}

fn guid() -> Result<[u8; 16], String> {
    let mut g = [0u8; 16];
    taaj::random(&mut g).map_err(|e| alloc::format!("no random numbers for the GUIDs ({e:?})"))?;
    // Version 4 (random), the RFC's variant.
    g[7] = (g[7] & 0x0F) | 0x40;
    g[8] = (g[8] & 0x3F) | 0x80;
    Ok(g)
}

fn install(files: &Files, disk: Disk, layout: &Layout, boot: &[(Vec<u8>, &str)]) -> Result<Disk, String> {
    // 1. The table.
    let esp = Partition { kind: ESP_GUID, guid: guid()?, first: layout.esp.0, count: layout.esp.1, name: "EFI system partition" };
    let taajfs = Partition { kind: TAAJFS_GUID, guid: guid()?, first: layout.taajfs.0, count: layout.taajfs.1, name: "TaajFS" };
    let table = gpt_table(layout.sectors, guid()?, &[esp, taajfs]).ok_or("the partitions do not fit the disk")?;
    for (lba, sector) in &table {
        disk.write(*lba, sector).map_err(|e| alloc::format!("writing the partition table: {}", e.describe()))?;
    }
    println!("install: the partition table: EFI system partition {} MiB, TaajFS {} MiB", mib(esp.count), mib(taajfs.count));

    // 2. The EFI system partition: FAT, the loader, the kernel.
    let mut region = Region::new(disk, window()?, esp.first, esp.count);
    let mut serial = [0u8; 4];
    let _ = taaj::random(&mut serial);
    let kind = fat::format(&mut region, None, u32::from_le_bytes(serial), "TAAJESP").map_err(|e| alloc::format!("formatting the EFI partition: {e}"))?;
    let mut volume = fat::Volume::mount(region).map_err(|e| alloc::format!("the new EFI partition: {e}"))?;
    for directory in ["EFI", "EFI/BOOT", "kernel"] {
        volume.make_directory(directory).map_err(|e| alloc::format!("the EFI partition's {directory}: {e}"))?;
    }
    for (data, to) in boot {
        volume.write(to, 0, data).map_err(|e| alloc::format!("the EFI partition's {to}: {e}"))?;
    }
    // Kernel A, good, nothing being tried (K132): `kernels try` adds a B.
    // 32 bytes, the size the loader rewrites in place (its ab.h).
    let mut state = [b' '; 32];
    state[..19].copy_from_slice(b"good=a try=- left=0");
    state[31] = b'\n';
    volume.write("kernel/boot.state", 0, &state).map_err(|e| alloc::format!("the EFI partition's kernel/boot.state: {e}"))?;
    let mut region = volume.into_device();
    fat::Sectors::flush(&mut region).map_err(|e| alloc::format!("the EFI partition: {e}"))?;
    let names: Vec<&str> = boot.iter().map(|(_, to)| *to).collect();
    println!("install: the EFI system partition ({kind:?}): {}", names.join(", "));

    // 3. TaajFS: made, then every file of the running system copied in.
    let mut region = Region::new(region.disk, window()?, taajfs.first, taajfs.count);
    let blocks = (taajfs.count / BLOCK_SECTORS) as u32;
    taajfs::format_volume(&mut region, blocks).map_err(|e| alloc::format!("making TaajFS: {e}"))?;
    let mut volume = taajfs::Volume::mount(region).map_err(|e| alloc::format!("the new TaajFS: {e}"))?;
    // As fs raises a volume it mounts (fileserver's disk.rs): the free
    // map and times, so that the copies carry the machine's time.
    volume.allow_free_map().map_err(|e| alloc::format!("TaajFS's free map: {e}"))?;
    volume.allow_times().map_err(|e| alloc::format!("TaajFS's times: {e}"))?;
    volume.set_clock(taaj::realtime_ns);
    let mut tree = Vec::new();
    walk(files, "", &mut tree)?;
    let (mut copied, mut directories, mut bytes) = (0usize, 0usize, 0usize);
    for (path, kind) in &tree {
        if *kind == Kind::Directory {
            volume.make_directory(path).map_err(|e| alloc::format!("/{path}: {e}"))?;
            directories += 1;
        } else {
            let data = read_file(files, path)?;
            volume.put(path, &data).map_err(|e| alloc::format!("/{path}: {e}"))?;
            copied += 1;
            bytes += data.len();
        }
    }
    let mut region = volume.into_device();
    taajfs::BlockDevice::flush(&mut region).map_err(|e| alloc::format!("TaajFS: {e}"))?;
    println!("install: TaajFS: {copied} files in {directories} directories, {} KiB", bytes / 1024);
    Ok(region.disk)
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let erase = match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => false,
        ["--erase-target"] => true,
        _ => {
            eprintln!("usage: install [--erase-target]");
            return 2;
        }
    };
    let Some(files) = taaj::file_service() else {
        eprintln!("install: started without the files");
        return 2;
    };
    let Some(target) = taaj::services().and_then(|s| s.lookup("install.disk").ok()) else {
        eprintln!("install: not allowed the second disk");
        return 2;
    };
    let disk = Disk::new(target);
    let sectors = match disk.info() {
        Ok((sectors, false)) => sectors,
        Ok((_, true)) => {
            eprintln!("install: the second disk is read-only");
            return 1;
        }
        Err(error) => {
            eprintln!("install: no second disk to install on ({})", error.describe());
            return 1;
        }
    };
    let Some(layout) = Layout::of(sectors) else {
        eprintln!("install: the second disk is {} MiB; it needs at least {} MiB", mib(sectors), mib(GPT_FIRST + ESP_SECTORS + TAAJFS_SECTORS_MIN + GPT_TAIL + 1) + 1);
        return 1;
    };
    // The boot files first: without them, nothing is touched.
    let mut boot = Vec::new();
    for (from, to, needed) in BOOT_FILES {
        match read_file(&files, from) {
            Ok(data) => boot.push((data, to)),
            Err(_) if !needed => {}
            Err(why) => {
                eprintln!("install: {why} - the loader and kernel to install come from /boot");
                return 1;
            }
        }
    }
    println!(
        "install: the second disk, {} MiB: an EFI system partition of {} MiB (the loader, the kernel) and TaajFS of {} MiB (every file)",
        mib(sectors),
        mib(layout.esp.1),
        mib(layout.taajfs.1)
    );
    if !erase {
        println!("install: nothing written - `install --erase-target` writes it, and everything on that disk is lost");
        return 0;
    }
    match install(&files, disk, &layout, &boot) {
        Ok(disk) => match disk.flush() {
            Ok(()) => {
                println!("install: done - the machine can boot TheTaaJ from the second disk (UEFI)");
                0
            }
            Err(error) => {
                eprintln!("install: the disk did not keep what was written ({})", error.describe());
                1
            }
        },
        Err(why) => {
            eprintln!("install: {why} - the second disk is not usable as it is");
            1
        }
    }
}
