//! snap - snapshots and writable clones of a TaajFS volume (J114, snap-3),
//! asked of the file service the volume is on.
//!
//! ```text
//! snap [-v PATH] take NAME                 the live tree kept as the snapshot NAME
//! snap [-v PATH] list                      the snapshots, each with when it was taken
//! snap [-v PATH] delete NAME               a snapshot deleted: what only it reached is free
//! snap [-v PATH] clone SNAPSHOT NAME       a writable clone of a snapshot
//! snap [-v PATH] clones                    the clones, each with when it was made;
//!                                          a clone's files are at PATH/.clones/NAME
//! snap [-v PATH] delete-clone NAME         a clone deleted
//! snap [-v PATH] rollback SNAPSHOT [--keep NAME | --no-keep]
//!                                          the live tree made the snapshot's again; the
//!                                          tree it was kept as a snapshot, named by the
//!                                          time unless --keep names it, or not
//! snap --reader ...                        the same, asked on the channel for reading:
//!                                          refused (ReadOnly) - who may ask, shown
//! ```
//!
//! PATH ("/" if none) says which volume: the system disk's, or /mnt's.
//! Only a program given the channel that may change files may ask (the
//! file service's rule for RESIZE and TRIM). A volume that keeps no
//! snapshots (not TaajFS: /tmp, a FAT /mnt) says so.
//!
//! Exit status: 0 done, 1 refused, 2 not asked (usage, no file service).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use taaj::files::{FileError, Files, Status};
use taaj::{eprintln, println};

taaj::program!(main);

fn usage() -> i64 {
    eprintln!("usage: snap [--reader] [-v PATH] take NAME | list | delete NAME | clone SNAPSHOT NAME | clones | delete-clone NAME | rollback SNAPSHOT [--keep NAME | --no-keep]");
    2
}

/// What a refusal means here.
fn why(error: &FileError) -> &str {
    match error {
        FileError::Refused(Status::NotSupported) => "this volume keeps no snapshots (not TaajFS)",
        FileError::Refused(Status::ReadOnly) => "refused: only the channel that may change files may ask (this one is for reading)",
        FileError::Refused(Status::NotPermitted) => "refused: only the file service's root channel may ask",
        FileError::Refused(Status::NotFound) => "no such snapshot or clone",
        FileError::Refused(Status::Exists) => "one by that name already",
        FileError::Refused(Status::BadName) => "not a name a snapshot may have",
        FileError::Refused(Status::Busy) => "busy: a scrub or a trim is running",
        error => error.describe(),
    }
}

/// When a snapshot was taken or a clone made (j114-rest-1), as `ls -l`
/// says a time: "taken 2026-12-19 10:00:00 UTC" - or that it is not
/// known (one from before times were kept, or taken with no clock).
fn when(nanoseconds: u64, what: &str) -> String {
    match nanoseconds / 1_000_000_000 {
        0 => format!("{what} at a time not kept"),
        seconds => format!("{what} {} UTC", date(seconds)),
    }
}

/// `seconds` since 1970 as a UTC date and time, by Howard Hinnant's
/// days-to-civil reckoning (as ls's).
fn date(seconds: u64) -> String {
    let days = seconds / 86_400;
    let second = seconds % 86_400;
    let z = days + 719_468; // days since 0000-03-01
    let era = z / 146_097;
    let of_era = z - era * 146_097;
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let day_of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let m = (5 * day_of_year + 2) / 153; // 0 = March
    let day = day_of_year - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}", second / 3600, second / 60 % 60, second % 60)
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let mut words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let reader = words.first() == Some(&"--reader");
    if reader {
        words.remove(0);
    }
    let mut path = "/";
    if let ["-v", given, ..] = words[..] {
        path = given;
        words.drain(..2);
    }
    let files = if reader {
        // The channel for reading this program was given as "reader".
        taaj::services().and_then(|services| services.lookup("reader").ok()).map(Files::new)
    } else {
        taaj::file_service()
    };
    let Some(files) = files else {
        eprintln!("snap: started without the file service");
        return 2;
    };
    let done: Result<(), FileError> = match words[..] {
        ["take", name] => files.snapshot_take(path, name).map(|()| println!("snap: {name} taken")),
        ["list"] => files.snapshots_timed(path).map(|list| {
            for (name, time) in &list {
                println!("  {name}  {}", when(*time, "taken"));
            }
            println!("snap: {} snapshots", list.len());
        }),
        ["delete", name] => files.snapshot_delete(path, name).map(|()| println!("snap: {name} deleted")),
        ["clone", snapshot, name] => files.clone_make(path, snapshot, name).map(|()| println!("snap: {name} is a writable clone of {snapshot}")),
        ["clones"] => files.clones_timed(path).map(|list| {
            for (name, time) in &list {
                println!("  {name}  {}", when(*time, "made"));
            }
            println!("snap: {} clones", list.len());
        }),
        ["delete-clone", name] => files.clone_delete(path, name).map(|()| println!("snap: the clone {name} deleted")),
        ["rollback", snapshot, ref how @ ..] => {
            let keep = match how {
                [] => Some(""),
                ["--keep", keep] => Some(*keep),
                ["--no-keep"] => None,
                _ => return usage(),
            };
            files.roll_back(path, snapshot, keep).map(|kept| match kept {
                Some(kept) => println!("snap: rolled back to {snapshot}; what was there is the snapshot {kept}"),
                None => println!("snap: rolled back to {snapshot}"),
            })
        }
        _ => return usage(),
    };
    match done {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("snap: {path}: {}", why(&error));
            1
        }
    }
}
