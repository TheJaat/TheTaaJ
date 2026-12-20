//! fstrim - tells the disk every free block of the volume a path is on
//! (fstools-1, J117's TRIM on TheTaaJ). The file service does it, in
//! steps between other requests, and never tells a block a tree a crash
//! could come back to still needs; this asks, waits, and says how many.
//!
//! `--wipe` (k184-rest-1, K184) writes zeroes over every free block
//! instead: for what files removed left on the disk - a key file taken
//! into the key ring, then removed - and every older copy of them that
//! copy-on-write left in blocks freed since. What a snapshot still
//! reaches is not free, and stays. Not on an encrypted volume: its free
//! blocks hold only what its key sealed.
//!
//! ```text
//! fstrim [PATH]          PATH's volume ("/" if none)
//! fstrim --wipe [PATH]   the same volume's free space written with zeroes
//! ```
//!
//! Exit status: 0 when done, 1 if the disk takes no discards (or, with
//! --wipe, the volume is encrypted or the file service cannot wipe), 2 if
//! it could not be asked.

#![no_std]
#![no_main]

extern crate alloc;

use taaj::files::{FileError, Status};
use taaj::{eprintln, println};

taaj::program!(main);

/// How long it waits for the answer, in ticks (10 ms each): ten minutes.
const PATIENCE: u64 = 60_000;

fn main() -> i64 {
    let arguments = taaj::arguments();
    let (wipe, rest) = match arguments.split_first() {
        Some((first, rest)) if first == "--wipe" => (true, rest),
        _ => (false, arguments.as_slice()),
    };
    let path = match rest {
        [] => "/",
        [path] if !path.starts_with("--") => path.as_str(),
        _ => {
            eprintln!("usage: fstrim [--wipe] [PATH]");
            return 2;
        }
    };
    let Some(files) = taaj::file_service() else {
        eprintln!("fstrim: started without the file service");
        return 2;
    };
    if wipe {
        return match files.wipe(path, PATIENCE) {
            Ok(written) => {
                println!("fstrim: {path}: {written} free blocks written with zeroes");
                0
            }
            Err(FileError::Refused(Status::NotSupported)) => {
                eprintln!("fstrim: {path}: not wiped - an encrypted volume (nothing readable is free), or a file service that cannot");
                1
            }
            Err(error) => {
                eprintln!("fstrim: {path}: {}", error.describe());
                2
            }
        };
    }
    match files.trim(path, PATIENCE) {
        Ok(told) => {
            println!("fstrim: {path}: {told} blocks discarded");
            0
        }
        Err(FileError::Refused(Status::NotSupported)) => {
            eprintln!("fstrim: {path}: the disk takes no discards");
            1
        }
        Err(error) => {
            eprintln!("fstrim: {path}: {}", error.describe());
            2
        }
    }
}
