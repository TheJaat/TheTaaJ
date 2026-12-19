//! heapswap: a test and a measure of a heap made of swap (K208).
//!
//!   heapswap touch MIB [reserve]   a block of MIB MiB, every page of it
//!                                  touched once: the cost a page, and
//!                                  what was counted against the program
//!   heapswap malloc ROUNDS [reserve]
//!                                  many blocks of many sizes made and
//!                                  given back: the cost of each
//!   heapswap pressure MIB          MIB MiB of heap in 1 MiB blocks,
//!                                  each page written and read back - on
//!                                  a machine with less free, the kernel
//!                                  sends pages to swapd as it goes
//!   heapswap survive               an 8 MiB block written; then, after
//!                                  SECONDS (10) in which swapd is
//!                                  ended (`service kill swapd`), another
//!                                  8 MiB block - from the swapd started
//!                                  again - and the first read back
//!
//! Each turns the heap's switch on (`taaj::heap_from_swap`) unless
//! `reserve` is said, and says how many of its regions were swap pieces.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::boxed::Box;
use alloc::vec::Vec;

use taaj::println;

taaj::program!(main);

fn regions() -> alloc::string::String {
    let (swap, reserved, _) = taaj::heap_regions();
    alloc::format!("{swap} swap pieces, {reserved} reserved regions")
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let word = |n: usize| arguments.get(n).map(|text| text.as_str());
    let number = |n: usize, or: u64| word(n).and_then(|text| text.parse().ok()).unwrap_or(or);
    let reserve = arguments.iter().any(|text| text == "reserve");
    taaj::heap_from_swap(!reserve);
    let how = if reserve { "reserve" } else { "swap" };
    match word(0) {
        Some("touch") => touch(number(1, 64), how),
        Some("malloc") => malloc(number(1, 200_000), how),
        Some("pressure") => pressure(number(1, 160)),
        Some("survive") => survive(number(1, 10)),
        _ => {
            println!("usage: heapswap touch MIB [reserve] | malloc ROUNDS [reserve] | pressure MIB | survive [SECONDS]");
            2
        }
    }
}

/// One block of `mib` MiB, each page written once, timed.
fn touch(mib: u64, how: &str) -> i64 {
    let page = taaj::page_size() as usize;
    let bytes = (mib << 20) as usize;
    let before = taaj::memory_used();
    let mut block: Vec<u8> = Vec::with_capacity(bytes);
    let base = block.as_mut_ptr();
    let started = taaj::monotonic_ns();
    for at in (0..bytes).step_by(page) {
        // SAFETY: inside the block's capacity, which is ours.
        unsafe { base.add(at).write_volatile(at as u8 | 1) };
    }
    let took = taaj::monotonic_ns() - started;
    let used = taaj::memory_used() - before;
    let mut wrong = 0;
    for at in (0..bytes).step_by(page) {
        // SAFETY: as above, written just now.
        if unsafe { base.add(at).read_volatile() } != at as u8 | 1 {
            wrong += 1;
        }
    }
    let pages = (bytes / page) as u64;
    println!(
        "heapswap: touch ({how}): {pages} pages, {} ns a page; {} MiB more counted against heapswap; {}; {}",
        took / pages,
        used >> 20,
        regions(),
        if wrong == 0 { "every page as written".into() } else { alloc::format!("{wrong} pages WRONG") }
    );
    drop(block);
    i64::from(wrong != 0)
}

/// `rounds` blocks of sizes from 16 bytes to 64 KiB made, filled a
/// little, and given back, 4096 alive at a time.
fn malloc(rounds: u64, how: &str) -> i64 {
    let mut alive: Vec<Option<Box<[u8]>>> = Vec::new();
    alive.resize_with(4096, || None);
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut wrong = 0u64;
    let started = taaj::monotonic_ns();
    for round in 0..rounds {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let slot = (seed % 4096) as usize;
        // Mostly small, now and then big: 16 B to 64 KiB.
        let size = if seed >> 60 == 0 { 4096 + (seed >> 20) as usize % (60 << 10) } else { 16 + (seed >> 20) as usize % 1024 };
        if let Some(old) = alive[slot].take() {
            if old[0] != old.len() as u8 || old[old.len() - 1] != (old.len() >> 8) as u8 {
                wrong += 1;
            }
        }
        let mut block = alloc::vec![0u8; size].into_boxed_slice();
        block[0] = size as u8;
        block[size - 1] = (size >> 8) as u8;
        alive[slot] = Some(block);
        let _ = round;
    }
    let took = taaj::monotonic_ns() - started;
    println!(
        "heapswap: malloc ({how}): {rounds} blocks made and given back, {} ns each; {}; {}",
        took / rounds.max(1),
        regions(),
        if wrong == 0 { "every block as written".into() } else { alloc::format!("{wrong} blocks WRONG") }
    );
    i64::from(wrong != 0)
}

/// `mib` MiB of heap in 1 MiB blocks: every page given its own words,
/// then every page read back.
fn pressure(mib: u64) -> i64 {
    let page = taaj::page_size() as usize;
    let words = page / 8;
    let mut blocks: Vec<Vec<u64>> = Vec::new();
    let mut n = 0u64;
    for _ in 0..mib {
        let mut block: Vec<u64> = Vec::with_capacity((1 << 20) / 8);
        for _ in 0..(1 << 20) / page {
            let at = block.len();
            block.resize(at + words, 0);
            block[at] = n;
            block[at + words / 2] = n ^ 0x4845_4150_4845_4150;
            n += 1;
        }
        blocks.push(block);
    }
    let started = taaj::ticks();
    let mut wrong = 0u64;
    let mut n = 0u64;
    for block in &blocks {
        for at in (0..block.len()).step_by(words) {
            if block[at] != n || block[at + words / 2] != n ^ 0x4845_4150_4845_4150 {
                wrong += 1;
            }
            n += 1;
        }
    }
    println!(
        "heapswap: pressure: {mib} MiB of heap: {n} pages written and read back in {} ticks; {}; {}",
        taaj::ticks() - started,
        regions(),
        if wrong == 0 { "every page as written".into() } else { alloc::format!("{wrong} pages WRONG") }
    );
    i64::from(wrong != 0)
}

/// A block written, swapd ended meanwhile (by the test), and the heap
/// still growing - from a new session with the swapd started again -
/// and the first block still as written: its pages are in memory, held
/// by heapswap's own mapping of its piece.
fn survive(seconds: u64) -> i64 {
    const BYTES: usize = 8 << 20;
    let page = taaj::page_size() as usize;
    let fill = |block: &mut Vec<u8>, mark: u8| {
        block.resize(BYTES, 0);
        for at in (0..BYTES).step_by(page) {
            block[at] = mark ^ (at / page) as u8;
        }
    };
    let check = |block: &Vec<u8>, mark: u8| (0..BYTES).step_by(page).filter(|&at| block[at] != mark ^ (at / page) as u8).count();
    let mut first: Vec<u8> = Vec::with_capacity(BYTES);
    fill(&mut first, 0x5a);
    println!("heapswap: survive: the first block written ({}); waiting {seconds} s", regions());
    let until = taaj::monotonic_ns() + seconds * 1_000_000_000;
    while taaj::monotonic_ns() < until {
        taaj::sleep(10);
    }
    let mut second: Vec<u8> = Vec::with_capacity(BYTES);
    fill(&mut second, 0xa5);
    let wrong = check(&first, 0x5a) + check(&second, 0xa5);
    let (_, _, sessions) = taaj::heap_regions();
    println!(
        "heapswap: survive: a second block after the wait; {sessions} sessions; {}; {}",
        regions(),
        if wrong == 0 { "every page as written".into() } else { alloc::format!("{wrong} pages WRONG") }
    );
    i64::from(wrong != 0)
}
