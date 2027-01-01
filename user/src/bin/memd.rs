//! memd - the memory manager (K86, memory-manager-1).
//!
//! When the machine has no memory left, a program that touches a new
//! page waits in the kernel, and memd is told (MEMORY_MANAGER). It
//! looks who has what (MEMORY_HOLDERS), chooses a program - never a
//! service: `servicefile::memory::choose` - and ends it (MEMORY_STOP).
//! The others get their pages and go on. Until memd, whoever asked next
//! was ended: often a service that needed one page, with all that hung
//! on it, while the program that had taken the rest went on.
//!
//! It may need no memory itself then: there is none, and the kernel does
//! not let the manager wait for itself. Everything it uses - its stack,
//! the list, what printing touches - is used once at the start. A
//! machine with no memd goes on as it did before.
//!
//!   0  the system handle, with KILL

#![no_std]
#![no_main]

use abi::memory_manager::Holder;
use servicefile::memory::choose;
use taaj::{println, Handle};

taaj::program!(main);

/// Most processes looked at: as many as the kernel tells of.
const HOLDERS_MAX: usize = 256;
/// Memory may come by itself - a program ending, a cache given back at
/// the pressure signal: a wait this short is let go by.
const GRACE: u64 = 5;
/// Most programs remembered as waiting when a wait began.
const ASKED_MAX: usize = 32;
/// How long the chosen one has to be gone before another is chosen.
const END_WAIT: u64 = 100;

fn main() -> i64 {
    let mut words = [0u64; HOLDERS_MAX * Holder::WORDS];
    let Some(system) = taaj::startup_handle(0) else {
        println!("[memd] started without the system handle");
        return 1;
    };
    let manager = match taaj::memory_manager(system) {
        Ok(manager) => manager,
        Err(error) => {
            println!("[memd] no manager's handle: {error:?}");
            return 2;
        }
    };
    // Once, for nothing: every page it will use is there afterwards.
    let _ = choose(holders(manager, &mut words));
    println!("[memd] ready: with no memory left, the program that has the most ends, and no service");
    loop {
        if let Err(error) = taaj::object_wait(&[manager]) {
            println!("[memd] cannot wait: {error:?}");
            return 2;
        }
        // Who waited when the wait began, kept over the grace: a program
        // touching memory as fast as it can waits, is given a page that
        // came back, and waits again - read once, after the grace, it
        // could be between two waits and not count as asking, and the
        // largest quiet one was ended for it (aarch64-bigmem-test: the
        // 2 GiB hold ended, not exhaust with 1869 MiB, in the full test
        // of 2026-12-16).
        let mut asked = [0u64; ASKED_MAX];
        for (slot, holder) in asked.iter_mut().zip(holders(manager, &mut words).filter(|holder| holder.waiting > 0)) {
            *slot = holder.pid;
        }
        taaj::sleep(GRACE);
        if !waited_for(manager) {
            continue;
        }
        let now = holders(manager, &mut words).map(|holder| Holder { waiting: holder.waiting.max(u64::from(asked.contains(&holder.pid))), ..holder });
        let chosen = choose(now);
        // Who waits, said with what is done for it (swap-restart-1): a
        // service waiting is not the same failure as a program that
        // touched past what there is, and the log said only whom memd
        // ended.
        let waiter = holders(manager, &mut words).find(|holder| holder.waiting > 0 && chosen.is_none_or(|chosen| holder.pid != chosen.pid));
        let Some(chosen) = chosen else {
            match waiter {
                Some(waiter) => println!("[memd] no memory left, and no program to end for it ({} \"{}\" waits)", waiter.pid, waiter.name()),
                None => println!("[memd] no memory left, and no program to end for it"),
            }
            taaj::sleep(END_WAIT);
            continue;
        };
        // Err: nobody waits any more, or it has just ended. Looked again.
        if taaj::memory_stop(manager, chosen.pid).is_err() {
            continue;
        }
        match waiter {
            // With what the waiter has (swap-margin-1): a service that
            // waits with far more than it starts with has grown while
            // memory was short - swapd's kept pages did, before
            // swap-margin-1 - and the log said only its name.
            Some(waiter) => println!(
                "[memd] no memory left: {} \"{}\" ended, which had {} MiB, for {} \"{}\" waiting, which has {} MiB",
                chosen.pid,
                chosen.name(),
                chosen.memory >> 20,
                waiter.pid,
                waiter.name(),
                waiter.memory >> 20
            ),
            None => println!("[memd] no memory left: {} \"{}\" ended, which had {} MiB", chosen.pid, chosen.name(), chosen.memory >> 20),
        }
        let end = taaj::ticks() + END_WAIT;
        while taaj::ticks() < end && holders(manager, &mut words).any(|holder| holder.pid == chosen.pid) {
            taaj::sleep(1);
        }
    }
}

fn holders(manager: Handle, words: &mut [u64]) -> impl Iterator<Item = Holder> + Clone + '_ {
    let count = taaj::memory_holders(manager, words).unwrap_or(0);
    words.as_chunks::<{ Holder::WORDS }>().0[..count].iter().map(|words| Holder::from_words(*words))
}

/// Whether a program still waits for memory.
fn waited_for(manager: Handle) -> bool {
    matches!(taaj::object_wait_until(&[manager], taaj::ticks()), Ok(Some(_)))
}
