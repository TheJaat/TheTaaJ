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
//!   with files memuser grab FILE   the same, once FILE is there: two of
//!                                  them start, then take at once
//!   with files memuser back FILE   writes FILE, gives those 20 s to take
//!                                  all and be ended, and then must find
//!                                  their memory free - while the shell,
//!                                  waiting for this one, still holds
//!                                  them; it goes on until it is ended
//!   memuser hold                   takes memory until it runs low (the
//!                                  kernel's signal), then holds it,
//!                                  asking for nothing, until it is ended
//!   memuser call MIB               has the kernel write MIB of memory it
//!                                  never touched (RANDOM, a MiB a call):
//!                                  with memory gone, a call waits for
//!                                  memd to free some instead of failing
//!                                  (K86's rest, memory-wait-1)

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

/// Takes memory until it is ended; says when it has `said` MiB.
fn grab(said: u64) -> i64 {
    println!("memuser: taking memory");
    let mut mib = 0;
    while filled(1 << 20).is_some() {
        mib += 1;
        if mib == said {
            println!("memuser: has what the ended ones had, {mib} MiB");
        }
    }
    println!("memuser: was refused memory, not ended");
    1
}

/// Takes memory a MiB at a time until the kernel says it runs low, then
/// holds it, quiet, until it is ended.
fn hold() -> i64 {
    let Ok(low) = taaj::memory_pressure() else {
        eprintln!("memuser: no memory-pressure handle");
        return 2;
    };
    let mut mib = 0u64;
    while taaj::poll(&[low]).ok().flatten().is_none() {
        if filled(1 << 20).is_none() {
            println!("memuser: was refused memory, not ended");
            return 1;
        }
        mib += 1;
    }
    println!("memuser: holding {mib} MiB, memory low");
    loop {
        taaj::sleep(100);
    }
}

/// Has the kernel write `mib` MiB of memory never touched, a MiB a
/// call: each call needs 256 new pages, found in the system call.
fn call(mib: usize) -> i64 {
    let Ok(base) = taaj::memory_reserve((mib as u64) << 20, true) else { return 3 };
    // SAFETY: just reserved, writable, never given back; only the kernel
    // writes it, through RANDOM.
    let memory = unsafe { core::slice::from_raw_parts_mut(base, mib << 20) };
    for (done, chunk) in memory.chunks_mut(1 << 20).enumerate() {
        if let Err(error) = taaj::random(chunk) {
            println!("memuser: call: RANDOM refused after {done} MiB: {error:?}");
            return 1;
        }
    }
    // Every page really written: random bytes are never a whole zero page.
    // In this machine's pages (K161).
    let written = memory.chunks(taaj::page_size() as usize).all(|page| page.iter().any(|&byte| byte != 0));
    println!("memuser: call: {mib} MiB written by the kernel, {}", if written { "every page" } else { "PAGES LEFT EMPTY" });
    i64::from(!written)
}

fn quiet(mib: usize) -> i64 {
    let Some(files) = taaj::file_service() else {
        eprintln!("memuser: no files (with files memuser quiet MIB)");
        return 2;
    };
    let Some(words) = filled(mib << 20) else { return 3 };
    println!("memuser: quiet with {mib} MiB");
    let (mut rounds, mut wrong) = (0u64, 0u64);
    let end = taaj::ticks() + 300 * 100;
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
        (Some("hold"), None) => hold(),
        (Some("call"), Some(mib)) => call(mib),
        (Some("grab"), None) => {
            if let Some(file) = arguments.get(1) {
                let Some(files) = taaj::file_service() else { return 2 };
                while files.stat(file.as_str()).is_err() {
                    taaj::sleep(1);
                }
            }
            grab(u64::MAX)
        }
        (Some("back"), None) if arguments.len() == 2 => {
            let Some(files) = taaj::file_service() else { return 2 };
            if files.write(arguments[1].as_str(), b"go").is_err() {
                return 3;
            }
            taaj::sleep(2000);
            grab(100)
        }
        _ => {
            eprintln!("usage: memuser quiet MIB | memuser grab [FILE] | memuser back FILE | memuser hold | memuser call MIB");
            2
        }
    }
}
