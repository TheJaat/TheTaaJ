//! swapcheck: a test of E5 - swap memory bigger than the machine has
//! free, written and read back.
//!
//!   swapcheck MIB
//!
//!   swapcheck two MIB GO
//!   swapcheck fill FILE
//!
//! Asks swapd for MIB MiB (64 if not said), writes every page - its
//! number, and a word of its own in the middle - and reads every page
//! back. On a machine with less memory free than that, the kernel sends
//! pages to swapd as it goes (the log says how many), and they come
//! back from /var/swap when read.
//!
//! `two` (K290, swap-limits-1): the same, after asking for a second
//! MIB MiB in a second session of its own, which swapd's budget per
//! program refuses when the two are more than it (say 2 x 160 MiB of a
//! 256 MiB budget) - a session each was the way past the old limit per
//! session. It says whether the second was given, then holds the first,
//! untouched, until the file GO is there - meanwhile another program
//! swaps with no contention for memory: touched together the two
//! thrashed, and under emulation took more than the boot's time - then
//! checks the first.
//!
//! `fill` (K288, swap-limits-1): writes FILE until the disk takes no
//! more - in 1 MiB pieces, then smaller ones down to 4 KiB - and says
//! how much: a disk filled while swapd writes, for its refusal for good.

#![no_std]
#![no_main]

extern crate alloc;

use taaj::println;
use taaj::swap::Swap;

taaj::program!(main);

fn main() -> i64 {
    let arguments = taaj::arguments();
    match arguments.first().map(|text| text.as_str()) {
        Some("fill") => return fill(arguments.get(1).map_or("var/fill", |text| text.as_str())),
        Some("two") => {
            let mib: u64 = arguments.get(1).and_then(|text| text.parse().ok()).unwrap_or(64);
            return two(mib, arguments.get(2).map_or("var/go", |text| text.as_str()));
        }
        _ => {}
    }
    let mib: u64 = arguments.first().and_then(|text| text.parse().ok()).unwrap_or(64);
    let memory = match Swap::new(mib << 20) {
        Ok(memory) => memory,
        Err(error) => {
            println!("swapcheck: no swap memory: {error:?}");
            return 1;
        }
    };
    check(mib, &memory)
}

/// Every page of `memory` written and read back, said: 0 if every page
/// was as written.
fn check(mib: u64, memory: &Swap) -> i64 {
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

/// Two sessions of MIB MiB each (K290): the second is refused if the two
/// are past this program's budget. The first is held until the file `go`
/// is there (ten minutes at most), then checked.
fn two(mib: u64, go: &str) -> i64 {
    let first = match Swap::new(mib << 20) {
        Ok(memory) => memory,
        Err(error) => {
            println!("swapcheck: no swap memory: {error:?}");
            return 1;
        }
    };
    match Swap::new(mib << 20) {
        Ok(_second) => println!("swapcheck: a second session's {mib} MiB was given: no budget per program"),
        Err(error) => println!("swapcheck: a second session's {mib} MiB was refused ({error:?}): past this program's budget"),
    }
    let Some(files) = taaj::file_service() else {
        println!("swapcheck: started without the file service");
        return 2;
    };
    let since = taaj::ticks();
    while files.stat(go).is_err() && taaj::ticks() - since < 600 * abi::TICKS_PER_SECOND {
        taaj::sleep(abi::TICKS_PER_SECOND / 10);
    }
    check(mib, &first)
}

/// FILE written until the disk takes no more (K288).
fn fill(name: &str) -> i64 {
    let Some(files) = taaj::file_service() else {
        println!("swapcheck: started without the file service");
        return 2;
    };
    // Not zeros, nor one byte repeated: a volume that kept those as
    // nothing would never fill.
    let mut seed: u64 = taaj::ticks() | 1;
    let mut chunk = alloc::vec![0u8; 1 << 20];
    let mut at: u64 = 0;
    let mut size = chunk.len();
    let mut last = None;
    while size >= 4096 {
        for word in chunk[..size].chunks_exact_mut(8) {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            word.copy_from_slice(&seed.to_le_bytes());
        }
        match files.write_from(name, at, &chunk[..size]) {
            Ok(_) => at += size as u64,
            Err(error) => {
                last = Some(error);
                size /= 4;
            }
        }
    }
    println!(
        "swapcheck: /{name} filled with {} MiB: the disk took no more ({})",
        at >> 20,
        last.map_or("?", |error| error.describe())
    );
    0
}
