//! swapcheck: a test of E5 - swap memory bigger than the machine has
//! free, written and read back.
//!
//!   swapcheck MIB
//!
//! Asks swapd for MIB MiB (64 if not said), writes every page - its
//! number, and a word of its own in the middle - and reads every page
//! back. On a machine with less memory free than that, the kernel sends
//! pages to swapd as it goes (the log says how many), and they come
//! back from /var/swap when read.

#![no_std]
#![no_main]

extern crate alloc;

use taaj::println;
use taaj::swap::Swap;

taaj::program!(main);

fn main() -> i64 {
    let mib: u64 = taaj::arguments().first().and_then(|text| text.parse().ok()).unwrap_or(64);
    let memory = match Swap::new(mib << 20) {
        Ok(memory) => memory,
        Err(error) => {
            println!("swapcheck: no swap memory: {error:?}");
            return 1;
        }
    };
    let page = taaj::page_size();
    let pages = memory.len() / page;
    let base = memory.as_ptr();
    let at = |n: u64, offset: u64| (base as u64 + n * page + offset) as *mut u64;
    for n in 0..pages {
        // SAFETY: inside the swap memory, mapped writable for `memory`'s life.
        unsafe {
            at(n, 0).write_volatile(n);
            at(n, page / 2).write_volatile(n ^ 0x5357_4150_5357_4150);
        }
    }
    let started = taaj::ticks();
    let mut wrong = 0u64;
    for n in 0..pages {
        // SAFETY: as above.
        let (first, middle) = unsafe { (at(n, 0).read_volatile(), at(n, page / 2).read_volatile()) };
        if first != n || middle != n ^ 0x5357_4150_5357_4150 {
            wrong += 1;
        }
    }
    println!(
        "swapcheck: {mib} MiB of swap memory: {pages} pages written and read back in {} ticks; {}",
        taaj::ticks() - started,
        if wrong == 0 { "every page as written".into() } else { alloc::format!("{wrong} pages WRONG") }
    );
    i64::from(wrong != 0)
}
