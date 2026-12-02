//! pagecheck: a test of K88 and K89 - a paged memory object, this
//! program its own pager, and its pages given back when memory runs
//! short and asked for again.
//!
//!   with programs pagecheck
//!
//! A thread is the pager: it answers each FILL with the page's own
//! bytes (its number, in every word). The main thread maps the object
//! read-only and reads every page: each is asked for once. Then it takes
//! memory - touching reserved pages - until the kernel says memory is
//! short (K86), waits a moment, gives that memory back, and reads every
//! page again: the pages the kernel gave back meanwhile are asked for a
//! second time, and every byte is still what the pager gave.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use taaj::println;

taaj::program!(main);

/// The object's pages: 2 MiB of 4 KiB pages.
const PAGES: u64 = 512;
/// Its key: comes back in every FILL.
const KEY: u64 = 0x5A6E;
/// The most memory taken to make it short: 2 GiB of address space.
const BALLAST_MAX: u64 = 2 << 30;

static FILLS: AtomicU64 = AtomicU64::new(0);
static WRONG: AtomicU64 = AtomicU64::new(0);
static DONE: AtomicBool = AtomicBool::new(false);

/// The word every 8 bytes of page `n` hold.
fn word(n: u64) -> u64 {
    0x7061_6765_0000_0000 | n
}

fn main() -> i64 {
    let page = taaj::page_size();
    let Ok((ask, pager)) = taaj::channel_create() else { return 1 };
    let memory = match taaj::memory_paged(PAGES * page, ask, KEY, false) {
        Ok(memory) => memory,
        Err(error) => {
            println!("pagecheck: no paged object: {error:?}");
            return 2;
        }
    };
    let Ok(serving) = taaj::thread::spawn(move || {
        let mut message = vec![0u8; abi::pager::HEADER + page as usize];
        let mut bytes = vec![0u8; page as usize];
        while !DONE.load(Ordering::Relaxed) {
            if !matches!(taaj::object_wait_until(&[pager], taaj::ticks() + 10), Ok(Some(_))) {
                continue;
            }
            let Ok((n, _)) = taaj::receive(pager, &mut message, &mut []) else { return };
            match abi::pager::decode(&message[..n]) {
                Some((abi::pager::FILL, KEY, offset)) => {
                    for chunk in bytes.chunks_exact_mut(8) {
                        chunk.copy_from_slice(&word(offset / page).to_le_bytes());
                    }
                    // Counted before it is given: once the page is there,
                    // the main thread may look at the count.
                    FILLS.fetch_add(1, Ordering::SeqCst);
                    if taaj::memory_supply(memory, offset, &bytes).is_err() {
                        WRONG.fetch_add(1, Ordering::Relaxed);
                    }
                }
                _ => {
                    WRONG.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    }) else {
        return 3;
    };

    let Ok(base) = taaj::memory_map(memory, false) else { return 4 };
    let read_all = || -> u64 {
        let mut wrong = 0;
        for n in 0..PAGES {
            for at in [0, page / 2, page - 8] {
                // SAFETY: inside the mapping, which lives to the end.
                let got = unsafe { (base.add((n * page + at) as usize) as *const u64).read_volatile() };
                if got != word(n) {
                    wrong += 1;
                }
            }
        }
        wrong
    };
    let mut wrong = read_all();
    let first = FILLS.load(Ordering::SeqCst);
    wrong += read_all();
    let again = FILLS.load(Ordering::SeqCst) - first;
    println!("pagecheck: {PAGES} pages read: {first} asked of the pager, {again} more read again");

    // Memory made short: reserved pages touched until the kernel says so.
    let Ok(pressure) = taaj::memory_pressure() else { return 5 };
    let Ok(ballast) = taaj::memory_reserve(BALLAST_MAX, true) else { return 6 };
    let mut taken = 0;
    while taken < BALLAST_MAX {
        // SAFETY: reserved above, writable; touched a page at a time.
        unsafe { ballast.add(taken as usize).write_volatile(1) };
        taken += page;
        // The kernel looks at free memory each tick (K86): a tick's pause
        // every MiB, so that it looks before the ballast has gone much
        // further - the margin is the kernel's reserve, a few MiB.
        if taken % (1 << 20) == 0 {
            taaj::sleep(1);
            if matches!(taaj::object_wait_until(&[pressure], taaj::ticks()), Ok(Some(_))) {
                break;
            }
        }
    }
    // A few calls: the kernel gives pages back on the way out of them.
    for _ in 0..20 {
        taaj::sleep(1);
    }
    let _ = taaj::memory_unmap(ballast);
    let before = FILLS.load(Ordering::Relaxed);
    wrong += read_all();
    let refilled = FILLS.load(Ordering::Relaxed) - before;
    DONE.store(true, Ordering::Relaxed);
    let _ = serving.join();
    println!(
        "pagecheck: memory short after {} MiB taken; {refilled} pages given back meanwhile and asked of the pager again; {}",
        taken >> 20,
        if wrong == 0 && WRONG.load(Ordering::Relaxed) == 0 { "every byte as the pager gave it" } else { "WRONG bytes" }
    );
    if wrong != 0 || first != PAGES || again != 0 || refilled == 0 {
        return 7;
    }
    0
}
