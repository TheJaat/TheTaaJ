//! forever: a program that does not end - until someone ends it.
//!
//! What a kill has to cope with depends on what the program is doing
//! when it comes, so this does whichever its argument says, forever:
//!
//!   (nothing), spin   computes, in user mode, with no system call -
//!                     only the timer interrupt gets the kernel back
//!   yield             makes system calls in a loop
//!   sleep             sleeps
//!   wait              waits for a message that will never come, on a
//!                     channel it made itself
//!   for TICKS         not forever: computes for TICKS ticks, then exits
//!                     with 0 - so that a test can stop it under a
//!                     debugger, and see it end by itself once the
//!                     debugger is gone (debug-test)
//!   nap TICKS         not forever: one sleep of TICKS ticks, then exits
//!                     with 0 if it was whole, 3 if it was cut short - a
//!                     debugger's stop inside it must not cut it (K262,
//!                     debugwait-test)
//!
//! In the shell: run it, then press Ctrl+C. The kernel's kill self-test
//! runs it in every mode.

#![no_std]
#![no_main]

use taaj::println;

taaj::program!(main);

fn main() -> i64 {
    let arguments = taaj::arguments();
    let mode = arguments.first().map_or("", |mode| mode.as_str());
    if mode == "for" {
        let ticks: u64 = arguments.get(1).and_then(|n| n.parse().ok()).unwrap_or(100);
        println!("forever: spin for {ticks} ticks");
        let end = taaj::ticks() + ticks;
        while taaj::ticks() < end {
            core::hint::spin_loop();
        }
        return 0;
    }
    if mode == "nap" {
        let ticks: u64 = arguments.get(1).and_then(|n| n.parse().ok()).unwrap_or(100);
        println!("forever: one nap of {ticks} ticks");
        let start = taaj::ticks();
        let whole = taaj::sleep_unless_signalled(ticks);
        let slept = taaj::ticks() - start;
        println!("forever: the nap {} after {slept} ticks", if whole { "was whole" } else { "was cut short" });
        return if whole { 0 } else { 3 };
    }
    println!("forever: {} until stopped (Ctrl+C)", if mode.is_empty() { "spin" } else { mode });
    match mode {
        "yield" => loop {
            taaj::yield_now();
        },
        "sleep" => loop {
            taaj::sleep(1000);
        },
        "wait" => {
            // Both ends stay open, so the wait cannot end by itself.
            let Ok((ours, _theirs)) = taaj::channel_create() else { return 1 };
            let error = taaj::receive(ours, &mut [0u8; 8], &mut []);
            println!("forever: the wait ended: {error:?}");
            1
        }
        _ => loop {
            core::hint::spin_loop();
        },
    }
}
