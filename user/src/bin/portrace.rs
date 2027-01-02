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
//! close wakes; and a quiet close queued before a message is handed out
//! before it, the message's wake-up not used up (what fs relies on).
//! "portrace: quiet ok", or FAILED with what was wrong.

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

/// One wait with a close or a message coming: how long it lasted, in ms,
/// and the key it took (None: none by its deadline, DEADLINE_TICKS on).
/// `what`: the binding's kind. `close`: the peer closed by another
/// thread, else a message sent, a fifth of a second on.
fn waited(what: u64, close: bool) -> Result<(u64, Option<u64>), &'static str> {
    const KEY: u64 = 7;
    let port = taaj::port_create().map_err(|_| "no port")?;
    let (ours, theirs) = taaj::channel_create().map_err(|_| "no channel")?;
    taaj::port_bind(port, ours, KEY, what).map_err(|_| "the bind refused")?;
    let other = taaj::thread::spawn(move || {
        taaj::sleep(TOLD_AFTER_TICKS);
        if close {
            let _ = taaj::close(theirs);
        } else {
            let _ = taaj::send(theirs, &[1], &[]);
        }
    })
    .map_err(|_| "no thread")?;
    let start = taaj::monotonic_ns();
    let mut keys = [0u64; 1];
    let got = taaj::port_wait(port, &mut keys, Some(taaj::ticks() + DEADLINE_TICKS));
    let ms = (taaj::monotonic_ns() - start) / 1_000_000;
    other.join();
    let _ = taaj::close(ours);
    if !close {
        let _ = taaj::close(theirs);
    }
    let _ = taaj::close(port);
    // The deadline's wake-up looks at the port and takes what is queued:
    // nothing means nothing was.
    let key = got.map_err(|_| "the wait failed")?.map(|_| keys[0]);
    Ok((ms, key))
}

/// The waits a quiet end's close must not cut short: 1 s.
const DEADLINE_TICKS: u64 = abi::TICKS_PER_SECOND;
/// When the other thread closes or sends: a fifth of a second on.
const TOLD_AFTER_TICKS: u64 = abi::TICKS_PER_SECOND / 5;

/// `waited` until `expected` holds of what it gave (the ms, the key), up
/// to three times in all; the last refusal if it never does. A busy host
/// - this host's night runs have held whole machines still for seconds -
/// can hold this thread back so that the close or the message comes
/// before the kernel looks at the port, and from here that looks just as
/// a wake-up would: a run that went otherwise than expected is tried
/// again, and a real fault, which goes so every time, still fails.
fn waited_until(what: u64, close: bool, expected: impl Fn(u64, Option<u64>) -> Result<(), &'static str>) -> Result<(), &'static str> {
    let mut last = Ok(());
    for _ in 0..3 {
        let (ms, key) = waited(what, close)?;
        last = expected(ms, key);
        if last.is_ok() {
            return last;
        }
    }
    last
}

fn quiet() -> Result<(), &'static str> {
    // READY: the close wakes the waiter, well before its deadline.
    waited_until(abi::wait::READY, true, |ms, key| match (ms, key) {
        (ms, Some(7)) if ms < 900 => Ok(()),
        _ => Err("READY: the close did not wake the waiter"),
    })?;
    // QUIET_END: a message wakes it as READY's does.
    waited_until(abi::wait::QUIET_END, false, |ms, key| match (ms, key) {
        (ms, Some(7)) if ms < 900 => Ok(()),
        _ => Err("QUIET_END: a message did not wake the waiter"),
    })?;
    // QUIET_END: the close queues the key, nobody woken - the wait ends
    // at its deadline (a tick's slack) with the key, not at the close.
    waited_until(abi::wait::QUIET_END, true, |ms, key| match (ms, key) {
        (ms, Some(7)) if ms >= 980 => Ok(()),
        (_, Some(7)) => Err("QUIET_END: the close woke the waiter"),
        _ => Err("QUIET_END: the close's key was not queued"),
    })?;
    in_order()?;
    in_order_asleep()?;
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

/// `in_order` with the waiter asleep (the second review): another thread
/// closes a quiet end, and a fifth of a second later sends on a READY
/// one, while this one waits on the port - the message, not the close,
/// wakes it (two fifths of a second on, not one), and it is handed the
/// close first, then the message, at once. Tried again as `waited_until`
/// is, should the host hold the other thread back past the deadline.
fn in_order_asleep() -> Result<(), &'static str> {
    let mut last = Ok(());
    for _ in 0..3 {
        let port = taaj::port_create().map_err(|_| "no port")?;
        let (a, a_peer) = taaj::channel_create().map_err(|_| "no channel")?;
        let (b, b_peer) = taaj::channel_create().map_err(|_| "no channel")?;
        taaj::port_bind(port, a, 1, abi::wait::QUIET_END).map_err(|_| "the bind refused")?;
        taaj::port_bind(port, b, 2, abi::wait::READY).map_err(|_| "the bind refused")?;
        let other = taaj::thread::spawn(move || {
            taaj::sleep(TOLD_AFTER_TICKS);
            let _ = taaj::close(a_peer);
            taaj::sleep(TOLD_AFTER_TICKS);
            let _ = taaj::send(b_peer, &[1], &[]);
        })
        .map_err(|_| "no thread")?;
        let start = taaj::monotonic_ns();
        let mut keys = [0u64; 1];
        let first = taaj::port_wait(port, &mut keys, Some(taaj::ticks() + DEADLINE_TICKS));
        let ms = (taaj::monotonic_ns() - start) / 1_000_000;
        let mut next = [0u64; 1];
        let second = taaj::port_wait(port, &mut next, Some(taaj::ticks()));
        other.join();
        for handle in [a, b, b_peer, port] {
            let _ = taaj::close(handle);
        }
        last = match (first, second) {
            // Two fifths of a second less two ticks: woken by the message.
            (Ok(Some(1)), Ok(Some(1))) if keys[0] == 1 && next[0] == 2 && (380..900).contains(&ms) => return Ok(()),
            (Ok(Some(1)), _) if keys[0] == 1 && ms < 380 => Err("a quiet close woke the waiter"),
            (Ok(Some(1)), Ok(Some(1))) if keys[0] == 1 && next[0] == 2 => Err("a message after a quiet close: the waiter woken late"),
            _ => Err("a message after a quiet close, the waiter asleep: not handed out in order"),
        };
    }
    last
}

/// What fs relies on (speed-read-1): a quiet close queued before a
/// message that wakes is handed out first, and that message's wake-up is
/// not used up by it - a wait of one key takes the close, the next the
/// message, at once; a wait of two takes both, in that order.
fn in_order() -> Result<(), &'static str> {
    for capacity in [1, 2] {
        let port = taaj::port_create().map_err(|_| "no port")?;
        let (a, a_peer) = taaj::channel_create().map_err(|_| "no channel")?;
        let (b, b_peer) = taaj::channel_create().map_err(|_| "no channel")?;
        taaj::port_bind(port, a, 1, abi::wait::QUIET_END).map_err(|_| "the bind refused")?;
        taaj::port_bind(port, b, 2, abi::wait::READY).map_err(|_| "the bind refused")?;
        let _ = taaj::close(a_peer);
        let _ = taaj::send(b_peer, &[1], &[]);
        let mut keys = [0u64; 2];
        let first = taaj::port_wait(port, &mut keys[..capacity], Some(taaj::ticks() + DEADLINE_TICKS));
        let order_ok = match (capacity, first) {
            (1, Ok(Some(1))) if keys[0] == 1 => {
                let mut next = [0u64; 1];
                matches!(taaj::port_wait(port, &mut next, Some(taaj::ticks())), Ok(Some(1))) && next[0] == 2
            }
            (2, Ok(Some(2))) => keys == [1, 2],
            _ => false,
        };
        for handle in [a, b, b_peer, port] {
            let _ = taaj::close(handle);
        }
        if !order_ok {
            return Err("a quiet close and a message after it: not handed out in order");
        }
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
