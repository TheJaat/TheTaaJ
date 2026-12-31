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
//!
//! First, QUIET_END (speed-read-1): a binding that a message wakes but
//! the peer's close only queues - the waiter sleeps on to its deadline,
//! and its next wait takes the key at once - against READY, which the
//! close wakes. "portrace: quiet ok", or FAILED with what was wrong.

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

/// How long a wait with a close or a message coming lasted, in ms, and
/// the key it - or, with none by its deadline (DEADLINE_TICKS on), the
/// next wait - took.
/// `what`: the binding's kind. `close`: the peer closed after 50 ms by
/// another thread, else a message sent then.
fn waited(what: u64, close: bool) -> Result<(u64, Option<u64>), &'static str> {
    const KEY: u64 = 7;
    let port = taaj::port_create().map_err(|_| "no port")?;
    let (ours, theirs) = taaj::channel_create().map_err(|_| "no channel")?;
    taaj::port_bind(port, ours, KEY, what).map_err(|_| "the bind refused")?;
    let other = taaj::thread::spawn(move || {
        taaj::sleep(5);
        if close {
            let _ = taaj::close(theirs);
        } else {
            let _ = taaj::send(theirs, &[1], &[]);
        }
    })
    .map_err(|_| "no thread")?;
    let start = taaj::monotonic_ns();
    let mut keys = [0u64; 1];
    let got = taaj::port_wait(port, &mut keys, Some(taaj::ticks() + DEADLINE_TICKS)).map_err(|_| "the wait failed")?;
    let ms = (taaj::monotonic_ns() - start) / 1_000_000;
    other.join();
    let key = match got {
        Some(_) => Some(keys[0]),
        // Nothing by its deadline: the key must be there for the next
        // wait, at once. (The deadline's wake-up looks at the port, so a
        // queued key is taken by that wait already.)
        None => match taaj::port_wait(port, &mut keys, Some(taaj::ticks())) {
            Ok(Some(_)) => Some(keys[0]),
            _ => return Err("the close's key was not queued"),
        },
    };
    let _ = taaj::close(ours);
    if !close {
        let _ = taaj::close(theirs);
    }
    let _ = taaj::close(port);
    Ok((ms, key))
}

/// The waits a quiet end's close must not cut short: 1 s.
const DEADLINE_TICKS: u64 = abi::TICKS_PER_SECOND;

fn quiet() -> Result<(), &'static str> {
    // READY: the close wakes the waiter, well before its deadline.
    match waited(abi::wait::READY, true)? {
        (ms, Some(7)) if ms < 900 => {}
        _ => return Err("READY: the close did not wake the waiter"),
    }
    // QUIET_END: a message wakes it as READY's does.
    match waited(abi::wait::QUIET_END, false)? {
        (ms, Some(7)) if ms < 900 => {}
        _ => return Err("QUIET_END: a message did not wake the waiter"),
    }
    // QUIET_END: the close queues the key, nobody woken - the wait ends
    // at its deadline (a tick's slack) with the key, not at the close.
    match waited(abi::wait::QUIET_END, true)? {
        (ms, Some(7)) if ms >= 980 => {}
        (_, Some(7)) => return Err("QUIET_END: the close woke the waiter"),
        _ => return Err("QUIET_END: the close's key was lost"),
    }
    // object_wait takes no QUIET_END: ports only.
    let (a, b) = taaj::channel_create().map_err(|_| "no channel")?;
    let refused = matches!(taaj::object_wait_for(&[[a, abi::wait::QUIET_END]], Some(taaj::ticks())), Err(abi::Error::InvalidArgument));
    let _ = taaj::close(a);
    let _ = taaj::close(b);
    if !refused {
        return Err("object_wait took QUIET_END");
    }
    Ok(())
}

fn main() -> i64 {
    match quiet() {
        Ok(()) => println!("portrace: quiet ok"),
        Err(what) => {
            println!("portrace: FAILED - quiet: {what}");
            return 1;
        }
    }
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
