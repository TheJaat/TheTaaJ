//! mapflood: one memory object mapped again and again (map-limit-1) -
//! checked by the kernel's own self-test (selftest/user.rs, `mappings`),
//! which starts it with no handle at all, as a sandboxed program is.
//!
//! A mapping costs the kernel memory of its own: the record of the
//! region, and the page tables that map it. Before map-limit-1 neither
//! was counted anywhere, so a program holding one object could map it
//! until the machine had no memory left - its account never grew.
//! Mapped copy-on-write (K201), a plain object is mapped in pages, one
//! table for each 2 MiB with pages of 4 KiB: a 2 MiB object costs a
//! table (4 KiB), or two, a mapping.
//!
//!   1. CYCLES mappings of a page made and unmapped one after the
//!      other: its account must not grow - the tables stay, and are
//!      used again, not made again (`cycles`).
//!   2. Its limit lowered to ROOM above what it holds, it makes a 2 MiB
//!      object and maps it private until refused (at most TRIES times).
//!      Any refusal must be OutOfMemory - with pages of 4 KiB there
//!      must be one, before TRIES - and its account must not be past its
//!      limit: the tables are counted, and stop it. Then all unmapped.
//!   3. Reads of reserved memory never written, a byte a table's reach
//!      apart: each makes a table, and they must be refused (`reads`).
//!
//! Exits 0 when every check passed, else the number of the first that
//! failed (and a line saying which). The kernel compares the machine's
//! free memory before and after, and while it runs (the self-test).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use taaj::{println, Error};

taaj::program!(main);

const MIB: u64 = 1 << 20;
/// Its limit: what it holds once its object is made, and ROOM more - for
/// about 1000 mappings' tables with pages of 4 KiB.
const ROOM: u64 = 4 * MIB;
/// One table's reach with pages of 4 KiB: each mapping needs a table of
/// its own (two, if it straddles a 2 MiB line). Small, so that a mapping
/// is cheap to make - emulated AArch64 and RISC-V boots run this too
/// (map-limit-1's bug 6: 16 MiB objects outlasted their boots).
const OBJECT: u64 = 2 * MIB;
/// Mappings asked for at most: 16 MiB of tables with pages of 4 KiB,
/// four times what its limit could ever count.
const TRIES: usize = 4096;
/// Map and unmap cycles after: no growth.
const CYCLES: usize = 10_000;

fn main() -> i64 {
    let cycled = cycles();
    if cycled != 0 {
        return cycled;
    }
    let Ok(object) = taaj::memory_create(OBJECT) else {
        println!("mapflood: no object of {} MiB", OBJECT / MIB);
        return 1;
    };
    let limit = taaj::memory_limit(taaj::memory_used() + ROOM);
    // With bigger pages (16 or 64 KiB) a table reaches 32 or 512 MiB,
    // and neighbouring mappings share one: their tables take the flood
    // to its limit only after more than TRIES. Counted all the same -
    // the self-test compares the machine's memory with the account - but
    // only pages of 4 KiB must be refused within TRIES.
    let small_pages = taaj::page_size() == 4096;
    let mut mapped: Vec<*mut u8> = Vec::with_capacity(TRIES);
    let start = taaj::memory_used();
    let mut refused = None;
    while mapped.len() < TRIES {
        match taaj::memory_map_private(object) {
            Ok(at) => mapped.push(at),
            Err(error) => {
                refused = Some(error);
                break;
            }
        }
    }
    let used = taaj::memory_used();
    println!(
        "mapflood: {} mappings of a {} MiB object, then {refused:?}; its account {} KiB at the start, {} KiB after, its limit {} KiB",
        mapped.len(),
        OBJECT / MIB,
        start / 1024,
        used / 1024,
        limit / 1024
    );
    let mut failed = 0;
    if refused.is_some_and(|refused| refused != Error::OutOfMemory) || (small_pages && refused.is_none()) {
        println!("mapflood: FAIL: not refused with OutOfMemory in {TRIES} mappings ({refused:?})");
        failed = 2;
    } else if used > limit {
        println!("mapflood: FAIL: its account ({} KiB) is past its limit ({} KiB)", used / 1024, limit / 1024);
        failed = 3;
    } else if used <= start {
        println!("mapflood: FAIL: {} mappings and its account did not grow: their page tables were not counted", mapped.len());
        failed = 4;
    }
    for &at in &mapped {
        if taaj::memory_unmap(at).is_err() {
            println!("mapflood: FAIL: a mapping could not be unmapped");
            return 5;
        }
    }
    if failed != 0 {
        return failed;
    }
    reads(limit)
}

/// 1. CYCLES mappings of a page made and unmapped: no growth. First,
/// with room: after the flood its account is at its limit, and a
/// mapping's tables are held against the limit before it is made (the
/// most a page can need), so even one page is refused (bug 7).
fn cycles() -> i64 {
    // A page, mapped and unmapped CYCLES times.
    let Ok(page) = taaj::memory_create(4096) else {
        println!("mapflood: no page");
        return 6;
    };
    // The first mapping may make a table where none was (bug 3); kept,
    // it serves every cycle after. So the count starts after one.
    if let Ok(at) = taaj::memory_map(page, true) {
        let _ = taaj::memory_unmap(at);
    }
    let before = taaj::memory_used();
    for _ in 0..CYCLES {
        match taaj::memory_map(page, true) {
            Ok(at) => {
                if taaj::memory_unmap(at).is_err() {
                    println!("mapflood: FAIL: a page could not be unmapped");
                    return 7;
                }
            }
            Err(error) => {
                println!("mapflood: FAIL: a page could not be mapped: {error:?}");
                return 8;
            }
        }
    }
    let after = taaj::memory_used();
    println!(
        "mapflood: {CYCLES} mappings of a page made and unmapped: its account {} KiB before, {} KiB after",
        before / 1024,
        after / 1024
    );
    if after != before {
        println!("mapflood: FAIL: its account grew in {CYCLES} cycles");
        return 9;
    }
    0
}

/// 3. Reads that make tables (map-limit-1's bug 1): reserved memory never
/// written reads as the shared zero page, which costs no frame - but a
/// table for each 2 MiB read in. Read by the kernel (a send's data), one
/// byte a window, across reservations of RESERVE: the reads must be
/// refused (a failed call) soon after its tables take it past its limit,
/// never far past it.
fn reads(limit: u64) -> i64 {
    const RESERVE: u64 = 64 << 30;
    // One table's reach: a page of entries of 8 bytes, each a page.
    let page = taaj::page_size();
    let window = page / 8 * page;
    let Ok((a, b)) = taaj::channel_create() else {
        println!("mapflood: no channel");
        return 10;
    };
    let mut read = 0u64;
    let mut refused = None;
    'all: for _ in 0..8 {
        let Ok(base) = taaj::memory_reserve(RESERVE, true) else {
            break;
        };
        for at in (0..RESERVE).step_by(window as usize) {
            // SAFETY: inside the reservation just made, readable; the
            // kernel reads it, not this program.
            let byte = unsafe { core::slice::from_raw_parts(base.add(at as usize), 1) };
            if let Err(error) = taaj::send(a, byte, &[]) {
                refused = Some(error);
                break 'all;
            }
            let _ = taaj::receive(b, &mut [0u8; 1], &mut []);
            read += 1;
        }
    }
    let used = taaj::memory_used();
    println!("mapflood: {read} windows of reserved memory read, then {refused:?}; its account {} KiB, its limit {} KiB", used / 1024, limit / 1024);
    if refused != Some(Error::OutOfMemory) {
        println!("mapflood: FAIL: reads that made tables were not refused with OutOfMemory");
        return 11;
    }
    // Past by what one touch makes at most: a table a level.
    if used > limit + 5 * page {
        println!("mapflood: FAIL: its account went past its limit");
        return 12;
    }
    0
}
