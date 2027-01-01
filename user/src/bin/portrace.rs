//! portrace: ports closed while the channels bound to them are told they
//! are ready (deadlock-1) - the kernel must not stop.
//!
//!   with programs portrace [ROUNDS]
//!
//! A channel that becomes ready (a message, room to send) tells every
//! port bound to it (`Shared::tell_ports` in the kernel's ipc.rs). The
//! channel's note of a port is weak: to tell it, the kernel takes a
//! strong reference for a moment. If the port's holder closes it in that
//! moment, the kernel's reference is the last one, and the port is
//! dropped by the telling - whose `Drop` tidies the notes of the very
//! channel whose lock the telling holds. A spinlock taken twice on one
//! CPU, with interrupts off: that CPU stops for good, and every other
//! CPU that touches the channel after it (deadlock-1's journal, Bugs:
//! aarch64-keys-test hung so, with three CPUs on one lock).
//!
//! One channel, four threads: a sender sends on one end as fast as it
//! can, a receiver drains the other, and two binders each make a port,
//! bind the receiving end to it (READY) and the sending end
//! (WRITABLE), and close it - ROUNDS (20,000) times each. Every send and
//! every receive tells the ports, every close may land in a telling.
//! The test (portrace-test.sh) checks the program finishes and the
//! machine still answers.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use taaj::println;

taaj::program!(main);

/// Set when the binders are done: the sender and receiver stop.
static STOP: AtomicBool = AtomicBool::new(false);
static SENT: AtomicU64 = AtomicU64::new(0);
static RECEIVED: AtomicU64 = AtomicU64::new(0);
static CLOSED: AtomicU64 = AtomicU64::new(0);
static FAILED: AtomicU64 = AtomicU64::new(0);

const BINDERS: usize = 2;

fn main() -> i64 {
    let line = taaj::command_line();
    let rounds = line.arguments.first().and_then(|s: &String| s.parse::<u64>().ok()).unwrap_or(20_000);
    println!("portrace: {rounds} rounds a binder, {BINDERS} binders");
    let Ok((to, from)) = taaj::channel_create() else {
        println!("portrace: FAILED - no channel");
        return 1;
    };
    let Ok(sender) = taaj::thread::spawn(move || {
        while !STOP.load(Ordering::Relaxed) {
            match taaj::send(to, &[1], &[]) {
                Ok(()) => {
                    SENT.fetch_add(1, Ordering::Relaxed);
                }
                Err(_) => taaj::yield_now(), // full: the receiver catches up
            }
        }
        // One more, so a receiver asleep on the empty channel wakes and
        // sees STOP - tried again while the channel is full: dropped, the
        // receiver drained the rest and waited for good, and the program
        // never ended (stack-night-5's full test64: portrace64's dump had
        // the receiver in a receive on an empty channel, main joining it).
        while let Err(abi::Error::QueueFull) = taaj::send(to, &[0], &[]) {
            taaj::yield_now();
        }
    }) else {
        println!("portrace: FAILED - no sender");
        return 1;
    };
    let Ok(receiver) = taaj::thread::spawn(move || {
        let mut byte = [0u8; 1];
        loop {
            match taaj::receive(from, &mut byte, &mut []) {
                Ok(_) if byte[0] == 0 => break,
                Ok(_) => {
                    RECEIVED.fetch_add(1, Ordering::Relaxed);
                }
                Err(_) => break,
            }
        }
    }) else {
        println!("portrace: FAILED - no receiver");
        return 1;
    };
    let mut binders = alloc::vec::Vec::new();
    for _ in 0..BINDERS {
        let binder = taaj::thread::spawn(move || {
            for _ in 0..rounds {
                let Ok(port) = taaj::port_create() else {
                    FAILED.fetch_add(1, Ordering::Relaxed);
                    continue;
                };
                if taaj::port_bind(port, from, 1, abi::wait::READY).is_err()
                    || taaj::port_bind(port, to, 2, abi::wait::WRITABLE).is_err()
                {
                    FAILED.fetch_add(1, Ordering::Relaxed);
                }
                // The port's last handle: gone now, unless a telling
                // holds it this moment - then the telling drops it.
                let _ = taaj::close(port);
                CLOSED.fetch_add(1, Ordering::Relaxed);
            }
        });
        match binder {
            Ok(binder) => binders.push(binder),
            Err(_) => {
                println!("portrace: FAILED - no binder");
                STOP.store(true, Ordering::SeqCst);
                return 1;
            }
        }
    }
    for binder in binders {
        binder.join();
    }
    STOP.store(true, Ordering::SeqCst);
    sender.join();
    receiver.join();
    let (sent, received, closed, failed) = (
        SENT.load(Ordering::Relaxed),
        RECEIVED.load(Ordering::Relaxed),
        CLOSED.load(Ordering::Relaxed),
        FAILED.load(Ordering::Relaxed),
    );
    println!("portrace: {closed} ports closed, {sent} messages sent, {received} received, {failed} binds failed");
    if failed != 0 || sent == 0 || closed != rounds * BINDERS as u64 {
        println!("portrace: FAILED");
        return 1;
    }
    println!("portrace: done");
    0
}
