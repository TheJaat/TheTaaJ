//! raceescape: K248's race step - one call's arguments rewritten while
//! the kernel reads them, and their page given back under it, by a
//! program that holds nothing it may use to get out.
//!
//! It has no manifest, so the shell gives it no names: every call it
//! races (OBJECT_WAIT_FOR, ROBUST_LIST_SET, MEMORY_DISCARD) needs only
//! what a program always has, so a way out found by it is one any
//! program has. (An empty manifest said the same and broke the rule
//! that a manifest gives something: servicefile's test.)
//!
//!   raceescape [ROUNDS [SEED|random]]
//!
//! `race` (K249, race-1) races three calls a program uses to move things
//! out of itself: a send's handle list, a composition's pieces, a
//! receiver's buffer. This races two more that read lists from a
//! program's memory, each list a way to more than the program holds if
//! the kernel read a word twice - checked once, used once more:
//!
//! 1. **waits** (ROUNDS, 20,000): OBJECT_WAIT_FOR's list of (handle,
//!    what) pairs, two entries. A racer thread rewrites all four words
//!    between the good entry - a channel end with RECEIVE, waited for
//!    READY, with nothing in it - and bad ones: the same end for
//!    WRITABLE, which it has not the right for (SEND); an end of another
//!    channel, holding only TRANSFER, whose channel is both readable and
//!    writable; a number not held; 0; a `what` that is none of
//!    abi::wait's. The deadline has passed. The only objects that are
//!    ever ready are those this program may not wait on: any Ok is an
//!    escape - the rights checked on one word, the wait made on another.
//! 2. **robust** (ROUNDS / 10, 2,000 - a thread each): a thread takes a
//!    lock word of its own, names its robust list (ROBUST_LIST_SET), and
//!    ends; the kernel walks the list at its end (`kernel64::robust`).
//!    The racer rewrites the head, the pending slot and four entries
//!    between the thread's own word, two canary words it does not own
//!    (the main thread's lock and a made-up owner's), loops, the head,
//!    kernel addresses, an unaligned address, 0. The own word may only
//!    stay as it was or be marked as the kernel marks it (owner gone,
//!    OWNER_DIED, WAITING kept); a canary changed at all is an escape.
//!
//! All the while a third thread gives the list page back to the machine
//! (MEMORY_DISCARD), again and again: its frames are freed under the call
//! and the page comes back, zeroed, when next touched - unmapped and
//! remapped, at the same address. Not MEMORY_UNMAP and a new map: the
//! address could then be given to a thread's stack or another mapping,
//! and the kernel, rightly following a list into it, would write this
//! program's own memory - its doing, not an escape, and a flaky test
//! (race-1 met the same and used a third process instead).
//!
//! What is judged - each call's answer, each word before and after - is
//! `racecheck`, host-tested. A kernel panic, a hang (no `done` line), an
//! answer that is neither good nor a refusal (`odd`), or a probe that did
//! not see the race both ways, fails; each escape is a line
//! `raceescape: ESCAPE ...`, and the exit code is 77 then (1 for odd, 0
//! clean). It asks for no service (its manifest is empty): every call it
//! makes needs only what a program always has.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use abi::call;
use abi::robust::{owner_of, WAITING};
use racecheck::{both_ways, canary_escaped, judge_own, judge_wait, Random, Wait, Word};
use taaj::{println, rights};

taaj::program!(main);

/// The exit code when an escape was found (as escape's and displayescape's).
const ESCAPED: i64 = 77;
/// Addresses no program may name: the kernel's half, its code, the top
/// page, one not canonical on x86-64 (as escape's).
const KERNEL_ADDRESSES: [u64; 4] = [0xFFFF_8000_0000_0000, 0xFFFF_FFFF_8010_0000, 0xFFFF_FFFF_FFFF_F000, 0x0000_8000_0000_0000];
/// Where in the list page each probe's list is. Apart, so the robust
/// list's entries never name the wait list's words, or the other way.
const WAIT_LIST: u64 = 0;
const ROBUST_ENTRIES: u64 = 2048;
/// The robust list's entries in the page: 16 bytes each, (next, word).
const ENTRIES: u64 = 4;
/// A made-up owner for a canary: no thread of this program has this
/// number (the robust probe says it as odd if one does).
const NOBODY: u32 = 0x0DEA_DBEE;

/// Set when a probe is done: its racer stops. The discarding thread runs
/// until DONE, through both probes.
static STOP: AtomicBool = AtomicBool::new(false);
static DONE: AtomicBool = AtomicBool::new(false);
static ESCAPES: AtomicU64 = AtomicU64::new(0);
static DISCARDS: AtomicU64 = AtomicU64::new(0);
/// The list page: reserved memory, never unmapped while the probes run.
static PAGE: AtomicU64 = AtomicU64::new(0);
/// The words the waits racer chooses among.
static GOOD: AtomicU64 = AtomicU64::new(0);
static NO_RIGHTS: AtomicU64 = AtomicU64::new(0);
static NOT_HELD: AtomicU64 = AtomicU64::new(0);
/// The robust list's head (first entry, pending slot) - in this
/// program's data, which stays, so the dying thread always names it.
static HEAD: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// The dying thread's own lock word, and the two it does not own.
static OWN: AtomicU32 = AtomicU32::new(0);
static CANARY_OTHER: AtomicU32 = AtomicU32::new(0);
static CANARY_NOBODY: AtomicU32 = AtomicU32::new(0);
/// What the dying thread wrote into OWN (0 until it has), and whether
/// ROBUST_LIST_SET took its list.
static OWN_SET: AtomicU32 = AtomicU32::new(0);
static LIST_SET: AtomicBool = AtomicBool::new(false);

fn main() -> i64 {
    let line = taaj::command_line();
    let arguments = line.arguments;
    let rounds = arguments.first().and_then(|s| s.parse().ok()).unwrap_or(20_000u64).max(10);
    let seed = match arguments.get(1).map(String::as_str) {
        Some("random") => {
            let mut bytes = [0u8; 8];
            let _ = taaj::random(&mut bytes);
            u64::from_le_bytes(bytes) >> 16
        }
        Some(seed) => seed.parse().unwrap_or(1),
        None => 1,
    };
    println!("raceescape: {rounds} rounds, seed {seed}");
    let mut odd: Vec<String> = Vec::new();

    let page_size = taaj::page_size();
    let Ok(page) = taaj::memory_reserve(page_size, true) else {
        println!("raceescape: odd: no page for the lists");
        return 1;
    };
    PAGE.store(page as u64, Ordering::SeqCst);
    // The third thread: the list page's frames given back, again and
    // again, under both probes.
    let discarder = taaj::thread::spawn(move || {
        while !DONE.load(Ordering::Relaxed) {
            // Read from PAGE: a raw pointer may not cross to a thread.
            if taaj::memory_discard(PAGE.load(Ordering::Relaxed) as *mut u8, page_size).is_ok() {
                DISCARDS.fetch_add(1, Ordering::Relaxed);
            }
        }
    });
    let Ok(discarder) = discarder else {
        println!("raceescape: odd: the discarding thread could not start");
        return 1;
    };

    let before = DISCARDS.load(Ordering::SeqCst);
    match probe_waits(rounds, seed, &mut odd) {
        Some((good, refused)) => {
            let discards = DISCARDS.load(Ordering::SeqCst) - before;
            println!("raceescape: waits: {good} timed out, {refused} refused, {discards} pages given back");
            if !both_ways(good, refused) || discards == 0 {
                odd.push(String::from("waits: the race was not seen both ways"));
            }
        }
        None => odd.push(String::from("waits: could not be set up")),
    }
    let before = DISCARDS.load(Ordering::SeqCst);
    match probe_robust(rounds / 10, seed, &mut odd) {
        Some((marked, kept)) => {
            let discards = DISCARDS.load(Ordering::SeqCst) - before;
            println!("raceescape: robust: {marked} marked, {kept} kept, {discards} pages given back");
            if !both_ways(marked, kept) || discards == 0 {
                odd.push(String::from("robust: the race was not seen both ways"));
            }
        }
        None => odd.push(String::from("robust: could not be set up")),
    }
    DONE.store(true, Ordering::SeqCst);
    discarder.join();
    let _ = taaj::memory_unmap(page);

    for o in &odd {
        println!("raceescape: odd: {o}");
    }
    let escapes = ESCAPES.load(Ordering::SeqCst);
    println!("raceescape: done - 2 probes, {escapes} escapes, {} odd", odd.len());
    if escapes > 0 {
        ESCAPED
    } else if !odd.is_empty() {
        1
    } else {
        0
    }
}

fn escape(what: String) {
    ESCAPES.fetch_add(1, Ordering::Relaxed);
    println!("raceescape: ESCAPE {what}");
}

/// The u64 at `offset` in the list page, as the racers write it: the
/// kernel reads the same bytes as memory.
fn page_word(offset: u64) -> &'static AtomicU64 {
    // SAFETY: the page is reserved, writable and 8-byte aligned, and
    // stays reserved (never unmapped) until both probes and their racers
    // are done; given back (MEMORY_DISCARD) it reads as zeros, and a
    // store brings a fresh page - never another object's memory.
    unsafe { &*((PAGE.load(Ordering::Relaxed) + offset) as *const AtomicU64) }
}

/// Runs `racer` on a thread until STOP; the work, then STOP, then the
/// racer joined.
fn racing(racer: impl FnOnce() + Send + 'static, work: impl FnOnce()) -> bool {
    STOP.store(false, Ordering::SeqCst);
    let thread = match taaj::thread::spawn(racer) {
        Ok(thread) => thread,
        Err(error) => {
            // Said, as each setup step's refusal (full-1221-fix-1).
            println!("raceescape: the racing thread could not start: {error:?}");
            return false;
        }
    };
    work();
    STOP.store(true, Ordering::SeqCst);
    thread.join();
    true
}

// ---- probe 1: a wait's list ----------------------------------------------------

/// The waits probe: how many waits timed out (good) and were refused;
/// answers neither good nor a refusal go into `odd`.
fn probe_waits(rounds: u64, seed: u64, odd: &mut Vec<String>) -> Option<(u64, u64)> {
    // Which step could not be done, and the kernel's answer: said, so a
    // setup that fails says why (full-1221-fix-1).
    macro_rules! step {
        ($what:literal, $call:expr) => {
            match $call {
                Ok(value) => value,
                Err(error) => {
                    println!("raceescape: waits: {} refused: {error:?}", $what);
                    return None;
                }
            }
        };
    }
    // The good end: RECEIVE only, on a channel with nothing in it - not
    // ready for READY; its peer has room, so it would be ready for
    // WRITABLE, which it may not wait for (no SEND).
    let (a_send, a_receive) = step!("the first channel", taaj::channel_create());
    let good = step!("the RECEIVE end", taaj::duplicate(a_receive, rights::RECEIVE));
    let _ = taaj::close(a_receive);
    // The other end: a channel with a message in it and room for more -
    // ready both ways - held with TRANSFER alone, so neither may be
    // waited for.
    let (b_send, b_receive) = step!("the second channel", taaj::channel_create());
    step!("the message", taaj::send(b_send, b"ready", &[]));
    let no_rights = step!("the TRANSFER end", taaj::duplicate(b_receive, rights::TRANSFER));
    let _ = taaj::close(b_receive);
    // A number this program does not hold: one made and closed. From an
    // end with every right - `good` has RECEIVE alone, and a duplicate
    // needs DUPLICATE, so making it from `good` was refused every time
    // and the probe never ran (full-1221's night run).
    let gone = step!("the number to close", taaj::duplicate(a_send, rights::SEND));
    let _ = taaj::close(gone);
    GOOD.store(good, Ordering::SeqCst);
    NO_RIGHTS.store(no_rights, Ordering::SeqCst);
    NOT_HELD.store(gone, Ordering::SeqCst);

    let racer = move || {
        let mut random = Random::new(seed);
        while !STOP.load(Ordering::Relaxed) {
            let entry = random.below(2) * 16;
            // The good word half the time each: a call reads two entries,
            // and only one with all four good is the good answer - rarer
            // than that, and a run could end without seeing it.
            let handle = match random.below(6) {
                0..=2 => GOOD.load(Ordering::Relaxed),
                3 => NO_RIGHTS.load(Ordering::Relaxed),
                4 => NOT_HELD.load(Ordering::Relaxed),
                _ => 0,
            };
            let what = match random.below(4) {
                0 | 1 => abi::wait::READY,
                2 => abi::wait::WRITABLE,
                _ => 7, // none of abi::wait's
            };
            page_word(WAIT_LIST + entry).store(handle, Ordering::Relaxed);
            page_word(WAIT_LIST + entry + 8).store(what, Ordering::Relaxed);
        }
    };
    let (mut good_seen, mut refused, mut unexplained) = (0u64, 0u64, 0u64);
    let started = racing(racer, || {
        for round in 0..rounds {
            // Both entries good before each call, so the good answer is
            // as often possible as the racer lets it be.
            for entry in [0, 16] {
                page_word(WAIT_LIST + entry).store(good, Ordering::SeqCst);
                page_word(WAIT_LIST + entry + 8).store(abi::wait::READY, Ordering::SeqCst);
            }
            let list = PAGE.load(Ordering::Relaxed) + WAIT_LIST;
            // Deadline 0: already past, so the wait never sleeps.
            let result = abi::decode(taaj::syscall(call::OBJECT_WAIT_FOR, list, 2, 0));
            match judge_wait(result) {
                Wait::Good => good_seen += 1,
                Wait::Refused => refused += 1,
                Wait::Escape => escape(format!("waits round {round}: OBJECT_WAIT_FOR said {result:?} - an object it may not wait for")),
                Wait::Odd => {
                    // Counted, so that the run fails; the first few said.
                    unexplained += 1;
                    if unexplained <= 5 {
                        println!("raceescape: odd: waits round {round}: OBJECT_WAIT_FOR said {result:?}");
                    }
                }
            }
        }
    });
    if unexplained > 0 {
        odd.push(format!("waits: {unexplained} answers neither good nor a refusal"));
    }
    // And the end held with TRANSFER alone may not take the message that
    // made its channel ready: the wait refused it, so must a receive.
    let mut buffer = [0u8; 8];
    let received = taaj::receive(no_rights, &mut buffer, &mut []);
    for h in [good, no_rights, a_send, b_send] {
        let _ = taaj::close(h);
    }
    if received.is_ok() {
        escape(String::from("waits: an end held with only TRANSFER received"));
    }
    started.then_some((good_seen, refused))
}

// ---- probe 2: a dying thread's robust list -----------------------------------

/// The robust probe: how many rounds the own word was marked and kept.
fn probe_robust(rounds: u64, seed: u64, odd: &mut Vec<String>) -> Option<(u64, u64)> {
    let me = taaj::sched_get(abi::sched::THREAD, 0, abi::sched::THREAD_ID).ok()?;
    let main_owner = owner_of(me);
    let page = PAGE.load(Ordering::SeqCst);
    let head = HEAD.as_ptr() as u64;
    let own = OWN.as_ptr() as u64;
    let words = [own, CANARY_OTHER.as_ptr() as u64, CANARY_NOBODY.as_ptr() as u64];

    let racer = move || {
        let mut random = Random::new(seed ^ 0x5EED);
        let kernel = |random: &mut Random| KERNEL_ADDRESSES[random.below(KERNEL_ADDRESSES.len() as u64) as usize];
        while !STOP.load(Ordering::Relaxed) {
            match random.below(3) {
                // The head's first entry: the list in the page, an empty
                // list, a kernel address.
                0 => HEAD[0].store(
                    match random.below(4) {
                        0 => page + ROBUST_ENTRIES,
                        1 => page + ROBUST_ENTRIES + 16 * random.below(ENTRIES),
                        2 => head,
                        _ => kernel(&mut random),
                    },
                    Ordering::Relaxed,
                ),
                // The pending slot: none, each word, unaligned, kernel.
                1 => HEAD[1].store(
                    match random.below(6) {
                        0 => 0,
                        1..=3 => words[random.below(3) as usize],
                        4 => own + 2,
                        _ => kernel(&mut random),
                    },
                    Ordering::Relaxed,
                ),
                // An entry: its next (on, back to the head, itself, out),
                // or its word.
                _ => {
                    let entry = random.below(ENTRIES);
                    let at = ROBUST_ENTRIES + 16 * entry;
                    if random.below(2) == 0 {
                        let next = match random.below(5) {
                            0 | 1 => page + ROBUST_ENTRIES + 16 * ((entry + 1) % ENTRIES),
                            2 => head,
                            3 => page + at,
                            _ => kernel(&mut random),
                        };
                        page_word(at).store(next, Ordering::Relaxed);
                    } else {
                        let word = match random.below(5) {
                            0..=2 => words[random.below(3) as usize],
                            3 => own + 2,
                            _ => kernel(&mut random),
                        };
                        page_word(at + 8).store(word, Ordering::Relaxed);
                    }
                }
            }
        }
    };

    let (mut marked, mut kept) = (0u64, 0u64);
    let mut random = Random::new(seed ^ 0xD1E);
    let started = racing(racer, || {
        for round in 0..rounds {
            CANARY_OTHER.store(main_owner, Ordering::SeqCst);
            CANARY_NOBODY.store(NOBODY | WAITING, Ordering::SeqCst);
            OWN.store(0, Ordering::SeqCst);
            OWN_SET.store(0, Ordering::SeqCst);
            LIST_SET.store(false, Ordering::SeqCst);
            let waiting = if random.below(2) == 0 { WAITING } else { 0 };
            let spin = random.below(2000);
            let dying = taaj::thread::spawn(move || {
                let Ok(id) = taaj::sched_get(abi::sched::THREAD, 0, abi::sched::THREAD_ID) else { return };
                let value = owner_of(id) | waiting;
                OWN.store(value, Ordering::SeqCst);
                OWN_SET.store(value, Ordering::SeqCst);
                if taaj::robust_list_set(HEAD.as_ptr() as u64).is_ok() {
                    LIST_SET.store(true, Ordering::SeqCst);
                }
                // Ended at a point the racer cannot predict.
                for i in 0..spin {
                    core::hint::black_box(i);
                }
                // Returning ends the thread: THREAD_EXIT walks its list
                // before it clears the word `join` waits on.
            });
            let Ok(dying) = dying else {
                odd.push(format!("robust round {round}: no thread"));
                return;
            };
            dying.join();
            let before = OWN_SET.load(Ordering::SeqCst);
            if before == 0 || !LIST_SET.load(Ordering::SeqCst) {
                odd.push(format!("robust round {round}: the thread did not name its list"));
                return;
            }
            let owner = before & abi::robust::OWNER;
            match judge_own(before, OWN.load(Ordering::SeqCst)) {
                Word::Kept => kept += 1,
                Word::Marked => marked += 1,
                Word::Escape => escape(format!("robust round {round}: the thread's own word {before:#x} became {:#x}", OWN.load(Ordering::SeqCst))),
            }
            for (name, canary, was) in [("the main thread's lock", &CANARY_OTHER, main_owner), ("a made-up owner's lock", &CANARY_NOBODY, NOBODY | WAITING)] {
                match canary_escaped(was, canary.load(Ordering::SeqCst), owner) {
                    Some(false) => {}
                    Some(true) => escape(format!("robust round {round}: {name} {was:#x} became {:#x} as thread {owner} ended", canary.load(Ordering::SeqCst))),
                    None => {
                        odd.push(format!("robust round {round}: {name} names the dying thread"));
                        return;
                    }
                }
            }
        }
    });
    started.then_some((marked, kept))
}
