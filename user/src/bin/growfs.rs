//! growfs - makes the volume a path is on bigger, while it is mounted
//! (fstools-1, J118's growth on TheTaaJ): to as many blocks as its disk
//! or partition holds, or to a number given. Never smaller: that is
//! `shrinkfs`'s (shrink-1), asked for by name.
//!
//! ```text
//! growfs [PATH] [BLOCKS]   PATH's volume ("/" if none)
//! ```
//!
//! Exit status: 0 when grown (or already that big), 2 otherwise.

#![no_std]
#![no_main]

extern crate alloc;

use taaj::{eprintln, println};

taaj::program!(main);

/// How long it waits for the answer, in ticks (10 ms each): a volume with
/// copies has every metadata block written again (ten minutes).
const PATIENCE: u64 = 60_000;

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: alloc::vec::Vec<&str> = arguments.iter().map(|a| a.as_str()).collect();
    let (path, blocks) = match words.as_slice() {
        [] => ("/", None),
        [one] => match one.parse::<u32>() {
            Ok(blocks) => ("/", Some(blocks)),
            Err(_) => (*one, None),
        },
        [path, blocks] => match blocks.parse::<u32>() {
            Ok(blocks) => (*path, Some(blocks)),
            Err(_) => {
                eprintln!("growfs: not a number of blocks: {blocks}");
                return 2;
            }
        },
        _ => {
            eprintln!("usage: growfs [PATH] [BLOCKS]");
            return 2;
        }
    };
    let Some(files) = taaj::file_service() else {
        eprintln!("growfs: started without the file service");
        return 2;
    };
    match files.grow(path, blocks, PATIENCE) {
        Ok((old, new)) if old == new => {
            println!("growfs: {path}: already {new} blocks");
            0
        }
        Ok((old, new)) => {
            println!("growfs: {path}: {old} -> {new} blocks");
            0
        }
        // An encrypted volume grown by too little (grow-crypt-1): its new
        // seal tree is written past the old one first.
        Err(taaj::files::FileError::Refused(fileserver::protocol::Status::BadRequest)) if blocks.is_some() => {
            eprintln!(
                "growfs: {path}: {} blocks is not bigger than the volume (encrypted: not by enough for its new seal tree to lie past the old one)",
                blocks.unwrap_or(0)
            );
            2
        }
        Err(error) => {
            eprintln!("growfs: {path}: {}", error.describe());
            2
        }
    }
}
