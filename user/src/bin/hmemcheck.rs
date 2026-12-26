//! hmemcheck - high memory's check (K175, k175-8): fills memory, every
//! page with words of its own, then reads every page back and checks it.
//!
//!   hmemcheck [MIB]    fills MIB of memory (640 if not said), in pieces
//!                      of 32 MiB; waits a little (so that copies of it
//!                      started together all hold theirs at once); checks
//!                      every page, twice, with that wait between; exits
//!                      0 if every word was as written, 1 if not, 2 if
//!                      the memory could not be had
//!
//! On the 32-bit kernel a program's pages come from high memory - above
//! the 1.25 GiB the kernel's direct map holds - first: the kernel zeroes
//! them, and copies to and from them, through temporary mappings. Several
//! of these at once, more than the direct map's worth, check that those
//! pages are each the program's own and keep what it wrote. The kernel's
//! i686 boot with `hmem` on its command line starts them (selftest's
//! `high_memory_programs`); the shell can too.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use taaj::{eprintln, println};

taaj::program!(main);

const MIB: usize = 1 << 20;
const PAGE: usize = 4096;
const PIECE: usize = 32 * MIB;

/// The word at `index` of page `page`, for the process `salt`: every
/// page's words differ from every other page's, and another process's.
fn word(salt: u64, page: usize, index: usize) -> u64 {
    let x = salt ^ ((page as u64) << 12 | index as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x ^ (x >> 29)
}

fn fill(salt: u64, first_page: usize, words: &mut [u64]) {
    for (n, page) in words.chunks_exact_mut(PAGE / 8).enumerate() {
        for (index, w) in page.iter_mut().enumerate() {
            *w = word(salt, first_page + n, index);
        }
    }
}

/// The pages of `words` that do not hold what `fill` wrote.
fn bad_pages(salt: u64, first_page: usize, words: &[u64]) -> usize {
    words
        .chunks_exact(PAGE / 8)
        .enumerate()
        .filter(|(n, page)| page.iter().enumerate().any(|(index, &w)| w != word(salt, first_page + n, index)))
        .count()
}

fn main() -> i64 {
    let mib: usize = taaj::arguments().first().and_then(|word| word.parse().ok()).unwrap_or(640);
    let salt = taaj::process_id().wrapping_mul(0x2545_f491_4f6c_dd1d) | 1;
    let pieces = mib.div_ceil(PIECE / MIB).max(1);
    let mut held: Vec<&'static mut [u64]> = Vec::new();
    for n in 0..pieces {
        let Ok(base) = taaj::memory_reserve(PIECE as u64, true) else {
            eprintln!("hmemcheck: no memory for piece {n} of {pieces} ({} MiB had)", n * PIECE / MIB);
            return 2;
        };
        // SAFETY: just reserved, writable, page-aligned, never given back
        // while this program runs.
        let words = unsafe { core::slice::from_raw_parts_mut(base.cast::<u64>(), PIECE / 8) };
        fill(salt, n * PIECE / PAGE, words);
        held.push(words);
    }
    let pages = pieces * PIECE / PAGE;
    let mut bad = 0;
    for round in 0..2 {
        // The others started with this one fill theirs meanwhile.
        taaj::sleep(if round == 0 { 300 } else { 100 });
        bad = held.iter().enumerate().map(|(n, words)| bad_pages(salt, n * PIECE / PAGE, words)).sum::<usize>();
        if bad != 0 {
            break;
        }
    }
    if bad != 0 {
        eprintln!("hmemcheck: {bad} of {pages} pages ({} MiB) did not keep what was written", pieces * PIECE / MIB);
        return 1;
    }
    println!("hmemcheck: {} MiB, {pages} pages, each written and checked twice: all as written", pieces * PIECE / MIB);
    0
}
