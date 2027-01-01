//! tether: a program tied to its starter (map-limit-1, K300) - checked by
//! the kernel's own self-test (selftest/user.rs, `lifelines`), which
//! starts it as the starter, with a launcher and its own file as a memory
//! object:
//!
//!   tether MODE    (handles: the arguments, a launcher, the image)
//!
//! It starts two copies of itself from the image, "tied" and "loose",
//! each of which only sleeps (started with no handle at all), and makes
//! a lifeline for "tied" alone (PROCESS_LIFELINE). First the refusals: a
//! lifeline of a process handle without KILL is AccessDenied, of a
//! channel WrongType, of no handle InvalidHandle; a lifeline
//! cannot be duplicated. Then, by MODE:
//!
//!   - `killed`: it waits to be killed by the self-test;
//!   - `crashed`: it writes to address 0, and is ended for it;
//!   - `closed`: it closes the lifeline itself, waits for "tied" to
//!     end (STOPPED), finds "loose" still running, ends it and exits 0.
//!
//! In the first two the self-test checks that "tied" ended and "loose"
//! did not. Exits 0 when every check it makes passed, else the number of
//! the first that failed (and a line saying which).

#![no_std]
#![no_main]

use taaj::{println, rights, Error};

taaj::program!(main);

fn main() -> i64 {
    // A copy started by the starter: given nothing, it only waits.
    if taaj::startup_handle(1).is_none() {
        loop {
            taaj::sleep(1_000);
        }
    }
    let arguments = taaj::arguments();
    let mode = arguments.first().map_or("", |mode| mode.as_str());
    let (launcher, image) = (taaj::startup_handle(1).unwrap_or(0), taaj::startup_handle(2).unwrap_or(0));
    let Ok(tied) = taaj::spawn_image(launcher, image, "tied", &[], 0) else {
        println!("[tether] FAILED (1): tied not started");
        return 1;
    };
    let Ok(lifeline) = taaj::lifeline(tied) else {
        println!("[tether] FAILED (2): no lifeline for tied");
        return 2;
    };
    // Refused: without KILL, of what is no process, of no handle, and a
    // copy of the lifeline.
    let waiter = taaj::duplicate(tied, rights::TRANSFER | rights::DUPLICATE).unwrap_or(0);
    let refusals = [
        (taaj::lifeline(waiter), Error::AccessDenied, "a lifeline of a handle without KILL"),
        // A channel of its own, with every right (KILL among them):
        // rights are asked before the kind, as PROCESS_KILL does.
        (taaj::lifeline(taaj::channel_create().map_or(0, |(end, _)| end)), Error::WrongType, "a lifeline of a channel"),
        (taaj::lifeline(0), Error::InvalidHandle, "a lifeline of no handle"),
        (taaj::duplicate(lifeline, rights::TRANSFER), Error::AccessDenied, "a copy of a lifeline"),
    ];
    for (n, (answer, wanted, what)) in refusals.into_iter().enumerate() {
        if answer != Err(wanted) {
            println!("[tether] FAILED ({}): {what}: {answer:?}, not {wanted:?}", 3 + n);
            return 3 + n as i64;
        }
    }
    let _ = taaj::close(waiter);
    // Started after the lifeline is made: once the self-test sees it,
    // "tied" is tied.
    let Ok(loose) = taaj::spawn_image(launcher, image, "loose", &[], 0) else {
        println!("[tether] FAILED (10): loose not started");
        return 10;
    };
    match mode {
        "killed" => loop {
            taaj::sleep(1_000);
        },
        "crashed" => {
            // Time for the self-test to find both children first (it
            // looks a tick at a time): crashed at once, "tied" was gone
            // before it was ever seen (boot 5).
            taaj::sleep(50);
            println!("[tether] crashing, with tied's lifeline held");
            // SAFETY: none - a write to address 0, which no program has
            // mapped: the fault ends this program, as the test wants.
            unsafe { core::ptr::null_mut::<u64>().write_volatile(1) };
            11
        }
        "closed" => {
            let _ = taaj::close(lifeline);
            match taaj::wait_any(&[tied]) {
                Ok((0, code)) if code == abi::STOPPED => {}
                other => {
                    println!("[tether] FAILED (12): tied did not end when its lifeline was closed: {other:?}");
                    return 12;
                }
            }
            // Loose is running still: waiting for it 10 ticks times out.
            if taaj::object_wait_until(&[loose], taaj::ticks() + 10) != Ok(None) {
                println!("[tether] FAILED (13): loose ended with tied's lifeline");
                return 13;
            }
            let _ = taaj::kill(loose);
            let _ = taaj::wait_any(&[loose]);
            println!("[tether] closing the lifeline ended tied (STOPPED); loose ran on");
            0
        }
        _ => {
            println!("[tether] FAILED (14): no such mode {mode:?}");
            14
        }
    }
}
