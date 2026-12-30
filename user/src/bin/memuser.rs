//! memuser - memory-manager-1's check (K86): programs on a machine that
//! runs out of memory.
//!
//!   with files memuser quiet MIB   fills MIB of memory, then uses the
//!                                  file service, over and over, until
//!                                  the file `memuser.done` is there;
//!                                  then says whether every byte is as
//!                                  it was, and how many times the file
//!                                  service did not answer as it should
//!   memuser grab                   takes memory until it is ended
//!   with files memuser grab FILE   the same, once FILE is there: two of
//!                                  them start, then take at once
//!   with files memuser back FILE   writes FILE, gives those 20 s to take
//!                                  all and be ended, and then must find
//!                                  their memory free - while the shell,
//!                                  waiting for this one, still holds
//!                                  them; it goes on until it is ended
//!   memuser hold                   takes memory until it runs low (the
//!                                  kernel's signal), then holds it,
//!                                  asking for nothing, until it is ended
//!   memuser call MIB               has the kernel write MIB of memory it
//!                                  never touched (RANDOM, a MiB a call):
//!                                  with memory gone, a call waits for
//!                                  memd to free some instead of failing
//!                                  (K86's rest, memory-wait-1)
//!   memuser touch                  times a page's first touch
//!                                  (fault-cost-1): 4 KiB pages in 1 MiB
//!                                  reservations (no big page fits), the
//!                                  same pages again after a discard, a
//!                                  read then a write (the zero page,
//!                                  then a frame), and 2 MiB big pages
//!                                  (K91) in a 64 MiB reservation; each
//!                                  in nanoseconds a touch

#![no_std]
#![no_main]

extern crate alloc;

use taaj::{eprintln, println};

taaj::program!(main);

fn word(at: usize) -> u64 {
    (at as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5157
}

/// `size` bytes, each page written with its own words.
fn filled(size: usize) -> Option<&'static mut [u64]> {
    let base = taaj::memory_reserve(size as u64, true).ok()?;
    // SAFETY: just reserved, writable, zeroed when touched, aligned to a
    // page, never given back.
    let words = unsafe { core::slice::from_raw_parts_mut(base.cast::<u64>(), size / 8) };
    for at in (0..words.len()).step_by(64) {
        words[at] = word(at);
    }
    Some(words)
}

/// Takes memory until it is ended; says when it has `said` MiB.
fn grab(said: u64) -> i64 {
    println!("memuser: taking memory");
    let mut mib = 0;
    while filled(1 << 20).is_some() {
        mib += 1;
        if mib == said {
            println!("memuser: has what the ended ones had, {mib} MiB");
        }
    }
    println!("memuser: was refused memory, not ended");
    1
}

/// Takes memory a MiB at a time until the kernel says it runs low, then
/// holds it, quiet, until it is ended.
fn hold() -> i64 {
    let Ok(low) = taaj::memory_pressure() else {
        eprintln!("memuser: no memory-pressure handle");
        return 2;
    };
    let mut mib = 0u64;
    while taaj::poll(&[low]).ok().flatten().is_none() {
        if filled(1 << 20).is_none() {
            println!("memuser: was refused memory, not ended");
            return 1;
        }
        mib += 1;
    }
    println!("memuser: holding {mib} MiB, memory low");
    loop {
        taaj::sleep(100);
    }
}

/// Has the kernel write `mib` MiB of memory never touched, a MiB a
/// call: each call needs 256 new pages, found in the system call.
fn call(mib: usize) -> i64 {
    let Ok(base) = taaj::memory_reserve((mib as u64) << 20, true) else { return 3 };
    // SAFETY: just reserved, writable, never given back; only the kernel
    // writes it, through RANDOM.
    let memory = unsafe { core::slice::from_raw_parts_mut(base, mib << 20) };
    for (done, chunk) in memory.chunks_mut(1 << 20).enumerate() {
        if let Err(error) = taaj::random(chunk) {
            println!("memuser: call: RANDOM refused after {done} MiB: {error:?}");
            return 1;
        }
    }
    // Every page really written: random bytes are never a whole zero page.
    // In this machine's pages (K161).
    let written = memory.chunks(taaj::page_size() as usize).all(|page| page.iter().any(|&byte| byte != 0));
    println!("memuser: call: {mib} MiB written by the kernel, {}", if written { "every page" } else { "PAGES LEFT EMPTY" });
    i64::from(!written)
}

fn quiet(mib: usize) -> i64 {
    let Some(files) = taaj::file_service() else {
        eprintln!("memuser: no files (with files memuser quiet MIB)");
        return 2;
    };
    let Some(words) = filled(mib << 20) else { return 3 };
    println!("memuser: quiet with {mib} MiB");
    let (mut rounds, mut wrong) = (0u64, 0u64);
    let end = taaj::ticks() + 300 * 100;
    while files.stat("memuser.done").is_err() {
        let text = alloc::format!("round {rounds}");
        let mut back = alloc::vec::Vec::new();
        let done = files.write("memuser.file", text.as_bytes()).is_ok() && files.read("memuser.file", |bytes| back.extend_from_slice(bytes)).is_ok();
        if !done || back != text.as_bytes() {
            wrong += 1;
        }
        rounds += 1;
        if taaj::ticks() > end {
            eprintln!("memuser: nobody made the file `memuser.done` in three minutes");
            return 4;
        }
        taaj::sleep(2);
    }
    let kept = (0..words.len()).step_by(64).all(|at| words[at] == word(at));
    println!("memuser: quiet to the end: {}; {rounds} rounds with the file service, {wrong} not as they should be", if kept { "every byte kept" } else { "BYTES LOST" });
    i64::from(!kept || wrong > 0)
}

/// The 4 KiB pages `touch` times: 64 reservations of 1 MiB.
const TOUCH_REGIONS: usize = 64;
const TOUCH_REGION: usize = 1 << 20;
const PAGE: usize = 4096;
const BIG: usize = 2 << 20;

/// Writes one byte in each page of each region; the nanoseconds it took
/// a page. A first touch each, unless the pages are mapped.
fn touch_pages(regions: &[*mut u8], step: usize, read_first: bool) -> u64 {
    let start = taaj::monotonic_ns();
    let mut count = 0u64;
    for &base in regions {
        for at in (0..TOUCH_REGION).step_by(step) {
            // SAFETY: inside a reservation of this program's, writable.
            unsafe {
                if read_first {
                    core::ptr::read_volatile(base.add(at));
                }
                core::ptr::write_volatile(base.add(at), 1);
            }
            count += 1;
        }
    }
    (taaj::monotonic_ns() - start) / count
}

/// Times first touches (fault-cost-1): what a page fault costs here.
fn touch() -> i64 {
    let mut regions = alloc::vec::Vec::new();
    for _ in 0..TOUCH_REGIONS {
        let Ok(base) = taaj::memory_reserve(TOUCH_REGION as u64, true) else { return 3 };
        regions.push(base);
    }
    let first = touch_pages(&regions, PAGE, false);
    let mapped = touch_pages(&regions, PAGE, false);
    for &base in &regions {
        if taaj::memory_discard(base, TOUCH_REGION as u64).is_err() {
            return 4;
        }
    }
    let again = touch_pages(&regions, PAGE, false);
    for &base in &regions {
        let _ = taaj::memory_discard(base, TOUCH_REGION as u64);
    }
    let read_write = touch_pages(&regions, PAGE, true);
    let pages = TOUCH_REGIONS * TOUCH_REGION / PAGE;
    println!("memuser: touch: {pages} pages of 4 KiB: {first} ns each the first time, {again} after a discard, {read_write} read then written, {mapped} mapped");
    // Big pages: a 64 MiB reservation, one byte in each 2 MiB window.
    let Ok(base) = taaj::memory_reserve(64 << 20, true) else { return 3 };
    let start = taaj::monotonic_ns();
    let mut windows = 0u64;
    for at in (0..64 << 20).step_by(BIG) {
        // SAFETY: inside the reservation, writable.
        unsafe { core::ptr::write_volatile(base.add(at), 1) };
        windows += 1;
    }
    let big = (taaj::monotonic_ns() - start) / windows;
    println!("memuser: touch: {windows} windows of 2 MiB: {big} ns each");
    0
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    match (arguments.first().map(|word| word.as_str()), arguments.get(1).and_then(|word| word.parse().ok())) {
        (Some("quiet"), Some(mib)) => quiet(mib),
        (Some("hold"), None) => hold(),
        (Some("call"), Some(mib)) => call(mib),
        (Some("touch"), None) => touch(),
        (Some("grab"), None) => {
            if let Some(file) = arguments.get(1) {
                let Some(files) = taaj::file_service() else { return 2 };
                while files.stat(file.as_str()).is_err() {
                    taaj::sleep(1);
                }
            }
            grab(u64::MAX)
        }
        (Some("back"), None) if arguments.len() == 2 => {
            let Some(files) = taaj::file_service() else { return 2 };
            if files.write(arguments[1].as_str(), b"go").is_err() {
                return 3;
            }
            taaj::sleep(2000);
            // 64 MiB: the two it waits for held all there was, so any
            // big share proves theirs came back. It was 100, nearly all
            // one program can have on the test's 256 MiB machine (101 on
            // main in stack-batch-2's measure, then 99 - and 96 with the
            // batch's bigger programs and kernel): no margin left.
            grab(64)
        }
        _ => {
            eprintln!("usage: memuser quiet MIB | memuser grab [FILE] | memuser back FILE | memuser hold | memuser call MIB | memuser touch");
            2
        }
    }
}
