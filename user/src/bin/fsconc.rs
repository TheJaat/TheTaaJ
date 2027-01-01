//! fsconc: the file service with several clients at once (J78's
//! baseline, design-j78-k203-1) - how requests from 1, 2, 4 ... threads
//! share the one thread that serves them today, and how long a read
//! waits behind a commit.
//!
//!   with files fsconc N...     each measurement with N threads at once,
//!                              for each N given (1 to 16), its files
//!                              removed after
//!
//! Each thread is a client of its own: its own `Files` on the service's
//! root channel, so its own reply channels - as separate programs would
//! be, without the cost of starting them. Measured for each N:
//!
//!   - read: each thread reads small files (4 KiB, 64 of them, in the
//!     block cache) READS times - the service's per-request work, no
//!     disk;
//!   - stat: each thread looks up those files READS times;
//!   - write: each thread makes WRITES files of 1 KiB, each a commit
//!     (requests waiting together share one, J71);
//!   - read beside a writer: the read again, while one more thread
//!     writes a 4 KiB file over and over (each a commit) until the
//!     readers are done - what a read waits for while a commit is
//!     written, the wait J78 is about.
//!
//! For each: the requests a second from all threads together, and each
//! request's time as a client saw it - the mean, the 99th percentile
//! and the longest. Only times are measured; what they mean is for the
//! journal (docs/design/fs-threads.md), not a test. Since write-batch-1
//! the file service holds plain writes for a commit within 50 ms, so
//! "each a commit" above is each a commit only where /etc/fs-no-defer is.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use taaj::files::{FileError, Files};
use taaj::{eprintln, println, Handle};

taaj::program!(main);

const SMALL_FILES: usize = 64;
const SMALL_SIZE: usize = 4096;
const READS: usize = 2000;
const WRITES: usize = 100;
const THREADS_MAX: usize = 16;

fn small(n: usize) -> String {
    format!("fsconc/r/f{:02}", n % SMALL_FILES)
}

/// Each request's time, in ns, as one thread saw it.
type Times = Vec<u64>;

/// The requests a second, and the mean, 99th percentile and longest
/// time of one, in us, over every thread's times; `wall` the whole run.
fn summary(times: &mut [u64], wall: u64) -> String {
    times.sort_unstable();
    let count = times.len().max(1);
    let total: u64 = times.iter().sum();
    let mean_tenths = total / 100 / count as u64;
    let p99 = times.get(count * 99 / 100).copied().unwrap_or(0) / 1000;
    let longest = times.last().copied().unwrap_or(0) / 1000;
    let per_second = times.len() as u64 * 1_000_000_000 / wall.max(1);
    format!("{per_second} a second in all; mean {}.{} us, 99% {p99} us, longest {longest} us", mean_tenths / 10, mean_tenths % 10)
}

/// Runs `step(thread, n, files)` `count` times on each of `threads`
/// threads at once, each request timed. The first error a thread meets
/// ends that thread and is counted.
fn together(channel: Handle, threads: usize, count: usize, step: fn(usize, usize, &Files) -> Result<(), FileError>) -> Result<(Times, u64), &'static str> {
    let failures = Arc::new(AtomicUsize::new(0));
    let start = taaj::monotonic_ns();
    let mut running = Vec::new();
    let mut results: Vec<Arc<taaj::sync::Mutex<Times>>> = Vec::new();
    for thread in 0..threads {
        let failures = failures.clone();
        let result = Arc::new(taaj::sync::Mutex::new(Vec::new()));
        results.push(result.clone());
        let started = taaj::thread::spawn(move || {
            let files = Files::new(channel);
            let mut times = Vec::with_capacity(count);
            for n in 0..count {
                let at = taaj::monotonic_ns();
                if step(thread, n, &files).is_err() {
                    failures.fetch_add(1, Ordering::Relaxed);
                    break;
                }
                times.push(taaj::monotonic_ns() - at);
            }
            *result.lock() = times;
        })
        .map_err(|_| "starting a thread")?;
        running.push(started);
    }
    for thread in running {
        thread.join();
    }
    let wall = taaj::monotonic_ns() - start;
    if failures.load(Ordering::Relaxed) > 0 {
        return Err("a request failed");
    }
    let mut all = Vec::new();
    for result in results {
        all.append(&mut result.lock());
    }
    Ok((all, wall))
}

fn read_one(_: usize, n: usize, files: &Files) -> Result<(), FileError> {
    let mut got = 0;
    files.read(&small(n * 7 + 3), |piece| got += piece.len())?;
    if got != SMALL_SIZE {
        return Err(FileError::Refused(taaj::files::Status::BadRequest));
    }
    Ok(())
}

fn stat_one(_: usize, n: usize, files: &Files) -> Result<(), FileError> {
    files.stat(&small(n * 5 + 1)).map(|_| ())
}

fn write_one(thread: usize, n: usize, files: &Files) -> Result<(), FileError> {
    files.write(&format!("fsconc/w/t{thread}f{n:03}"), &[0x5au8; 1024]).map(|_| ())
}

fn measure(files: &Files, channel: Handle, threads: usize) -> Result<(), &'static str> {
    let (mut times, wall) = together(channel, threads, READS, read_one)?;
    println!("fsconc: {threads} at once: read 4 KiB: {}", summary(&mut times, wall));
    let (mut times, wall) = together(channel, threads, READS, stat_one)?;
    println!("fsconc: {threads} at once: stat: {}", summary(&mut times, wall));
    files.make_directory("fsconc/w").map_err(|_| "making fsconc/w")?;
    let (mut times, wall) = together(channel, threads, WRITES, write_one)?;
    println!("fsconc: {threads} at once: write 1 KiB, a file made each: {}", summary(&mut times, wall));
    for thread in 0..threads {
        for n in 0..WRITES {
            files.remove(&format!("fsconc/w/t{thread}f{n:03}")).map_err(|_| "removing a file written")?;
        }
    }
    // The readers again, with a writer committing beside them.
    let done = Arc::new(AtomicBool::new(false));
    let commits = Arc::new(AtomicUsize::new(0));
    let writer = {
        let (done, commits) = (done.clone(), commits.clone());
        taaj::thread::spawn(move || {
            let files = Files::new(channel);
            let data = vec![0xa5u8; SMALL_SIZE];
            let mut n = 0;
            while !done.load(Ordering::Relaxed) {
                if files.write(&format!("fsconc/w/x{}", n % 8), &data).is_err() {
                    break;
                }
                n += 1;
                commits.fetch_add(1, Ordering::Relaxed);
            }
        })
        .map_err(|_| "starting the writer")?
    };
    let readers = together(channel, threads, READS, read_one);
    done.store(true, Ordering::Relaxed);
    writer.join();
    let (mut times, wall) = readers?;
    let written = commits.load(Ordering::Relaxed);
    println!(
        "fsconc: {threads} at once: read 4 KiB beside a writer: {}; the writer {} commits a second",
        summary(&mut times, wall),
        written as u64 * 1_000_000_000 / wall.max(1)
    );
    for n in 0..8 {
        let _ = files.remove(&format!("fsconc/w/x{n}"));
    }
    files.remove("fsconc/w").map_err(|_| "removing fsconc/w")?;
    Ok(())
}

fn run(files: &Files, counts: &[usize]) -> Result<(), &'static str> {
    let channel = taaj::services().and_then(|services| services.lookup("files").ok()).ok_or("finding the file service")?;
    files.make_directory("fsconc").map_err(|_| "making fsconc")?;
    files.make_directory("fsconc/r").map_err(|_| "making fsconc/r")?;
    let data = vec![0x3cu8; SMALL_SIZE];
    for n in 0..SMALL_FILES {
        files.write(&small(n), &data).map_err(|_| "writing a small file")?;
    }
    // Read once, so every run finds them in the block cache.
    for n in 0..SMALL_FILES {
        files.read(&small(n), |_| ()).map_err(|_| "reading a small file")?;
    }
    for &threads in counts {
        measure(files, channel, threads)?;
    }
    for n in 0..SMALL_FILES {
        files.remove(&small(n)).map_err(|_| "removing a small file")?;
    }
    files.remove("fsconc/r").map_err(|_| "removing fsconc/r")?;
    files.remove("fsconc").map_err(|_| "removing fsconc")?;
    Ok(())
}

fn main() -> i64 {
    let Some(files) = taaj::file_service() else {
        eprintln!("fsconc: this program was not given the files (with files fsconc 1 2 4)");
        return 2;
    };
    let arguments = taaj::arguments();
    let counts: Vec<usize> = arguments.iter().filter_map(|a| a.parse::<usize>().ok()).filter(|&n| (1..=THREADS_MAX).contains(&n)).collect();
    if counts.is_empty() || counts.len() != arguments.len() {
        eprintln!("usage: fsconc N... (each N 1 to {THREADS_MAX})");
        return 2;
    }
    let started = taaj::monotonic_ns();
    match run(&files, &counts) {
        Ok(()) => {
            println!("fsconc: done in {} ms", (taaj::monotonic_ns() - started) / 1_000_000);
            0
        }
        Err(what) => {
            eprintln!("fsconc: FAILED - {what}");
            1
        }
    }
}
