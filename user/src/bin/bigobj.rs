//! bigobj: a memory object over 512 MiB (K93) - a model's weights are 1
//! to 3 GiB. Makes one of 1.5 GiB, maps it writable and writes a word in
//! every page, maps it again read-only and reads each back, and checks
//! that one past the largest is refused. bigmem-test.sh runs it on a
//! machine of 4 GiB.
//!
//!   bigobj        the checks: "bigobj: ... all passed"

#![no_std]
#![no_main]

use taaj::{println, Error};

taaj::program!(main);

const SIZE: u64 = 1536 << 20;

fn main() -> i64 {
    // A word on every page of this machine's (K161): each page touched
    // once, whatever its size.
    let page_size = taaj::page_size();
    let started = taaj::monotonic_ns();
    let Ok(memory) = taaj::memory_create(SIZE) else {
        println!("bigobj: FAILED - no object of {} MiB", SIZE >> 20);
        return 1;
    };
    let made = taaj::monotonic_ns();
    let Ok(writing) = taaj::memory_map(memory, true) else {
        println!("bigobj: FAILED - not mapped");
        return 1;
    };
    let mapped = taaj::monotonic_ns();
    for page in 0..SIZE / page_size {
        // SAFETY: SIZE bytes, mapped writable just above.
        unsafe { writing.add((page * page_size) as usize).cast::<u64>().write_volatile(page ^ 0x5a5a) };
    }
    let Ok(reading) = taaj::memory_map(memory, false) else {
        println!("bigobj: FAILED - not mapped a second time");
        return 1;
    };
    // SAFETY: the same SIZE bytes, mapped readable.
    let wrong = (0..SIZE / page_size).filter(|&page| unsafe { reading.add((page * page_size) as usize).cast::<u64>().read_volatile() } != page ^ 0x5a5a).count();
    let on_boundary = (writing as u64).is_multiple_of(2 << 20) && (reading as u64).is_multiple_of(2 << 20);
    let _ = taaj::memory_unmap(reading);
    let _ = taaj::memory_unmap(writing);
    let _ = taaj::close(memory);
    let refused = taaj::memory_create(abi::MEMORY_MAX + 1) == Err(Error::InvalidArgument);
    println!(
        "bigobj: {} MiB made in {} ms, mapped in {} us{}; every page written and read back: {}; past the largest refused: {}",
        SIZE >> 20,
        (made - started) / 1_000_000,
        (mapped - made) / 1000,
        if on_boundary { ", on 2 MiB boundaries" } else { "" },
        if wrong == 0 { "yes" } else { "NO" },
        if refused { "yes" } else { "NO" },
    );
    if wrong == 0 && refused && on_boundary {
        println!("bigobj: all passed");
        0
    } else {
        1
    }
}
