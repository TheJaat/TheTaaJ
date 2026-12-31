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
//!
//! While memory is short, a third thread maps the object again and
//! again, holds each mapping a moment and reads every page through it
//! (evict-race-1). A mapping made while the kernel is giving the
//! object's pages back must lose each page given back after it - not
//! keep a frame the kernel has freed, and read whatever was put there
//! next. The pages it asks for again count with the main thread's: a
//! page given back is asked for again by whichever thread reads it first.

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
/// The mapping thread's: stop, mappings made, words read wrong.
static MAPPING_DONE: AtomicBool = AtomicBool::new(false);
static MAPS: AtomicU64 = AtomicU64::new(0);
static MAPPED_WRONG: AtomicU64 = AtomicU64::new(0);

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
    // MEMORY_INFO (webkit-1): this object is PAGED, a fresh one PLAIN,
    // each its size; a channel is no memory.
    let plain = taaj::memory_create(3 * page);
    let infos = (taaj::memory_info(memory), plain.map(taaj::memory_info), taaj::memory_info(ask));
    if let Ok(plain) = plain {
        let _ = taaj::close(plain);
    }
    if infos != (Ok((abi::memory_info::PAGED, PAGES * page)), Ok(Ok((abi::memory_info::PLAIN, 3 * page))), Err(taaj::Error::WrongType)) {
        println!("pagecheck: memory_info wrong: {infos:?}");
        return 10;
    }
    println!("pagecheck: memory_info: paged, plain and a channel told apart");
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

    // The pages asked for from here on: given back, then read again -
    // by the mapping thread below while memory is short, or by the last
    // read_all. Counted from here, not after the mapping thread: it reads
    // every page over and over, and where it is slow (AArch64, emulated)
    // it asked for every page given back before the last read_all came.
    let before = FILLS.load(Ordering::SeqCst);

    // A mapping made, held and read, over and over, while memory is made
    // short and the kernel gives pages back (evict-race-1).
    let Ok(mapping) = taaj::thread::spawn(move || {
        while !MAPPING_DONE.load(Ordering::Relaxed) {
            let Ok(at) = taaj::memory_map(memory, false) else {
                taaj::sleep(1);
                continue;
            };
            // Held a moment: pages are given back meanwhile.
            taaj::sleep(2);
            for n in 0..PAGES {
                for offset in [0, page - 8] {
                    // SAFETY: inside the mapping, unmapped only below.
                    let got = unsafe { (at.add((n * page + offset) as usize) as *const u64).read_volatile() };
                    if got != word(n) {
                        MAPPED_WRONG.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            let _ = taaj::memory_unmap(at);
            MAPS.fetch_add(1, Ordering::Relaxed);
        }
    }) else {
        return 8;
    };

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
    MAPPING_DONE.store(true, Ordering::Relaxed);
    let _ = mapping.join();
    wrong += read_all();
    let refilled = FILLS.load(Ordering::SeqCst) - before;
    DONE.store(true, Ordering::Relaxed);
    let _ = serving.join();
    println!(
        "pagecheck: memory short after {} MiB taken; {refilled} pages given back meanwhile and asked of the pager again; {}",
        taken >> 20,
        if wrong == 0 && WRONG.load(Ordering::Relaxed) == 0 { "every byte as the pager gave it" } else { "WRONG bytes" }
    );
    let (maps, mapped_wrong) = (MAPS.load(Ordering::Relaxed), MAPPED_WRONG.load(Ordering::Relaxed));
    println!(
        "pagecheck: {maps} mappings made and read whole while memory was short; {}",
        if mapped_wrong == 0 { "every byte as the pager gave it".into() } else { alloc::format!("WRONG: {mapped_wrong} words read wrong through them") }
    );
    if wrong != 0 || first != PAGES || again != 0 || refilled == 0 {
        return 7;
    }
    if mapped_wrong != 0 || maps == 0 {
        return 9;
    }
    0
}
