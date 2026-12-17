//! ipcbench: the IPC benchmark (K60) - what a message costs, measured
//! from a program, so that the `ipc` lane's work (K61 `channel_call`,
//! K62 one copy per message) has numbers to be measured against.
//!
//!   with programs ipcbench all      every measurement
//!   with programs ipcbench calls    channel_calls to the other program,
//!                                   a few at a time, for `trace -c` to
//!                                   take apart (K251); and an empty
//!                                   system call's time
//!   ipcbench serve                  (the other end, started by `all`)
//!
//! Measured:
//!   - the round trip of a small request (16 bytes) and its reply, to
//!     another program (a switch of address space each way) and to
//!     another thread of this one;
//!   - the same round trip on one channel, as a send and a receive and
//!     as one channel_call (K61);
//!   - bulk data through messages of 1024 bytes, one way;
//!   - bulk data through a shared memory object: written here, read
//!     there, a short message each way per megabyte;
//!   - several clients at once, each request 50 us of work, to a server
//!     that serves them with one thread and then with four (K73: a pool
//!     on a port).
//!
//! The other program is started through init with two channels as its
//! input and output (taaj::start): requests come in on one, replies go
//! out on the other. Only the numbers are printed: whether they are
//! good is for the journal, not for a test - an emulated CPU or a busy
//! host is slower, and that is not a failure.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use taaj::{eprintln, println, Error, Handle};

taaj::program!(main);

const ROUND_TRIPS: usize = 5000;
const BULK_BYTES: usize = 8 << 20;
const MESSAGE: usize = 1024;
const SHARED: u64 = 1 << 20;
const SHARED_ROUNDS: u64 = 16;

// The requests: a kind byte first.
const ROUND_TRIP: u8 = b'R';
const BULK: u8 = b'B';
const BULK_END: u8 = b'E';
const MEMORY: u8 = b'M';
const GO: u8 = b'G';
const QUIT: u8 = b'Q';
/// A channel end comes with it: answer requests on it, on the same end,
/// until it closes (K61).
const CALLS: u8 = b'C';
/// Client channel ends come with it, and a byte, the threads: serve them
/// with a pool of that many (K73), until POOL_END.
const POOL: u8 = b'P';
const POOL_END: u8 = b'X';
/// A channel end comes with it, shared as init's request channel is:
/// each request on it carries the end to answer on (call-reply-1). The
/// server closes that end as soon as it has answered, as init does.
const ANSWERS: u8 = b'A';
/// The same, but each answered end is closed only after the next wait:
/// the wait is the server's next system call (call-reply-1's journal).
const ANSWERS_WAIT_FIRST: u8 = b'W';

/// Clients at once, and each one's requests, for the pool.
const CLIENTS: usize = 4;
const POOL_CALLS: usize = 400;
/// What a request costs the server, in ns: the work a service does.
const WORK_NS: u64 = 50_000;

/// The other end: answers requests on `requests`, replies on `replies`,
/// until QUIT (or the channel closes).
fn serve(requests: Handle, replies: Handle) {
    let mut message = [0u8; MESSAGE];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let mut bulk = 0u64;
    let mut pool: Option<(taaj::pool::Pool, Handle, alloc::sync::Arc<core::sync::atomic::AtomicU64>)> = None;
    let mut shared: Option<*const u8> = None;
    loop {
        let Ok((length, count)) = taaj::receive(requests, &mut message, &mut handles) else { return };
        match message.first().copied() {
            Some(ROUND_TRIP) => {
                let _ = send(replies, &message[..length], &[]);
            }
            Some(BULK) => bulk += length as u64,
            Some(BULK_END) => {
                let _ = send(replies, &bulk.to_le_bytes(), &[]);
                bulk = 0;
            }
            Some(MEMORY) if count == 1 => {
                shared = taaj::memory_map(handles[0], false).ok().map(|p| p as *const u8);
                let _ = send(replies, b"ok", &[]);
            }
            Some(GO) => {
                let sum = shared.map_or(0u64, |base| {
                    // SAFETY: SHARED bytes, mapped above for as long as
                    // this runs.
                    let bytes = unsafe { core::slice::from_raw_parts(base, SHARED as usize) };
                    bytes.chunks_exact(8).fold(0u64, |s, w| s.wrapping_add(u64::from_le_bytes(w.try_into().unwrap_or([0; 8]))))
                });
                let _ = send(replies, &sum.to_le_bytes(), &[]);
            }
            Some(CALLS) if count == 1 => serve_calls(handles[0]),
            Some(ANSWERS) if count == 1 => serve_answers(handles[0], false),
            Some(ANSWERS_WAIT_FIRST) if count == 1 => serve_answers(handles[0], true),
            Some(POOL) if length == 2 && count > 0 => {
                pool = serve_pool(&handles[..count], message[1] as usize);
                let _ = send(replies, b"ok", &[]);
            }
            Some(POOL_END) => {
                let overlaps = pool.take().map_or(u64::MAX, |(pool, port, overlaps)| {
                    pool.stop();
                    let _ = taaj::close(port);
                    overlaps.load(core::sync::atomic::Ordering::Relaxed)
                });
                let _ = send(replies, &overlaps.to_le_bytes(), &[]);
            }
            Some(QUIT) | None => return,
            _ => {}
        }
    }
}

/// Serves `clients` with a pool of `threads` on one port (K73): each
/// request is WORK_NS of work, then answered with itself. Counts the
/// times a client was found being served by two threads at once - which
/// a port's keys must never allow.
fn serve_pool(clients: &[Handle], threads: usize) -> Option<(taaj::pool::Pool, Handle, alloc::sync::Arc<core::sync::atomic::AtomicU64>)> {
    use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    let port = taaj::port_create().ok()?;
    let channels: alloc::sync::Arc<Vec<Handle>> = alloc::sync::Arc::new(clients.to_vec());
    let busy: alloc::sync::Arc<Vec<AtomicBool>> = alloc::sync::Arc::new(clients.iter().map(|_| AtomicBool::new(false)).collect());
    let overlaps = alloc::sync::Arc::new(AtomicU64::new(0));
    for (key, &channel) in clients.iter().enumerate() {
        taaj::port_bind(port, channel, key as u64, abi::wait::READY).ok()?;
    }
    let counted = alloc::sync::Arc::clone(&overlaps);
    let pool = taaj::pool::serve(threads, port, move |key| {
        let index = key as usize;
        let Some(&channel) = channels.get(index) else { return };
        if busy[index].swap(true, Ordering::AcqRel) {
            counted.fetch_add(1, Ordering::Relaxed);
        }
        let mut message = [0u8; 16];
        let received = taaj::receive(channel, &mut message, &mut []);
        if let Ok((length, _)) = received {
            let until = taaj::monotonic_ns() + WORK_NS;
            while taaj::monotonic_ns() < until {
                core::hint::spin_loop();
            }
            let _ = send(channel, &message[..length], &[]);
        }
        busy[index].store(false, Ordering::Release);
        if received.is_ok() {
            let _ = taaj::port_bind(port, channel, key, abi::wait::READY);
        } else {
            let _ = taaj::close(channel);
        }
    })
    .ok()?;
    Some((pool, port, overlaps))
}

/// CLIENTS threads of this program, each making POOL_CALLS calls on its
/// own channel to the other program's pool of `threads`: requests a
/// second, and whether every reply was its own request's.
fn pooled(to_it: Handle, from_it: Handle, threads: u8) -> Option<(u64, bool)> {
    let mut ours = Vec::new();
    let mut theirs = Vec::new();
    for _ in 0..CLIENTS {
        let (mine, other) = taaj::channel_create().ok()?;
        ours.push(mine);
        theirs.push(other);
    }
    send(to_it, &[POOL, threads], &theirs).ok()?;
    let mut reply = [0u8; 16];
    taaj::receive(from_it, &mut reply, &mut []).ok()?;
    let wrong = alloc::sync::Arc::new(core::sync::atomic::AtomicBool::new(false));
    let start = taaj::monotonic_ns();
    let clients: Vec<_> = ours
        .iter()
        .map(|&channel| {
            let wrong = alloc::sync::Arc::clone(&wrong);
            taaj::thread::spawn(move || {
                let mut request = [0u8; 16];
                let mut reply = [0u8; 16];
                for n in 0..POOL_CALLS as u64 {
                    request[..8].copy_from_slice(&n.to_le_bytes());
                    let answered = taaj::call(channel, &request, &[], &mut reply, &mut [], None);
                    if answered != Ok((16, 0)) || reply[..8] != request[..8] {
                        // A reply not to this request: the order broken.
                        wrong.store(true, core::sync::atomic::Ordering::Relaxed);
                        return;
                    }
                }
            })
        })
        .collect::<Result<_, _>>()
        .ok()?;
    for client in clients {
        client.join();
    }
    let ns = taaj::monotonic_ns() - start;
    let all_answered = !wrong.load(core::sync::atomic::Ordering::Relaxed);
    for channel in ours {
        let _ = taaj::close(channel);
    }
    send(to_it, &[POOL_END], &[]).ok()?;
    let overlaps = receive_u64(from_it)?;
    let requests = (CLIENTS * POOL_CALLS) as u64;
    Some((requests * 1_000_000_000 / ns.max(1), all_answered && overlaps == 0))
}

/// Answers each request on `channel` with itself, on the same end, until
/// the channel closes.
fn serve_calls(channel: Handle) {
    let mut message = [0u8; 16];
    while let Ok((length, _)) = taaj::receive(channel, &mut message, &mut []) {
        let _ = send(channel, &message[..length], &[]);
    }
    let _ = taaj::close(channel);
}

/// Answers each request on `shared` on the channel end it carries, as
/// init answers a start: waited for as init waits (OBJECT_WAIT, then
/// the receive), until `shared` closes. `wait_first`: the answered end
/// is closed after the next wait, not before it. The kernel holds a
/// caller on the server's CPU only until the end of the server's next
/// system call after the answer (K199): a close there lets the caller
/// go to another CPU before the server waits.
fn serve_answers(shared: Handle, wait_first: bool) {
    let mut message = [0u8; 16];
    let mut carried = [0u64; 1];
    let mut answered: Option<Handle> = None;
    while matches!(taaj::object_wait_until(&[shared], abi::wait::FOREVER), Ok(Some(_))) {
        if let Some(end) = answered.take() {
            let _ = taaj::close(end);
        }
        match taaj::receive(shared, &mut message, &mut carried) {
            Ok((length, 1)) => {
                let _ = send(carried[0], &message[..length], &[]);
                if wait_first {
                    answered = Some(carried[0]);
                } else {
                    let _ = taaj::close(carried[0]);
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    if let Some(end) = answered {
        let _ = taaj::close(end);
    }
    let _ = taaj::close(shared);
}

/// Round trips of 16 bytes in init's shape (call-reply-1): a channel of
/// the caller's own made for each, its far end sent with the request on
/// `shared`, the answer received at the near end - as a send and then a
/// receive, or as one channel_call_reply (`one`). Their times in ns.
fn answered(shared: Handle, one: bool) -> Option<Vec<u64>> {
    let mut request = [0u8; 16];
    request[0] = ROUND_TRIP;
    let mut reply = [0u8; 16];
    let mut times = Vec::with_capacity(ROUND_TRIPS);
    for _ in 0..ROUND_TRIPS {
        let start = taaj::monotonic_ns();
        let (mine, theirs) = taaj::channel_create().ok()?;
        if one {
            taaj::call_reply(shared, &request, &[theirs], mine, &mut reply, &mut [], None).ok()?;
        } else {
            send(shared, &request, &[theirs]).ok()?;
            taaj::receive(mine, &mut reply, &mut []).ok()?;
        }
        let _ = taaj::close(mine);
        times.push(taaj::monotonic_ns() - start);
    }
    Some(times)
}

/// Round trips of 16 bytes on one channel as channel_call's (K61); their
/// times in ns.
fn calls(channel: Handle) -> Option<Vec<u64>> {
    let mut request = [0u8; 16];
    request[0] = ROUND_TRIP;
    let mut reply = [0u8; 16];
    let mut times = Vec::with_capacity(ROUND_TRIPS);
    for _ in 0..ROUND_TRIPS {
        let start = taaj::monotonic_ns();
        taaj::call(channel, &request, &[], &mut reply, &mut [], None).ok()?;
        times.push(taaj::monotonic_ns() - start);
    }
    Some(times)
}

/// Sends, waiting while the queue is full: bulk data outruns its reader.
fn send(channel: Handle, data: &[u8], handles: &[Handle]) -> Result<(), Error> {
    loop {
        match taaj::send(channel, data, handles) {
            Err(Error::QueueFull) => taaj::yield_now(),
            result => return result,
        }
    }
}

fn receive_u64(channel: Handle) -> Option<u64> {
    let mut reply = [0u8; 16];
    let (length, _) = taaj::receive(channel, &mut reply, &mut []).ok()?;
    (length == 8).then(|| u64::from_le_bytes(reply[..8].try_into().unwrap_or([0; 8])))
}

/// The median and the 99th percentile of `times`, in ns.
fn spread(times: &mut [u64]) -> (u64, u64) {
    times.sort_unstable();
    (times[times.len() / 2], times[times.len() * 99 / 100])
}

/// Round trips of 16 bytes to the other end; their times in ns.
fn round_trips(to: Handle, from: Handle) -> Option<Vec<u64>> {
    let mut request = [0u8; 16];
    request[0] = ROUND_TRIP;
    let mut reply = [0u8; 16];
    let mut times = Vec::with_capacity(ROUND_TRIPS);
    for _ in 0..ROUND_TRIPS {
        let start = taaj::monotonic_ns();
        send(to, &request, &[]).ok()?;
        taaj::receive(from, &mut reply, &mut []).ok()?;
        times.push(taaj::monotonic_ns() - start);
    }
    Some(times)
}

/// MB/s (bytes per microsecond) for `bytes` in `ns`.
fn megabytes_per_second(bytes: u64, ns: u64) -> u64 {
    bytes * 1000 / ns.max(1)
}

fn all() -> i64 {
    let started = taaj::monotonic_ns();
    let cpus = taaj::services()
        .and_then(|s| s.lookup("system").ok())
        .and_then(|system| taaj::system_info(system).ok())
        .map_or(0, |info| info.cpus);
    if cpus > 0 {
        println!("ipcbench: on {cpus} CPUs");
    }

    // The other program: requests to it on one channel, replies from it
    // on another.
    let (Ok((to_it, its_requests)), Ok((its_replies, from_it))) = (taaj::channel_create(), taaj::channel_create()) else {
        eprintln!("ipcbench: no channels");
        return 1;
    };
    let given = taaj::start::Given { input: Some(its_requests), output: Some(its_replies), ..Default::default() };
    let process = match taaj::start::start("ipcbench", &["serve"], given) {
        Ok(process) => process,
        Err(why) => {
            eprintln!("ipcbench: could not start the other end: {why}");
            return 1;
        }
    };

    // 1. Round trips, to the other program.
    let Some(mut times) = round_trips(to_it, from_it) else {
        eprintln!("ipcbench: the round trips to the other program failed");
        return 1;
    };
    let (median, p99) = spread(&mut times);
    println!("ipcbench: round trip, two programs, 16 bytes: median {median} ns, 99% {p99} ns ({ROUND_TRIPS} times)");

    // 1b. The same on one channel: a send and a receive, then one call
    // (K61).
    let Ok((mine, theirs)) = taaj::channel_create() else {
        eprintln!("ipcbench: no channels");
        return 1;
    };
    if send(to_it, &[CALLS], &[theirs]).is_err() {
        eprintln!("ipcbench: the channel for calls could not be sent");
        return 1;
    }
    match (round_trips(mine, mine), calls(mine)) {
        (Some(mut two), Some(mut one)) => {
            let (two_median, two_p99) = spread(&mut two);
            let (median, p99) = spread(&mut one);
            println!("ipcbench: round trip, two programs, one channel: send and receive median {two_median} ns, 99% {two_p99} ns; channel_call median {median} ns, 99% {p99} ns");
        }
        _ => println!("ipcbench: the round trips on one channel failed"),
    }
    let _ = taaj::close(mine);

    // 1c. In init's shape (call-reply-1): a shared request channel, an
    // answer channel of the caller's own each time - a send and a
    // receive, then one channel_call_reply; with a server that closes
    // the answered end at once, then one that waits first.
    for (kind, server) in [(ANSWERS, "closes, then waits"), (ANSWERS_WAIT_FIRST, "waits, then closes")] {
        let Ok((shared, theirs)) = taaj::channel_create() else {
            eprintln!("ipcbench: no channels");
            return 1;
        };
        if send(to_it, &[kind], &[theirs]).is_err() {
            eprintln!("ipcbench: the shared channel could not be sent");
            return 1;
        }
        match (answered(shared, false), answered(shared, true)) {
            (Some(mut two), Some(mut one)) => {
                let (two_median, two_p99) = spread(&mut two);
                let (median, p99) = spread(&mut one);
                println!("ipcbench: round trip, two programs, init's shape (an answer channel each; the server {server}): send and receive median {two_median} ns, 99% {two_p99} ns; channel_call_reply median {median} ns, 99% {p99} ns");
            }
            _ => println!("ipcbench: the round trips in init's shape failed"),
        }
        let _ = taaj::close(shared);
    }

    // 2. Round trips, to a thread of this program.
    let (Ok((to_thread, thread_requests)), Ok((thread_replies, from_thread))) = (taaj::channel_create(), taaj::channel_create()) else {
        eprintln!("ipcbench: no channels");
        return 1;
    };
    let Ok(thread) = taaj::thread::spawn(move || serve(thread_requests, thread_replies)) else {
        eprintln!("ipcbench: could not start a thread");
        return 1;
    };
    match round_trips(to_thread, from_thread) {
        Some(mut times) => {
            let (median, p99) = spread(&mut times);
            println!("ipcbench: round trip, two threads, 16 bytes: median {median} ns, 99% {p99} ns ({ROUND_TRIPS} times)");
        }
        None => println!("ipcbench: the round trips to the thread failed"),
    }
    let _ = send(to_thread, &[QUIT], &[]);
    thread.join();

    // 3. Bulk data through messages, to the other program.
    let mut message = [0u8; MESSAGE];
    message[0] = BULK;
    let start = taaj::monotonic_ns();
    for _ in 0..BULK_BYTES / MESSAGE {
        if send(to_it, &message, &[]).is_err() {
            eprintln!("ipcbench: a bulk message could not be sent");
            return 1;
        }
    }
    let _ = send(to_it, &[BULK_END], &[]);
    let got = receive_u64(from_it).unwrap_or(0);
    let ns = taaj::monotonic_ns() - start;
    if got != BULK_BYTES as u64 {
        println!("ipcbench: messages: FAILED - {got} bytes arrived of {BULK_BYTES}");
    } else {
        println!("ipcbench: messages, {MESSAGE} bytes: {} MB/s ({} MiB)", megabytes_per_second(got, ns), BULK_BYTES >> 20);
    }

    // 4. Bulk data through a shared memory object: written here, read
    // and summed there - the sum says it all arrived.
    let shared = match taaj::memory_create(SHARED).and_then(|m| Ok((m, taaj::memory_map(m, true)?))) {
        Ok(shared) => shared,
        Err(error) => {
            eprintln!("ipcbench: no shared memory: {error:?}");
            return 1;
        }
    };
    let (memory, base) = shared;
    let lent = taaj::duplicate(memory, abi::rights::READ | abi::rights::TRANSFER);
    let mut ok = lent.is_ok_and(|lent| send(to_it, &[MEMORY], &[lent]).is_ok());
    let mut reply = [0u8; 16];
    ok = ok && taaj::receive(from_it, &mut reply, &mut []).is_ok_and(|(n, _)| &reply[..n] == b"ok");
    let start = taaj::monotonic_ns();
    for round in 0..SHARED_ROUNDS {
        // SAFETY: SHARED bytes, mapped writable above.
        let words = unsafe { core::slice::from_raw_parts_mut(base.cast::<u64>(), (SHARED / 8) as usize) };
        let mut sum = 0u64;
        for (n, word) in words.iter_mut().enumerate() {
            *word = round << 32 | n as u64;
            sum = sum.wrapping_add(*word);
        }
        ok = ok && send(to_it, &[GO], &[]).is_ok() && receive_u64(from_it) == Some(sum);
    }
    let ns = taaj::monotonic_ns() - start;
    if ok {
        let bytes = SHARED * SHARED_ROUNDS;
        println!("ipcbench: shared memory, 1 MiB at a time: {} MB/s ({} MiB), every byte checked", megabytes_per_second(bytes, ns), bytes >> 20);
    } else {
        println!("ipcbench: shared memory: FAILED - the other end did not read what was written");
    }

    // 5. Several clients at once, to a server with one thread and then
    // with four (K73).
    match (pooled(to_it, from_it, 1), pooled(to_it, from_it, 4)) {
        (Some((one, one_ok)), Some((four, four_ok))) => println!(
            "ipcbench: {CLIENTS} clients, {} us of work a request: a server with 1 thread {one} requests/s, with 4 threads {four} requests/s; every reply its own request's, no client served by two threads at once: {}",
            WORK_NS / 1000,
            if one_ok && four_ok { "yes" } else { "NO" }
        ),
        _ => println!("ipcbench: the pool: FAILED"),
    }

    let _ = send(to_it, &[QUIT], &[]);
    let _ = taaj::wait_any(&[process]);
    println!("ipcbench: done in {} ms", (taaj::monotonic_ns() - started) / 1_000_000);
    0
}

/// Calls paced for tracing: so many each tick, so that the trace's rings
/// (a few thousand events a CPU, read ten times a second) keep every
/// event of every one - a round trip is some 20.
const CALLS_A_TICK: usize = 10;
/// For this long.
const CALLS_FOR_NS: u64 = 2_000_000_000;

/// `calls`: channel_calls to the other program, paced, for `trace -c`
/// recording meanwhile; their median, and an empty system call's.
fn paced_calls() -> i64 {
    let (Ok((to_it, its_requests)), Ok((its_replies, from_it))) = (taaj::channel_create(), taaj::channel_create()) else {
        eprintln!("ipcbench: no channels");
        return 1;
    };
    let given = taaj::start::Given { input: Some(its_requests), output: Some(its_replies), ..Default::default() };
    let process = match taaj::start::start("ipcbench", &["serve"], given) {
        Ok(process) => process,
        Err(why) => {
            eprintln!("ipcbench: could not start the other end: {why}");
            return 1;
        }
    };
    let Ok((mine, theirs)) = taaj::channel_create() else {
        eprintln!("ipcbench: no channels");
        return 1;
    };
    if send(to_it, &[CALLS], &[theirs]).is_err() {
        eprintln!("ipcbench: the channel for calls could not be sent");
        return 1;
    }
    if let Err(why) = both_ways(mine) {
        eprintln!("ipcbench: a call and a send with a receive differ: {why}");
        return 1;
    }
    println!("ipcbench: a call and a send with a receive gave the same answers, 0 to 16 bytes, and the same refusals");
    let mut request = [0u8; 16];
    request[0] = ROUND_TRIP;
    let mut reply = [0u8; 16];
    let mut times = Vec::new();
    let start = taaj::monotonic_ns();
    while taaj::monotonic_ns() - start < CALLS_FOR_NS {
        for _ in 0..CALLS_A_TICK {
            let before = taaj::monotonic_ns();
            if taaj::call(mine, &request, &[], &mut reply, &mut [], None).is_err() {
                eprintln!("ipcbench: a call failed");
                return 1;
            }
            times.push(taaj::monotonic_ns() - before);
        }
        taaj::sleep(1);
    }
    let _ = taaj::close(mine);
    let (median, p99) = spread(&mut times);
    println!("ipcbench: calls, {CALLS_A_TICK} a tick: {} round trips, median {median} ns, 99% {p99} ns", times.len());
    // The cost of entering the kernel and leaving it, nothing done there:
    // 100 at a time, as the clock is read by a system call too.
    let mut empty: Vec<u64> = (0..ROUND_TRIPS / 100)
        .map(|_| {
            let before = taaj::monotonic_ns();
            for _ in 0..100 {
                core::hint::black_box(taaj::process_id());
            }
            (taaj::monotonic_ns() - before) / 100
        })
        .collect();
    let (median, p99) = spread(&mut empty);
    println!("ipcbench: an empty system call (process_id), timed from the program: median {median} ns, 99% {p99} ns (100 at a time)");
    match deadline_gone() {
        Ok(()) => println!("ipcbench: with its deadline gone, a ready port gave its key, an empty one and an empty channel timed out"),
        Err(why) => {
            eprintln!("ipcbench: with its deadline gone, {why}");
            return 1;
        }
    }
    // Waits whose deadline is gone (portwait-1): a file service asking
    // "any more requests?" with the deadline now. 100 at a time.
    let (Ok(port), Ok((_, empty_end))) = (taaj::port_create(), taaj::channel_create()) else {
        eprintln!("ipcbench: no port");
        return 1;
    };
    let _ = taaj::port_bind(port, empty_end, 1, abi::wait::READY);
    let mut keys = [0u64; 4];
    let hundred = |wait: &mut dyn FnMut()| {
        let mut times: Vec<u64> = (0..ROUND_TRIPS / 100)
            .map(|_| {
                let before = taaj::monotonic_ns();
                for _ in 0..100 {
                    wait();
                }
                (taaj::monotonic_ns() - before) / 100
            })
            .collect();
        spread(&mut times).0
    };
    let by_port = hundred(&mut || {
        let _ = core::hint::black_box(taaj::port_wait(port, &mut keys, Some(0)));
    });
    let by_object = hundred(&mut || {
        let _ = core::hint::black_box(taaj::object_wait_until(&[empty_end], 0));
    });
    let by_sleep = hundred(&mut || {
        let _ = core::hint::black_box(taaj::sleep_until_ns(0));
    });
    println!("ipcbench: a wait with its deadline gone, nothing ready: port_wait median {by_port} ns, object_wait_until median {by_object} ns, sleep_until median {by_sleep} ns (100 at a time)");
    let _ = taaj::close(port);
    let _ = taaj::close(empty_end);
    let _ = send(to_it, &[QUIT], &[]);
    let _ = taaj::wait_any(&[process]);
    for end in [to_it, from_it] {
        let _ = taaj::close(end);
    }
    0
}

/// Waits with their deadline gone (portwait-1) give what a wait gives:
/// a ready port its key, an empty port and an empty channel a time-out.
fn deadline_gone() -> Result<(), &'static str> {
    let port = taaj::port_create().map_err(|_| "no port")?;
    let (to, end) = taaj::channel_create().map_err(|_| "no channel")?;
    taaj::port_bind(port, end, 7, abi::wait::READY).map_err(|_| "no binding")?;
    let mut keys = [0u64; 4];
    let result = (|| {
        if taaj::port_wait(port, &mut keys, Some(0)) != Ok(None) {
            return Err("an empty port did not time out");
        }
        if taaj::object_wait_until(&[end], 0) != Ok(None) {
            return Err("an empty channel did not time out");
        }
        send(to, b"x", &[]).map_err(|_| "no send")?;
        if taaj::port_wait(port, &mut keys, Some(0)) != Ok(Some(1)) || keys[0] != 7 {
            return Err("a ready port did not give its key");
        }
        if taaj::object_wait_until(&[end], 0) != Ok(Some(0)) {
            return Err("a ready channel was not named");
        }
        Ok(())
    })();
    for handle in [port, to, end] {
        let _ = taaj::close(handle);
    }
    result
}

/// The same requests both ways (K251): by channel_call - the kernel's
/// fast way, its handle looked up once - and by a send and a receive,
/// the general way. The answers must be the same, byte for byte, and so
/// must the refusals: a handle without the right to receive, and one
/// closed.
fn both_ways(channel: Handle) -> Result<(), &'static str> {
    let mut request = [0u8; 16];
    for length in 0..=request.len() {
        for (i, byte) in request.iter_mut().enumerate() {
            *byte = (length * 31 + i * 7) as u8 | 1;
        }
        // (The echo answers what it is sent; an empty request is one.)
        let (mut by_call, mut by_send) = ([0u8; 16], [0u8; 16]);
        let called = taaj::call(channel, &request[..length], &[], &mut by_call, &mut [], None).map_err(|_| "a call failed")?;
        send(channel, &request[..length], &[]).map_err(|_| "a send failed")?;
        let (received, _) = taaj::receive(channel, &mut by_send, &mut []).map_err(|_| "a receive failed")?;
        if called.0 != received || by_call[..called.0] != by_send[..received] || by_call[..called.0] != request[..length] {
            return Err("an answer");
        }
    }
    // Rights still checked: a call needs both, send and receive.
    let send_only = taaj::duplicate(channel, abi::rights::SEND).map_err(|_| "no duplicate")?;
    let mut answer = [0u8; 16];
    let by_call = taaj::call(send_only, b"R", &[], &mut answer, &mut [], None).err();
    let by_receive = taaj::receive(send_only, &mut answer, &mut []).err();
    if by_call.is_none() || by_call != by_receive {
        return Err("a handle without the right to receive");
    }
    let _ = taaj::close(send_only);
    // Closed: refused alike.
    let closed = taaj::duplicate(channel, abi::rights::SEND | abi::rights::RECEIVE).map_err(|_| "no duplicate")?;
    let _ = taaj::close(closed);
    let by_call = taaj::call(closed, b"R", &[], &mut answer, &mut [], None).err();
    let by_send = taaj::send(closed, b"R", &[]).err();
    if by_call.is_none() || by_call != by_send {
        return Err("a closed handle");
    }
    Ok(())
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    match arguments.first().map(alloc::string::String::as_str) {
        Some("all") => all(),
        Some("calls") => paced_calls(),
        Some("serve") => match (taaj::stdin(), taaj::stdout()) {
            (Some(requests), Some(replies)) => {
                serve(requests, replies);
                0
            }
            _ => 2,
        },
        _ => {
            eprintln!("usage: ipcbench all|calls");
            2
        }
    }
}
