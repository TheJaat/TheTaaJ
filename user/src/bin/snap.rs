//! snap - snapshots and writable clones of a TaajFS volume (J114, snap-3),
//! asked of the file service the volume is on.
//!
//! ```text
//! snap [-v PATH] take NAME                 the live tree kept as the snapshot NAME
//! snap [-v PATH] list                      the snapshots
//! snap [-v PATH] delete NAME               a snapshot deleted: what only it reached is free
//! snap [-v PATH] clone SNAPSHOT NAME       a writable clone of a snapshot
//! snap [-v PATH] clones                    the clones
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
        ["list"] => files.snapshots(path).map(|names| {
            for name in &names {
                println!("  {name}");
            }
            println!("snap: {} snapshots", names.len());
        }),
        ["delete", name] => files.snapshot_delete(path, name).map(|()| println!("snap: {name} deleted")),
        ["clone", snapshot, name] => files.clone_make(path, snapshot, name).map(|()| println!("snap: {name} is a writable clone of {snapshot}")),
        ["clones"] => files.clones(path).map(|names| {
            for name in &names {
                println!("  {name}");
            }
            println!("snap: {} clones", names.len());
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
