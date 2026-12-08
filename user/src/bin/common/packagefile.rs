//! A package file checked where it lies (J99): shared by the packages
//! service, which shows the packages in use, and `pkg`, which adds
//! them - so that both take the same packages as good.

use alloc::string::String;
use alloc::vec::Vec;

use crypto::Audited;
use fileserver::protocol::{Kind, READ_MAX};
use pkg::active;
use pkg::signature::BLOCK;
use pkg::stream::{Check, Index};
use taaj::files::{File, Files};

/// Exactly `out.len()` bytes of `file` from `offset`.
pub fn read_exactly(file: &File, offset: u64, out: &mut [u8]) -> Result<(), String> {
    let mut done = 0;
    while done < out.len() {
        let n = file.read_at(offset + done as u64, &mut out[done..]).map_err(|error| String::from(error.describe()))?;
        if n == 0 {
            return Err(String::from("shorter than it was a moment ago"));
        }
        done += n;
    }
    Ok(())
}

/// The package in `file`, `size` bytes, checked against `trusted`: all
/// of it read once, a piece at a time, never all held (pkg::stream).
pub fn check(file: &File, size: u64, trusted: &[[u8; 32]]) -> Result<Index, String> {
    let mut check = Check::new(size).map_err(|error| alloc::format!("{error}"))?;
    let mut piece = alloc::vec![0u8; READ_MAX];
    while check.seen() < check.signed() {
        let want = usize::try_from(check.signed() - check.seen()).map_or(READ_MAX, |left| left.min(READ_MAX));
        let n = file.read_at(check.seen(), &mut piece[..want]).map_err(|error| String::from(error.describe()))?;
        if n == 0 {
            return Err(String::from("shorter than it was a moment ago"));
        }
        check.update(&piece[..n]);
    }
    let mut block = [0u8; BLOCK];
    read_exactly(file, check.signed(), &mut block)?;
    check.finish::<Audited>(&block, trusted).map_err(|error| alloc::format!("{error}"))
}

/// The keys trusted: each 32-byte file in `packages/trusted` whose name
/// ends ".pub". `root` is "" or "/": how `files` names the disk's root.
pub fn trusted(files: &Files, root: &str) -> Vec<[u8; 32]> {
    let directory = alloc::format!("{root}{}", active::TRUSTED);
    let mut names = Vec::new();
    let _ = files.list(&directory, |name, kind, size| {
        if kind == Kind::File && size == 32 && name.ends_with(".pub") {
            names.push(String::from(name));
        }
    });
    let mut keys = Vec::new();
    for name in names {
        let mut key = Vec::new();
        if files.read(&alloc::format!("{directory}/{name}"), |bytes| key.extend_from_slice(bytes)).is_ok() {
            if let Ok(key) = <[u8; 32]>::try_from(key.as_slice()) {
                keys.push(key);
            }
        }
    }
    keys
}
