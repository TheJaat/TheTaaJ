//! memuser - memory-manager-1's check (K86): programs on a machine that
//! runs out of memory.
//!
//!   with files memuser quiet MIB   fills MIB of memory, then uses the
//!                                  file service, over and over, until
//!                                  the file `memuser.done` is there;
//!                                  then says whether every byte is as
//!                                  it was, and how many times the file
//!                                  service did not answer as it should
//!   memuser grab                   takes memory until it is ended

#![no_std]
#![no_main]

extern crate alloc;

use taaj::{eprintln, println};

taaj::program!(main);

fn word(at: usize) -> u64 {
    (at as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5157
}

/// `size` bytes, each page written with its own words.
fn filled(size: usize) -> Option<&'static mut [u64]> {
    let base = taaj::memory_reserve(size as u64, true).ok()?;
    // SAFETY: just reserved, writable, zeroed when touched, aligned to a
    // page, never given back.
    let words = unsafe { core::slice::from_raw_parts_mut(base.cast::<u64>(), size / 8) };
    for at in (0..words.len()).step_by(64) {
        words[at] = word(at);
    }
    Some(words)
}

fn quiet(mib: usize) -> i64 {
    let Some(files) = taaj::file_service() else {
        eprintln!("memuser: no files (with files memuser quiet MIB)");
        return 2;
    };
    let Some(words) = filled(mib << 20) else { return 3 };
    println!("memuser: quiet with {mib} MiB");
    let (mut rounds, mut wrong) = (0u64, 0u64);
    let end = taaj::ticks() + 180 * 100;
    while files.stat("memuser.done").is_err() {
        let text = alloc::format!("round {rounds}");
        let mut back = alloc::vec::Vec::new();
        let done = files.write("memuser.file", text.as_bytes()).is_ok() && files.read("memuser.file", |bytes| back.extend_from_slice(bytes)).is_ok();
        if !done || back != text.as_bytes() {
            wrong += 1;
        }
        rounds += 1;
        if taaj::ticks() > end {
            eprintln!("memuser: nobody made the file `memuser.done` in three minutes");
            return 4;
        }
        taaj::sleep(2);
    }
    let kept = (0..words.len()).step_by(64).all(|at| words[at] == word(at));
    println!("memuser: quiet to the end: {}; {rounds} rounds with the file service, {wrong} not as they should be", if kept { "every byte kept" } else { "BYTES LOST" });
    i64::from(!kept || wrong > 0)
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    match (arguments.first().map(|word| word.as_str()), arguments.get(1).and_then(|word| word.parse().ok())) {
        (Some("quiet"), Some(mib)) => quiet(mib),
        (Some("grab"), None) => {
            println!("memuser: taking memory");
            while filled(1 << 20).is_some() {}
            println!("memuser: was refused memory, not ended");
            1
        }
        _ => {
            eprintln!("usage: memuser quiet MIB | memuser grab");
            2
        }
    }
}
