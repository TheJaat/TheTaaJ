//! quota - the quotas of the volume a path is on (fstools-1, J117's
//! quotas on TheTaaJ): each owner's limits, in blocks and in files, and
//! what it uses. Setting one asks the file service on its root channel.
//!
//! ```text
//! quota [-p PATH]                         every owner with a limit or use
//! quota [-p PATH] get OWNER               one owner's
//! quota [-p PATH] set OWNER BLOCKS FILES  one owner's limits (0: none)
//! ```
//!
//! Exit status: 0, 1 if the volume keeps no quotas, 2 if it could not
//! be asked or the arguments are wrong.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use taaj::files::{FileError, Status};
use taaj::{eprintln, println};

taaj::program!(main);

const USAGE: &str = "usage: quota [-p PATH] [get OWNER | set OWNER BLOCKS FILES]";

fn number(text: &str) -> Option<u64> {
    text.parse().ok()
}

/// A limit as said: a number, or "-" for none.
fn limit(value: u64) -> String {
    if value == 0 { String::from("-") } else { alloc::format!("{value}") }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let mut words: alloc::vec::Vec<&str> = arguments.iter().map(|a| a.as_str()).collect();
    let mut path = "/";
    if words.first() == Some(&"-p") {
        let Some(&given) = words.get(1) else {
            eprintln!("{USAGE}");
            return 2;
        };
        path = given;
        words.drain(..2);
    }
    let Some(files) = taaj::file_service() else {
        eprintln!("quota: started without the file service");
        return 2;
    };
    let shown = |result: Result<alloc::vec::Vec<(u32, [u64; 4])>, FileError>| match result {
        Ok(quotas) => {
            println!("{:>10} {:>10} {:>10} {:>8} {:>8}", "owner", "blocks", "limit", "files", "limit");
            for (owner, [block_limit, file_limit, blocks, used]) in quotas {
                println!("{owner:>10} {blocks:>10} {:>10} {used:>8} {:>8}", limit(block_limit), limit(file_limit));
            }
            0
        }
        Err(FileError::Refused(Status::NotSupported)) => {
            println!("quota: {path}: no quotas kept");
            1
        }
        Err(error) => {
            eprintln!("quota: {path}: {}", error.describe());
            2
        }
    };
    match words.as_slice() {
        [] => shown(files.quotas(path, None)),
        ["get", owner] => match number(owner).and_then(|o| u32::try_from(o).ok()) {
            Some(owner) => shown(files.quotas(path, Some(owner))),
            None => {
                eprintln!("quota: not an owner: {owner}");
                2
            }
        },
        ["set", owner, blocks, files_limit] => {
            let (Some(owner), Some(blocks), Some(count)) = (number(owner).and_then(|o| u32::try_from(o).ok()), number(blocks), number(files_limit)) else {
                eprintln!("{USAGE}");
                return 2;
            };
            match files.set_quota(path, owner, blocks, count) {
                Ok(()) => {
                    println!("quota: owner {owner}: at most {} blocks and {} files", limit(blocks), limit(count));
                    0
                }
                Err(error) => {
                    eprintln!("quota: {path}: {}", error.describe());
                    2
                }
            }
        }
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}
