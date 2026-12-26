//! bigobj: a memory object over 512 MiB (K93) - a model's weights are 1
//! to 3 GiB. Makes one of 1.5 GiB, maps it writable and writes a word in
//! every page, maps it again read-only and reads each back, and checks
//! that one past the largest is refused. bigmem-test.sh runs it on a
//! machine of 4 GiB.
//!
//!   bigobj        the checks: "bigobj: ... all passed"
//!   bigobj flood  paged objects of 4 GiB made and kept until the kernel
//!                 refuses one (k85-half-1, K85): each is 16 MiB of list
//!                 on the kernel's heap, which is at most 256 MiB - a
//!                 quarter of it is kept for every other call. Then, still
//!                 holding them, a channel and an object of 1 MiB are made
//!                 and used; then all are let go and one more is made
//!                 ("bigobj: flood: ... all passed")

#![no_std]
#![no_main]

use taaj::{println, Error};

taaj::program!(main);

const SIZE: u64 = 1536 << 20;

/// The most paged objects `flood` keeps: more than the heap could hold.
const FLOOD_MAX: usize = 32;

fn flood() -> i64 {
    let Ok((pager, theirs)) = taaj::channel_create() else {
        println!("bigobj: flood: FAILED - no channel for the pager");
        return 1;
    };
    let mut held = [0 as taaj::Handle; FLOOD_MAX];
    let mut made = 0;
    let refused = loop {
        if made == FLOOD_MAX {
            break None;
        }
        match taaj::memory_paged(abi::MEMORY_MAX, theirs, made as u64, false) {
            Ok(handle) => {
                held[made] = handle;
                made += 1;
            }
            Err(error) => break Some(error),
        }
    };
    // The kernel still serves while they are held: a channel, and an
    // object of 1 MiB mapped and written.
    let served = taaj::channel_create().is_ok_and(|(a, b)| {
        let _ = taaj::close(a);
        let _ = taaj::close(b);
        true
    }) && taaj::memory_create(1 << 20).is_ok_and(|memory| {
        let ok = taaj::memory_map(memory, true).is_ok_and(|at| {
            // SAFETY: 1 MiB, mapped writable just now.
            unsafe { at.add(4096).write_volatile(7) };
            let _ = taaj::memory_unmap(at);
            true
        });
        let _ = taaj::close(memory);
        ok
    });
    for &handle in &held[..made] {
        let _ = taaj::close(handle);
    }
    let again = taaj::memory_paged(abi::MEMORY_MAX, theirs, 0, false).is_ok_and(|handle| taaj::close(handle).is_ok());
    let _ = taaj::close(theirs);
    let _ = taaj::close(pager);
    println!(
        "bigobj: flood: {made} paged objects of 4 GiB made, the next {}; the kernel served meanwhile: {}; one made again after they were let go: {}",
        match refused {
            Some(Error::OutOfMemory) => "refused: out of memory",
            Some(_) => "refused, but not for want of memory",
            None => "never refused",
        },
        if served { "yes" } else { "NO" },
        if again { "yes" } else { "NO" },
    );
    if made > 0 && refused == Some(Error::OutOfMemory) && served && again {
        println!("bigobj: flood: all passed");
        0
    } else {
        1
    }
}

fn main() -> i64 {
    if taaj::arguments().iter().any(|word| word == "flood") {
        return flood();
    }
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
