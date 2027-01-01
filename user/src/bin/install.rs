//! `install --disk N --erase-target --plain`, `install [--disk N]`,
//! `install --list`: TheTaaJ put on one of the machine's other disks,
//! to boot from it (K12), from the command line - a script's and a
//! test's installer. People install with `installer`, the window, which
//! makes the first user and encrypts the disk (installer-gui-1).
//!
//! What the disk becomes (`install::plan`):
//!
//! ```text
//!   a GPT (K11), two partitions:
//!     1  EFI system partition, 64 MiB at 1 MiB, FAT:
//!          \EFI\BOOT\BOOTX64.EFI   the loader (the path firmware starts)
//!          \kernel\kernel.elf      the kernel, which the loader reads
//!          \kernel\menu.cfg        the boot menu, if /boot has one
//!          \kernel\boot.state      which kernel boots: A, good (K132)
//!     2  TaajFS, the rest: every file of the running system, but what
//!          `install::copy` leaves out - the users, their homes, the key
//!          rings, the log, the services kept on (an installed machine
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
//! With it, everything on that disk is lost: there is no asking twice,
//! so that a script (and a test) can run it - but only with `--disk N`
//! naming the disk even when there is one (R8), and only with `--plain`:
//! the command line makes no encrypted disk, which needs its first user
//! (K109's decision 3: installs are encrypted by default; the window
//! asks for the user). A disk installed here starts with no users, as
//! before installer-gui-1.
//!
//! The disks it may install on are the ones init found besides the
//! system's, up to three (K76): disk 1 is "install.disk", disk 2
//! "install.disk.2", disk 3 "install.disk.3" (`devices::target_name`).
//! `--list` says what each is. The writing is the engine's
//! (common/install_engine.rs), shared with the window.

#![no_std]
#![no_main]

extern crate alloc;

// Shared with the installer window, which uses what the command line
// does not (the progress in thousandths, the disk's title, a password).
#[allow(dead_code)]
#[path = "common/install_engine.rs"]
mod install_engine;

use alloc::string::String;
use alloc::vec::Vec;
use install::command::{self, Act};
use install::confirm::Confirmed;
use install::encryption::Protection;
use install::plan::Layout;
use taaj::{eprintln, println};

taaj::program!(main);

fn main() -> i64 {
    let arguments = taaj::arguments();
    let Some(asked) = command::asked(&command::words(&arguments)) else {
        eprintln!("usage: install --disk N --erase-target --plain, install [--disk N], install --list (N: 1 to {})", devices::TARGETS);
        return 2;
    };
    let looked = install_engine::targets();
    let not_given = looked.not_given;
    let mut found = looked.targets;
    let listed: Vec<command::Target> = found.iter().map(|t| command::Target { number: t.number, sectors: t.sectors, read_only: t.read_only }).collect();
    if asked.list {
        if listed.is_empty() {
            println!("install: no disk to install on - only the system's");
            // On a line of its own: the first is what tests read.
            if not_given {
                println!("install:   (or none was given to it: it sees the disks only in an administrator's session)");
            }
        }
        for (target, engine) in listed.iter().zip(&found) {
            // The first line as devmgr64-test, ahci64-test and the
            // install tests read it, to its end; what the disk says it
            // is on a line of its own after it.
            println!("install: {}", command::list_line(target));
            if !engine.model.is_empty() {
                let serial = if engine.serial.is_empty() { String::new() } else { alloc::format!(", serial {}", engine.serial) };
                println!("install:   {}{serial}", engine.model);
            }
        }
        return 0;
    }
    let Some(files) = taaj::file_service() else {
        eprintln!("install: started without the files");
        return 2;
    };
    let index = match command::choose(asked.disk, &listed) {
        Ok(index) => index,
        Err(refusal) => {
            eprintln!("install: {}", refusal.text());
            return 1;
        }
    };
    let target = found.swap_remove(index);
    let number = target.number;
    let Some(layout) = Layout::of(target.sectors) else { return 1 };
    println!(
        "install: disk {number}, {} MiB: an EFI system partition of {} MiB (the loader, the kernel) and TaajFS of {} MiB (every file)",
        install::mib(target.sectors),
        install::mib(layout.esp.1),
        install::mib(layout.taajfs.1)
    );
    match command::act(&asked) {
        Act::Dry => {
            println!("install: nothing written - `install --disk {number} --erase-target --plain` writes it, and everything on that disk is lost");
            return 0;
        }
        Act::NeedsDisk => {
            eprintln!("install: {}", command::NEEDS_DISK);
            return 1;
        }
        Act::NeedsWindow => {
            eprintln!("install: {}", command::NEEDS_WINDOW);
            return 1;
        }
        Act::Write => {}
    }
    let identity = match target.identity() {
        Ok(identity) => identity,
        Err(why) => {
            eprintln!("install: failed: {why}; nothing written");
            return 1;
        }
    };
    let confirmed = Confirmed::by_command_line(identity);
    let setup = install_engine::Setup { protection: Protection::Plain, user: None };
    let mut last = None;
    let result = install_engine::run(&files, target, confirmed, setup, &mut |phase| {
        // Each phase once (the copy's counts are the window's bar).
        // Done is said below, with how the disk boots.
        let kind = core::mem::discriminant(&phase);
        if last != Some(kind) && phase != install_engine::Phase::Done {
            last = Some(kind);
            println!("install: {}", phase.text());
        }
    });
    match result {
        Ok(bios) => {
            let by = if bios { "UEFI or BIOS" } else { "UEFI" };
            println!("install: done - the machine can boot TheTaaJ from disk {number} ({by})");
            0
        }
        Err(failure) => {
            eprintln!("install: failed: {}", failure.text(number));
            1
        }
    }
}
