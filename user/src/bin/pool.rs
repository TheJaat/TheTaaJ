//! pool - a pool of disks, managed while it is mounted (fs-pool-1, phase
//! 3; taajfs-pools.md part 4): mnt assembles each pool found on the disks
//! besides the system's at its start and mounts it in /mnt (at the name
//! /etc/mnt/pools gives it, else `pool`, `pool.2` ...); this asks mnt for
//! what is done to it. A member is named by its id (32 hex digits, as
//! `pool status` shows) or by its disk; a disk by its name in /mnt's
//! terms - `disk`, `disk.2`, `disk.3` - and a TaajFS partition on one by
//! its number after a colon: `disk.2:1`.
//!
//! ```text
//! pool status [PATH]                 the groups, the members, the walk
//! pool scrub [PATH]                  every block read on every side, mended (in the background)
//! pool replace PATH OLD NEW [--force]
//! pool attach PATH MEMBER NEW [--force]
//! pool detach PATH MEMBER
//! pool offline PATH MEMBER
//! pool online PATH MEMBER [--discard]
//! pool add PATH DISK [--force]       a new group of one disk
//! pool add PATH --mirror A B ... | --stripe A B ... [--unit BLOCKS] [--force]
//! pool add PATH --finish DISK...     the group a cut left EMPTY finished
//! pool import PATH --only MEMBER...  a pool refused for a split brain: the side named
//! ```
//!
//! PATH is the pool's mount point (`/mnt/pool` if none is given). A NEW
//! disk that holds something - a volume, another pool's member, a
//! partition table - is refused, naming it, unless --force is given.
//! Only an administrator may (the file service refuses anyone else).
//!
//! Exit status: 0 done, 1 refused (nothing changed), 2 not asked.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use fileserver::pool as kinds;
use fileserver::protocol::text8s;
use taaj::{eprintln, println};

taaj::program!(main);

/// How long a request may take, in ticks (10 ms): a change commits, an
/// import assembles and mounts.
const PATIENCE: u64 = 6_000;

const USAGE: &str = "usage: pool status|scrub [PATH]\n       pool replace PATH OLD NEW [--force]\n       pool attach PATH MEMBER NEW [--force]\n       pool detach|offline PATH MEMBER\n       pool online PATH MEMBER [--discard]\n       pool add PATH DISK | --mirror A B ... | --stripe A B ... [--unit BLOCKS] [--force]\n       pool add PATH --finish DISK...\n       pool import PATH --only MEMBER...";

fn main() -> i64 {
    let arguments = taaj::arguments();
    let mut words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let force = take(&mut words, "--force");
    let discard = take(&mut words, "--discard");
    let flags = if force { kinds::FORCE } else { 0 } | if discard { kinds::DISCARD } else { 0 };
    let asked: Result<(&str, u64, Vec<u8>), &str> = match words.as_slice() {
        ["status"] => Ok(("/mnt/pool", kinds::STATUS, Vec::new())),
        ["status", path] => Ok((path, kinds::STATUS, Vec::new())),
        ["scrub"] => Ok(("/mnt/pool", kinds::SCRUB, Vec::new())),
        ["scrub", path] => Ok((path, kinds::SCRUB, Vec::new())),
        ["replace", path, old, new] => Ok((path, kinds::REPLACE | flags, text8s(&[old, new]))),
        ["attach", path, member, new] => Ok((path, kinds::ATTACH | flags, text8s(&[member, new]))),
        ["detach", path, member] => Ok((path, kinds::DETACH, text8s(&[member]))),
        ["offline", path, member] => Ok((path, kinds::OFFLINE, text8s(&[member]))),
        ["online", path, member] => Ok((path, kinds::ONLINE | flags, text8s(&[member]))),
        ["import", path, "--only", members @ ..] if !members.is_empty() => Ok((path, kinds::IMPORT, text8s(members))),
        ["add", path, rest @ ..] => add(rest).map(|data| (*path, kinds::ADD | flags, data)),
        _ => Err(USAGE),
    };
    let (path, number, data) = match asked {
        Ok(asked) if (force && number_kind_takes_force(asked.1)) || !force => asked,
        Ok(_) => {
            eprintln!("pool: --force is for a new disk (replace, attach, add)");
            return 2;
        }
        Err(why) => {
            eprintln!("{why}");
            return 2;
        }
    };
    if discard && number & kinds::KIND != kinds::ONLINE {
        eprintln!("pool: --discard is for online");
        return 2;
    }
    let Some(files) = taaj::file_service() else {
        eprintln!("pool: started without the file service");
        return 2;
    };
    match files.pool(path, number, &data, PATIENCE) {
        Ok(answer) if number & kinds::KIND == kinds::STATUS => {
            println!("{}", String::from_utf8_lossy(&answer).trim_end());
            0
        }
        Ok(answer) => {
            let words = String::from_utf8_lossy(answer.get(1..).unwrap_or(&[])).into_owned();
            match answer.first() {
                Some(&kinds::DONE) => {
                    println!("pool: {words}");
                    0
                }
                _ => {
                    eprintln!("pool: refused: {words}");
                    1
                }
            }
        }
        Err(error) => {
            eprintln!("pool: {path}: {}", error.describe());
            2
        }
    }
}

/// Whether `word` was given; taken out of `words`.
fn take(words: &mut Vec<&str>, word: &str) -> bool {
    let before = words.len();
    words.retain(|w| *w != word);
    words.len() != before
}

fn number_kind_takes_force(number: u64) -> bool {
    matches!(number & kinds::KIND, kinds::REPLACE | kinds::ATTACH | kinds::ADD)
}

/// `pool add`'s shape and disks: ADD's data.
fn add(rest: &[&str]) -> Result<Vec<u8>, &'static str> {
    let mut unit = taajfs::pool::UNIT;
    let mut rest: Vec<&str> = rest.to_vec();
    if let Some(at) = rest.iter().position(|w| *w == "--unit") {
        let value = rest.get(at + 1).and_then(|v| v.parse::<u32>().ok()).ok_or("pool add: --unit takes a number of blocks")?;
        unit = value;
        rest.drain(at..at + 2);
    }
    match rest.as_slice() {
        [disk] if !disk.starts_with("--") => Ok(kinds::add_data(1, 1, unit, &[disk])),
        ["--finish", disks @ ..] if !disks.is_empty() => Ok(kinds::add_data(0, 0, unit, disks)),
        ["--stripe", disks @ ..] if disks.len() >= 2 && disks.iter().all(|d| !d.starts_with("--")) => Ok(kinds::add_data(disks.len() as u16, 1, unit, disks)),
        ["--mirror", ..] => {
            // Each --mirror a column of its disks.
            let mut columns: Vec<Vec<&str>> = Vec::new();
            for word in &rest {
                if *word == "--mirror" {
                    columns.push(Vec::new());
                } else {
                    columns.last_mut().ok_or(USAGE)?.push(word);
                }
            }
            let sides = columns[0].len();
            if sides < 2 || columns.iter().any(|c| c.len() != sides) {
                return Err("pool add: each --mirror names the same number of disks, two or more");
            }
            let disks: Vec<&str> = columns.concat();
            Ok(kinds::add_data(columns.len() as u16, sides as u16, unit, &disks))
        }
        _ => Err(USAGE),
    }
}
