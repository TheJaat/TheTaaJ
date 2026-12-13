//! shrinkfs - makes the volume a path is on smaller, while it is mounted
//! (shrink-1, J118's shrink on TheTaaJ): to the number of blocks given.
//! What is past the new end - in the live tree, the snapshots and the
//! clones - is moved below it first, in one commit; then the volume is
//! made smaller, in another. A power cut between leaves it whole either
//! way. The disk or partition stays as big as it was: the volume no
//! longer reaches its end.
//!
//! An encrypted volume (shrink-2) has its seal tree moved too: a whole
//! new one written just after the new end, which the commit that makes
//! the volume smaller switches to. It must fit inside the old end, so
//! such a volume is made smaller by about 3% of it at least.
//!
//! ```text
//! shrinkfs [PATH] BLOCKS   PATH's volume ("/" if none)
//! ```
//!
//! Exit status: 0 when shrunk (or already that small), 1 if what the
//! volume holds does not fit, 2 otherwise.

#![no_std]
#![no_main]

extern crate alloc;

use taaj::files::{FileError, Status};
use taaj::{eprintln, println};

taaj::program!(main);

/// How long it waits for the answer, in ticks (10 ms each): every block
/// past the end read and written again, and a volume with copies has its
/// copies made again (ten minutes).
const PATIENCE: u64 = 60_000;

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: alloc::vec::Vec<&str> = arguments.iter().map(|a| a.as_str()).collect();
    let (path, blocks) = match words.as_slice() {
        [blocks] => ("/", *blocks),
        [path, blocks] => (*path, *blocks),
        _ => {
            eprintln!("usage: shrinkfs [PATH] BLOCKS");
            return 2;
        }
    };
    let Ok(blocks) = blocks.parse::<u32>() else {
        eprintln!("shrinkfs: not a number of blocks: {blocks}");
        return 2;
    };
    let Some(files) = taaj::file_service() else {
        eprintln!("shrinkfs: started without the file service");
        return 2;
    };
    match files.shrink(path, blocks, PATIENCE) {
        Ok((old, new)) if old == new => {
            println!("shrinkfs: {path}: already {new} blocks");
            0
        }
        Ok((old, new)) => {
            println!("shrinkfs: {path}: {old} -> {new} blocks");
            0
        }
        Err(FileError::Refused(Status::Full)) => {
            eprintln!("shrinkfs: {path}: what the volume holds does not fit in {blocks} blocks");
            1
        }
        Err(FileError::Refused(Status::NotSupported)) => {
            eprintln!("shrinkfs: {path}: this volume is not made smaller (not TaajFS, or a clone)");
            2
        }
        Err(FileError::Refused(Status::BadRequest)) => {
            eprintln!("shrinkfs: {path}: {blocks} blocks is not smaller than the volume (encrypted: not by enough for its seal tree to move inside the old end)");
            2
        }
        Err(error) => {
            eprintln!("shrinkfs: {path}: {}", error.describe());
            2
        }
    }
}
