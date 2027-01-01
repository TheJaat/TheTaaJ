//! `install [--disk N] [--erase-target]`, `install --list`: TheTaaJ put
//! on one of the machine's other disks,
//! to boot from it (K12), its loader and kernel where K134 says they
//! live - on an EFI system partition.
//!
//! What the disk becomes:
//!
//! ```text
//!   a GPT (K11), two partitions:
//!     1  EFI system partition, 64 MiB at 1 MiB, FAT:
//!          \EFI\BOOT\BOOTX64.EFI   the loader (the path firmware starts)
//!          \kernel\kernel.elf      the kernel, which the loader reads
//!          \kernel\menu.cfg        the boot menu, if /boot has one
//!          \kernel\boot.state      which kernel boots: A, good (K132)
//!     2  TaajFS, the rest: every file of the running system, but
//!          /etc/init/enabled (sshd-boot-1: an installed machine
//!          starts with its sshd off)
//!   and, in the gap the GPT leaves before partition 1, the BIOS
//!   loader: mbr.bin's code in the protective MBR, the disk's stage1
//!   and stage2 (K134's BIOS half) - if /boot has them - so that a PC
//!   without UEFI boots it too, by the same boot.state
//! ```
//!
//! The loader and the kernel come from `/boot` on the running system's
//! files (`make` puts them there on an installer's disk): a system
//! started from a CD cannot read the CD.
//!
//! Without `--erase-target` it says what it would do and writes nothing.
//! With it, everything on that disk is lost: there is no asking
//! twice, so that a script (and a test) can run it.
//!
//! The disks it may install on are the ones init found besides the
//! system's (the first it found), up to three (K76): disk 1 is
//! "install.disk", disk 2 "install.disk.2", disk 3 "install.disk.3"
//! (`devices::target_name`). `--list` says what each is. With one, it
//! is the one; with several, `--disk N` says which - nothing is written
//! on a guess, since the wrong one would be erased. Everything is written with the libraries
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
use taajfs::partition::{bios_boot, gpt_table, Partition, ESP_GUID, GPT_FIRST, TAAJFS_GUID};

taaj::program!(main);

const SECTOR: u64 = abi::block::SECTOR as u64;
/// The EFI system partition: 64 MiB (the user, 2026-12-26, j102-kernel-1:
/// the kernel was 16.8 MB at stack-night-1, and 32 MiB no longer held
/// kernels A and B). Room for both (K134's updates: `kernels try`
/// removes the slot it replaces first), and a third to spare.
const ESP_SECTORS: u64 = 64 << 20 >> 9;
/// TaajFS's least: 16 MiB.
const TAAJFS_SECTORS_MIN: u64 = 16 << 20 >> 9;
/// The copy of the table at the disk's end: its 32 sectors of entries
/// and its header, and the last usable sector before them.
const GPT_TAIL: u64 = 33;
/// TaajFS's blocks, in sectors.
const BLOCK_SECTORS: u64 = taajfs::format::BLOCK_SIZE as u64 / SECTOR;

/// What goes on the EFI system partition: from /boot, to where. The
/// menu is optional (a loader without one boots the kernel). So is the
/// kernel's signature (K107): without it the loader boots the kernel
/// only with Secure Boot off, and says so.
const BOOT_FILES: [(&str, &str, bool); 4] = [
    ("boot/BOOTX64.EFI", "EFI/BOOT/BOOTX64.EFI", true),
    ("boot/kernel.elf", "kernel/kernel.elf", true),
    ("boot/kernel.elf.sig", "kernel/kernel.elf.sig", false),
    ("boot/menu.cfg", "kernel/menu.cfg", false),
];

/// The BIOS loader (K134's BIOS half), from /boot: all three, or the
/// disk boots by UEFI only.
const BIOS_FILES: [&str; 3] = ["boot/mbr.bin", "boot/diskboot.bin", "boot/stage2.bin"];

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
        // many as a TaajFS volume holds, about 10 TiB since J75: the
        // rest of a bigger disk is left free, outside any partition.
        // (Until K1's work it stopped at 4 GiB, the limit of before
        // J75: all but that much of a PC's own disk was left unused.)
        let blocks = (sectors.checked_sub(GPT_TAIL + 1 + first)? / BLOCK_SECTORS).min(u64::from(taajfs::format::max_blocks(taajfs::format::VERSION_LIMITS)));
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

fn install(files: &Files, disk: Disk, layout: &Layout, boot: &[(Vec<u8>, &str)], bios: Option<&[Vec<u8>]>) -> Result<Disk, String> {
    // 1. The table, and the BIOS loader in the gap before partition 1.
    let esp = Partition { kind: ESP_GUID, guid: guid()?, first: layout.esp.0, count: layout.esp.1, name: "EFI system partition" };
    let taajfs = Partition { kind: TAAJFS_GUID, guid: guid()?, first: layout.taajfs.0, count: layout.taajfs.1, name: "TaajFS" };
    let mut table = gpt_table(layout.sectors, guid()?, &[esp, taajfs]).ok_or("the partitions do not fit the disk")?;
    let mut loader = Vec::new();
    if let Some([mbr, stage1, stage2]) = bios {
        loader = bios_boot(&mut table[0].1, esp.first, mbr, stage1, stage2)
            .ok_or("boot/mbr.bin, diskboot.bin and stage2.bin are not the BIOS loader, or do not fit before the EFI partition")?;
    }
    for (lba, sector) in &table {
        disk.write(*lba, sector).map_err(|e| alloc::format!("writing the partition table: {}", e.describe()))?;
    }
    for (lba, bytes) in &loader {
        for (n, sector) in bytes.as_chunks::<512>().0.iter().enumerate() {
            disk.write(lba + n as u64, sector).map_err(|e| alloc::format!("writing the BIOS loader: {}", e.describe()))?;
        }
    }
    if bios.is_some() {
        println!("install: the BIOS loader, before the first partition");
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
    taajfs::format_volume17(&mut region, blocks).map_err(|e| alloc::format!("making TaajFS: {e}"))?;
    let mut volume = taajfs::Volume::mount(region).map_err(|e| alloc::format!("the new TaajFS: {e}"))?;
    // As fs raises a volume it mounts (fileserver's disk.rs): the free
    // map and times, so that the copies carry the machine's time.
    volume.allow_free_map().map_err(|e| alloc::format!("TaajFS's free map: {e}"))?;
    volume.allow_times().map_err(|e| alloc::format!("TaajFS's times: {e}"))?;
    volume.set_clock(taaj::realtime_ns);
    let mut tree = Vec::new();
    walk(files, "", &mut tree)?;
    // An installed machine is a fresh one: the `start when-asked`
    // services kept on here (sshd-boot-1: the machine's sshd, on a
    // developer's run disk) are not kept on there. Its administrator
    // turns them on, with `service enable`, if they want them.
    let kept_on = servicefile::enabled::FILE;
    if tree.iter().any(|(path, _)| path == kept_on) {
        tree.retain(|(path, _)| path != kept_on);
        println!("install: /{kept_on} left out: the new system starts with sshd off, until an administrator says `service enable sshd`");
    }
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

/// What the command line asks.
#[derive(Debug, PartialEq, Eq)]
struct Asked {
    list: bool,
    /// Which disk, 1 to devices::TARGETS; None: the only one there is.
    disk: Option<usize>,
    erase: bool,
}

fn asked(arguments: &[&str]) -> Option<Asked> {
    let mut asked = Asked { list: false, disk: None, erase: false };
    let mut rest = arguments;
    while let [first, more @ ..] = rest {
        rest = more;
        match *first {
            "--list" if !asked.list => asked.list = true,
            "--erase-target" if !asked.erase => asked.erase = true,
            "--disk" if asked.disk.is_none() => {
                let [number, more @ ..] = rest else { return None };
                rest = more;
                asked.disk = Some(number.parse().ok().filter(|n| (1..=devices::TARGETS).contains(n))?);
            }
            _ => return None,
        }
    }
    // --list only looks.
    (!asked.list || (asked.disk.is_none() && !asked.erase)).then_some(asked)
}

/// The disks there are to install on: their numbers (from 1), their
/// channels and sizes, and whether each is read-only. A name with no
/// driver behind it answers nothing, and is left out.
fn targets() -> Vec<(usize, Disk, u64, bool)> {
    let Some(services) = taaj::services() else { return Vec::new() };
    (0..devices::TARGETS)
        .filter_map(|n| {
            let disk = Disk::new(services.lookup(devices::target_name(n)).ok()?);
            let (sectors, read_only) = disk.info().ok()?;
            Some((n + 1, disk, sectors, read_only))
        })
        .collect()
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let Some(asked) = asked(&arguments.iter().map(String::as_str).collect::<Vec<_>>()) else {
        eprintln!("usage: install [--disk N] [--erase-target], install --list (N: 1 to {})", devices::TARGETS);
        return 2;
    };
    let erase = asked.erase;
    let mut targets = targets();
    if asked.list {
        if targets.is_empty() {
            println!("install: no disk to install on - only the system's");
        }
        for (number, _, sectors, read_only) in &targets {
            println!("install: disk {number}: {} MiB{}", mib(*sectors), if *read_only { ", read-only" } else { "" });
        }
        return 0;
    }
    let Some(files) = taaj::file_service() else {
        eprintln!("install: started without the files");
        return 2;
    };
    let chosen = match (asked.disk, targets.len()) {
        (_, 0) => {
            eprintln!("install: no disk to install on - only the system's");
            return 1;
        }
        (None, 1) => 0,
        (None, many) => {
            eprintln!("install: {many} disks to install on - say which: install --disk N (install --list shows them); nothing written");
            return 1;
        }
        (Some(number), _) => match targets.iter().position(|t| t.0 == number) {
            Some(index) => index,
            None => {
                eprintln!("install: there is no disk {number} (install --list shows the disks)");
                return 1;
            }
        },
    };
    let (number, disk, sectors, read_only) = targets.swap_remove(chosen);
    if read_only {
        eprintln!("install: disk {number} is read-only");
        return 1;
    }
    let Some(layout) = Layout::of(sectors) else {
        eprintln!("install: disk {number} is {} MiB; it needs at least {} MiB", mib(sectors), mib(GPT_FIRST + ESP_SECTORS + TAAJFS_SECTORS_MIN + GPT_TAIL + 1) + 1);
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
    let mut bios = Vec::new();
    for from in BIOS_FILES {
        if let Ok(data) = read_file(&files, from) {
            bios.push(data);
        }
    }
    let bios = (bios.len() == BIOS_FILES.len()).then_some(bios);
    println!(
        "install: disk {number}, {} MiB: an EFI system partition of {} MiB (the loader, the kernel) and TaajFS of {} MiB (every file)",
        mib(sectors),
        mib(layout.esp.1),
        mib(layout.taajfs.1)
    );
    if !erase {
        println!("install: nothing written - `install --erase-target` writes it, and everything on that disk is lost");
        return 0;
    }
    match install(&files, disk, &layout, &boot, bios.as_deref()) {
        Ok(disk) => match disk.flush() {
            Ok(()) => {
                let by = if bios.is_some() { "UEFI or BIOS" } else { "UEFI" };
                println!("install: done - the machine can boot TheTaaJ from disk {number} ({by})");
                0
            }
            Err(error) => {
                eprintln!("install: the disk did not keep what was written ({})", error.describe());
                1
            }
        },
        Err(why) => {
            eprintln!("install: {why} - disk {number} is not usable as it is");
            1
        }
    }
}
