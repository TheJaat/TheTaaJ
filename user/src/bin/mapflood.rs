//! mapflood: one memory object mapped again and again (map-limit-1) -
//! checked by the kernel's own self-test (selftest/user.rs, `mappings`),
//! which starts it with no handle at all, as a sandboxed program is.
//!
//! A mapping costs the kernel memory of its own: the record of the
//! region, and the page tables that map it. Before map-limit-1 neither
//! was counted anywhere, so a program holding one object could map it
//! until the machine had no memory left - its account never grew.
//! Mapped copy-on-write (K201), a plain object is mapped in pages of 4
//! KiB, one table for each 2 MiB: a 16 MiB object costs eight tables, 32
//! KiB, a mapping.
//!
//!   1. Its limit lowered to LIMIT, it makes a 16 MiB object and maps it
//!      private until refused (at most TRIES times). It must be refused,
//!      with OutOfMemory, before TRIES, and its account must not be past
//!      its limit: the tables are counted, and stop it.
//!   2. Every mapping unmapped, then another CYCLES mappings of a page
//!      made and unmapped one after the other: its account must not
//!      grow - the tables stay, and are used again, not made again.
//!
//!   3. Reads of reserved memory never written, a byte every 2 MiB:
//!      each makes a table, and they must be refused (`reads`).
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
/// Its limit: the object and the program, and room for about 1500
/// mappings' tables.
const LIMIT: u64 = 64 * MIB;
const OBJECT: u64 = 16 * MIB;
/// Mappings asked for at most: 128 MiB of tables, twice what its limit
/// could ever count.
const TRIES: usize = 4096;
/// Map and unmap cycles after: no growth.
const CYCLES: usize = 10_000;

fn main() -> i64 {
    let limit = taaj::memory_limit(LIMIT);
    let Ok(object) = taaj::memory_create(OBJECT) else {
        println!("mapflood: no object of {} MiB", OBJECT / MIB);
        return 1;
    };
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
    if refused != Some(Error::OutOfMemory) {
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
    let unmapped = taaj::memory_used();
    // A page, mapped and unmapped CYCLES times.
    let Ok(page) = taaj::memory_create(4096) else {
        println!("mapflood: no page");
        return 6;
    };
    // The first mapping may make a table where none was left (the
    // floods' are at other addresses); kept, it serves every cycle after.
    // So the count starts after one.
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
        "mapflood: unmapped, its account {} KiB; {CYCLES} mappings of a page made and unmapped: {} KiB before, {} KiB after",
        unmapped / 1024,
        before / 1024,
        after / 1024
    );
    if after != before {
        println!("mapflood: FAIL: its account grew in {CYCLES} cycles");
        return 9;
    }
    if failed != 0 {
        return failed;
    }
    reads(limit)
}

/// 3. Reads that make tables (map-limit-1's bug 1): reserved memory never
/// written reads as the shared zero page, which costs no frame - but a
/// table for each 2 MiB read in. Read by the kernel (a send's data), one
/// byte a window, across reservations of RESERVE: the reads must be
/// refused (a failed call) soon after its tables take it past its limit,
/// never far past it.
fn reads(limit: u64) -> i64 {
    const RESERVE: u64 = 64 << 30;
    const WINDOW: u64 = 2 * MIB;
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
        for at in (0..RESERVE).step_by(WINDOW as usize) {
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
    if used > limit + 5 * 4096 {
        println!("mapflood: FAIL: its account went past its limit");
        return 12;
    }
    0
}
