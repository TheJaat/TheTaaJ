//! fsbench: the file-system benchmark (TheTaaJ J70) - what file work
//! costs, measured from a program through the file service, so that
//! TaajFS version 7 (J71-J75: group commits, a free map on disk, hashed
//! directories, checksums) has numbers to be measured against.
//!
//!   with files fsbench all     every measurement, its files removed after
//!   with files fsbench fill    files of 1 MiB until the volume is full,
//!                              kept: a full volume for the next boot to
//!                              mount (fs says how long mounting took)
//!
//! Measured (each a mean; the files under /fsbench):
//!   - small files: 200 files of 1 KiB made and written, read, removed;
//!   - one big file: 8 MiB written (WRITE_FROM, 1 MiB a request), read
//!     into memory (READ_INTO) and read by messages (READ);
//!   - a directory of 2000 names: each made, each looked up (in a mixed
//!     order), the whole listed, each removed.
//!
//! The blocks each request writes are counted on the host, exactly
//! (fileserver's `blocks` example): they do not depend on the CPU. Only
//! times are measured here; whether they are good is for the journal,
//! not a test - an emulated CPU or a busy host is slower.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec;
use taaj::files::{FileError, Files};
use taaj::{eprintln, println};

taaj::program!(main);

const SMALL: usize = 200;
const BIG: usize = 8 << 20;
const NAMES: usize = 2000;

/// Mean microseconds, with a decimal.
fn mean(ns: u64, count: usize) -> String {
    let tenths = ns / 100 / count.max(1) as u64;
    format!("{}.{}", tenths / 10, tenths % 10)
}

fn megabytes_per_second(bytes: usize, ns: u64) -> u64 {
    bytes as u64 * 1000 / ns.max(1)
}

/// Runs `step` `count` times, timed; the first error ends it.
fn timed(count: usize, mut step: impl FnMut(usize) -> Result<(), FileError>) -> Result<u64, FileError> {
    let start = taaj::monotonic_ns();
    for n in 0..count {
        step(n)?;
    }
    Ok(taaj::monotonic_ns() - start)
}

fn failed(what: &str, error: FileError) -> i64 {
    eprintln!("fsbench: FAILED - {what}: {}", error.describe());
    1
}

fn small_files(files: &Files) -> Result<(), (&'static str, FileError)> {
    let data = [0x5au8; 1024];
    files.make_directory("fsbench/small").map_err(|e| ("making fsbench/small", e))?;
    let name = |n: usize| format!("fsbench/small/f{n:03}");
    let made = timed(SMALL, |n| files.write(&name(n), &data).map(|_| ())).map_err(|e| ("writing a small file", e))?;
    let mut total = 0u64;
    let read = timed(SMALL, |n| files.read(&name(n), |piece| total += piece.len() as u64).map(|_| ())).map_err(|e| ("reading a small file", e))?;
    if total != (SMALL * 1024) as u64 {
        return Err(("reading the small files back: not every byte came", FileError::Refused(taaj::files::Status::BadRequest)));
    }
    let removed = timed(SMALL, |n| files.remove(&name(n))).map_err(|e| ("removing a small file", e))?;
    files.remove("fsbench/small").map_err(|e| ("removing fsbench/small", e))?;
    println!("fsbench: small files, 1 KiB, {SMALL} of them: made and written {} us, read {} us, removed {} us each", mean(made, SMALL), mean(read, SMALL), mean(removed, SMALL));
    Ok(())
}

fn big_file(files: &Files) -> Result<(), (&'static str, FileError)> {
    let mut data = vec![0u8; 1 << 20];
    for (n, byte) in data.iter_mut().enumerate() {
        *byte = (n * 7) as u8;
    }
    let written = timed(BIG >> 20, |n| files.write_from("fsbench/big", (n << 20) as u64, &data).map(|_| ())).map_err(|e| ("writing the big file", e))?;
    let unreachable = |error| ("making memory for the big file", FileError::Unreachable(error));
    let memory = taaj::memory_create(BIG as u64).map_err(unreachable)?;
    let start = taaj::monotonic_ns();
    let got = files.read_into("fsbench/big", memory).map_err(|e| ("reading the big file into memory", e))?;
    let into = taaj::monotonic_ns() - start;
    let _ = taaj::close(memory);
    let mut by_messages = 0usize;
    let start = taaj::monotonic_ns();
    files.read("fsbench/big", |piece| by_messages += piece.len()).map_err(|e| ("reading the big file by messages", e))?;
    let messages = taaj::monotonic_ns() - start;
    if got != BIG as u64 || by_messages != BIG {
        return Err(("reading the big file back: not every byte came", FileError::Refused(taaj::files::Status::BadRequest)));
    }
    files.remove("fsbench/big").map_err(|e| ("removing the big file", e))?;
    println!(
        "fsbench: one big file, {} MiB: written {} MB/s, read {} MB/s into memory, {} MB/s by messages",
        BIG >> 20,
        megabytes_per_second(BIG, written),
        megabytes_per_second(BIG, into),
        megabytes_per_second(BIG, messages)
    );
    Ok(())
}

fn many_names(files: &Files) -> Result<(), (&'static str, FileError)> {
    files.make_directory("fsbench/many").map_err(|e| ("making fsbench/many", e))?;
    let name = |n: usize| format!("fsbench/many/n{n:04}");
    let made = timed(NAMES, |n| files.append(&name(n), &[]).map(|_| ())).map_err(|e| ("making a name", e))?;
    // Looked up in a mixed order: 7919 is prime, so n * 7919 mod 2000
    // goes through every name once.
    let looked = timed(NAMES, |n| files.stat(&name(n * 7919 % NAMES)).map(|_| ())).map_err(|e| ("looking a name up", e))?;
    let start = taaj::monotonic_ns();
    let listed = files.list("fsbench/many", |_, _, _| {}).map_err(|e| ("listing the directory", e))?;
    let list = taaj::monotonic_ns() - start;
    if listed != NAMES {
        return Err(("listing the directory: not every name was there", FileError::Refused(taaj::files::Status::BadRequest)));
    }
    let removed = timed(NAMES, |n| files.remove(&name(n))).map_err(|e| ("removing a name", e))?;
    files.remove("fsbench/many").map_err(|e| ("removing fsbench/many", e))?;
    println!(
        "fsbench: a directory of {NAMES} names: made {} us, looked up {} us each, listed in {} ms, removed {} us each",
        mean(made, NAMES),
        mean(looked, NAMES),
        list / 1_000_000,
        mean(removed, NAMES)
    );
    Ok(())
}

fn all(files: &Files) -> i64 {
    let started = taaj::monotonic_ns();
    if let Err(error) = files.make_directory("fsbench") {
        return failed("making fsbench", error);
    }
    for step in [small_files, big_file, many_names] {
        if let Err((what, error)) = step(files) {
            return failed(what, error);
        }
    }
    if let Err(error) = files.remove("fsbench") {
        return failed("removing fsbench", error);
    }
    println!("fsbench: done in {} ms", (taaj::monotonic_ns() - started) / 1_000_000);
    0
}

/// Files of 1 MiB until there is no room, kept.
fn fill(files: &Files) -> i64 {
    let data = vec![0xa5u8; 1 << 20];
    if let Err(error) = files.make_directory("full") {
        return failed("making full", error);
    }
    let mut count = 0;
    let start = taaj::monotonic_ns();
    loop {
        match files.write(&format!("full/f{count:03}"), &data) {
            Ok(_) => count += 1,
            Err(FileError::Refused(taaj::files::Status::Full)) => break,
            Err(error) => return failed("filling the volume", error),
        }
    }
    println!("fsbench: filled: {count} files of 1 MiB in {} ms, and the volume is full", (taaj::monotonic_ns() - start) / 1_000_000);
    0
}

fn main() -> i64 {
    let Some(files) = taaj::file_service() else {
        eprintln!("fsbench: this program was not given the files (with files fsbench all)");
        return 2;
    };
    match taaj::arguments().first().map(String::as_str) {
        Some("all") => all(&files),
        Some("fill") => fill(&files),
        _ => {
            eprintln!("usage: fsbench all | fill");
            2
        }
    }
}
