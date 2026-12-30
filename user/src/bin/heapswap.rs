//! heapswap: a test and a measure of a heap made of swap (K208).
//!
//!   heapswap touch MIB [reserve]   a block of MIB MiB, every page of it
//!                                  touched once: the cost a page, and
//!                                  what was counted against the program
//!   heapswap malloc ROUNDS [reserve]
//!                                  many blocks of many sizes made and
//!                                  given back: the cost of each
//!   heapswap pressure MIB          MIB MiB of heap in 1 MiB blocks,
//!                                  each page written and read back - on
//!                                  a machine with less free, the kernel
//!                                  sends pages to swapd as it goes
//!   heapswap hostile               swapd asked what a program set on
//!                                  harming it might ask (k208-1's
//!                                  review): it must answer each, end
//!                                  only that program's sessions, and
//!                                  keep serving everyone else
//!   heapswap deaf                  the heap's session asked of a "swapd"
//!                                  that never answers: the heap waits
//!                                  ANSWER_WAIT (10 s), not for ever,
//!                                  then takes reserved memory
//!   heapswap survive               an 8 MiB block written; then, after
//!                                  SECONDS (10) in which swapd is
//!                                  ended (`service kill swapd`), another
//!                                  8 MiB block - from the swapd started
//!                                  again - and the first read back
//!   heapswap zero                  a swap object made with ZERO, this
//!                                  program its pager: its pages the
//!                                  kernel's zeros, never asked of the
//!                                  pager; read first, the shared zero
//!                                  page, not counted (K92); written,
//!                                  counted, and seen by a thread that
//!                                  read them first through a second
//!                                  mapping; given back by
//!                                  MEMORY_DISCARD (k208-zero-1)
//!   heapswap two                 the same with two processes (K92,
//!                                  k92-two-1): a ZERO object shared with
//!                                  a second process (`heapswap two-b`,
//!                                  started by this one: run it as `with
//!                                  programs heapswap two`), read first,
//!                                  written by each, privately by the
//!                                  second, discarded by each - both
//!                                  processes' counts exact at every step
//!   heapswap limit                 a swap object's pages touched past
//!                                  this program's limit: it is ended
//!                                  "out of memory", not left waiting
//!                                  (supply-limit-1)
//!   heapswap thrash                hibernate's livelock (batch1-hib-fix,
//!                                  mem-fast-3): a 1 MiB block of heap
//!                                  touched over and over while memory
//!                                  nobody can take (plain objects,
//!                                  counted against this program) holds
//!                                  the machine at the swap level - this
//!                                  program's pages then go in turn, and
//!                                  its heap may be the only swap there
//!                                  is. Its pages, taken and asked for
//!                                  again at once, must stay: the rounds
//!                                  under pressure cost what they cost
//!                                  before it, not a STORE and a FILL a
//!                                  page each
//!
//! Each turns the heap's switch on (`taaj::heap_from_swap`) unless
//! `reserve` is said, and says how many of its regions were swap pieces.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use taaj::println;

taaj::program!(main);

fn regions() -> alloc::string::String {
    let (swap, reserved, _) = taaj::heap_regions();
    alloc::format!("{swap} swap pieces, {reserved} reserved regions")
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let word = |n: usize| arguments.get(n).map(|text| text.as_str());
    let number = |n: usize, or: u64| word(n).and_then(|text| text.parse().ok()).unwrap_or(or);
    let reserve = arguments.iter().any(|text| text == "reserve");
    taaj::heap_from_swap(!reserve);
    let how = if reserve { "reserve" } else { "swap" };
    match word(0) {
        Some("touch") => touch(number(1, 64), how),
        Some("malloc") => malloc(number(1, 200_000), how),
        Some("pressure") => pressure(number(1, 160)),
        Some("survive") => survive(number(1, 10)),
        Some("hostile") => hostile(),
        Some("deaf") => deaf(),
        Some("zero") => zero(),
        Some("two") => two(),
        Some("two-b") => two_b(),
        Some("limit") => limit(),
        Some("thrash") => thrash(),
        _ => {
            println!("usage: heapswap touch MIB [reserve] | malloc ROUNDS [reserve] | pressure MIB | survive [SECONDS] | hostile | deaf | zero | two | limit | thrash");
            2
        }
    }
}

/// `heapswap thrash` (see the top of this file): the 1 MiB block's
/// rounds timed before memory is held and under pressure.
fn thrash() -> i64 {
    const ROUNDS: u64 = 3000;
    /// A round under pressure may cost this many times one before it, at
    /// most - and never less than THRASH_FLOOR_NS a page: a STORE and a
    /// FILL a page cost tens of microseconds.
    const SLOWER: u64 = 8;
    const THRASH_FLOOR_NS: u64 = 2_000;
    let page = taaj::page_size() as usize;
    let bytes = 1usize << 20;
    let pages = (bytes / page) as u64;
    let mut block: Vec<u8> = Vec::with_capacity(bytes);
    let base = block.as_mut_ptr();
    // Rounds of the block, timed: ns a page. With `held`, a MiB more of
    // memory nobody can take before any round that finds memory not
    // short (`pressure` not ready): it stays at the swap level, as
    // hibernate's image held it. How many rounds found it short, and the
    // slowest round's ns a page.
    let rounds = |count: u64, held: Option<&mut Vec<(taaj::Handle, *mut u8)>>, pressure: taaj::Handle| -> (u64, u64, u64) {
        let mut held = held;
        let mut short = 0;
        let mut took = 0;
        let mut slowest = 0;
        for round in 0..count {
            if let Some(held) = held.as_deref_mut() {
                if taaj::poll(&[pressure]).ok().flatten().is_some() {
                    short += 1;
                } else if held.len() < HELD_MAX {
                    if let Some(piece) = hold_mib(page) {
                        held.push(piece);
                    }
                }
            }
            let started = taaj::monotonic_ns();
            for at in (0..bytes).step_by(page) {
                // SAFETY: inside the block's capacity, which is ours.
                unsafe { base.add(at).write_volatile((round as u8) | 1) };
            }
            let round_took = taaj::monotonic_ns() - started;
            took += round_took;
            slowest = slowest.max(round_took / pages);
            // A system call each round: reclaim runs on its way back
            // while memory is short.
            taaj::yield_now();
        }
        (took / (count * pages), short, slowest)
    };
    let Ok(pressure) = taaj::memory_pressure() else {
        println!("heapswap: thrash: no pressure handle");
        return 1;
    };
    let (before, _, _) = rounds(ROUNDS, None, pressure);
    // Memory nobody can take, a MiB at a time, until it is short.
    let mut held = Vec::new();
    while taaj::poll(&[pressure]).ok().flatten().is_none() && held.len() < HELD_MAX {
        let Some(piece) = hold_mib(page) else { break };
        held.push(piece);
    }
    // Its pages taken in turn now, and asked for again at once.
    let (warm, _, warm_slowest) = rounds(ROUNDS / 10, Some(&mut held), pressure);
    let (under, short, _) = rounds(ROUNDS, Some(&mut held), pressure);
    for &(memory, address) in &held {
        let _ = taaj::memory_unmap(address);
        let _ = taaj::close(memory);
    }
    let _ = taaj::close(pressure);
    drop(block);
    let limit = (before * SLOWER).max(THRASH_FLOOR_NS);
    // Short for nine rounds in ten at least, and its pages taken at first
    // - one of the first rounds slower than the limit: some of its pages
    // taken and asked for again (the review: their average is not, when
    // only the first few rounds pay) - or the test did not test.
    let tested = short * 10 >= ROUNDS * 9 && warm_slowest > limit;
    let kept = under <= limit;
    println!(
        "heapswap: thrash: {} MiB held, memory short in {short} of {ROUNDS} rounds; {pages} pages a round, {before} ns a page before, {warm} the first rounds under pressure (the slowest {warm_slowest}), {under} after them (at most {limit}): {}",
        held.len(),
        if !tested { "NOT TESTED" } else if kept { "its pages kept" } else { "THRASHED" }
    );
    i64::from(!tested || !kept)
}

/// The most MiB `heapswap thrash` holds.
const HELD_MAX: usize = 4096;

/// A MiB of memory nobody can take: a plain object, mapped and every
/// page written. None if none can be had.
fn hold_mib(page: usize) -> Option<(taaj::Handle, *mut u8)> {
    let memory = taaj::memory_create(1 << 20).ok()?;
    let Ok(address) = taaj::memory_map(memory, true) else {
        let _ = taaj::close(memory);
        return None;
    };
    for at in (0..1usize << 20).step_by(page) {
        // SAFETY: the object's 1 MiB, mapped writable just now.
        unsafe { address.add(at).write_volatile(1) };
    }
    Some((memory, address))
}

/// One block of `mib` MiB, each page written once, timed.
fn touch(mib: u64, how: &str) -> i64 {
    let page = taaj::page_size() as usize;
    let bytes = (mib << 20) as usize;
    let before = taaj::memory_used();
    let mut block: Vec<u8> = Vec::with_capacity(bytes);
    let base = block.as_mut_ptr();
    let started = taaj::monotonic_ns();
    for at in (0..bytes).step_by(page) {
        // SAFETY: inside the block's capacity, which is ours.
        unsafe { base.add(at).write_volatile(at as u8 | 1) };
    }
    let took = taaj::monotonic_ns() - started;
    let used = taaj::memory_used() - before;
    let mut wrong = 0;
    for at in (0..bytes).step_by(page) {
        // SAFETY: as above, written just now.
        if unsafe { base.add(at).read_volatile() } != at as u8 | 1 {
            wrong += 1;
        }
    }
    let pages = (bytes / page) as u64;
    println!(
        "heapswap: touch ({how}): {pages} pages, {} ns a page; {} MiB more counted against heapswap; {}; {}",
        took / pages,
        used >> 20,
        regions(),
        if wrong == 0 { "every page as written".into() } else { alloc::format!("{wrong} pages WRONG") }
    );
    drop(block);
    i64::from(wrong != 0)
}

/// `rounds` blocks of sizes from 16 bytes to 64 KiB made, filled a
/// little, and given back, 4096 alive at a time.
fn malloc(rounds: u64, how: &str) -> i64 {
    let mut alive: Vec<Option<Box<[u8]>>> = Vec::new();
    alive.resize_with(4096, || None);
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut wrong = 0u64;
    let started = taaj::monotonic_ns();
    for round in 0..rounds {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let slot = (seed % 4096) as usize;
        // Mostly small, now and then big: 16 B to 64 KiB.
        let size = if seed >> 60 == 0 { 4096 + (seed >> 20) as usize % (60 << 10) } else { 16 + (seed >> 20) as usize % 1024 };
        if let Some(old) = alive[slot].take() {
            if old[0] != old.len() as u8 || old[old.len() - 1] != (old.len() >> 8) as u8 {
                wrong += 1;
            }
        }
        let mut block = alloc::vec![0u8; size].into_boxed_slice();
        block[0] = size as u8;
        block[size - 1] = (size >> 8) as u8;
        alive[slot] = Some(block);
        let _ = round;
    }
    let took = taaj::monotonic_ns() - started;
    println!(
        "heapswap: malloc ({how}): {rounds} blocks made and given back, {} ns each; {}; {}",
        took / rounds.max(1),
        regions(),
        if wrong == 0 { "every block as written".into() } else { alloc::format!("{wrong} blocks WRONG") }
    );
    i64::from(wrong != 0)
}

/// `mib` MiB of heap in 1 MiB blocks: every page given its own words,
/// then every page read back.
fn pressure(mib: u64) -> i64 {
    let page = taaj::page_size() as usize;
    let words = page / 8;
    let mut blocks: Vec<Vec<u64>> = Vec::new();
    let mut n = 0u64;
    for _ in 0..mib {
        let mut block: Vec<u64> = Vec::with_capacity((1 << 20) / 8);
        for _ in 0..(1 << 20) / page {
            let at = block.len();
            block.resize(at + words, 0);
            block[at] = n;
            block[at + words / 2] = n ^ 0x4845_4150_4845_4150;
            n += 1;
        }
        blocks.push(block);
    }
    let started = taaj::ticks();
    let mut wrong = 0u64;
    let mut n = 0u64;
    for block in &blocks {
        for at in (0..block.len()).step_by(words) {
            if block[at] != n || block[at + words / 2] != n ^ 0x4845_4150_4845_4150 {
                wrong += 1;
            }
            n += 1;
        }
    }
    println!(
        "heapswap: pressure: {mib} MiB of heap: {n} pages written and read back in {} ticks; {}; {}",
        taaj::ticks() - started,
        regions(),
        if wrong == 0 { "every page as written".into() } else { alloc::format!("{wrong} pages WRONG") }
    );
    i64::from(wrong != 0)
}

/// A block written, swapd ended meanwhile (by the test), and the heap
/// still growing - from a new session with the swapd started again -
/// and the first block still as written: its pages are in memory, held
/// by heapswap's own mapping of its piece.
fn survive(seconds: u64) -> i64 {
    const BYTES: usize = 8 << 20;
    let page = taaj::page_size() as usize;
    let fill = |block: &mut Vec<u8>, mark: u8| {
        block.resize(BYTES, 0);
        for at in (0..BYTES).step_by(page) {
            block[at] = mark ^ (at / page) as u8;
        }
    };
    let check = |block: &Vec<u8>, mark: u8| (0..BYTES).step_by(page).filter(|&at| block[at] != mark ^ (at / page) as u8).count();
    let mut first: Vec<u8> = Vec::with_capacity(BYTES);
    fill(&mut first, 0x5a);
    println!("heapswap: survive: the first block written ({}); waiting {seconds} s", regions());
    let until = taaj::monotonic_ns() + seconds * 1_000_000_000;
    while taaj::monotonic_ns() < until {
        taaj::sleep(10);
    }
    let mut second: Vec<u8> = Vec::with_capacity(BYTES);
    fill(&mut second, 0xa5);
    let wrong = check(&first, 0x5a) + check(&second, 0xa5);
    let (_, _, sessions) = taaj::heap_regions();
    println!(
        "heapswap: survive: a second block after the wait; {sessions} sessions; {}; {}",
        regions(),
        if wrong == 0 { "every page as written".into() } else { alloc::format!("{wrong} pages WRONG") }
    );
    i64::from(wrong != 0)
}

/// A channel to swapd's "swap", or None.
fn swapd() -> Option<taaj::Handle> {
    taaj::services()?.lookup(protocols::swap::NAME).ok()
}

/// The status of a `Given` on `answer` within three seconds, and the
/// handle with it; None if none came (or it closed).
fn answered(answer: taaj::Handle) -> Option<(u8, Option<taaj::Handle>)> {
    let mut reply = [0u8; 8];
    let mut handles = [0u64; 1];
    let got = taaj::receive_until(answer, &mut reply, &mut handles, taaj::ticks() + 300);
    let _ = taaj::close(answer);
    let (n, count) = got.ok()?;
    let given = protocols::swap::Given::decode(&reply[..n])?;
    Some((given.status, (count == 1).then_some(handles[0])))
}

/// The status of a `Kept` on `answer` (swap 2) within three seconds,
/// and its two handles; None if none came (or it closed).
fn answered_kept(answer: taaj::Handle) -> Option<(u8, Option<(taaj::Handle, taaj::Handle)>)> {
    let mut reply = [0u8; 8];
    let mut handles = [0u64; 2];
    let got = taaj::receive_until(answer, &mut reply, &mut handles, taaj::ticks() + 300);
    let _ = taaj::close(answer);
    let (n, count) = got.ok()?;
    let kept = protocols::swap::Kept::decode(&reply[..n])?;
    Some((kept.status, (count == 2).then_some((handles[0], handles[1]))))
}

/// Sends `message` with an answer channel first and `more` after it on
/// `to`: the answer's end, or None if it could not be sent.
fn ask(to: taaj::Handle, message: &[u8], more: &[taaj::Handle]) -> Option<taaj::Handle> {
    let (answer, theirs) = taaj::channel_create().ok()?;
    let mut handles = alloc::vec![theirs];
    handles.extend_from_slice(more);
    if taaj::send(to, message, &handles).is_err() {
        let _ = taaj::close(answer);
        return None;
    }
    Some(answer)
}

/// Whether swapd answers a Ping now.
fn alive(service: taaj::Handle) -> bool {
    let mut out = [0u8; 4];
    let length = protocols::swap::Ping.encode(&mut out).unwrap_or(0);
    ask(service, &out[..length], &[]).and_then(answered).is_some_and(|(status, _)| status == 0)
}

/// A session (HeapSession, swap 2): (its sending end, the pager
/// channel's sending end) - both made by swapd.
fn session(service: taaj::Handle) -> Option<(taaj::Handle, taaj::Handle)> {
    let mut out = [0u8; 4];
    let length = protocols::swap::HeapSession.encode(&mut out)?;
    match ask(service, &out[..length], &[]).and_then(answered_kept) {
        Some((0, Some((pager, channel)))) => Some((channel, pager)),
        _ => None,
    }
}

/// Swap memory (LiveMemory, swap 2): (the memory, its life's sending
/// end), or the status refused with.
fn live_memory(service: taaj::Handle, size: u64) -> Result<(taaj::Handle, taaj::Handle), u8> {
    let mut out = [0u8; 16];
    let length = protocols::swap::LiveMemory { size }.encode(&mut out).unwrap_or(0);
    match ask(service, &out[..length], &[]).and_then(answered_kept) {
        Some((0, Some(two))) => Ok(two),
        Some((status, _)) => Err(status),
        None => Err(u8::MAX),
    }
}

/// Whether the session's channel was closed by swapd within three
/// seconds: a send on its end then says PeerClosed. (This program holds
/// only a sending end, so it cannot wait for the close.)
fn closed_by_swapd(channel: taaj::Handle) -> bool {
    for _ in 0..300 {
        if taaj::send(channel, &[], &[]) == Err(taaj::Error::PeerClosed) {
            return true;
        }
        taaj::sleep(1);
    }
    false
}

/// A piece of `size` registered on `session` with `key`: its status, and
/// the object (the caller's to close); None if nothing was answered.
fn piece(session: (taaj::Handle, taaj::Handle), key: u64, size: u64) -> Option<(u8, taaj::Handle)> {
    let memory = taaj::memory_paged(size, session.1, key, true).ok()?;
    let copy = taaj::duplicate(memory, abi::rights::WRITE | abi::rights::TRANSFER).ok()?;
    let mut out = [0u8; 24];
    let length = protocols::swap::Piece { key, size }.encode(&mut out)?;
    let status = ask(session.0, &out[..length], &[copy]).and_then(answered).map(|(status, _)| status);
    status.map(|status| (status, memory))
}

/// What a program set on harming swapd might ask, each followed by a
/// check that swapd still answers - and serves a session made after it.
/// Every step's result in one line; 0 only if all held.
fn hostile() -> i64 {
    let Some(service) = swapd() else {
        println!("heapswap: hostile: no swap");
        return 1;
    };
    let mut failed: Vec<&str> = Vec::new();
    let mut check = |ok: bool, what: &'static str| {
        if !ok {
            failed.push(what);
        }
    };
    let page = taaj::page_size();
    let mib = 1u64 << 20;

    // 1. A session sent a message too big for it, left in its channel;
    // a session made after it must still be served.
    let bad = session(service);
    check(bad.is_some(), "a first session");
    if let Some((channel, _)) = bad {
        let _ = taaj::send(channel, &[7u8; 64], &[]);
    }
    let later = session(service);
    let served = later.and_then(|later| piece(later, 1, mib)).is_some_and(|(status, _)| status == 0);
    check(served, "a session after one with a message too big");
    // The bad one was ended: its channel closed by swapd.
    let ended = bad.is_some_and(|(channel, _)| closed_by_swapd(channel));
    check(ended, "the session with a message too big ended");

    // 2. LiveMemory, whose object swapd made - counted against swapd, not
    // the asker - is refused (K289); swap memory is a session's piece
    // the asker makes (`taaj::swap::Swap`). Sessions still served after.
    let memory = live_memory(service, mib);
    if let Ok((memory, life)) = memory {
        let _ = taaj::close(memory);
        let _ = taaj::close(life);
    }
    check(memory == Err(2), "LiveMemory refused - swap memory counted against swapd, not its asker (K289)");
    check(session(service).and_then(|later| piece(later, 1, mib)).is_some_and(|(status, _)| status == 0), "a session after LiveMemory refused");

    // 3. Pieces of a page, then as many 1 MiB pieces as a session takes:
    // refused past the limits, every one answered.
    let many = session(service);
    let tiny = many.and_then(|many| piece(many, 0, page));
    check(tiny.is_some_and(|(status, _)| status == 2), "a piece of one page refused");
    let mut taken = 0;
    let mut refused = 0;
    if let Some(many) = many {
        for key in 1..=80 {
            match piece(many, key, mib) {
                Some((0, _)) => taken += 1,
                Some(_) => refused += 1,
                None => break,
            }
        }
    }
    check(taken == 64 && refused == 16, "64 pieces taken in a session, the rest refused");

    // 4. A STORE off a page's start, sent on a session's own pager
    // channel: refused (swapd says so), and swapd goes on. A whole
    // page's STORE is more than a program's message may hold once the
    // page is 16 KiB (MESSAGE_MAX: only the kernel sends those), and the
    // send was refused before swapd saw it (k161-pagesize-2): as much of
    // one as a message holds, which swapd's offset check reads all the
    // same. With 4 KiB pages it is the whole STORE, as before.
    if let Some(forged) = session(service) {
        if piece(forged, 1, mib).is_some_and(|(status, _)| status == 0) {
            let mut store = alloc::vec![0x66u8; (abi::pager::HEADER + page as usize).min(abi::MESSAGE_MAX as usize)];
            store[..abi::pager::HEADER].copy_from_slice(&abi::pager::encode(abi::pager::STORE, 1, mib - page / 2));
            let _ = taaj::send(forged.1, &store, &[]);
        }
    }
    check(alive(service), "swapd after an unaligned STORE");

    // 5. Answers nobody waits for: 1100 sessions asked for with the
    // answer's end closed first. None may stay in swapd's table.
    for _ in 0..1100 {
        let Ok((answer, answer_theirs)) = taaj::channel_create() else { break };
        let _ = taaj::close(answer);
        let mut out = [0u8; 4];
        let length = protocols::swap::HeapSession.encode(&mut out).unwrap_or(0);
        // Sent for certain: a full channel is tried again a tick later
        // (swapd reads as fast as it can). Not sent, the ends are still
        // heapswap's, and closed.
        let mut sent = false;
        for _ in 0..500 {
            match taaj::send(service, &out[..length], &[answer_theirs]) {
                Ok(()) => {
                    sent = true;
                    break;
                }
                Err(taaj::Error::QueueFull) => taaj::sleep(1),
                Err(_) => break,
            }
        }
        if !sent {
            let _ = taaj::close(answer_theirs);
        }
    }
    check(session(service).is_some(), "a session after 1100 answers nobody waited for");

    // 6. A request too big, and one with eight handles.
    let _ = taaj::send(service, &[1u8; 4000], &[]);
    let mut eight = Vec::new();
    for _ in 0..8 {
        if let Ok((a, b)) = taaj::channel_create() {
            let _ = taaj::close(a);
            eight.push(b);
        }
    }
    let _ = taaj::send(service, &[2u8; 9], &eight);
    check(alive(service), "swapd after a request too big and one with eight handles");

    // 7. Sessions until swapd says FULL: it must refuse,
    // not end. Since swapd-port-1 it waits on a port, not on 256 handles
    // at most: more than the 90 sessions it took before, 256 at most.
    let mut sessions = Vec::new();
    while let Some(one) = session(service) {
        sessions.push(one);
        if sessions.len() > 300 {
            break;
        }
    }
    let opened = sessions.len();
    check((128..=256).contains(&opened), "sessions refused at their limit");
    check(alive(service), "swapd at its limits");

    // 8. swapd-hostile-1: version 1's Memory and Heap, which handed
    // swapd an end the asker could keep a copy of and read from under
    // swapd, are refused; and the ends swapd gives cannot be read.
    let mut out = [0u8; 16];
    let length = protocols::swap::Heap.encode(&mut out).unwrap_or(0);
    let (old_ours, old_theirs) = taaj::channel_create().unwrap_or((0, 0));
    let old_heap = ask(service, &out[..length], &[old_theirs]).and_then(answered);
    let _ = taaj::close(old_ours);
    let length = protocols::swap::Memory { size: mib }.encode(&mut out).unwrap_or(0);
    let (old_life, old_life_theirs) = taaj::channel_create().unwrap_or((0, 0));
    let old_memory = ask(service, &out[..length], &[old_life_theirs]).and_then(answered);
    let _ = taaj::close(old_life);
    check(matches!(old_heap, Some((2, None))) && matches!(old_memory, Some((2, None))), "version 1's Heap and Memory refused");
    let unreadable = |end: taaj::Handle| {
        let mut byte = [0u8; 1];
        matches!(taaj::receive_until(end, &mut byte, &mut [], taaj::ticks()), Err(taaj::Error::AccessDenied))
    };
    let readable_session = sessions.first().is_some_and(|&(channel, pager)| !unreadable(channel) || !unreadable(pager));
    check(!sessions.is_empty() && !readable_session, "a session's ends, as given, cannot be read");
    for (channel, pager) in sessions {
        let _ = taaj::close(channel);
        let _ = taaj::close(pager);
    }
    println!(
        "heapswap: hostile: {opened} more sessions then FULL, LiveMemory refused; {}",
        if failed.is_empty() { "swapd answered every step and served the others".into() } else { alloc::format!("FAILED: {}", failed.join("; ")) }
    );
    i64::from(!failed.is_empty())
}

/// The heap's session asked of a channel nobody reads (a swapd that
/// took the request and never answered): `alloc` must give up after
/// ANSWER_WAIT, not wait for ever under the heap's lock (k208-1's
/// review), and the block come from reserved memory.
fn deaf() -> i64 {
    let Ok((deaf, unread)) = taaj::channel_create() else { return 1 };
    taaj::heap_swap_service(deaf);
    taaj::heap_from_swap(true);
    let start = taaj::ticks();
    let mut block: Vec<u8> = Vec::with_capacity(8 << 20);
    block.resize(8 << 20, 0x3c);
    let waited = taaj::ticks() - start;
    // A byte of each page (K161: this machine's).
    let right = block.iter().step_by(taaj::page_size() as usize).all(|&byte| byte == 0x3c);
    // Asked again: the switch is off now, no second wait.
    let again = taaj::ticks();
    let second: Vec<u8> = alloc::vec![1; 8 << 20];
    let waited_again = taaj::ticks() - again;
    let _ = taaj::close(unread);
    println!(
        "heapswap: deaf: the heap waited {waited} ticks for a swapd that never answered, then {waited_again}; {}; {}",
        regions(),
        if right && second[0] == 1 { "every page as written" } else { "pages WRONG" }
    );
    i64::from(!(right && (900..=1300).contains(&waited) && waited_again < 100))
}

/// FILLs the kernel sent `zero`'s object: none, with ZERO.
static ZERO_FILLS: AtomicU64 = AtomicU64::new(0);
static ZERO_DONE: AtomicBool = AtomicBool::new(false);
/// `zero`'s reader thread and its main thread, in turn (K92,
/// k92-objects-1): 1 the reader started, 2 go, 3 it has read every page
/// first (the zero page), 4 the main thread has written them; then the
/// words the reader found wrong, plus 5. The reader's start is waited
/// for before anything is counted: its stack's first touches are not the
/// reads'.
static ZERO_STEP: AtomicU64 = AtomicU64::new(0);

/// A swap object made with ZERO (k208-zero-1), this program its pager:
/// each page is the kernel's zeros at its first touch - never asked of
/// the pager - and counted against this program; MEMORY_DISCARD gives a
/// page's memory back, and the page is zeros again at its next touch.
/// ZERO without SWAP is refused. A kernel without ZERO asks the pager
/// for every page: the pager thread answers with zeros, so that such a
/// kernel fails this by its count, not by a wait.
///
/// Read first, a page is the shared zero page (K92, k92-objects-1):
/// nothing counted but the mapping's page tables. A second mapping, read
/// first by another thread - on another CPU, if there is one, whose TLB
/// then holds the zero page - must see every word written through the
/// first: the first write of each page takes the zero page out of every
/// mapping of it, and every CPU forgets it.
fn zero() -> i64 {
    const PAGES: u64 = 256;
    let page = taaj::page_size();
    let Ok((ours, theirs)) = taaj::channel_create() else { return 3 };
    let alone = taaj::memory_paged_flags(PAGES * page, theirs, 1, abi::pager::ZERO);
    if let Ok(memory) = alone {
        let _ = taaj::close(memory);
    }
    let Ok(memory) = taaj::memory_paged_flags(PAGES * page, theirs, 1, abi::pager::SWAP | abi::pager::ZERO) else {
        println!("heapswap: zero: the kernel refused SWAP | ZERO");
        return 4;
    };
    let Ok(pager) = taaj::thread::spawn(move || {
        let mut message = alloc::vec![0u8; abi::pager::HEADER + page as usize];
        let zeros = alloc::vec![0u8; page as usize];
        while !ZERO_DONE.load(Ordering::Relaxed) {
            if !matches!(taaj::object_wait_until(&[ours], taaj::ticks() + 10), Ok(Some(_))) {
                continue;
            }
            let Ok((n, _)) = taaj::receive(ours, &mut message, &mut []) else { return };
            if let Some((abi::pager::FILL, _, offset)) = abi::pager::decode(&message[..n]) {
                ZERO_FILLS.fetch_add(1, Ordering::SeqCst);
                let _ = taaj::memory_supply(memory, offset, &zeros);
            }
        }
    }) else {
        return 5;
    };
    let Ok(base) = taaj::memory_map(memory, true) else { return 6 };
    let Ok(mirror) = taaj::memory_map(memory, false) else { return 7 };
    let word = |n: u64| 0x5a5a_0000_0000_0000 | n;
    let mirror_at = mirror as usize;
    let Ok(reader) = taaj::thread::spawn(move || {
        let mirror = mirror_at as *const u8;
        let read = |n: u64, at: u64| {
            // SAFETY: inside the second mapping, unmapped only after this
            // thread is joined.
            unsafe { (mirror.add((n * page + at) as usize) as *const u64).read_volatile() }
        };
        let wait_for = |step: u64| {
            while ZERO_STEP.load(Ordering::SeqCst) != step {
                taaj::yield_now();
            }
        };
        let mut wrong = 0u64;
        ZERO_STEP.store(1, Ordering::SeqCst);
        wait_for(2);
        for n in 0..PAGES {
            for at in [0, page - 8] {
                if read(n, at) != 0 {
                    wrong += 1;
                }
            }
        }
        ZERO_STEP.store(3, Ordering::SeqCst);
        wait_for(4);
        for n in 0..PAGES {
            for at in [0, page - 8] {
                if read(n, at) != word(n) {
                    wrong += 1;
                }
            }
        }
        ZERO_STEP.store(5 + wrong, Ordering::SeqCst);
    }) else {
        return 8;
    };
    let read = |n: u64, at: u64| {
        // SAFETY: n < PAGES and at < page: inside the mapping, which is
        // unmapped only at the end.
        unsafe { (base.add((n * page + at) as usize) as *const u64).read_volatile() }
    };
    // Ten seconds at most for the reader: a reader ended by a fault must
    // fail this step, not hang it.
    let deadline = taaj::ticks() + 10 * abi::TICKS_PER_SECOND;
    let wait_for = |step: u64| {
        while ZERO_STEP.load(Ordering::SeqCst) < step {
            if taaj::ticks() > deadline {
                return false;
            }
            taaj::yield_now();
        }
        true
    };
    let started = wait_for(1);
    let before = taaj::memory_used();
    ZERO_STEP.store(2, Ordering::SeqCst);
    let mut wrong = 0u64;
    for n in 0..PAGES {
        for at in [0, page - 8] {
            if read(n, at) != 0 {
                wrong += 1;
            }
        }
    }
    let read_first = started && wait_for(3);
    let read_counted = (taaj::memory_used() - before) / page;
    for n in 0..PAGES {
        for at in [0, page - 8] {
            // SAFETY: as `read`; the mapping is writable.
            unsafe { (base.add((n * page + at) as usize) as *mut u64).write_volatile(word(n)) };
        }
    }
    let written = taaj::memory_used();
    let touched = (written - before) / page;
    ZERO_STEP.store(4, Ordering::SeqCst);
    // The reader's end: its count of wrong words, plus 5. One that never
    // got there (ended by a fault) is not waited for, and all its words
    // are counted wrong.
    let seen_wrong = if read_first && wait_for(5) {
        reader.join();
        ZERO_STEP.load(Ordering::SeqCst) - 5
    } else {
        4 * PAGES
    };
    let half = PAGES / 2;
    // Counted from just before the discard, not from `written`: the
    // reader's `join` above unmaps its stack, and the page of it the
    // reader touched is given back then - one page more than the discard
    // gave (k92-discard-1: "129 of 128" in round 4's heapswap64-test;
    // k161-pagesize-2 found the same with 16 KiB pages). Only the discard
    // is between this count and the next.
    let kept = taaj::memory_used();
    let discarded = taaj::memory_discard(base, half * page).is_ok();
    let dropped = kept.saturating_sub(taaj::memory_used()) / page;
    for n in 0..PAGES {
        let want = if n < half { 0 } else { word(n) };
        for at in [0, page - 8] {
            if read(n, at) != want {
                wrong += 1;
            }
        }
    }
    let fills = ZERO_FILLS.load(Ordering::SeqCst);
    ZERO_DONE.store(true, Ordering::Relaxed);
    pager.join();
    let _ = taaj::memory_unmap(mirror);
    let _ = taaj::memory_unmap(base);
    let _ = taaj::close(memory);
    let _ = taaj::close(theirs);
    let _ = taaj::close(ours);
    // A page's own count is exact; the mappings' page tables may add a
    // few to the first touch's: all of the reads' count (the zero page,
    // K92), a few of the writes'.
    let right = alone.is_err() && fills == 0 && read_counted <= 8 && (PAGES..=PAGES + 8).contains(&touched) && discarded && dropped == half && wrong == 0 && seen_wrong == 0;
    println!(
        "heapswap: zero: {PAGES} pages touched, {fills} asked of the pager, {read_counted} counted when read first, {touched} once written; {} of {half} discarded given back; ZERO alone {}; {}; {}",
        if discarded { alloc::format!("{dropped}") } else { "none (refused)".into() },
        if alone.is_err() { "refused" } else { "TAKEN" },
        if wrong == 0 { "every page zeros at its first touch, as written, and zeros again once discarded".into() } else { alloc::format!("{wrong} words WRONG") },
        if seen_wrong == 0 { "a second mapping read first saw every write".into() } else { alloc::format!("a second mapping read first: {seen_wrong} words WRONG") }
    );
    i64::from(!right)
}

/// `two`'s pager thread: what it was asked for (never, for ZERO), and
/// whether it has started - waited for before the first count, so that
/// its stack and buffers are counted before it, not in it.
static TWO_FILLS: AtomicU64 = AtomicU64::new(0);
static TWO_DONE: AtomicBool = AtomicBool::new(false);
static TWO_UP: AtomicBool = AtomicBool::new(false);

/// `two`'s object: its pages, and the three written - W by heapswap (A),
/// V by the second process (B) through its shared mapping, P by B
/// privately and later by A.
const TWO_PAGES: u64 = 64;
const TWO_W: u64 = 3;
const TWO_V: u64 = 17;
const TWO_P: u64 = 40;
/// Written by the kernel, a message B receives into its shared mapping.
const TWO_R: u64 = 50;
/// Who wrote a word: A, B through its shared mapping, B privately.
const BY_A: u64 = 0xA;
const BY_B: u64 = 0xB;
const BY_B_PRIVATE: u64 = 0xC;
/// The kernel, for A: the page of a message from A, received by B.
const BY_MESSAGE: u64 = 0xD;

/// The word `who` writes at both ends of page `n`.
fn two_word(n: u64, who: u64) -> u64 {
    0x5a5a_0000_0000_0000 | (who << 32) | n
}

/// B's steps, asked by A one at a time (the request's one byte); B
/// answers each with its `memory_used` and the words it found wrong.
mod two_step {
    /// The object's handle comes with it: B maps it twice, shared and
    /// writable, and private (K201).
    pub const MAP: u8 = 0;
    pub const PING: u8 = 1;
    pub const CHECK_ZERO: u8 = 2;
    pub const CHECK_A_WROTE: u8 = 3;
    pub const WRITE_V: u8 = 4;
    pub const WRITE_PRIVATE: u8 = 5;
    pub const CHECK_A_WROTE_P: u8 = 6;
    /// The next message, a page, is received into the shared mapping's
    /// page R: the kernel writes it.
    pub const RECEIVE_R: u8 = 7;
    pub const CHECK_DISCARDED: u8 = 8;
    pub const WRITE_V_AGAIN: u8 = 9;
    pub const DISCARD_V: u8 = 10;
    pub const END: u8 = 11;
}

/// The words of `two`'s object's pages mapped at `base` (both ends of
/// each page) that are not `want(n)`.
fn two_wrong(base: *const u8, want: impl Fn(u64) -> u64) -> u64 {
    let page = taaj::page_size();
    let mut wrong = 0;
    for n in 0..TWO_PAGES {
        for at in [0, page - 8] {
            // SAFETY: n < TWO_PAGES and at < page: inside a mapping of
            // the object, unmapped only after the last check.
            if unsafe { (base.add((n * page + at) as usize) as *const u64).read_volatile() } != want(n) {
                wrong += 1;
            }
        }
    }
    wrong
}

/// `who`'s word written at both ends of page `n` at `base`.
fn two_write(base: *mut u8, n: u64, who: u64) {
    let page = taaj::page_size();
    for at in [0, page - 8] {
        // SAFETY: as `two_wrong`; the mapping is writable (or private).
        unsafe { (base.add((n * page + at) as usize) as *mut u64).write_volatile(two_word(n, who)) };
    }
}

/// What page `n` holds if the pages in `written` were written, each by
/// its writer, and the rest never (or discarded).
fn two_holds(written: &[(u64, u64)]) -> impl Fn(u64) -> u64 + '_ {
    move |n| written.iter().find(|(page, _)| *page == n).map_or(0, |&(page, who)| two_word(page, who))
}

/// K92 with two processes (k92-two-1): one ZERO object, made by this
/// program (A, its pager too), shared with a second process (B: this
/// program again, `heapswap two-b`, its handle sent on a channel), which
/// maps it shared and writable, and private. Step by step, each counted
/// in both processes' `memory_used` between two of B's answers:
///
///   1. A reads every page: zeros; A only its page tables, B nothing.
///   2. B reads every page, both mappings: zeros; B only its page
///      tables, A nothing - the shared zero page, not a frame each.
///   3. A writes page W: both see it in every mapping (B's private one
///      too: unwritten there, it is the object's); one frame, A's (the
///      maker's), B nothing.
///   4. B writes page V through its shared mapping: A sees it; the frame
///      is charged to A, the maker, not to B.
///   5. B writes P and W through its private mapping: two copies of its
///      own, charged to B; A sees neither, nor B's shared mapping.
///   6. A writes P: B's shared mapping sees it, its private copy stays.
///   7. The kernel writes page R, read first by both: B receives a
///      message from A, a page long, into it (`user_pages`' write, not
///      a fault). Both see it; one frame, A's.
///   8. A discards every page (MEMORY_DISCARD): A's four frames given
///      back; both see zeros, but B's private copies stay, still B's.
///   9. B writes V again, and 10. discards it through its mapping: one
///      frame charged to A, then given back to A.
///  11. B unmaps both mappings and ends: its two copies given back.
///
/// The counts are exact but for the page tables of 1 and 2 (at most 8).
/// Nothing is given back or taken in a step but what it says: no thread
/// ends and nothing is allocated between the counts (k92-discard-1's
/// "129 of 128" was a thread's stack, unmapped inside a window), and
/// the pager thread is running before the first. A process that starts
/// another by `fork` would copy-on-write as B's private mapping does;
/// TheTaaJ has none (`fork` is ENOSYS), so the private mapping stands
/// for it.
fn two() -> i64 {
    let page = taaj::page_size();
    let Ok((ours, theirs)) = taaj::channel_create() else { return 3 };
    let Ok(memory) = taaj::memory_paged_flags(TWO_PAGES * page, theirs, 1, abi::pager::SWAP | abi::pager::ZERO) else {
        println!("heapswap: two: the kernel refused SWAP | ZERO");
        return 4;
    };
    let Ok(pager) = taaj::thread::spawn(move || {
        let mut message = alloc::vec![0u8; abi::pager::HEADER + page as usize];
        let zeros = alloc::vec![0u8; page as usize];
        while !TWO_DONE.load(Ordering::Relaxed) {
            let waited = taaj::object_wait_until(&[ours], taaj::ticks() + 10);
            TWO_UP.store(true, Ordering::SeqCst);
            if !matches!(waited, Ok(Some(_))) {
                continue;
            }
            let Ok((n, _)) = taaj::receive(ours, &mut message, &mut []) else { return };
            if let Some((abi::pager::FILL, _, offset)) = abi::pager::decode(&message[..n]) {
                TWO_FILLS.fetch_add(1, Ordering::SeqCst);
                let _ = taaj::memory_supply(memory, offset, &zeros);
            }
        }
    }) else {
        return 5;
    };
    let Ok(base) = taaj::memory_map(memory, true) else { return 6 };
    let (Ok((to_b, its_requests)), Ok((its_replies, from_b))) = (taaj::channel_create(), taaj::channel_create()) else { return 7 };
    let given = taaj::start::Given { input: Some(its_requests), output: Some(its_replies), ..Default::default() };
    let b = match taaj::start::start("heapswap", &["two-b"], given) {
        Ok(b) => b,
        Err(why) => {
            println!("heapswap: two: the second process could not be started: {why}");
            return 8;
        }
    };
    // One of B's steps (with `handles`, and `more` as a second message
    // if not empty): its memory_used and its wrong words; None if it did
    // not answer in ten seconds (or ended).
    let ask = |step: u8, handles: &[taaj::Handle], more: &[u8]| -> Option<(u64, u64)> {
        taaj::send(to_b, &[step], handles).ok()?;
        if !more.is_empty() {
            taaj::send(to_b, more, &[]).ok()?;
        }
        let mut reply = [0u8; 16];
        let (n, _) = taaj::receive_until(from_b, &mut reply, &mut [], taaj::ticks() + 10 * abi::TICKS_PER_SECOND).ok()?;
        (n == 16).then(|| (u64::from_le_bytes(reply[..8].try_into().unwrap_or([0; 8])), u64::from_le_bytes(reply[8..].try_into().unwrap_or([0; 8]))))
    };
    let Ok(copy) = taaj::duplicate(memory, abi::rights::READ | abi::rights::WRITE | abi::rights::TRANSFER) else { return 9 };
    // The page B receives into page R, made now: nothing is allocated
    // between the counts.
    let mut message = alloc::vec![0u8; page as usize];
    message[..8].copy_from_slice(&two_word(TWO_R, BY_MESSAGE).to_le_bytes());
    message[page as usize - 8..].copy_from_slice(&two_word(TWO_R, BY_MESSAGE).to_le_bytes());
    while !TWO_UP.load(Ordering::SeqCst) {
        taaj::yield_now();
    }
    // Every count from here is between two of B's answers: (A's, B's)
    // change in pages. Nothing is allocated, and no thread ends, until
    // the last.
    let mut counts = [(0i64, 0i64); 11];
    let mut wrong = 0u64;
    let mut answered = true;
    let Some((mut b_used, _)) = ask(two_step::MAP, &[copy], &[]) else {
        println!("heapswap: two: the second process did not map the object");
        let _ = taaj::close(to_b);
        let _ = taaj::wait_any(&[b]);
        return 10;
    };
    let mut a_used = taaj::memory_used();
    let delta = |now: u64, then: u64| (now as i64 - then as i64) / page as i64;
    for (phase, count) in counts.iter_mut().enumerate() {
        // A's part before B's step, B's step, and A's look after it.
        let step = match phase {
            0 => {
                wrong += two_wrong(base, |_| 0);
                two_step::PING
            }
            1 => two_step::CHECK_ZERO,
            2 => {
                two_write(base, TWO_W, BY_A);
                wrong += two_wrong(base, two_holds(&[(TWO_W, BY_A)]));
                two_step::CHECK_A_WROTE
            }
            3 => two_step::WRITE_V,
            4 => two_step::WRITE_PRIVATE,
            5 => {
                two_write(base, TWO_P, BY_A);
                two_step::CHECK_A_WROTE_P
            }
            6 => two_step::RECEIVE_R,
            7 => {
                if taaj::memory_discard(base, TWO_PAGES * page).is_err() {
                    wrong += 1;
                }
                wrong += two_wrong(base, |_| 0);
                two_step::CHECK_DISCARDED
            }
            8 => two_step::WRITE_V_AGAIN,
            9 => two_step::DISCARD_V,
            _ => two_step::END,
        };
        // RECEIVE_R's page follows the step at once: B waits for it.
        let more: &[u8] = if step == two_step::RECEIVE_R { &message } else { &[] };
        let Some((b_now, b_wrong)) = ask(step, &[], more) else {
            answered = false;
            break;
        };
        wrong += b_wrong;
        wrong += match phase {
            3 | 4 => two_wrong(base, two_holds(&[(TWO_W, BY_A), (TWO_V, BY_B)])),
            5 => two_wrong(base, two_holds(&[(TWO_W, BY_A), (TWO_V, BY_B), (TWO_P, BY_A)])),
            6 => two_wrong(base, two_holds(&[(TWO_W, BY_A), (TWO_V, BY_B), (TWO_P, BY_A), (TWO_R, BY_MESSAGE)])),
            8 => two_wrong(base, two_holds(&[(TWO_V, BY_B)])),
            9 | 10 => two_wrong(base, |_| 0),
            _ => 0,
        };
        let a_now = taaj::memory_used();
        *count = (delta(a_now, a_used), delta(b_now, b_used));
        (a_used, b_used) = (a_now, b_now);
    }
    let _ = taaj::close(to_b);
    let ended = taaj::wait_any(&[b]).map_or(-1, |(_, code)| code);
    let fills = TWO_FILLS.load(Ordering::SeqCst);
    TWO_DONE.store(true, Ordering::Relaxed);
    pager.join();
    let _ = taaj::memory_unmap(base);
    let _ = taaj::close(from_b);
    let _ = taaj::close(b);
    let _ = taaj::close(memory);
    let _ = taaj::close(theirs);
    let _ = taaj::close(ours);
    // Exact, but for the page tables of the first reads.
    let tables = |n: i64| (0..=8).contains(&n);
    let want: [(i64, i64); 11] = [(0, 0), (0, 0), (1, 0), (1, 0), (0, 2), (1, 0), (1, 0), (-4, 0), (1, 0), (-1, 0), (0, -2)];
    let counted = counts.iter().zip(want.iter()).enumerate().all(|(phase, (&(a, b), &(want_a, want_b)))| match phase {
        0 => tables(a) && b == 0,
        1 => a == 0 && tables(b),
        _ => (a, b) == (want_a, want_b),
    });
    let right = answered && ended == 0 && fills == 0 && wrong == 0 && counted;
    let c = |phase: usize| alloc::format!("A {:+}, B {:+}", counts[phase].0, counts[phase].1);
    println!(
        "heapswap: two: {TWO_PAGES} pages of a ZERO object shared with a second process; read first by A: {}; by B: {}; A wrote one: {}; B wrote one: {}; B wrote two privately: {}; A wrote one B holds privately: {}; the kernel wrote one, a message B received: {}; A discarded all: {}; B wrote one again: {}; B discarded it: {}; B unmapped and ended: {}; {fills} asked of the pager; {}{}",
        c(0),
        c(1),
        c(2),
        c(3),
        c(4),
        c(5),
        c(6),
        c(7),
        c(8),
        c(9),
        c(10),
        if wrong == 0 { "every word as each mapping should see it".into() } else { alloc::format!("{wrong} words WRONG") },
        if !answered {
            "; the second process stopped answering".into()
        } else if ended != 0 {
            alloc::format!("; the second process ended with {ended}")
        } else {
            alloc::string::String::new()
        }
    );
    i64::from(!right)
}

/// `heapswap two`'s second process (B): its steps, asked on its standard
/// input, answered on its standard output with its `memory_used` and the
/// words it found wrong (two u64s). It allocates nothing after it has
/// mapped the object: its counts are its mappings' alone.
fn two_b() -> i64 {
    let (Some(requests), Some(replies)) = (taaj::stdin(), taaj::stdout()) else { return 2 };
    let page = taaj::page_size();
    let mut shared: *mut u8 = core::ptr::null_mut();
    let mut private: *mut u8 = core::ptr::null_mut();
    loop {
        let mut request = [0u8; 1];
        let mut handles = [0u64; 1];
        let Ok((_, count)) = taaj::receive(requests, &mut request, &mut handles) else { return 0 };
        let mut wrong = 0u64;
        // Copies of the two mappings' places (`move`): MAP sets them.
        let both = move |want: &dyn Fn(u64) -> u64, private_want: &dyn Fn(u64) -> u64| two_wrong(shared, want) + two_wrong(private, private_want);
        match request[0] {
            two_step::MAP if count == 1 => {
                let (Ok(writable), Ok(copy)) = (taaj::memory_map(handles[0], true), taaj::memory_map_private(handles[0])) else { return 3 };
                let _ = taaj::close(handles[0]);
                (shared, private) = (writable, copy);
            }
            two_step::PING => {}
            two_step::CHECK_ZERO => wrong = both(&|_| 0, &|_| 0),
            two_step::CHECK_A_WROTE => {
                let holds = two_holds(&[(TWO_W, BY_A)]);
                wrong = both(&holds, &holds);
            }
            two_step::WRITE_V => {
                two_write(shared, TWO_V, BY_B);
                let holds = two_holds(&[(TWO_W, BY_A), (TWO_V, BY_B)]);
                wrong = both(&holds, &holds);
            }
            two_step::WRITE_PRIVATE => {
                two_write(private, TWO_P, BY_B_PRIVATE);
                two_write(private, TWO_W, BY_B_PRIVATE);
                wrong = both(&two_holds(&[(TWO_W, BY_A), (TWO_V, BY_B)]), &two_holds(&[(TWO_W, BY_B_PRIVATE), (TWO_V, BY_B), (TWO_P, BY_B_PRIVATE)]));
            }
            two_step::CHECK_A_WROTE_P => {
                wrong = both(&two_holds(&[(TWO_W, BY_A), (TWO_V, BY_B), (TWO_P, BY_A)]), &two_holds(&[(TWO_W, BY_B_PRIVATE), (TWO_V, BY_B), (TWO_P, BY_B_PRIVATE)]));
            }
            two_step::RECEIVE_R => {
                // SAFETY: TWO_R < TWO_PAGES: one page of the shared
                // mapping, writable; the kernel writes it, not this
                // program.
                let into = unsafe { core::slice::from_raw_parts_mut(shared.add((TWO_R * page) as usize), page as usize) };
                if !matches!(taaj::receive(requests, into, &mut []), Ok((n, 0)) if n == page as usize) {
                    wrong += 1;
                }
                let holds = two_holds(&[(TWO_W, BY_A), (TWO_V, BY_B), (TWO_P, BY_A), (TWO_R, BY_MESSAGE)]);
                wrong += both(&holds, &two_holds(&[(TWO_W, BY_B_PRIVATE), (TWO_V, BY_B), (TWO_P, BY_B_PRIVATE), (TWO_R, BY_MESSAGE)]));
            }
            two_step::CHECK_DISCARDED => wrong = both(&|_| 0, &two_holds(&[(TWO_W, BY_B_PRIVATE), (TWO_P, BY_B_PRIVATE)])),
            two_step::WRITE_V_AGAIN => {
                two_write(shared, TWO_V, BY_B);
                let holds = two_holds(&[(TWO_V, BY_B)]);
                wrong = both(&holds, &two_holds(&[(TWO_W, BY_B_PRIVATE), (TWO_V, BY_B), (TWO_P, BY_B_PRIVATE)]));
            }
            two_step::DISCARD_V => {
                // SAFETY: TWO_V < TWO_PAGES: a page of the shared mapping.
                if taaj::memory_discard(unsafe { shared.add((TWO_V * page) as usize) }, page).is_err() {
                    wrong += 1;
                }
                wrong += both(&|_| 0, &two_holds(&[(TWO_W, BY_B_PRIVATE), (TWO_P, BY_B_PRIVATE)]));
            }
            two_step::END => {
                let _ = taaj::memory_unmap(shared);
                let _ = taaj::memory_unmap(private);
            }
            _ => return 4,
        }
        let mut reply = [0u8; 16];
        reply[..8].copy_from_slice(&taaj::memory_used().to_le_bytes());
        reply[8..].copy_from_slice(&wrong.to_le_bytes());
        if taaj::send(replies, &reply, &[]).is_err() || request[0] == two_step::END {
            return 0;
        }
    }
}

/// Supplies refused at `limit`'s limit, counted by its pager thread.
static LIMIT_REFUSED: AtomicU64 = AtomicU64::new(0);

/// A swap object (no ZERO), this program its pager, touched past the
/// program's own memory limit (supply-limit-1): the pager's answer is
/// refused, and the toucher must be ended "out of memory" - as at a
/// first touch of reserved memory - not left waiting for ever for a page
/// that will not come (k208-1's hang, entry 1136). This program ends so;
/// the line after the touch is never said.
fn limit() -> i64 {
    const PAGES: u64 = 256;
    let page = taaj::page_size();
    let Ok((ours, theirs)) = taaj::channel_create() else { return 3 };
    let Ok(memory) = taaj::memory_paged_flags(PAGES * page, theirs, 1, abi::pager::SWAP) else { return 4 };
    let Ok(_pager) = taaj::thread::spawn(move || {
        let mut message = alloc::vec![0u8; abi::pager::HEADER + page as usize];
        let bytes = alloc::vec![0x77u8; page as usize];
        loop {
            if !matches!(taaj::object_wait_until(&[ours], taaj::ticks() + 10), Ok(Some(_))) {
                continue;
            }
            let Ok((n, _)) = taaj::receive(ours, &mut message, &mut []) else { return };
            if let Some((abi::pager::FILL, _, offset)) = abi::pager::decode(&message[..n]) {
                if taaj::memory_supply(memory, offset, &bytes) == Err(taaj::Error::OutOfMemory) {
                    LIMIT_REFUSED.fetch_add(1, Ordering::SeqCst);
                }
            }
        }
    }) else {
        return 5;
    };
    let Ok(base) = taaj::memory_map(memory, false) else { return 6 };
    // Room for 16 of its pages (and a little for the rest), no more.
    let limit = taaj::memory_limit(taaj::memory_used() + 16 * page);
    println!("heapswap: limit: {} KiB, {} KiB used; touching {PAGES} pages of a swap object", limit >> 10, taaj::memory_used() >> 10);
    let mut sum = 0u64;
    for n in 0..PAGES {
        // SAFETY: n < PAGES: inside the mapping, never unmapped.
        sum += u64::from(unsafe { base.add((n * page) as usize).read_volatile() });
    }
    println!(
        "heapswap: limit: WRONG: {PAGES} pages touched past the limit ({sum}), {} supplies refused",
        LIMIT_REFUSED.load(Ordering::SeqCst)
    );
    1
}
