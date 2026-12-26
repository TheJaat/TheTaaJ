//! ipcbench: the IPC benchmark (K60) - what a message costs, measured
//! from a program, so that the `ipc` lane's work (K61 `channel_call`,
//! K62 one copy per message) has numbers to be measured against.
//!
//!   with programs ipcbench all      every measurement, then `ways`
//!   with programs ipcbench calls    channel_calls to the other program,
//!                                   a few at a time, for `trace -c` to
//!                                   take apart (K251); and an empty
//!                                   system call's time
//!   with programs ipcbench pool [N] the pools only, N rounds (50),
//!                                   each failure said with what it was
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
/// with a pool of that many (K73), until POOL_END. Two bytes more
/// (k251-port-1): 1 for a pool answering by port_reply_receive
/// (`taaj::pool::serve_answering`), and 1 for no work a request.
const POOL: u8 = b'P';
const POOL_END: u8 = b'X';
/// A channel end comes with it, shared as init's request channel is:
/// each request on it carries the end to answer on (call-reply-1). The
/// server closes that end as soon as it has answered, as init does.
const ANSWERS: u8 = b'A';
/// The same, but each answered end is closed only after the next wait:
/// the wait is the server's next system call (call-reply-1's journal).
const ANSWERS_WAIT_FIRST: u8 = b'W';
/// As ANSWERS, but each request received at once, with no wait first
/// (K251): the server waits in its receive, so a request and the end it
/// carries go straight to it - one copy, none queued.
const ANSWERS_AT_ONCE: u8 = b'D';
/// As CALLS, but each answer sent and the next request waited for in
/// one system call, channel_reply_receive (K251).
const REPLY_RECEIVE: u8 = b'Y';
/// K251's fallbacks: two big requests with a handle, the first received
/// with a buffer for its handles the kernel cannot write, the second
/// with the server's table full - each refused, then taken. Its second
/// byte: 1 if the server waits in its receive first (the message would
/// go straight to it), 0 if it waits for the message to be queued.
const FALLBACKS: u8 = b'F';
/// K251: a big request with a handle to a server waiting in its
/// receive, whose buffer for the handles' numbers another of its
/// threads makes read-only meanwhile. The receive fails, and the handle
/// must not stay behind in the server's table.
const NUMBERS_LOST: u8 = b'N';
/// Register messages (K251, k251-regs-1): a server answering each
/// request with itself by channel_reply_receive_regs (`serve_regs`).
/// Its requests that begin with one of the five below ask for something
/// else (`both_ways_regs`).
const REGS: u8 = b'K';
/// Answered with the request's four words as they came, all 32 bytes:
/// no byte past a message travels.
const REGS_JUNK: u8 = 0xf1;
/// Answered with 100 bytes from memory: too long for registers.
const REGS_BIG: u8 = 0xf2;
/// Answered with a byte and a handle.
const REGS_HANDLE: u8 = 0xf3;
/// Answered by a send, then 20 ms before the next wait: the next request
/// is queued, and taken from the queue into registers.
const REGS_LATE: u8 = 0xf4;
/// Answered "p" by a send; then a receive into a read-only page, waiting
/// first, so that the next request - in registers - is delivered to it
/// and cannot be written: BadAddress, and the request still there for
/// the receive after it (the kernel's put_back). That request answered
/// with itself if so, "x" if not.
const REGS_PUT_BACK: u8 = 0xf5;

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
            Some(REPLY_RECEIVE) if count == 1 => serve_replying(handles[0]),
            Some(ANSWERS_AT_ONCE) if count == 1 => serve_answers_at_once(handles[0]),
            Some(FALLBACKS) if count == 1 && length == 2 => serve_fallbacks(handles[0], message[1] == 1),
            Some(NUMBERS_LOST) if count == 1 => serve_numbers_lost(handles[0]),
            Some(REGS) if count == 1 => serve_regs(handles[0]),
            Some(ANSWERS) if count == 1 => serve_answers(handles[0], false),
            Some(ANSWERS_WAIT_FIRST) if count == 1 => serve_answers(handles[0], true),
            Some(POOL) if (length == 2 || length == 4) && count > 0 => {
                let (answering, no_work) = (length == 4 && message[2] == 1, length == 4 && message[3] == 1);
                pool = serve_pool(&handles[..count], message[1] as usize, answering, if no_work { 0 } else { WORK_NS });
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
/// request is `work_ns` of work, then answered with itself. Counts the
/// times a client was found being served by two threads at once - which
/// a port's keys must never allow. `answering` (K251, k251-port-1): the
/// pool's threads answer, arm the key again and take the next request in
/// one call (`taaj::pool::serve_answering`); otherwise by four (`serve`).
fn serve_pool(clients: &[Handle], threads: usize, answering: bool, work_ns: u64) -> Option<(taaj::pool::Pool, Handle, alloc::sync::Arc<core::sync::atomic::AtomicU64>)> {
    use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    let port = taaj::port_create().ok()?;
    let channels: alloc::sync::Arc<Vec<Handle>> = alloc::sync::Arc::new(clients.to_vec());
    let busy: alloc::sync::Arc<Vec<AtomicBool>> = alloc::sync::Arc::new(clients.iter().map(|_| AtomicBool::new(false)).collect());
    let overlaps = alloc::sync::Arc::new(AtomicU64::new(0));
    for (key, &channel) in clients.iter().enumerate() {
        taaj::port_bind(port, channel, key as u64, abi::wait::READY).ok()?;
    }
    let counted = alloc::sync::Arc::clone(&overlaps);
    let work = move || {
        let until = taaj::monotonic_ns() + work_ns;
        while taaj::monotonic_ns() < until {
            core::hint::spin_loop();
        }
    };
    let pool = if answering {
        taaj::pool::serve_answering(threads, port, 16, move |key, taken, answer| {
            let index = key as usize;
            let Some(&channel) = channels.get(index) else { return taaj::pool::Next::default() };
            if busy[index].swap(true, Ordering::AcqRel) {
                counted.fetch_add(1, Ordering::Relaxed);
            }
            // The request the kernel took, or the key alone: received
            // here, as `serve`'s work does.
            let received = match taken {
                Some((request, handles)) => {
                    for &handle in handles.iter() {
                        let _ = taaj::close(handle);
                    }
                    answer[..request.len()].copy_from_slice(request);
                    Ok(request.len())
                }
                None => taaj::receive(channel, answer, &mut []).map(|(length, _)| length),
            };
            if received.is_ok() {
                work();
            }
            busy[index].store(false, Ordering::Release);
            match received {
                Ok(length) => taaj::pool::Next { answer: Some((channel, length)), rearm: Some((key, channel)) },
                Err(_) => {
                    let _ = taaj::close(channel);
                    taaj::pool::Next::default()
                }
            }
        })
        .ok()?
    } else {
        taaj::pool::serve(threads, port, move |key| {
            let index = key as usize;
            let Some(&channel) = channels.get(index) else { return };
            if busy[index].swap(true, Ordering::AcqRel) {
                counted.fetch_add(1, Ordering::Relaxed);
            }
            let mut message = [0u8; 16];
            let received = taaj::receive(channel, &mut message, &mut []);
            if let Ok((length, _)) = received {
                work();
                let _ = send(channel, &message[..length], &[]);
            }
            busy[index].store(false, Ordering::Release);
            if received.is_ok() {
                let _ = taaj::port_bind(port, channel, key, abi::wait::READY);
            } else {
                let _ = taaj::close(channel);
            }
        })
        .ok()?
    };
    Some((pool, port, overlaps))
}

/// CLIENTS threads of this program, each making POOL_CALLS calls on its
/// own channel to the other program's pool of `threads`: requests a
/// second, and whether every reply was its own request's. `answering`
/// and `no_work`: POOL's two bytes more.
fn pooled(to_it: Handle, from_it: Handle, threads: u8, answering: bool, no_work: bool) -> Option<(u64, bool)> {
    pooled_why(to_it, from_it, threads, answering, no_work).map(|(rate, why)| (rate, why.is_none()))
}

/// `pooled`, saying what went wrong if anything did (reply-match-1): the
/// first client's call that failed or was answered with another
/// request's reply, and the times a client was served by two threads.
fn pooled_why(to_it: Handle, from_it: Handle, threads: u8, answering: bool, no_work: bool) -> Option<(u64, Option<alloc::string::String>)> {
    use alloc::string::String;
    let mut ours = Vec::new();
    let mut theirs = Vec::new();
    for _ in 0..CLIENTS {
        let (mine, other) = taaj::channel_create().ok()?;
        ours.push(mine);
        theirs.push(other);
    }
    send(to_it, &[POOL, threads, answering as u8, no_work as u8], &theirs).ok()?;
    let mut reply = [0u8; 16];
    taaj::receive(from_it, &mut reply, &mut []).ok()?;
    let wrong: alloc::sync::Arc<taaj::sync::Mutex<Option<String>>> = alloc::sync::Arc::new(taaj::sync::Mutex::new(None));
    let start = taaj::monotonic_ns();
    let clients: Vec<_> = ours
        .iter()
        .enumerate()
        .map(|(client, &channel)| {
            let wrong = alloc::sync::Arc::clone(&wrong);
            taaj::thread::spawn(move || {
                let mut request = [0u8; 16];
                let mut reply = [0u8; 16];
                for n in 0..POOL_CALLS as u64 {
                    request[..8].copy_from_slice(&n.to_le_bytes());
                    request[8] = client as u8;
                    let answered = taaj::call_in_memory(channel, &request, &[], &mut reply, &mut [], None);
                    if answered != Ok((16, 0)) || reply != request {
                        // A reply not to this request: the order broken.
                        let got = u64::from_le_bytes(reply[..8].try_into().unwrap_or([0; 8]));
                        let mut first = wrong.lock();
                        if first.is_none() {
                            *first = Some(alloc::format!("client {client} call {n}: {answered:?}, the reply call {got} of client {}", reply[8]));
                        }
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
    let mut why = wrong.lock().take();
    for channel in ours {
        let _ = taaj::close(channel);
    }
    send(to_it, &[POOL_END], &[]).ok()?;
    let overlaps = receive_u64(from_it)?;
    if overlaps != 0 {
        let before = why.map(|w| alloc::format!("{w}; ")).unwrap_or_default();
        why = Some(alloc::format!("{before}{overlaps} times a client served by two threads at once"));
    }
    let requests = (CLIENTS * POOL_CALLS) as u64;
    Some((requests * 1_000_000_000 / ns.max(1), why))
}

/// `pool ROUNDS` (reply-match-1): the pools of 5. and 6. of `all`, each
/// run ROUNDS times, every failure said with what it was - for a rare
/// one, which one boot of `all` would show once in many.
fn pool_rounds(rounds: usize) -> i64 {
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
    // (threads, answering, no work): 5.'s two, then 6.'s four.
    const RUNS: [(u8, bool, bool); 6] = [(1, false, false), (4, false, false), (1, false, true), (1, true, true), (4, false, true), (4, true, true)];
    let mut failed = 0usize;
    let started = taaj::monotonic_ns();
    for round in 0..rounds {
        for (threads, answering, no_work) in RUNS {
            match pooled_why(to_it, from_it, threads, answering, no_work) {
                Some((_, None)) => {}
                Some((_, Some(why))) => {
                    failed += 1;
                    println!("ipcbench: pool round {round}, {threads} threads, {}, {}: NO - {why}", if answering { "port_reply_receive" } else { "plain calls" }, if no_work { "no work" } else { "50 us of work" });
                }
                None => {
                    failed += 1;
                    println!("ipcbench: pool round {round}, {threads} threads: FAILED - the pool could not be set up");
                }
            }
        }
    }
    println!("ipcbench: pool rounds: {rounds} rounds of {} pools, {failed} failed, in {} ms", RUNS.len(), (taaj::monotonic_ns() - started) / 1_000_000);
    let _ = send(to_it, &[QUIT], &[]);
    let _ = taaj::wait_any(&[process]);
    i64::from(failed != 0)
}

/// Answers each request on `channel` with itself, on the same end, until
/// the channel closes.
fn serve_calls(channel: Handle) {
    // Room for a register message (K251): `both_ways_regs` sends 0 to 32.
    let mut message = [0u8; abi::regs::MAX as usize];
    while let Ok((length, _)) = taaj::receive(channel, &mut message, &mut []) {
        let _ = send(channel, &message[..length], &[]);
    }
    let _ = taaj::close(channel);
}

/// REGS' server (K251, register messages): each request answered with
/// itself, in registers, by channel_reply_receive_regs - through the raw
/// call, so that the words are seen as the kernel gave them. A request it
/// cannot take there (BufferTooSmall: longer than 32 bytes, or with
/// handles) taken by a receive, and answered with its length (2 bytes)
/// and handle count. A kernel without register messages: `serve_calls`.
fn serve_regs(channel: Handle) {
    let mut length = abi::regs::NO_ANSWER;
    let mut words = [0u64; abi::regs::WORDS];
    let mut big = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    loop {
        let (made, out) = taaj::syscall6_regs(abi::call::CHANNEL_REPLY_RECEIVE_REGS, [channel, length, words[0], words[1], words[2], words[3]]);
        length = abi::regs::NO_ANSWER;
        match abi::decode(made) {
            Ok(n) => {
                words = [out[1], out[2], out[3], out[4]];
                match (n, words[0] as u8) {
                    (0, _) => length = 0,
                    (_, REGS_JUNK) => length = abi::regs::MAX,
                    (_, REGS_BIG) => {
                        let _ = send(channel, &[REGS_BIG; 100], &[]);
                    }
                    (_, REGS_HANDLE) => {
                        if let Ok((a, b)) = taaj::channel_create() {
                            let _ = send(channel, b"h", &[b]);
                            let _ = taaj::close(a);
                        }
                    }
                    (_, REGS_LATE) => {
                        let mut echo = [0u8; abi::regs::MAX as usize];
                        let n = abi::regs::unpack(&words, n, &mut echo);
                        let _ = send(channel, &echo[..n], &[]);
                        taaj::sleep(2);
                    }
                    (_, REGS_PUT_BACK) => {
                        let _ = send(channel, b"p", &[]);
                        put_back_check(channel);
                    }
                    _ => length = n,
                }
            }
            Err(Error::BufferTooSmall) if out[0] == abi::regs::SENT => {
                let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                let Ok((n, count)) = taaj::receive(channel, &mut big, &mut handles) else { break };
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
                let _ = send(channel, &[n as u8, (n >> 8) as u8, count as u8], &[]);
            }
            Err(Error::UnknownCall) => return serve_calls(channel),
            Err(_) => break,
        }
    }
    let _ = taaj::close(channel);
}

/// REGS_PUT_BACK's receive: into a read-only page, waiting before the
/// request in registers comes - BadAddress; then the request, taken by a
/// plain receive, answered with itself; "x" if either went otherwise.
fn put_back_check(channel: Handle) {
    let Ok(page) = taaj::memory_reserve(4096, true) else { return };
    // SAFETY: the first byte of the page just reserved, writable.
    unsafe { page.write_volatile(0) };
    let _ = taaj::memory_protect(page, 4096, abi::access::READ);
    let got = taaj::syscall5(abi::call::CHANNEL_RECEIVE, channel, page as u64, abi::regs::MAX, 0, 0);
    let mut message = [0u8; abi::regs::MAX as usize];
    let then = taaj::receive_until(channel, &mut message, &mut [], taaj::ticks() + abi::TICKS_PER_SECOND / 5);
    match (abi::decode(got), then) {
        (Err(_), Ok((n, 0))) => {
            let _ = send(channel, &message[..n], &[]);
        }
        _ => {
            let _ = send(channel, b"x", &[]);
        }
    }
    let _ = taaj::memory_unmap(page);
}

/// `serve_calls` with each answer and the next wait one system call
/// (channel_reply_receive, K251). A kernel without it: `serve_calls`.
fn serve_replying(channel: Handle) {
    let mut message = [0u8; 16];
    let mut answer = [0u8; 16];
    let mut length = None;
    loop {
        let (reply_end, answered) = match length {
            Some(n) => (channel, n),
            None => (0, 0),
        };
        answer[..answered].copy_from_slice(&message[..answered]);
        match taaj::reply_receive(channel, reply_end, &answer[..answered], &[], &mut message, &mut [], None) {
            Ok((n, _)) => length = Some(n),
            Err(taaj::CallReplyError { error: Error::UnknownCall, .. }) => return serve_calls(channel),
            Err(_) => break,
        }
    }
    let _ = taaj::close(channel);
}

/// As `serve_answers`, but each request received at once, with no wait
/// first (K251): a request and the end it carries go straight to this
/// server, waiting in its receive.
fn serve_answers_at_once(shared: Handle) {
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut carried = [0u64; 1];
    loop {
        match taaj::receive(shared, &mut message, &mut carried) {
            Ok((length, 1)) => {
                let (answer, n) = answer_for(&message[..length]);
                let _ = send(carried[0], &answer[..n], &[]);
                let _ = taaj::close(carried[0]);
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = taaj::close(shared);
}

/// NUMBERS_LOST's server: what the receive gave, and whether a message
/// was still there after it, sent back on the end the first request
/// carries.
fn serve_numbers_lost(shared: Handle) {
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut carried = [0u64; 1];
    let Ok((_, 1)) = taaj::receive(shared, &mut message, &mut carried) else { return };
    let answer_to = carried[0];
    // One page of this machine's (K161): MEMORY_PROTECT takes whole pages.
    let page_size = taaj::page_size();
    let Ok(page) = taaj::memory_reserve(page_size, true) else { return };
    // SAFETY: the first byte of the page just reserved, writable.
    unsafe { page.write_volatile(0) };
    // Read-only once this thread waits in its receive, then said so.
    let page_at = page as u64;
    let protector = taaj::thread::spawn(move || {
        taaj::sleep(2);
        let _ = taaj::memory_protect(page_at as *mut u8, page_size, abi::access::READ);
        let _ = send(answer_to, b"read-only", &[]);
    });
    let Ok(protector) = protector else { return };
    let got = taaj::syscall5(abi::call::CHANNEL_RECEIVE, shared, message.as_mut_ptr() as u64, message.len() as u64, page_at, 1);
    protector.join();
    // Queued (not sent straight), the message is still here: taken now.
    let left = match taaj::receive_until(shared, &mut message, &mut carried, taaj::ticks() + abi::TICKS_PER_SECOND / 5) {
        Ok((_, 1)) => {
            let _ = taaj::close(carried[0]);
            1u8
        }
        _ => 0,
    };
    let mut report = Vec::new();
    report.extend_from_slice(&got.to_le_bytes());
    report.push(left);
    let _ = send(answer_to, &report, &[]);
    let _ = taaj::close(answer_to);
    let _ = taaj::memory_unmap(page);
    let _ = taaj::close(shared);
}

/// FALLBACKS' server: what each receive gave, sent back on the end the
/// first request carries.
fn serve_fallbacks(shared: Handle, at_once: bool) {
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut carried = [0u64; 1];
    let wait = || {
        if !at_once {
            let _ = taaj::object_wait_until(&[shared], abi::wait::FOREVER);
        }
    };
    let raw_receive = |message: &mut [u8], handles: u64| {
        taaj::syscall5(abi::call::CHANNEL_RECEIVE, shared, message.as_mut_ptr() as u64, message.len() as u64, handles, 1)
    };
    // A buffer for the handles in no page: refused, the message kept.
    wait();
    let bad_buffer = raw_receive(&mut message, 8);
    let Ok((length, 1)) = taaj::receive(shared, &mut message, &mut carried) else { return };
    let answer_to = carried[0];
    let first = answer_for(&message[..length]);
    // The table full: refused, the message kept; taken with room for it.
    let mut fillers = Vec::new();
    while let Ok(filler) = taaj::duplicate(shared, abi::rights::RECEIVE) {
        fillers.push(filler);
    }
    let _ = send(answer_to, b"full", &[]);
    wait();
    let full = raw_receive(&mut message, carried.as_mut_ptr() as u64);
    if let Some(filler) = fillers.pop() {
        let _ = taaj::close(filler);
    }
    let second = taaj::receive(shared, &mut message, &mut carried);
    let mut report = Vec::new();
    report.extend_from_slice(&bad_buffer.to_le_bytes());
    report.extend_from_slice(&full.to_le_bytes());
    report.extend_from_slice(&first.0);
    report.push(first.1 as u8);
    match second {
        Ok((length, 1)) => {
            let _ = taaj::close(carried[0]);
            let (hash, n) = answer_for(&message[..length]);
            report.extend_from_slice(&hash);
            report.push(n as u8);
        }
        _ => report.extend_from_slice(&[0xff; 17]),
    }
    for filler in fillers {
        let _ = taaj::close(filler);
    }
    let _ = send(answer_to, &report, &[]);
    let _ = taaj::close(answer_to);
    let _ = taaj::close(shared);
}

/// Answers each request on `shared` on the channel end it carries, as
/// init answers a start: waited for as init waits (OBJECT_WAIT, then
/// the receive), until `shared` closes. `wait_first`: the answered end
/// is closed after the next wait, not before it. The kernel holds a
/// caller on the server's CPU only until the end of the server's next
/// system call after the answer (K199): a close there lets the caller
/// go to another CPU before the server waits.
fn serve_answers(shared: Handle, wait_first: bool) {
    // Requests of up to a whole message (K251's sizes); answered with
    // their first 16 bytes.
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut carried = [0u64; 1];
    let mut answered: Option<Handle> = None;
    while matches!(taaj::object_wait_until(&[shared], abi::wait::FOREVER), Ok(Some(_))) {
        if let Some(end) = answered.take() {
            let _ = taaj::close(end);
        }
        match taaj::receive(shared, &mut message, &mut carried) {
            Ok((length, 1)) => {
                let (answer, n) = answer_for(&message[..length]);
                let _ = send(carried[0], &answer[..n], &[]);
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

/// The answer the servers of requests with handles give: up to 16 bytes
/// the request itself, longer ones a hash of it and its length - so that
/// every byte of a big request is checked, in 16 bytes (K251). A word at
/// a time, so that hashing 16 KiB costs the server about a microsecond,
/// not the round trip's time many times over.
fn answer_for(request: &[u8]) -> ([u8; 16], usize) {
    let mut answer = [0u8; 16];
    if request.len() <= 16 {
        answer[..request.len()].copy_from_slice(request);
        return (answer, request.len());
    }
    let (words, rest) = request.as_chunks::<8>();
    let hash = words
        .iter()
        .map(|w| u64::from_le_bytes(*w))
        .chain(rest.iter().map(|&b| b as u64))
        .fold(0xcbf2_9ce4_8422_2325u64, |h, w| (h ^ w).wrapping_mul(0x100_0000_01b3).rotate_left(5));
    answer[..8].copy_from_slice(&hash.to_le_bytes());
    answer[8..].copy_from_slice(&(request.len() as u64).to_le_bytes());
    (answer, 16)
}

/// Round trips in init's shape with requests of `size` bytes, each
/// carrying its answer end, answered with 16 bytes (K251's sizes): as
/// channel_call_reply's. Their times in ns.
fn answered_sized(shared: Handle, size: usize, rounds: usize) -> Option<Vec<u64>> {
    let mut request = alloc::vec![0u8; size];
    request[0] = ROUND_TRIP;
    let mut reply = [0u8; 16];
    let mut times = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        let start = taaj::monotonic_ns();
        let (mine, theirs) = taaj::channel_create().ok()?;
        taaj::call_reply(shared, &request, &[theirs], mine, &mut reply, &mut [], None).ok()?;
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
        taaj::call_in_memory(channel, &request, &[], &mut reply, &mut [], None).ok()?;
        times.push(taaj::monotonic_ns() - start);
    }
    Some(times)
}

/// 1b'' (K251, register messages): three ways' round trips of 16 bytes,
/// (median, 99%) each - channel_call_regs to `serve_regs`, channel_call
/// through memory to it, channel_call_regs to `serve_replying`. None: no
/// register messages here.
fn regs_round_trips(to_it: Handle) -> Result<Option<[(u64, u64); 3]>, &'static str> {
    let mut request = [0u8; 16];
    request[0] = ROUND_TRIP;
    let mut reply = [0u8; 16];
    let mut results = [(0, 0); 3];
    for (n, (kind, in_regs)) in [(REGS, true), (REGS, false), (REPLY_RECEIVE, true)].into_iter().enumerate() {
        let (mine, theirs) = taaj::channel_create().map_err(|_| "no channels")?;
        send(to_it, &[kind], &[theirs]).map_err(|_| "the channel could not be sent")?;
        let mut times = Vec::with_capacity(ROUND_TRIPS);
        // The channel closed however the calls end: its server goes back
        // to `serve`, where `all`'s QUIT reaches it.
        let calls = (|| {
            for _ in 0..ROUND_TRIPS {
                let start = taaj::monotonic_ns();
                let got = if in_regs {
                    match taaj::call_regs(mine, &request, &mut reply) {
                        Err(taaj::CallReplyError { error: Error::UnknownCall, .. }) => return Ok(false),
                        got => got.map_err(|_| "a call in registers failed")?,
                    }
                } else {
                    taaj::call_in_memory(mine, &request, &[], &mut reply, &mut [], None).map_err(|_| "a call failed")?.0
                };
                times.push(taaj::monotonic_ns() - start);
                if got != 16 || reply != request {
                    return Err("an answer was not its request");
                }
            }
            Ok(true)
        })();
        let _ = taaj::close(mine);
        if !calls? {
            return Ok(None);
        }
        results[n] = spread(&mut times);
    }
    Ok(Some(results))
}

/// Calls in registers to `serve_regs` and through memory to
/// `serve_replying` - in a second server program - one of each in turn,
/// so that a busy host slows both alike: (median, 99%) of each.
fn interleaved_round_trips(to_it: Handle) -> Result<[(u64, u64); 2], &'static str> {
    let (Ok((to_other, its_requests)), Ok((its_replies, from_other))) = (taaj::channel_create(), taaj::channel_create()) else { return Err("no channels") };
    let given = taaj::start::Given { input: Some(its_requests), output: Some(its_replies), ..Default::default() };
    let other = taaj::start::start("ipcbench", &["serve"], given).map_err(|_| "no second server")?;
    let (regs, theirs) = taaj::channel_create().map_err(|_| "no channels")?;
    send(to_it, &[REGS], &[theirs]).map_err(|_| "the channel could not be sent")?;
    let (memory, theirs) = taaj::channel_create().map_err(|_| "no channels")?;
    send(to_other, &[REPLY_RECEIVE], &[theirs]).map_err(|_| "the channel could not be sent")?;
    let mut request = [0u8; 16];
    request[0] = ROUND_TRIP;
    let mut reply = [0u8; 16];
    let (mut in_regs, mut in_memory) = (Vec::with_capacity(ROUND_TRIPS), Vec::with_capacity(ROUND_TRIPS));
    let mut result = Ok(());
    for _ in 0..ROUND_TRIPS {
        let start = taaj::monotonic_ns();
        let a = taaj::call_regs(regs, &request, &mut reply);
        let middle = taaj::monotonic_ns();
        let b = taaj::call_in_memory(memory, &request, &[], &mut reply, &mut [], None);
        in_regs.push(middle - start);
        in_memory.push(taaj::monotonic_ns() - middle);
        if a != Ok(16) || b != Ok((16, 0)) || reply != request {
            result = Err("an interleaved call failed");
            break;
        }
    }
    for end in [regs, memory] {
        let _ = taaj::close(end);
    }
    let _ = send(to_other, &[QUIT], &[]);
    let _ = taaj::wait_any(&[other]);
    for end in [to_other, from_other] {
        let _ = taaj::close(end);
    }
    result.map(|()| [spread(&mut in_regs), spread(&mut in_memory)])
}

/// K251's register messages, both ways: the same requests, 0 to 32
/// bytes, in registers and through memory, to a server answering in
/// registers and to one answering through memory (`serve_calls`), must
/// get the same answers byte for byte; and the edges - no byte past a
/// message, a request too long, an answer too long or with handles, a
/// request with handles or too long for the server in registers, a
/// queued request taken into registers, a buffer that cannot take one
/// (put back), refusals of a closed and a send-only handle. Ok(false): no
/// register messages in this kernel.
fn both_ways_regs(to_it: Handle) -> Result<bool, &'static str> {
    // The server's channel closed whatever the outcome: a server left
    // serving it would never hear `ways`' QUIT.
    let mut open = None;
    let result = both_ways_regs_on(to_it, &mut open);
    if let Some(channel) = open {
        let _ = taaj::close(channel);
    }
    result
}

fn both_ways_regs_on(to_it: Handle, open: &mut Option<Handle>) -> Result<bool, &'static str> {
    let request_for = |length: usize| -> Vec<u8> { (0..length).map(|i| ((length * 11 + i * 7) as u8 & 0x7f) | 1).collect() };
    let mut reply = [0u8; abi::regs::MAX as usize];
    let lengths = 0..=abi::regs::MAX as usize;
    // The server in registers.
    let (regs, theirs) = taaj::channel_create().map_err(|_| "no channels")?;
    send(to_it, &[REGS], &[theirs]).map_err(|_| "the channel could not be sent")?;
    *open = Some(regs);
    match taaj::call_regs(regs, b"", &mut reply) {
        Err(taaj::CallReplyError { error: Error::UnknownCall, .. }) => return Ok(false),
        Ok(0) => {}
        _ => return Err("an empty request in registers"),
    }
    for length in lengths.clone() {
        let request = request_for(length);
        // Bytes below 0x80: the request never asks for an edge (REGS_*).
        reply.fill(0);
        let in_regs = taaj::call_regs(regs, &request, &mut reply).map_err(|_| "a call in registers failed")?;
        if in_regs != length || reply[..length] != request[..] {
            return Err("registers to registers: not its request");
        }
        reply.fill(0);
        let in_memory = taaj::call_in_memory(regs, &request, &[], &mut reply, &mut [], None).map_err(|_| "a call through memory failed")?;
        if in_memory != (length, 0) || reply[..length] != request[..] {
            return Err("memory to registers: not its request");
        }
        // And taaj::call, which picks registers for itself.
        reply.fill(0);
        let picked = taaj::call(regs, &request, &[], &mut reply, &mut [], None).map_err(|_| "taaj::call failed")?;
        if picked != (length, 0) || reply[..length] != request[..] {
            return Err("taaj::call: not its request");
        }
    }
    // No byte past a message: 3 bytes sent with every other bit set,
    // answered with all 32 bytes as the server got them.
    let full = u64::MAX;
    let (made, out) = taaj::syscall6_regs(abi::call::CHANNEL_CALL_REGS, [regs, 3, (full << 8) | u64::from(REGS_JUNK), full, full, full]);
    if abi::decode(made) != Ok(abi::regs::MAX) || out[0] != abi::regs::SENT || out[1..] != [0x00ff_ff00 | u64::from(REGS_JUNK), 0, 0, 0] {
        return Err("bytes past a message in registers travelled");
    }
    // Too long a request: refused before anything goes.
    let (made, out) = taaj::syscall6_regs(abi::call::CHANNEL_CALL_REGS, [regs, abi::regs::MAX + 1, 1, 2, 3, 4]);
    if abi::decode(made) != Err(Error::InvalidArgument) || out[0] != abi::regs::NOT_SENT {
        return Err("a request of 33 bytes in registers");
    }
    // Too long an answer, and one with a handle: left for a receive.
    let mut big = [0u8; 128];
    let mut handle = [0u64; 1];
    if taaj::call_regs(regs, &[REGS_BIG], &mut reply) != Err(taaj::CallReplyError { error: Error::BufferTooSmall, sent: true })
        || taaj::receive(regs, &mut big, &mut []) != Ok((100, 0))
        || big[..100].iter().any(|&b| b != REGS_BIG)
    {
        return Err("an answer too long for registers");
    }
    if taaj::call_regs(regs, &[REGS_HANDLE], &mut reply) != Err(taaj::CallReplyError { error: Error::BufferTooSmall, sent: true })
        || taaj::receive(regs, &mut big, &mut handle) != Ok((1, 1))
        || big[0] != b'h'
    {
        return Err("an answer with a handle to a call in registers");
    }
    let _ = taaj::close(handle[0]);
    // A request with a handle, and one too long, to the server in
    // registers: it takes them by a receive.
    let (a, b) = taaj::channel_create().map_err(|_| "no channels")?;
    let _ = taaj::close(a);
    let with_handle = taaj::call_in_memory(regs, b"q", &[b], &mut reply, &mut [], None).map_err(|_| "a request with a handle failed")?;
    if with_handle != (3, 0) || reply[..3] != [1, 0, 1] {
        return Err("a request with a handle to a server in registers");
    }
    let long = [7u8; 100];
    let too_long = taaj::call_in_memory(regs, &long, &[], &mut reply, &mut [], None).map_err(|_| "a long request failed")?;
    if too_long != (3, 0) || reply[..3] != [100, 0, 0] {
        return Err("a request too long for a server in registers");
    }
    // Queued first, then taken into registers.
    let late = [REGS_LATE, 1, 3];
    if taaj::call_regs(regs, &late, &mut reply) != Ok(3) || reply[..3] != late {
        return Err("a request answered late");
    }
    if taaj::call_regs(regs, b"queued", &mut reply) != Ok(6) || &reply[..6] != b"queued" {
        return Err("a queued request taken into registers");
    }
    // A request in registers to a buffer that cannot take it: put back.
    if taaj::call_regs(regs, &[REGS_PUT_BACK], &mut reply) != Ok(1) || reply[0] != b'p' {
        return Err("the put-back check");
    }
    taaj::sleep(3);
    if taaj::call_regs(regs, b"after put back", &mut reply) != Ok(14) || &reply[..14] != b"after put back" {
        return Err("a request in registers lost to a buffer that could not take it");
    }
    // Refused alike: a send-only handle, a closed one.
    let send_only = taaj::duplicate(regs, abi::rights::SEND).map_err(|_| "no duplicate")?;
    let by_regs = taaj::call_regs(send_only, b"R", &mut reply).err().map(|e| e.error);
    let by_memory = taaj::call_in_memory(send_only, b"R", &[], &mut reply, &mut [], None).err();
    let _ = taaj::close(send_only);
    if by_regs.is_none() || by_regs != by_memory {
        return Err("a send-only handle");
    }
    let closed = taaj::duplicate(regs, abi::rights::SEND | abi::rights::RECEIVE).map_err(|_| "no duplicate")?;
    let _ = taaj::close(closed);
    let by_regs = taaj::call_regs(closed, b"R", &mut reply).err().map(|e| e.error);
    let by_memory = taaj::call_in_memory(closed, b"R", &[], &mut reply, &mut [], None).err();
    if by_regs.is_none() || by_regs != by_memory {
        return Err("a closed handle");
    }
    let _ = taaj::close(regs);
    *open = None;
    // The server through memory, called in registers.
    let (plain, theirs) = taaj::channel_create().map_err(|_| "no channels")?;
    *open = Some(plain);
    send(to_it, &[CALLS], &[theirs]).map_err(|_| "the channel could not be sent")?;
    for length in lengths {
        let request = request_for(length);
        reply.fill(0);
        let in_regs = taaj::call_regs(plain, &request, &mut reply).map_err(|_| "a call in registers to a server in memory failed")?;
        if in_regs != length || reply[..length] != request[..] {
            return Err("registers to memory: not its request");
        }
    }
    Ok(true)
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

    // 1b'. The same calls, the server answering and waiting in one system
    // call (channel_reply_receive, K251).
    let Ok((mine, theirs)) = taaj::channel_create() else {
        eprintln!("ipcbench: no channels");
        return 1;
    };
    if send(to_it, &[REPLY_RECEIVE], &[theirs]).is_err() {
        eprintln!("ipcbench: the channel for calls could not be sent");
        return 1;
    }
    match calls(mine) {
        Some(mut one) => {
            let (median, p99) = spread(&mut one);
            println!("ipcbench: round trip, two programs, one channel, the server answering with channel_reply_receive: channel_call median {median} ns, 99% {p99} ns");
        }
        None => println!("ipcbench: the round trips on one channel failed"),
    }
    let _ = taaj::close(mine);

    // 1b''. In registers (K251, k251-regs-1): calls in registers to a
    // server answering in registers, calls through memory to it, and calls
    // in registers to a server answering with channel_reply_receive.
    match regs_round_trips(to_it) {
        Ok(Some([(both, both_p99), (to_regs, to_regs_p99), (from_regs, from_regs_p99)])) => println!(
            "ipcbench: round trip in registers, two programs, one channel, 16 bytes: channel_call_regs to a server answering with channel_reply_receive_regs median {both} ns, 99% {both_p99} ns; channel_call to it median {to_regs} ns, 99% {to_regs_p99} ns; channel_call_regs to a server answering with channel_reply_receive median {from_regs} ns, 99% {from_regs_p99} ns"
        ),
        Ok(None) => println!("ipcbench: round trip in registers: no register messages in this kernel"),
        Err(why) => println!("ipcbench: the round trips in registers failed: {why}"),
    }
    match interleaved_round_trips(to_it) {
        Ok([(regs, regs_p99), (memory, memory_p99)]) => println!(
            "ipcbench: round trip, two programs, one channel, 16 bytes, in turn: in registers both ways median {regs} ns, 99% {regs_p99} ns; through memory, the server answering with channel_reply_receive, median {memory} ns, 99% {memory_p99} ns"
        ),
        Err(why) => println!("ipcbench: the round trips in registers failed: {why}"),
    }

    // 1c. In init's shape (call-reply-1): a shared request channel, an
    // answer channel of the caller's own each time - a send and a
    // receive, then one channel_call_reply; with a server that closes
    // the answered end at once, then one that waits first.
    for (kind, server) in [(ANSWERS, "closes, then waits"), (ANSWERS_WAIT_FIRST, "waits, then closes"), (ANSWERS_AT_ONCE, "receives at once, no wait first")] {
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

    // 1d. The same with bigger requests (K251): what one copy instead of
    // two is worth by size, a server waiting first (queued) against one
    // receiving at once (straight to it).
    for size in [1024usize, 4096, abi::MESSAGE_MAX as usize] {
        let mut medians = [0u64; 2];
        for (n, kind) in [ANSWERS, ANSWERS_AT_ONCE].into_iter().enumerate() {
            let Ok((shared, theirs)) = taaj::channel_create() else {
                eprintln!("ipcbench: no channels");
                return 1;
            };
            if send(to_it, &[kind], &[theirs]).is_err() {
                eprintln!("ipcbench: the shared channel could not be sent");
                return 1;
            }
            match answered_sized(shared, size, ROUND_TRIPS / 5) {
                Some(mut times) => medians[n] = spread(&mut times).0,
                None => println!("ipcbench: the round trips in init's shape failed"),
            }
            let _ = taaj::close(shared);
        }
        println!("ipcbench: round trip, two programs, init's shape, {size}-byte requests: channel_call_reply median {} ns, the server waiting first; {} ns, the server receiving at once", medians[0], medians[1]);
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
    match (pooled(to_it, from_it, 1, false, false), pooled(to_it, from_it, 4, false, false)) {
        (Some((one, one_ok)), Some((four, four_ok))) => println!(
            "ipcbench: {CLIENTS} clients, {} us of work a request: a server with 1 thread {one} requests/s, with 4 threads {four} requests/s; every reply its own request's, no client served by two threads at once: {}",
            WORK_NS / 1000,
            if one_ok && four_ok { "yes" } else { "NO" }
        ),
        _ => println!("ipcbench: the pool: FAILED"),
    }

    // 6. The same pool with no work, its threads answering by plain calls
    // (a send, port_bind, port_wait and a receive a request) and by one
    // (port_reply_receive, K251's port form): what the calls cost a
    // service, nothing else measured.
    let runs = [(1, false), (1, true), (4, false), (4, true)].map(|(threads, answering)| pooled(to_it, from_it, threads, answering, true));
    match runs {
        [Some((plain_one, a)), Some((one, b)), Some((plain_four, c)), Some((four, d))] => println!(
            "ipcbench: {CLIENTS} clients, no work: a pool answering by plain calls, 1 thread {plain_one} requests/s, 4 threads {plain_four} requests/s; by port_reply_receive, 1 thread {one} requests/s, 4 threads {four} requests/s; every reply its own request's, no client served by two threads at once: {}",
            if a && b && c && d { "yes" } else { "NO" }
        ),
        _ => println!("ipcbench: the pool answering by port_reply_receive: FAILED"),
    }

    let _ = send(to_it, &[QUIT], &[]);
    let _ = taaj::wait_any(&[process]);

    // 6. K251's two ways compared (`ways`): every answer by
    // channel_reply_receive the same as by a send and a receive. Last,
    // with a server of its own once the one above has quit, so that
    // `all` - what ipcbench-test runs - checks them too; `calls`, which
    // ipcparts-test traces, still never meets them.
    let ways = ways();
    println!("ipcbench: done in {} ms", (taaj::monotonic_ns() - started) / 1_000_000);
    ways
}

/// Calls paced for tracing: so many each tick, so that the trace's rings
/// (a few thousand events a CPU, read ten times a second) keep every
/// event of every one - a round trip is some 20.
const CALLS_A_TICK: usize = 10;
/// For this long.
const CALLS_FOR_NS: u64 = 2_000_000_000;

/// `calls`: channel_calls to the other program, paced, for `trace -c`
/// recording meanwhile; their median, and an empty system call's.
/// `calls replying` (K251): the same calls, the other program answering
/// each and waiting for the next in one system call (channel_reply_receive),
/// so that `trace -c` takes apart a round trip whose two switches both go
/// straight where the kernel switches directly (k251-switch-1); their
/// median alone. Either way no call goes to any other server, before
/// those or after them, while the trace may still run: the round trips
/// `trace -c` takes apart are this server's alone (ipcparts-test checks
/// how each was answered).
fn paced_calls(replying: bool) -> i64 {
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
    if send(to_it, &[if replying { REPLY_RECEIVE } else { CALLS }], &[theirs]).is_err() {
        eprintln!("ipcbench: the channel for calls could not be sent");
        return 1;
    }
    // (The two ways compared once, in `calls`: here the answers' way is
    // the other program's.)
    if !replying {
        if let Err(why) = both_ways(mine) {
            eprintln!("ipcbench: a call and a send with a receive differ: {why}");
            return 1;
        }
        println!("ipcbench: a call and a send with a receive gave the same answers, 0 to 16 bytes, and the same refusals");
    }
    let mut request = [0u8; 16];
    request[0] = ROUND_TRIP;
    let mut reply = [0u8; 16];
    let mut times = Vec::new();
    let start = taaj::monotonic_ns();
    let mut number = 0u64;
    while taaj::monotonic_ns() - start < CALLS_FOR_NS {
        for _ in 0..CALLS_A_TICK {
            // Each request its own, so that an answer to another (one
            // late, or one twice) is seen.
            number += 1;
            request[8..].copy_from_slice(&number.to_le_bytes());
            let before = taaj::monotonic_ns();
            let answered = taaj::call_in_memory(mine, &request, &[], &mut reply, &mut [], None);
            times.push(taaj::monotonic_ns() - before);
            match answered {
                Ok((16, 0)) if reply == request => {}
                Ok(_) => {
                    eprintln!("ipcbench: a call failed: its answer was not its request's");
                    return 1;
                }
                Err(_) => {
                    eprintln!("ipcbench: a call failed");
                    return 1;
                }
            }
        }
        taaj::sleep(1);
    }
    let _ = taaj::close(mine);
    if replying {
        let (median, p99) = spread(&mut times);
        println!("ipcbench: calls answered by channel_reply_receive, {CALLS_A_TICK} a tick: {} round trips, median {median} ns, 99% {p99} ns", times.len());
        let _ = send(to_it, &[QUIT], &[]);
        let _ = taaj::wait_any(&[process]);
        for end in [to_it, from_it] {
            let _ = taaj::close(end);
        }
        return 0;
    }
    // (K251's both ways are `ipcbench ways`, not here: their calls to a
    // server answering with channel_reply_receive would fall inside the
    // trace's span, which must hold only this server's round trips.)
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
        let called = taaj::call_in_memory(channel, &request[..length], &[], &mut by_call, &mut [], None).map_err(|_| "a call failed")?;
        send(channel, &request[..length], &[]).map_err(|_| "a send failed")?;
        let (received, _) = taaj::receive(channel, &mut by_send, &mut []).map_err(|_| "a receive failed")?;
        if called.0 != received || by_call[..called.0] != by_send[..received] || by_call[..called.0] != request[..length] {
            return Err("an answer");
        }
    }
    // Rights still checked: a call needs both, send and receive.
    let send_only = taaj::duplicate(channel, abi::rights::SEND).map_err(|_| "no duplicate")?;
    let mut answer = [0u8; 16];
    let by_call = taaj::call_in_memory(send_only, b"R", &[], &mut answer, &mut [], None).err();
    let by_receive = taaj::receive(send_only, &mut answer, &mut []).err();
    if by_call.is_none() || by_call != by_receive {
        return Err("a handle without the right to receive");
    }
    let _ = taaj::close(send_only);
    // Closed: refused alike.
    let closed = taaj::duplicate(channel, abi::rights::SEND | abi::rights::RECEIVE).map_err(|_| "no duplicate")?;
    let _ = taaj::close(closed);
    let by_call = taaj::call_in_memory(closed, b"R", &[], &mut answer, &mut [], None).err();
    let by_send = taaj::send(closed, b"R", &[]).err();
    if by_call.is_none() || by_call != by_send {
        return Err("a closed handle");
    }
    Ok(())
}

/// `ways`: K251's both ways (below), against a server of its own - run
/// on its own, so that its calls to a server answering with
/// channel_reply_receive are never inside a trace of `calls`.
fn ways() -> i64 {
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
    let regs = match both_ways_regs(to_it) {
        Ok(true) => {
            println!("ipcbench: register messages gave the same answers as messages in memory, 0 to 32 bytes, to a server in registers and to one in memory, and the same refusals; nothing past a message, answers and requests too long or with handles left for a receive, a queued request and one put back taken");
            0
        }
        Ok(false) => {
            println!("ipcbench: no register messages in this kernel");
            0
        }
        Err(why) => {
            eprintln!("ipcbench: the two ways differ: register messages: {why}");
            1
        }
    };
    let status = match both_ways_k251(to_it) {
        Ok(true) => {
            println!("ipcbench: a request with a handle to a server waiting in its receive and to one not yet, and an answer by channel_reply_receive and by a send and a receive, gave the same answers, 0 to 16 bytes and 4095 to 16384, and the same refusals, a cycle through another channel and a receiver that cannot take the handles among them");
            0
        }
        Ok(false) => {
            println!("ipcbench: a request with a handle to a server waiting in its receive and to one not yet gave the same answers and refusals; no channel_reply_receive in this kernel");
            0
        }
        Err(why) => {
            eprintln!("ipcbench: the two ways differ: {why}");
            1
        }
    };
    let _ = send(to_it, &[QUIT], &[]);
    let _ = taaj::wait_any(&[process]);
    for end in [to_it, from_it] {
        let _ = taaj::close(end);
    }
    status.max(regs)
}

/// K251's both ways: (1) the same requests, each carrying the end its
/// answer comes on, to a server waiting in its receive - so they go
/// straight to it, one copy - and to one that waits first, so they are
/// queued; (2) calls to a server answering with channel_reply_receive
/// and to one answering with a send and a receive. The answers must be
/// the same byte for byte, and so must the refusals. The other program
/// serves one channel at a time, so each way is run in turn. Ok(false):
/// the kernel has no channel_reply_receive (its part not checked).
fn both_ways_k251(to_it: Handle) -> Result<bool, &'static str> {
    type Answers = Vec<(usize, [u8; 16])>;
    let request_for = |length: usize| -> Vec<u8> { (0..length).map(|i| (length * 13 + i * 5) as u8 | 2).collect() };
    // 0 to 16 bytes, and big ones (each answered with its hash): a
    // message with handles goes straight to a waiting receiver only from
    // the kernel's DIRECT_CARRYING_MIN (4 KiB) up.
    let lengths: Vec<usize> = (0..=16).chain([4095, 4096, 9000, abi::MESSAGE_MAX as usize]).collect();
    // (1) Handles to a receiver waiting and to one not yet: the answers,
    // and the refusals of a handle that may not travel (no TRANSFER), a
    // handle twice and the channel's own end sent through it.
    let with_handles = |kind: u8| -> Result<(Answers, [Option<Error>; 4]), &'static str> {
        let (shared, theirs) = taaj::channel_create().map_err(|_| "no channels")?;
        send(to_it, &[kind], &[theirs]).map_err(|_| "the shared channel could not be sent")?;
        let mut answers = Vec::new();
        for &length in &lengths {
            let request = request_for(length);
            let mut answer = [0u8; 16];
            let (mine, theirs) = taaj::channel_create().map_err(|_| "no channels")?;
            let got = taaj::call_reply(shared, &request, &[theirs], mine, &mut answer, &mut [], None).map_err(|_| "a request with a handle failed")?;
            answers.push((got.0, answer));
            let _ = taaj::close(mine);
        }
        let (a, b) = taaj::channel_create().map_err(|_| "no channels")?;
        let fixed = taaj::duplicate(a, abi::rights::SEND).map_err(|_| "no duplicate")?;
        let own = taaj::duplicate(shared, abi::rights::SEND | abi::rights::TRANSFER).map_err(|_| "no duplicate")?;
        // Big, so that a server waiting would be sent them straight.
        let big = request_for(abi::MESSAGE_MAX as usize);
        // A cycle through another channel (K66): an end of this one in
        // the other's inbox, then an end of the other sent through this.
        let (y0, y1) = taaj::channel_create().map_err(|_| "no channels")?;
        let inside = taaj::duplicate(shared, abi::rights::SEND | abi::rights::TRANSFER).map_err(|_| "no duplicate")?;
        send(y0, b"", &[inside]).map_err(|_| "an end could not be put in another channel")?;
        let refusals = [
            taaj::send(shared, &big, &[fixed]).err(),
            taaj::send(shared, &big, &[b, b]).err(),
            taaj::send(shared, &big, &[own]).err(),
            taaj::send(shared, &big, &[y1]).err(),
        ];
        // Each refused handle still the sender's: closed now, as its own.
        if [fixed, b, own, y1].iter().any(|&h| taaj::close(h).is_err()) {
            return Err("a refused handle was not still the sender's");
        }
        let _ = taaj::close(y0);
        for handle in [a, shared] {
            let _ = taaj::close(handle);
        }
        Ok((answers, refusals))
    };
    let (at_once, at_once_refused) = with_handles(ANSWERS_AT_ONCE)?;
    let (queued, queued_refused) = with_handles(ANSWERS)?;
    if at_once != queued || lengths.iter().zip(&at_once).any(|(&n, got)| (got.1, got.0) != answer_for(&request_for(n))) {
        return Err("an answer to a request with a handle");
    }
    if at_once_refused != queued_refused || at_once_refused != [Some(Error::AccessDenied), Some(Error::InvalidArgument), Some(Error::InvalidArgument), Some(Error::InvalidArgument)] {
        eprintln!("ipcbench: refused {at_once_refused:?} and {queued_refused:?}");
        return Err("a refusal of a request with a handle");
    }

    // (1b) The fallbacks: a receiver that cannot take a message's handles
    // gets the same refusal, and then the same message, either way.
    let fallbacks = |at_once: bool| -> Result<Vec<u8>, &'static str> {
        let (shared, theirs) = taaj::channel_create().map_err(|_| "no channels")?;
        send(to_it, &[FALLBACKS, at_once as u8], &[theirs]).map_err(|_| "the shared channel could not be sent")?;
        let (mine, answer_end) = taaj::channel_create().map_err(|_| "no channels")?;
        // Time for the server to be waiting in its receive.
        let settle = || {
            if at_once {
                taaj::sleep(2);
            }
        };
        settle();
        send(shared, &request_for(9000), &[answer_end]).map_err(|_| "the first request failed")?;
        let mut report = [0u8; 64];
        // A deadline, so that a server that never got a request fails the
        // test, not hangs it.
        let by = || taaj::ticks() + 30 * abi::TICKS_PER_SECOND;
        let Ok((4, 0)) = taaj::receive_until(mine, &mut report, &mut [], by()) else { return Err("no word that the table is full") };
        settle();
        let (x, y) = taaj::channel_create().map_err(|_| "no channels")?;
        send(shared, &request_for(abi::MESSAGE_MAX as usize), &[y]).map_err(|_| "the second request failed")?;
        let got = taaj::receive_until(mine, &mut report, &mut [], by()).map_err(|_| "no report from the server")?;
        for handle in [x, mine, shared] {
            let _ = taaj::close(handle);
        }
        Ok(report[..got.0].to_vec())
    };
    let straight = fallbacks(true)?;
    let queued_way = fallbacks(false)?;
    let mut expected = Vec::new();
    expected.extend_from_slice(&abi::encode(Err(Error::BadAddress)).to_le_bytes());
    expected.extend_from_slice(&abi::encode(Err(Error::TooManyHandles)).to_le_bytes());
    for length in [9000, abi::MESSAGE_MAX as usize] {
        let (hash, n) = answer_for(&request_for(length));
        expected.extend_from_slice(&hash);
        expected.push(n as u8);
    }
    if straight != queued_way || straight != expected {
        eprintln!("ipcbench: fallbacks {straight:?} and {queued_way:?}, not {expected:?}");
        return Err("a receiver that could not take a message's handles");
    }

    // (1c) A receiver's buffer for the numbers made read-only while it
    // waits: the receive fails, and the handle sent is not left in its
    // table under a number it never learns - closed, so its peer sees it
    // gone.
    let (shared, theirs) = taaj::channel_create().map_err(|_| "no channels")?;
    send(to_it, &[NUMBERS_LOST], &[theirs]).map_err(|_| "the shared channel could not be sent")?;
    let (mine, answer_end) = taaj::channel_create().map_err(|_| "no channels")?;
    send(shared, b"a", &[answer_end]).map_err(|_| "the first request failed")?;
    let by = || taaj::ticks() + 30 * abi::TICKS_PER_SECOND;
    let mut report = [0u8; 16];
    let Ok((9, 0)) = taaj::receive_until(mine, &mut report, &mut [], by()) else { return Err("no word that the buffer is read-only") };
    let (x, y) = taaj::channel_create().map_err(|_| "no channels")?;
    send(shared, &request_for(abi::MESSAGE_MAX as usize), &[y]).map_err(|_| "the request failed")?;
    let Ok((9, 0)) = taaj::receive_until(mine, &mut report, &mut [], by()) else { return Err("no report from the server") };
    let got = u64::from_le_bytes(report[..8].try_into().unwrap_or([0; 8]));
    let gone = taaj::receive_until(x, &mut report, &mut [], taaj::ticks() + 5 * abi::TICKS_PER_SECOND).err();
    for handle in [x, mine, shared] {
        let _ = taaj::close(handle);
    }
    if abi::decode(got).is_ok() || gone != Some(Error::PeerClosed) {
        eprintln!("ipcbench: a read-only buffer for the numbers: {:?}, a message left {}, the handle's peer {gone:?}", abi::decode(got), report[8]);
        return Err("a handle left behind in a receiver's table");
    }
    println!("ipcbench: a read-only buffer for the numbers: {:?}, {}", abi::decode(got), if report[8] == 1 { "queued" } else { "sent straight" });

    // (2) channel_reply_receive against a send and a receive.
    let calls_to = |kind: u8| -> Result<Answers, &'static str> {
        let (mine, theirs) = taaj::channel_create().map_err(|_| "no channels")?;
        send(to_it, &[kind], &[theirs]).map_err(|_| "the channel for calls could not be sent")?;
        let mut answers = Vec::new();
        for length in 0..=16 {
            let request = request_for(length);
            let mut answer = [0u8; 16];
            let got = taaj::call_in_memory(mine, &request, &[], &mut answer, &mut [], None).map_err(|_| "a call failed")?;
            answers.push((got.0, answer));
        }
        let _ = taaj::close(mine);
        Ok(answers)
    };
    // Its refusals, each as its send's or its receive's: a receive end
    // without RECEIVE (nothing to send first), an answer end closed, an
    // answer end without SEND - nothing received after either.
    let (end, far) = taaj::channel_create().map_err(|_| "no channels")?;
    let mut answer = [0u8; 16];
    let send_only = taaj::duplicate(end, abi::rights::SEND).map_err(|_| "no duplicate")?;
    let by_new = taaj::reply_receive(send_only, 0, &[], &[], &mut answer, &mut [], None).err();
    if by_new.is_some_and(|e| e.error == Error::UnknownCall) {
        for handle in [send_only, end, far] {
            let _ = taaj::close(handle);
        }
        return Ok(false);
    }
    let by_old = taaj::receive(send_only, &mut answer, &mut []).err();
    if by_old.is_none() || by_new.map(|e| (e.error, e.sent)) != by_old.map(|e| (e, true)) {
        return Err("a receive end without RECEIVE");
    }
    let closed = taaj::duplicate(end, abi::rights::SEND | abi::rights::RECEIVE).map_err(|_| "no duplicate")?;
    let _ = taaj::close(closed);
    let receive_only = taaj::duplicate(end, abi::rights::RECEIVE).map_err(|_| "no duplicate")?;
    for (what, reply_end) in [("a closed answer end", closed), ("an answer end without SEND", receive_only)] {
        let by_new = taaj::reply_receive(end, reply_end, b"R", &[], &mut answer, &mut [], None).err();
        let by_old = taaj::send(reply_end, b"R", &[]).err();
        if by_old.is_none() || by_new.map(|e| (e.error, e.sent)) != by_old.map(|e| (e, false)) {
            eprintln!("ipcbench: {what}: {by_new:?} and {by_old:?}");
            return Err("a refused answer");
        }
    }
    for handle in [send_only, receive_only, end, far] {
        let _ = taaj::close(handle);
    }
    let by_new = calls_to(REPLY_RECEIVE)?;
    let by_old = calls_to(CALLS)?;
    if by_new != by_old || (0..=16).any(|n| by_new[n].0 != n || by_new[n].1[..n] != request_for(n)[..]) {
        return Err("an answer by channel_reply_receive");
    }
    Ok(true)
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    match arguments.first().map(alloc::string::String::as_str) {
        Some("all") => all(),
        Some("calls") => paced_calls(arguments.get(1).is_some_and(|word| word == "replying")),
        Some("ways") => ways(),
        Some("pool") => pool_rounds(arguments.get(1).and_then(|n| n.parse().ok()).unwrap_or(50)),
        Some("serve") => match (taaj::stdin(), taaj::stdout()) {
            (Some(requests), Some(replies)) => {
                serve(requests, replies);
                0
            }
            _ => 2,
        },
        _ => {
            eprintln!("usage: ipcbench all|calls [replying]|ways|pool [ROUNDS]");
            2
        }
    }
}
