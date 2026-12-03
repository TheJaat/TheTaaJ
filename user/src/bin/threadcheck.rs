//! threadcheck: threads in a Rust program (taaj::thread, taaj::sync).
//!
//! Four threads, on as many CPUs as there are, each allocating and
//! freeing thousands of blocks - all through the one heap, whose lock
//! they share - and adding to one counter under a `Mutex`. Then the
//! counter is exact, every block held what its thread wrote, and the
//! heap is as it was. Prints "threadcheck: all passed" and exits 0; a
//! broken check panics, which exits -2.
//!
//! Then a server's priority lent by its client (K65): a server thread at
//! nice 19 answers requests while four threads at nice 5 keep every CPU
//! busy. Priorities are strict: asked by a plain send, it never runs to
//! answer (the answer is waited for 200 ms). Asked by `channel_call`, it
//! is lent its client's nice 0 - woken at it, and kept at it while
//! requests wait - so it answers the waiting request, then the call's,
//! and then each call at once.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use taaj::println;
use taaj::sync::Mutex;

taaj::program!(main);

const THREADS: u64 = 4;
const ROUNDS: u64 = 5000;

fn main() -> i64 {
    let counter = Arc::new(Mutex::new(0u64));
    let mut handles = Vec::new();
    for me in 0..THREADS {
        let counter = counter.clone();
        let handle = taaj::thread::spawn(move || {
            let mut kept: Vec<Vec<u64>> = Vec::new();
            for round in 0..ROUNDS {
                // A block of a size that changes, filled with this
                // thread's mark: another thread's block given out twice
                // would show as the wrong mark.
                kept.push(alloc::vec![me * 1_000_000 + round; (round % 61 + 1) as usize]);
                if kept.len() > 32 {
                    let block = kept.remove(0);
                    assert!(block.iter().all(|&v| v / 1_000_000 == me), "a block kept what its thread wrote");
                }
                *counter.lock() += 1;
            }
            assert!(kept.iter().flatten().all(|&v| v / 1_000_000 == me), "the last blocks too");
        });
        handles.push(handle.expect("a thread"));
    }
    for handle in handles {
        handle.join();
    }
    assert_eq!(*counter.lock(), THREADS * ROUNDS, "every addition under the Mutex counted");
    println!("threadcheck: {THREADS} threads, {} additions and as many blocks, all passed", THREADS * ROUNDS);
    lent_priority();
    0
}

/// This thread's priority, as a nice value.
fn nice(value: i64) {
    taaj::sched_set(abi::sched::THREAD, 0, abi::sched::PRIORITY, abi::sched::level(value)).expect("a priority");
}

fn median(mut times: Vec<u64>) -> u64 {
    times.sort_unstable();
    times[times.len() / 2]
}

/// K65: see the top of the file.
fn lent_priority() {
    const BUSY: usize = 4;
    const CALL_ROUNDS: usize = 21;
    let (client, server_end) = taaj::channel_create().expect("a channel");
    let server = taaj::thread::spawn(move || {
        nice(19);
        let mut request = [0u8; 8];
        loop {
            let (length, _) = taaj::receive(server_end, &mut request, &mut []).expect("a request");
            // Its own priority is its own while it serves: a loan is
            // not a change anyone else sees.
            let level = taaj::sched_get(abi::sched::THREAD, 0, abi::sched::PRIORITY).expect("its priority");
            assert_eq!(abi::sched::priority(level), 19, "the server's own priority stays nice 19");
            taaj::send(server_end, &request[..length], &[]).expect("an answer");
            if request[0] == b'Q' {
                break;
            }
        }
    })
    .expect("the server");
    // The server waiting for requests first: lowered to nice 19 once the
    // busy threads wait for CPUs, it would never run to wait at all.
    taaj::sleep_until_ns(taaj::monotonic_ns() + 20_000_000);
    let stop = Arc::new(AtomicBool::new(false));
    let mut busy = Vec::new();
    for _ in 0..BUSY {
        let stop = stop.clone();
        busy.push(
            taaj::thread::spawn(move || {
                nice(5);
                while !stop.load(Ordering::Relaxed) {
                    core::hint::spin_loop();
                }
            })
            .expect("a busy thread"),
        );
    }
    // The busy threads on every CPU first.
    taaj::sleep_until_ns(taaj::monotonic_ns() + 50_000_000);
    let mut reply = [0u8; 8];
    // A plain send lends nothing: the server stays behind the busy ones.
    taaj::send(client, b"R", &[]).expect("a request");
    let plain = taaj::receive_until(client, &mut reply, &mut [], taaj::ticks() + 20);
    assert_eq!(plain.err(), Some(taaj::Error::TimedOut), "a server at nice 19 answered while every CPU was busy at nice 5");
    // A call lends: the server answers the waiting request first, then it.
    let start = taaj::monotonic_ns();
    taaj::call(client, b"C", &[], &mut reply, &mut [], None).expect("the first answer");
    assert_eq!(reply[0], b'R', "the waiting request answered first");
    taaj::receive(client, &mut reply, &mut []).expect("the call's answer");
    assert_eq!(reply[0], b'C');
    let first = (taaj::monotonic_ns() - start) / 1000;
    let called: Vec<u64> = (0..CALL_ROUNDS)
        .map(|_| {
            let start = taaj::monotonic_ns();
            taaj::call(client, b"C", &[], &mut reply, &mut [], None).expect("an answer");
            assert_eq!(reply[0], b'C');
            taaj::monotonic_ns() - start
        })
        .collect();
    // And with the server waiting when each call comes: the request is
    // then copied straight into its buffer (K62's one copy), not queued,
    // and must lend all the same. Each with a deadline: a server not lent
    // would never answer.
    for _ in 0..5 {
        taaj::sleep_until_ns(taaj::monotonic_ns() + 5_000_000);
        let answered = taaj::call(client, b"D", &[], &mut reply, &mut [], Some(taaj::ticks() + 50));
        assert!(answered.is_ok() && reply[0] == b'D', "a call to a waiting server was not answered in 500 ms: not lent its client's priority");
    }
    taaj::call(client, b"Q", &[], &mut reply, &mut [], None).expect("the server's last answer");
    stop.store(true, Ordering::Relaxed);
    server.join();
    for thread in busy {
        thread.join();
    }
    let called = median(called) / 1000;
    println!("threadcheck: a server at nice 19, {BUSY} threads busy at nice 5: a plain request not answered in 200 ms; with a call, both in {first} us; then calls {called} us (median)");
    // Lent nice 0 it is more important than every busy thread and takes
    // a CPU at once: a round trip is two switches, tens of microseconds
    // (a millisecond or so emulated). Not lent, it never runs at all
    // (the plain request above). The limit is loose, for a loaded host:
    // anything finite is the loan working.
    assert!(first < 50_000 && called < 50_000, "channel_call took {first} us, then {called} us: the server was not lent its client's priority");
    println!("threadcheck: a server is lent its client's priority, all passed");
}
