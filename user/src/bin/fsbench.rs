//! fsbench: the file-system benchmark (TheTaaJ J70) - what file work
//! costs, measured from a program through the file service, so that
//! TaajFS version 7 (J71-J75: group commits, a free map on disk, hashed
//! directories, checksums) has numbers to be measured against.
//!
//!   with files fsbench all     every measurement, its files removed after
//!   with files fsbench fill    files of 1 MiB until the volume is full,
//!                              kept: a full volume for the next boot to
//!                              mount (fs says how long mounting took)
//!   with files fsbench small SIZE COUNT
//!                              J115: COUNT files of SIZE bytes in one
//!                              directory, as a C program makes them
//!                              (open with CREATE and TRUNCATE, write,
//!                              close), looked up, read, removed - the
//!                              workload `tools/smallfiles/` runs on
//!                              Linux's ext4 too
//!
//! Measured (each a mean; the files under /fsbench):
//!   - small files: 200 files of 1 KiB made and written, read, removed;
//!   - small files from four threads at once (J71, group commits): the
//!     same 200, 50 a thread, all writing at the same time - what many
//!     programs writing at once cost, which one program cannot show;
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
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};
use fileserver::{DiskStore, Store};
use fileserver::protocol::{self, Kind, Status};
use taaj::files::{open, FileError, Files};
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

/// Threads writing small files at the same time.
const WRITERS: usize = 4;

/// The small files again, made by WRITERS threads at once, each its own
/// share, each through its own `Files` on the service's channel. One
/// program waits for each answer before it asks again, so the service
/// never finds two of its requests waiting; several writers do, and
/// that is when requests share a commit (J71).
fn small_files_together(files: &Files) -> Result<(), (&'static str, FileError)> {
    let refused = |what| (what, FileError::Refused(taaj::files::Status::BadRequest));
    // The root channel, as `file_service` finds it: each thread makes
    // its own requests on it, with its own reply channels.
    let channel = taaj::services().and_then(|services| services.lookup("files").ok()).ok_or_else(|| refused("finding the file service"))?;
    files.make_directory("fsbench/together").map_err(|e| ("making fsbench/together", e))?;
    let name = |writer: usize, n: usize| format!("fsbench/together/w{writer}f{n:03}");
    let each = SMALL / WRITERS;
    let failures = Arc::new(AtomicUsize::new(0));
    let start = taaj::monotonic_ns();
    let mut threads = Vec::new();
    for writer in 0..WRITERS {
        let failures = failures.clone();
        let thread = taaj::thread::spawn(move || {
            let files = Files::new(channel);
            let data = [0x5au8; 1024];
            for n in 0..each {
                if files.write(&name(writer, n), &data).is_err() {
                    failures.fetch_add(1, Ordering::Relaxed);
                }
            }
        })
        .map_err(|_| refused("starting a writer thread"))?;
        threads.push(thread);
    }
    for thread in threads {
        thread.join();
    }
    let made = taaj::monotonic_ns() - start;
    if failures.load(Ordering::Relaxed) > 0 {
        return Err(refused("a writer thread could not write its files"));
    }
    let mut total = 0u64;
    for writer in 0..WRITERS {
        for n in 0..each {
            files.read(&name(writer, n), |piece| total += piece.len() as u64).map_err(|e| ("reading a file written together", e))?;
        }
    }
    if total != (WRITERS * each * 1024) as u64 {
        return Err(refused("reading the files written together back: not every byte came"));
    }
    for writer in 0..WRITERS {
        for n in 0..each {
            files.remove(&name(writer, n)).map_err(|e| ("removing a file written together", e))?;
        }
    }
    files.remove("fsbench/together").map_err(|e| ("removing fsbench/together", e))?;
    println!(
        "fsbench: small files, 1 KiB, {} of them from {WRITERS} threads at once: made and written {} us each, {} ms in all",
        WRITERS * each,
        mean(made, WRITERS * each),
        made / 1_000_000
    );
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
    // A READ a message (read_from): Files::read goes through memory for
    // a big file now (cp-big-2), as fast as read_into.
    let mut by_messages = 0usize;
    let start = taaj::monotonic_ns();
    loop {
        let n = files.read_from("fsbench/big", by_messages as u64, |_| {}).map_err(|e| ("reading the big file by messages", e))?;
        by_messages += n;
        if n < fileserver::protocol::READ_MAX {
            break;
        }
    }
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

/// j115-10: a file past a message read by `Files::read`, which asks no
/// READ first to find links and goes on through the window it keeps -
/// checked here on TaajFS, which has links (fscheck's store has none):
/// every byte, by its own name, through a link to it, through a link to
/// its directory, after a file grown past the first window; and a link
/// to nothing still NotFound, one to itself still Link.
fn reads_past_a_message(files: &Files) -> Result<(), (&'static str, FileError)> {
    let wrong = |what| (what, FileError::Refused(taaj::files::Status::BadRequest));
    let byte = |n: usize| (n * 7 + n / 251) as u8;
    let same = |name: &str, length: usize| -> Result<bool, FileError> {
        let mut at = 0;
        let mut good = true;
        let read = files.read(name, |piece| {
            good &= piece.iter().enumerate().all(|(i, &b)| b == byte(at + i));
            at += piece.len();
        })?;
        Ok(good && read == length as u64 && at == length)
    };
    files.make_directory("fsbench/past").map_err(|e| ("making fsbench/past", e))?;
    for length in [40_000, 200_000] {
        let data: Vec<u8> = (0..length).map(byte).collect();
        files.write("fsbench/past/f", &data).map_err(|e| ("writing a file past a message", e))?;
        if !same("fsbench/past/f", length).map_err(|e| ("reading it", e))? {
            return Err(wrong("reading a file past a message: not its bytes"));
        }
        if length == 40_000 {
            files.symlink("f", "fsbench/past/l").map_err(|e| ("making a link to it", e))?;
            files.symlink("past", "fsbench/d").map_err(|e| ("making a link to its directory", e))?;
        }
        if !same("fsbench/past/l", length).map_err(|e| ("reading it through a link", e))? {
            return Err(wrong("reading a file past a message through a link: not its bytes"));
        }
        if !same("fsbench/d/f", length).map_err(|e| ("reading it through a linked directory", e))? {
            return Err(wrong("reading a file past a message through a linked directory: not its bytes"));
        }
        // read_into, which asks no READ first either: through both links.
        for name in ["fsbench/past/l", "fsbench/d/f"] {
            let memory = taaj::memory_create(length as u64).map_err(|e| ("an object to read into", FileError::Unreachable(e)))?;
            let got = files.read_into(name, memory);
            let bytes = taaj::memory_map(memory, false).map(|base| {
                // SAFETY: the object is `length` bytes, mapped here to read.
                let good = unsafe { core::slice::from_raw_parts(base, length) }.iter().enumerate().all(|(n, &b)| b == byte(n));
                let _ = taaj::memory_unmap(base);
                good
            });
            let _ = taaj::close(memory);
            if got.map_err(|e| ("read_into through a link", e))? != length as u64 || bytes != Ok(true) {
                return Err(wrong("read_into through a link: not its bytes"));
            }
        }
    }
    files.symlink("nothing", "fsbench/past/dangling").map_err(|e| ("making a link to nothing", e))?;
    files.symlink("self", "fsbench/past/self").map_err(|e| ("making a link to itself", e))?;
    if files.read("fsbench/past/dangling", |_| {}) != Err(FileError::Refused(taaj::files::Status::NotFound)) {
        return Err(wrong("reading a link to nothing: not NotFound"));
    }
    if files.read("fsbench/past/self", |_| {}) != Err(FileError::Refused(taaj::files::Status::Link)) {
        return Err(wrong("reading a link to itself: not Link"));
    }
    for name in ["fsbench/past/self", "fsbench/past/dangling", "fsbench/past/l", "fsbench/past/f", "fsbench/d", "fsbench/past"] {
        files.remove(name).map_err(|e| ("removing fsbench/past", e))?;
    }
    println!("fsbench: reads past a message: 40000 and 200000 bytes, by name, through a link and a linked directory, every byte; read_into through both; a link to nothing and a loop refused");
    Ok(())
}

fn many_names(files: &Files) -> Result<(), (&'static str, FileError)> {
    files.make_directory("fsbench/many").map_err(|e| ("making fsbench/many", e))?;
    let name = |n: usize| format!("fsbench/many/n{n:04}");
    let made = timed(NAMES, |n| files.append(&name(n), &[]).map(|_| ())).map_err(|e| ("making a name", e))?;
    // Looked up in a mixed order: 7919 is prime, so n * 7919 mod 2000
    // goes through every name once.
    let looked = timed(NAMES, |n| files.stat(&name(n * 7919 % NAMES)).map(|_| ())).map_err(|e| ("looking a name up", e))?;
    through_a_ring(files, &name)?;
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

/// K251 step 3 (k251-rings-1): the same lookups through a ring
/// (`Files::ring`) and by a call each, in turn - four rounds of NAMES
/// each way, so that a busy host slows both alike - then names made and
/// removed both ways. Every answer through the ring is checked: its tag
/// one asked, its name's kind. A service without rings: said, and
/// nothing measured.
fn through_a_ring(files: &Files, name: &impl Fn(usize) -> String) -> Result<(), (&'static str, FileError)> {
    let mut ring = match files.ring() {
        Ok(ring) => ring,
        Err(error) => {
            println!("fsbench: no ring for files ({}): measured by calls only", error.describe());
            return Ok(());
        }
    };
    // One ring a channel, and a doorbell that is not a channel refused,
    // more times than the service keeps rings (the review of
    // k251-rings-1).
    match ring.second_ring() {
        Err(FileError::Refused(Status::Busy)) => {}
        Err(error) => return Err(("a second ring on one channel: not refused Busy", error)),
        Ok(()) => return Err(("a second ring on one channel: given", FileError::Refused(Status::Ok))),
    }
    for _ in 0..=fileserver::rings::RINGS_MAX {
        let not_a_channel = taaj::memory_create(4096).map_err(|e| ("a memory object for a doorbell", FileError::Unreachable(e)))?;
        match files.ring_asked_with(not_a_channel) {
            Err(FileError::Refused(Status::BadRequest)) => {}
            Err(error) => return Err(("a ring with a doorbell that is not a channel: not refused BadRequest", error)),
            Ok(()) => return Err(("a ring with a doorbell that is not a channel: given", FileError::Refused(Status::Ok))),
        }
    }
    println!("fsbench: a second ring on one channel refused, and {} doorbells that are not channels", fileserver::rings::RINGS_MAX + 1);
    // Every ring taken (the service cannot tell one program from another,
    // so one may take them all - the second review of k251-rings-1): the
    // next is refused Busy, and the program keeps to messages, which are
    // still served; the rings given back, one is had again.
    let mut more = Vec::new();
    let refused = loop {
        match files.ring() {
            Ok(another) if more.len() < fileserver::rings::RINGS_MAX => more.push(another),
            Ok(_) => return Err(("more rings than RINGS_MAX given", FileError::Refused(Status::Ok))),
            Err(FileError::Refused(Status::Busy)) => break more.len() + 1,
            Err(error) => return Err(("a ring when all are taken: not refused Busy", error)),
        }
    };
    files.stat(&name(0)).map_err(|e| ("a name looked up by a call while every ring is taken", e))?;
    drop(more);
    // The service lets a ring go when it hears its channel closed: a
    // moment later than this.
    let mut again = None;
    for _ in 0..100 {
        match files.ring() {
            Ok(another) => {
                again = Some(another);
                break;
            }
            Err(FileError::Refused(Status::Busy)) => taaj::sleep(1),
            Err(error) => return Err(("a ring after the others were given back", error)),
        }
    }
    if again.is_none() {
        return Err(("a ring after the others were given back: still Busy", FileError::Refused(Status::Busy)));
    }
    drop(again);
    println!("fsbench: all {refused} rings taken, the next refused Busy and served by calls, and one had again after");
    let stat = |n: usize| (protocol::STAT, name(n * 7919 % NAMES), protocol::STAT_FOLLOW, Vec::new());
    let (mut by_calls, mut by_ring) = (Vec::new(), Vec::new());
    for _ in 0..4 {
        by_calls.push(timed(NAMES, |n| files.stat(&name(n * 7919 % NAMES)).map(|_| ())).map_err(|e| ("looking a name up", e))?);
        by_ring.push(ringed(&mut ring, NAMES, &stat, |reply| protocol::stat(&reply[1..]).is_some_and(|(kind, _)| kind == Kind::File)).map_err(|e| ("looking a name up through a ring", e))?);
    }
    // Made: the second half of a new directory's names through the ring,
    // the first by calls; removed the same way.
    files.make_directory("fsbench/ringed").map_err(|e| ("making fsbench/ringed", e))?;
    let half = NAMES / 2;
    let other = |n: usize| format!("fsbench/ringed/n{n:04}");
    let made_calls = timed(half, |n| files.append(&other(n), &[]).map(|_| ())).map_err(|e| ("making a name", e))?;
    let make = |n: usize| (protocol::WRITE, other(half + n), protocol::APPEND, Vec::new());
    let made_ring = ringed(&mut ring, half, &make, |reply| reply[0] == Status::Ok as u8).map_err(|e| ("making a name through a ring", e))?;
    let listed = files.list("fsbench/ringed", |_, _, _| {}).map_err(|e| ("listing fsbench/ringed", e))?;
    if listed != NAMES {
        return Err(("names made through a ring: not every one was there", FileError::Refused(Status::BadRequest)));
    }
    let removed_calls = timed(half, |n| files.remove(&other(n))).map_err(|e| ("removing a name", e))?;
    let remove = |n: usize| (protocol::REMOVE, other(half + n), 0, Vec::new());
    let removed_ring = ringed(&mut ring, half, &remove, |reply| reply[0] == Status::Ok as u8).map_err(|e| ("removing a name through a ring", e))?;
    files.remove("fsbench/ringed").map_err(|e| ("removing fsbench/ringed (not empty?)", e))?;
    // DropCache (bugfix-3-1, after the timings: it empties the caches).
    // Through the ring it is refused by this side's library
    // (`rings::Client::submit`, `rings::takes`) before anything is put in
    // the ring: the service never sees it, so this checks the client's
    // refusal and that the ring still answers after it - not the
    // service's. The service's own refusal of one put in the ring raw
    // (`rings::Served::take`) is host-tested, `rings::tests::
    // only_the_requests_a_ring_takes_are_served`. By a call on the same
    // root it is answered, with the bytes given back (block cache and MAP
    // copies, one function: serve.rs `drop_cache_begin`/`drop_cache_finish`).
    match ring.submit(protocol::DROP_CACHE, "", 0, &[]) {
        Err(FileError::Refused(Status::BadRequest)) => {}
        Err(error) => return Err(("a DropCache through a ring: not refused BadRequest", error)),
        Ok(_) => return Err(("a DropCache through a ring: taken", FileError::Refused(Status::Ok))),
    }
    ringed(&mut ring, 1, &stat, |reply| protocol::stat(&reply[1..]).is_some_and(|(kind, _)| kind == Kind::File)).map_err(|e| ("a lookup through the ring after a DropCache refused", e))?;
    let given = files.drop_cache().map_err(|e| ("a DropCache by a call", e))?;
    println!("fsbench: a DropCache through a ring refused, the ring answering after it; by a call, {given} bytes given back");
    let each = |times: &[u64]| times.iter().map(|&ns| mean(ns, NAMES)).collect::<Vec<_>>().join(", ");
    println!("fsbench: looked up by a call each {} us, through a ring {} us each (4 rounds of {NAMES}, in turn)", each(&by_calls), each(&by_ring));
    println!(
        "fsbench: {half} names made by a call each {} us, through a ring {} us; removed {} us, {} us",
        mean(made_calls, half),
        mean(made_ring, half),
        mean(removed_calls, half),
        mean(removed_ring, half)
    );
    let (rung, slept) = ring.counts();
    println!("fsbench: the ring's {} requests cost {rung} doorbells and {slept} waits for an answer", 4 * NAMES + 2 * half + 1);
    println!("fsbench: the ring's waits for an answer that ran out and found it there: {}", ring.late_wakes());
    Ok(())
}

/// `count` requests through `ring` - `request(n)` the nth - kept as many
/// at once as the ring takes; each answer checked by `good`. The time
/// taken.
fn ringed(ring: &mut taaj::files::FileRing, count: usize, request: &impl Fn(usize) -> (u8, String, u64, Vec<u8>), good: impl Fn(&[u8]) -> bool) -> Result<u64, FileError> {
    let start = taaj::monotonic_ns();
    let mut reply = taaj::message_buffer::MessageBuffer::zeroed();
    let mut asked = alloc::collections::BTreeMap::new();
    let (mut next, mut done) = (0, 0);
    while done < count {
        while next < count && ring.in_flight() < fileserver::rings::IN_FLIGHT_MAX {
            let (op, name, number, data) = request(next);
            match ring.submit(op, &name, number, &data) {
                Ok(tag) => {
                    asked.insert(tag, next);
                    next += 1;
                }
                Err(FileError::Refused(Status::Busy)) => break,
                Err(error) => return Err(error),
            }
        }
        let (tag, length) = ring.answer(&mut reply)?;
        if asked.remove(&tag).is_none() || length == 0 || !good(&reply[..length]) {
            eprintln!("fsbench: a ring's answer, tag {tag}: {:?}", &reply[..length.min(16)]);
            return Err(FileError::Refused(Status::from_u8(reply[0])));
        }
        done += 1;
    }
    Ok(taaj::monotonic_ns() - start)
}

/// How many names `small_sized` looks up again and again.
const AGAIN_NAMES: usize = 64;

/// J115: what a C program's small files cost - `open(O_CREAT|O_TRUNC)`,
/// `write`, `close` - then `stat`, a whole read, `unlink`, each a mean
/// over `count` files of `size` bytes in one directory. The same steps
/// as `tools/smallfiles/smallfiles.c` on Linux. Then, for comparison,
/// the same files made by `Files::write` (TRUNCATE, then WRITE by name):
/// what this program's other measurements use.
fn small_sized(files: &Files, size: usize, count: usize) -> Result<(), (&'static str, FileError)> {
    let data = vec![0x5au8; size];
    let directory = format!("smallfiles-{size}-{count}");
    files.make_directory(&directory).map_err(|e| ("making the directory", e))?;
    let name = |n: usize| format!("{directory}/f{n:05}");
    let made = timed(count, |n| {
        let file = files.open(&name(n), open::WRITE | open::CREATE | open::TRUNCATE)?;
        if size > 0 {
            file.write_at(0, &data)?;
        }
        Ok(())
    })
    .map_err(|e| ("making a small file", e))?;
    let mut sizes = 0u64;
    let looked = timed(count, |n| files.stat(&name(n * 7919 % count)).map(|(_, size)| sizes += size)).map_err(|e| ("looking a small file up", e))?;
    // The same few names looked up again and again, none changed between
    // (a compiler's headers, a shell's PATH): answered from what the
    // client kept, where its service tells it of changes (j115-rest-1).
    let few = count.min(AGAIN_NAMES);
    let again = timed(count, |n| files.stat(&name(n % few)).map(|_| ())).map_err(|e| ("looking a small file up again", e))?;
    let mut total = 0u64;
    let read = timed(count, |n| files.read(&name(n), |piece| total += piece.len() as u64).map(|_| ())).map_err(|e| ("reading a small file", e))?;
    if total != (count * size) as u64 || sizes != total {
        return Err(("reading the small files back: not every byte came", FileError::Refused(taaj::files::Status::BadRequest)));
    }
    let parts = read_parts(files, size, count, &name)?;
    // What a request costs apart from TaajFS: STAT of dev/null (the same
    // protocol, answered by `dev`, which looks nothing up on a disk), and
    // STAT on a file already open (`fs`, with no path to resolve).
    // (A program not given `dev` says "none" for it.)
    let floor = timed(count, |_| files.stat("dev/null").map(|_| ())).map(|ns| mean(ns, count)).unwrap_or_else(|_| String::from("none"));
    let opened = files.open(&name(0), open::READ).map_err(|e| ("opening a small file", e))?;
    let on_open = timed(count, |_| opened.stat().map(|_| ())).map_err(|e| ("asking an open file", e))?;
    drop(opened);
    let removed = timed(count, |n| files.remove(&name(n))).map_err(|e| ("removing a small file", e))?;
    let by_name = timed(count, |n| files.write(&name(n), &data).map(|_| ())).map_err(|e| ("writing a small file by name", e))?;
    for n in 0..count {
        files.remove(&name(n)).map_err(|e| ("removing a small file written by name", e))?;
    }
    files.remove(&directory).map_err(|e| ("removing the directory", e))?;
    println!(
        "fsbench: small {size} B x {count}: made {} us, looked up {} us, read {} us, removed {} us each; made by name {} us each",
        mean(made, count),
        mean(looked, count),
        mean(read, count),
        mean(removed, count),
        mean(by_name, count)
    );
    println!(
        "fsbench: small {size} B x {count}: a request's floor - STAT of dev/null {floor} us, STAT on an open file {} us each",
        mean(on_open, count)
    );
    println!("fsbench: small {size} B x {count}: a read's parts - {parts}");
    println!("fsbench: small {size} B x {count}: {few} names looked up again {} us each", mean(again, count));
    Ok(())
}

/// J115 (j115-10): what a whole read of each file is made of, each part
/// timed alone over the same files, so the read's mean can be taken
/// apart: one READ from 0 (a message's worth), one READ from READ_MAX
/// (the second message's worth; nothing for a file that fits one), a
/// memory object of the file's size made, mapped, unmapped and closed
/// (what a read past a message made each time), and the file read into
/// an object of its size kept for all of them (`Files::read_into`: its
/// READ_INTO, after the READ that `read_into` asks first).
fn read_parts(files: &Files, size: usize, count: usize, name: &impl Fn(usize) -> String) -> Result<String, (&'static str, FileError)> {
    let read_max = fileserver::protocol::READ_MAX as u64;
    let first = timed(count, |n| files.read_from(&name(n), 0, |_| {}).map(|_| ())).map_err(|e| ("a READ from 0", e))?;
    let second = timed(count, |n| files.read_from(&name(n), read_max, |_| {}).map(|_| ())).map_err(|e| ("a READ from READ_MAX", e))?;
    let object = timed(count, |_| {
        let memory = taaj::memory_create(size.max(1) as u64).map_err(FileError::Unreachable)?;
        let mapped = taaj::memory_map(memory, false).map(|base| {
            let _ = taaj::memory_unmap(base);
        });
        let _ = taaj::close(memory);
        mapped.map_err(FileError::Unreachable)
    })
    .map_err(|e| ("an object made and mapped", e))?;
    let kept = taaj::memory_create(size.max(1) as u64).map_err(|e| ("an object to read into", FileError::Unreachable(e)))?;
    let into = timed(count, |n| files.read_into(&name(n), kept).map(|_| ()));
    let _ = taaj::close(kept);
    let into = into.map_err(|e| ("reading into an object", e))?;
    Ok(format!(
        "READ from 0 {} us, READ from READ_MAX {} us, an object made, mapped, unmapped, closed {} us, read_into a kept object {} us",
        mean(first, count),
        mean(second, count),
        mean(object, count),
        mean(into, count)
    ))
}

/// TaajFS's own code, here, as `fs` runs it (built as every program
/// is): a volume on a disk in this program's memory, under the same
/// store and cache as `fs`'s, with no messages and no disk - what
/// fileserver's `smallfiles` example measures on the host. With the
/// times through the service, it says how much of them is TaajFS.
fn in_memory() -> Result<(), (&'static str, FileError)> {
    // 16 MiB: room for the files' inodes and directory blocks.
    const BLOCKS: u64 = (16 << 20) / taajfs::format::BLOCK_SIZE as u64;
    const FILES: usize = 1000;
    let failed = |what| (what, FileError::Refused(taaj::files::Status::BadRequest));
    let block = vec![0x5au8; taajfs::format::BLOCK_SIZE];
    let mut sum = 0u32;
    let start = taaj::monotonic_ns();
    for _ in 0..FILES {
        sum ^= taajfs::format::block_check(core::hint::black_box(&block));
    }
    let check = taaj::monotonic_ns() - start;
    let mut device = taajfs::device::MemDevice::new(BLOCKS);
    taajfs::volume::format(&mut device, BLOCKS).map_err(|_| failed("making a volume in memory"))?;
    let mut store = DiskStore::mount(taajfs::cache::Cache::new(device, 256)).map_err(|_| failed("mounting it"))?;
    store.make_directory("d").map_err(|_| failed("making a directory in it"))?;
    let name = |n: usize| format!("d/f{n:05}");
    let start = taaj::monotonic_ns();
    for n in 0..FILES {
        store.write(&name(n), fileserver::protocol::APPEND, &[]).map_err(|_| failed("making a file in it"))?;
    }
    let made = taaj::monotonic_ns() - start;
    let start = taaj::monotonic_ns();
    for n in 0..FILES {
        store.stat(&name(n * 7919 % FILES)).map_err(|_| failed("looking a file up in it"))?;
    }
    let looked = taaj::monotonic_ns() - start;
    println!(
        "fsbench: TaajFS's code here, on a disk in memory: a block's check {} us, an empty file made {} us, looked up {} us each ({sum:x})",
        mean(check, FILES),
        mean(made, FILES),
        mean(looked, FILES)
    );
    Ok(())
}

fn all(files: &Files) -> i64 {
    let started = taaj::monotonic_ns();
    // The block check's fast way, on a CPU the host tests cannot run
    // (crc32x-1: AArch64's CRC32 instructions): its sums against the
    // tables', before anything is timed.
    let way = taajfs::format::block_check_way();
    match taajfs::format::block_check_agrees() {
        Ok(()) => println!("fsbench: the block check by {way}: the tables' sum at every length to 600 bytes and alignment to 15"),
        Err((length, start)) => {
            eprintln!("fsbench: FAILED - the block check by {way} disagrees with the tables: {length} bytes from {start}");
            return 1;
        }
    }
    if let Err(error) = files.make_directory("fsbench") {
        return failed("making fsbench", error);
    }
    for step in [small_files, small_files_together, big_file, reads_past_a_message, many_names] {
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
    // Read once: the arguments come on a channel, which a second read
    // finds empty.
    let arguments = taaj::arguments();
    match arguments.first().map(String::as_str) {
        Some("all") => all(&files),
        Some("fill") => fill(&files),
        Some("small") => {
            let number = |n: usize| arguments.get(n).and_then(|a| a.parse::<usize>().ok());
            match (number(1), number(2)) {
                (Some(size), Some(count)) if count > 0 && count <= 100_000 => match small_sized(&files, size, count).and_then(|()| in_memory()) {
                    Ok(()) => 0,
                    Err((what, error)) => failed(what, error),
                },
                _ => {
                    eprintln!("usage: fsbench small SIZE COUNT (COUNT 1 to 100000)");
                    2
                }
            }
        }
        _ => {
            eprintln!("usage: fsbench all | fill | small SIZE COUNT");
            2
        }
    }
}
