//! fstrim - tells the disk every free block of the volume a path is on
//! (fstools-1, J117's TRIM on TheTaaJ). The file service does it, in
//! steps between other requests, and never tells a block a tree a crash
//! could come back to still needs; this asks, waits, and says how many.
//!
//! ```text
//! fstrim [PATH]      PATH's volume ("/" if none)
//! ```
//!
//! Exit status: 0 when done, 1 if the disk takes no discards, 2 if it
//! could not be asked.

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
    let path = match arguments.as_slice() {
        [] => "/",
        [path] => path.as_str(),
        _ => {
            eprintln!("usage: fstrim [PATH]");
            return 2;
        }
    };
    let Some(files) = taaj::file_service() else {
        eprintln!("fstrim: started without the file service");
        return 2;
    };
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
