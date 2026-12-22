//! esptool - an EFI system partition image, as the Makefile makes it
//! with dosfstools and mtools, made with TheTaaJ's own FAT code
//! (selfbuild-6, J97/J25 step 6), so that TheTaaJ can make its own
//! images' EFI partitions:
//!
//!   esptool IMAGE KIB LABEL ITEM...
//!
//! is, byte for byte,
//!
//!   mkfs.fat -C -n LABEL IMAGE KIB      (fat::format_as_mkfs_fat)
//!   mmd -i IMAGE ::/DIR                 for an ITEM DIR/
//!   mcopy -i IMAGE FILE ::/PATH         for an ITEM FILE=PATH
//!
//! the ITEMs in their order, with SOURCE_DATE_EPOCH set (it must be:
//! it is the volume id, and every date). One difference from those
//! tools, on purpose: every date is UTC. mkfs.fat writes the label's
//! date in UTC, but mtools writes the time zone's local time, so the
//! Makefile runs mtools with TZ=UTC0.
//!
//! KIB from 16384 to 131072 (16 to 128 MiB): the sizes whose layout
//! format_as_mkfs_fat knows. The names as mtools writes them: a name
//! that is a short name but for small letters ("kernel.elf") with NT's
//! case flags (Volume::set_case_flags), any other with a long name.

use std::process::ExitCode;

use fat::{MemDisk, Volume, MKFS_FAT_SECTORS};

/// The time every entry gets: SOURCE_DATE_EPOCH, in nanoseconds.
static EPOCH: std::sync::OnceLock<u64> = std::sync::OnceLock::new();

fn clock() -> u64 {
    EPOCH.get().copied().unwrap_or(0) * 1_000_000_000
}

fn usage() -> ExitCode {
    eprintln!("usage: esptool IMAGE KIB LABEL [DIR/ | FILE=PATH]...   (SOURCE_DATE_EPOCH set)");
    ExitCode::from(2)
}

fn fail(what: impl std::fmt::Display) -> ExitCode {
    eprintln!("esptool: {what}");
    ExitCode::FAILURE
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 3 {
        return usage();
    }
    let (image, label) = (&args[0], &args[2]);
    let Ok(kib) = args[1].parse::<u64>() else { return usage() };
    if kib * 2 < MKFS_FAT_SECTORS.0 || kib * 2 > MKFS_FAT_SECTORS.1 {
        return fail(format_args!("{kib} KiB: only {} to {} KiB", MKFS_FAT_SECTORS.0 / 2, MKFS_FAT_SECTORS.1 / 2));
    }
    let epoch = match std::env::var("SOURCE_DATE_EPOCH").map(|e| e.parse::<u32>()) {
        Ok(Ok(epoch)) => epoch,
        Ok(Err(_)) => return fail("SOURCE_DATE_EPOCH is not a number of seconds"),
        Err(_) => return fail("SOURCE_DATE_EPOCH is not set: it is the volume id and every date"),
    };
    EPOCH.set(u64::from(epoch)).expect("set once");

    let mut disk = MemDisk::new(kib * 2);
    if let Err(e) = fat::format_as_mkfs_fat(&mut disk, epoch, label, fat::unix_to_fat(u64::from(epoch))) {
        return fail(e);
    }
    let mut volume = match Volume::mount(disk) {
        Ok(volume) => volume,
        Err(e) => return fail(format_args!("the new volume: {e}")),
    };
    volume.set_clock(clock);
    volume.set_case_flags(true);
    for item in &args[3..] {
        let done = if let Some(dir) = item.strip_suffix('/') {
            volume.make_directory(dir.trim_start_matches('/')).map_err(|e| format!("{dir}: {e}"))
        } else if let Some((from, to)) = item.split_once('=') {
            // As mcopy without -o: a file already there is not
            // written over (Volume::write would write into it).
            if volume.find(to.trim_start_matches('/')).is_ok() {
                return fail(format_args!("{to} is there already"));
            }
            match std::fs::read(from) {
                // mcopy makes an empty file with no cluster; so does
                // Volume::write with no bytes.
                Ok(data) => volume.write(to.trim_start_matches('/'), 0, &data).map(|_| ()).map_err(|e| format!("{to}: {e}")),
                Err(e) => Err(format!("{from}: {e}")),
            }
        } else {
            return usage();
        };
        if let Err(e) = done {
            return fail(e);
        }
    }
    let disk = volume.into_device();
    if let Err(e) = std::fs::write(image, &disk.bytes) {
        return fail(format_args!("{image}: {e}"));
    }
    ExitCode::SUCCESS
}
