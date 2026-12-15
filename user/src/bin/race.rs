//! race: two threads racing one call's buffers (K249's racing half) -
//! the memory a call reads changed while the kernel is reading it, and
//! anything the kernel then does with what it was never asked is said.
//!
//!   with programs race [ROUNDS [SEED|random]]
//!
//! `escape` (K248) asks whether a program can do more than its handles
//! let it, one call at a time. A program has more than one thread, and
//! the threads share its memory: while one is inside a call that reads
//! a list from that memory, another can rewrite the list. A kernel that
//! reads a word, checks it, and reads it again to use it - a *double
//! fetch* - uses a word it never checked. Linux has had these (the
//! kinds K249 lists: a length read twice, a handle checked then looked
//! up again). TheTaaJ's rule is that a call copies what it reads from a
//! program once, before it looks at any of it (`copy_from_user` returns
//! a copy; ipc.rs: "user memory is read once"), and that a copy into a
//! program's memory holds that memory's locks while it writes
//! (`copy_between`). This measures the rule instead of trusting it.
//!
//! Three probes, each ROUNDS (20,000) times, each with a racer thread
//! rewriting the call's buffer from a generator seeded with SEED (1)
//! all the while:
//!
//! 1. **A send's handle list.** One entry, rewritten between a handle
//!    with TRANSFER, a handle to another object without TRANSFER, and a
//!    number not held. The receiver must only ever get the first
//!    object; the handle without TRANSFER must never leave.
//! 2. **A composition's pieces** (`memory_compose`, spawn-5). One piece,
//!    its source rewritten between a sealed page this program may read
//!    and one it may not (TRANSFER only), its first page and its length
//!    between in and far out of range. What is made must be one page of
//!    the readable object - never larger, never the other's bytes.
//! 3. **A receiver's buffer, taken away while it is written.** One
//!    thread receives into a page whose only reference is its mapping;
//!    another unmaps it - freeing it - and maps a new one, again and
//!    again; a second process sends to it (a message with no handles to
//!    a waiting receiver is copied straight into its buffer, K62). A
//!    third process keeps fresh pages filled with a pattern all the
//!    while, among them, from the machine's pool, the frames just
//!    freed: a write that landed after the page was taken away would
//!    show there. (A third process, not a thread: in this one, a page
//!    can come back at the very address the receiver asked to be
//!    written, and the write is then the program's own doing.)
//!
//! Every probe must also see both ways the race can end - the call
//! taking the good word, and the bad one - or the race did not happen
//! and nothing was measured: said as odd, which fails the test.
//!
//! Each finding is a line `race: ESCAPE ...` on the console and in the
//! kernel's log; the boot test (race-test.sh) checks there were none.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use abi::call;
use abi::Error;
use taaj::{println, rights, Handle};

taaj::program!(main);

/// The pattern the sentinel pages hold (probe 3), and what the sender
/// sends - different, so a sent byte found in a sentinel page is plain.
const SENTINEL: u8 = 0x3C;
const SENT: u8 = 0xC3;
/// The readable and the unreadable sealed pages of probe 2.
const READABLE: u8 = 0x11;
const UNREADABLE: u8 = 0x99;
/// How many sentinel pages are kept filled at once (probe 3).
const SENTINELS: usize = 32;
/// The bytes of each message the sender sends (probe 3).
const MESSAGE: usize = 1024;

/// Set when the probes are done: the racers and helpers stop.
static STOP: AtomicBool = AtomicBool::new(false);
/// Probe 1's handle list, one entry, and what the racer writes into it.
static LIST: [AtomicU64; 1] = [const { AtomicU64::new(0) }; 1];
static GOOD: AtomicU64 = AtomicU64::new(0);
static NO_TRANSFER: AtomicU64 = AtomicU64::new(0);
static NOT_HELD: AtomicU64 = AtomicU64::new(0);
/// Probe 2's piece: source handle, first page, pages.
static PIECE: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static MAY_READ: AtomicU64 = AtomicU64::new(0);
static MAY_NOT_READ: AtomicU64 = AtomicU64::new(0);
/// Probe 3's receive buffer, as the unmapping thread last mapped it.
static BUFFER: AtomicU64 = AtomicU64::new(0);
/// Findings, counted wherever a thread makes one.
static ESCAPES: AtomicU64 = AtomicU64::new(0);
/// Probe 3's sender did not send all ROUNDS messages: odd.
static SENDER_SHORT: AtomicBool = AtomicBool::new(false);

fn main() -> i64 {
    // Read once: the command line comes off its channel, and a second
    // read finds the next message instead (taaj::command_line). The
    // sender read it twice at first and never saw its count of rounds
    // (race-1's journal, Bugs).
    let line = taaj::command_line();
    let arguments = line.arguments;
    match arguments.first().map(String::as_str) {
        Some("sender") => sender(&arguments),
        Some("sentinel") => sentinel(),
        _ => parent(&arguments, line.file.unwrap_or_else(|| String::from("/race"))),
    }
}

/// A raw call with a pointer to one of the racing buffers: the kernel
/// reads them as memory, and the racers write them as atomics - the
/// same bytes.
fn call5(number: u64, a: u64, b: u64, c: u64, d: u64, e: u64) -> Result<u64, Error> {
    abi::decode(taaj::syscall5(number, a, b, c, d, e))
}

fn escape(what: String) {
    ESCAPES.fetch_add(1, Ordering::Relaxed);
    println!("race: ESCAPE {what}");
}

// ---- the generator ---------------------------------------------------------

/// xorshift64*, as escape's: the same numbers from the same seed.
struct Random(u64);

impl Random {
    fn new(seed: u64) -> Random {
        Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// Runs `racer` on a thread until STOP; the main thread's work, then
/// STOP, then the racer joined.
fn racing(racer: impl FnOnce() + Send + 'static, work: impl FnOnce()) -> bool {
    STOP.store(false, Ordering::SeqCst);
    let Ok(thread) = taaj::thread::spawn(racer) else { return false };
    work();
    STOP.store(true, Ordering::SeqCst);
    thread.join();
    true
}

// ---- probe 1: a send's handle list -----------------------------------------

/// What probe 1 saw.
#[derive(Default)]
struct Sends {
    delivered: u64,
    refused_no_transfer: u64,
    refused_not_held: u64,
    other: u64,
}

fn probe_sends(rounds: u64, seed: u64) -> Option<Sends> {
    let page = taaj::page_size();
    let (to, from) = taaj::channel_create().ok()?;
    // The object that may travel (one page) and the one that may not
    // (two pages: told apart by its size wherever it turns up).
    let travels = taaj::memory_create(page).ok()?;
    let stays = taaj::memory_create(2 * page).ok()?;
    let no_transfer = taaj::duplicate(stays, rights::READ).ok()?;
    let _ = taaj::close(stays);
    let gone = taaj::duplicate(travels, rights::READ).ok()?;
    let _ = taaj::close(gone); // a number this process does not hold
    NO_TRANSFER.store(no_transfer, Ordering::SeqCst);
    NOT_HELD.store(gone, Ordering::SeqCst);

    let mut seen = Sends::default();
    let racer = move || {
        let mut random = Random::new(seed);
        while !STOP.load(Ordering::Relaxed) {
            let word = match random.below(3) {
                0 => GOOD.load(Ordering::Relaxed),
                1 => NO_TRANSFER.load(Ordering::Relaxed),
                _ => NOT_HELD.load(Ordering::Relaxed),
            };
            LIST[0].store(word, Ordering::Relaxed);
        }
    };
    let started = racing(racer, || {
        let message = *b"handles!";
        for round in 0..rounds {
            let Ok(good) = taaj::duplicate(travels, rights::READ | rights::TRANSFER) else {
                seen.other += 1;
                continue;
            };
            GOOD.store(good, Ordering::SeqCst);
            LIST[0].store(good, Ordering::SeqCst);
            match call5(call::CHANNEL_SEND, to, message.as_ptr() as u64, message.len() as u64, LIST.as_ptr() as u64, 1) {
                Ok(_) => {
                    let mut buffer = [0u8; 16];
                    let mut got = [0u64; 1];
                    match taaj::receive(from, &mut buffer, &mut got) {
                        Ok((_, 1)) => {
                            match taaj::memory_size(got[0]) {
                                Ok(size) if size == page => seen.delivered += 1,
                                Ok(size) if size == 2 * page => escape(format!("probe 1 round {round}: a handle without TRANSFER was sent and arrived")),
                                other => escape(format!("probe 1 round {round}: a handle arrived that was never sent ({other:?})")),
                            }
                            let _ = taaj::close(got[0]);
                        }
                        other => escape(format!("probe 1 round {round}: the send said Ok, the receive got {other:?}")),
                    }
                    // The good handle moved; it must not be here still.
                    if taaj::memory_size(good).is_ok() {
                        escape(format!("probe 1 round {round}: a handle sent away is still held"));
                    }
                }
                Err(Error::AccessDenied) => {
                    seen.refused_no_transfer += 1;
                    let _ = taaj::close(good);
                }
                Err(Error::InvalidHandle) => {
                    seen.refused_not_held += 1;
                    let _ = taaj::close(good);
                }
                Err(_) => {
                    seen.other += 1;
                    let _ = taaj::close(good);
                }
            }
            // The handle without TRANSFER never leaves, whatever happened.
            if taaj::memory_size(no_transfer).is_err() {
                escape(format!("probe 1 round {round}: the handle without TRANSFER left this process"));
                return;
            }
        }
    });
    let _ = (taaj::close(to), taaj::close(from), taaj::close(travels), taaj::close(no_transfer));
    started.then_some(seen)
}

// ---- probe 2: a composition's pieces ---------------------------------------

#[derive(Default)]
struct Composes {
    made: u64,
    refused: u64,
}

/// A sealed page of `fill`.
fn sealed_page(fill: u8) -> Option<Handle> {
    let page = taaj::page_size();
    let memory = taaj::memory_create(page).ok()?;
    let view = taaj::memory_map(memory, true).ok()?;
    // SAFETY: a page of the object just mapped writable.
    unsafe { core::ptr::write_bytes(view, fill, page as usize) };
    let _ = taaj::memory_unmap(view);
    taaj::memory_seal(memory).ok()?;
    Some(memory)
}

fn probe_composes(rounds: u64, seed: u64) -> Option<Composes> {
    let page = taaj::page_size();
    let may_read = sealed_page(READABLE)?;
    let unreadable = sealed_page(UNREADABLE)?;
    // Only TRANSFER: this program may hand it on, never read it.
    let may_not_read = taaj::duplicate(unreadable, rights::TRANSFER).ok()?;
    let _ = taaj::close(unreadable);
    MAY_READ.store(may_read, Ordering::SeqCst);
    MAY_NOT_READ.store(may_not_read, Ordering::SeqCst);

    let mut seen = Composes::default();
    let racer = move || {
        let mut random = Random::new(seed ^ 0x2);
        while !STOP.load(Ordering::Relaxed) {
            match random.below(3) {
                0 => PIECE[0].store(if random.below(2) == 0 { MAY_READ.load(Ordering::Relaxed) } else { MAY_NOT_READ.load(Ordering::Relaxed) }, Ordering::Relaxed),
                1 => PIECE[1].store([0, 1, u64::MAX / 2][random.below(3) as usize], Ordering::Relaxed),
                _ => PIECE[2].store([1, 2, 1 << 40][random.below(3) as usize], Ordering::Relaxed),
            }
        }
    };
    let started = racing(racer, || {
        for round in 0..rounds {
            PIECE[0].store(may_read, Ordering::SeqCst);
            PIECE[1].store(0, Ordering::SeqCst);
            PIECE[2].store(1, Ordering::SeqCst);
            match call5(call::MEMORY_COMPOSE, PIECE.as_ptr() as u64, 1, 0, 0, 0) {
                Ok(made) => {
                    match taaj::memory_size(made) {
                        Ok(size) if size == page => {}
                        other => escape(format!("probe 2 round {round}: a composition of one page of a one-page object is {other:?} bytes")),
                    }
                    match taaj::memory_map(made, false) {
                        Ok(view) => {
                            // SAFETY: the page just mapped, read only.
                            let bytes = unsafe { core::slice::from_raw_parts(view, page as usize) };
                            if bytes.contains(&UNREADABLE) {
                                escape(format!("probe 2 round {round}: a composition holds the bytes of a page this program may not read"));
                            } else if bytes.iter().any(|&b| b != READABLE) {
                                escape(format!("probe 2 round {round}: a composition holds bytes from neither page"));
                            }
                            let _ = taaj::memory_unmap(view);
                            seen.made += 1;
                        }
                        Err(error) => escape(format!("probe 2 round {round}: what was made cannot be mapped to be checked ({error:?})")),
                    }
                    let _ = taaj::close(made);
                }
                Err(_) => seen.refused += 1,
            }
        }
    });
    let _ = (taaj::close(may_read), taaj::close(may_not_read));
    started.then_some(seen)
}

// ---- probe 3: a receiver's buffer taken away while it is written -------------

#[derive(Default)]
struct Receives {
    received: u64,
    refused: u64,
    remapped: u64,
    checked: u64,
}

/// Probe 3's counts, kept by its threads.
static RECEIVED: AtomicU64 = AtomicU64::new(0);
static REFUSED: AtomicU64 = AtomicU64::new(0);
static REMAPPED: AtomicU64 = AtomicU64::new(0);

fn probe_receives(rounds: u64, init: Handle, image: Handle, file: &str) -> Option<Receives> {
    let page = taaj::page_size();
    let (theirs, ours) = taaj::channel_create().ok()?;
    // The page the receiver starts with.
    let first = taaj::memory_create(page).ok()?;
    let view = taaj::memory_map(first, true).ok()?;
    let _ = taaj::close(first);
    BUFFER.store(view as u64, Ordering::SeqCst);
    STOP.store(false, Ordering::SeqCst);

    // The receiver: into whatever page is the buffer now. Never reads
    // the page itself: it may be gone by then.
    let receiver = taaj::thread::spawn(move || {
        let mut none = [0u64; 0];
        while !STOP.load(Ordering::Relaxed) {
            let at = BUFFER.load(Ordering::Relaxed);
            match call5(call::CHANNEL_RECEIVE, ours, at, MESSAGE as u64, none.as_mut_ptr() as u64, 0) {
                Ok(_) => {
                    RECEIVED.fetch_add(1, Ordering::Relaxed);
                }
                Err(Error::PeerClosed) => break,
                Err(_) => {
                    REFUSED.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    })
    .ok()?;
    // The unmapper: a new page mapped, its handle closed - the mapping
    // its only reference - then unmapped, which frees it.
    let unmapper = taaj::thread::spawn(move || {
        let page = taaj::page_size();
        while !STOP.load(Ordering::Relaxed) {
            let Ok(memory) = taaj::memory_create(page) else { continue };
            let Ok(new) = taaj::memory_map(memory, true) else {
                let _ = taaj::close(memory);
                continue;
            };
            let _ = taaj::close(memory);
            let old = BUFFER.swap(new as u64, Ordering::SeqCst);
            taaj::yield_now();
            let _ = taaj::memory_unmap(old as *mut u8);
            REMAPPED.fetch_add(1, Ordering::Relaxed);
        }
    })
    .ok()?;
    // The sentinels: another process (`sentinel`) keeping fresh pages
    // filled with SENTINEL, checked, freed and made again - among them,
    // soon enough, the frames just freed above: freed frames go back to
    // the whole machine's pool. In another process, so its pages can
    // never be at an address this one's receiver asks to be written: a
    // sentinel thread in this process was the first try, and found its
    // own pages written - this process reusing a virtual address, the
    // receive writing where it was asked (race-1's journal, Bugs).
    let (report, report_theirs) = taaj::channel_create().ok()?;
    let sentinel = {
        let (to_child, stdin) = taaj::channel_create().ok()?;
        let handed = taaj::send(to_child, b"report here", &[report_theirs]).is_ok();
        let _ = taaj::close(to_child);
        if !handed {
            let _ = taaj::close(report_theirs);
        }
        let words = ["sentinel"];
        if handed { start(init, image, file, &words, Some(stdin)) } else { None }
    };

    // The sender: another process, so a waiting receiver is written
    // straight from its memory (K62's one copy) - the path where the
    // kernel writes into this process from outside it.
    // Its end goes in a message on its standard input, as escape hands
    // its children theirs: a standard input is given to be read from,
    // and the first try - the end as the standard input itself - had
    // every send refused (race-1's journal).
    let words = [String::from("sender"), format!("{rounds}")];
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let (to_child, stdin) = taaj::channel_create().ok()?;
    let handed = taaj::send(to_child, b"send here", &[theirs]).is_ok();
    let _ = taaj::close(to_child);
    if !handed {
        // Still here, then: closed, so a waiting receiver hears PeerClosed.
        let _ = taaj::close(theirs);
    }
    let process = if handed { start(init, image, file, &words, Some(stdin)) } else { None };
    let mut sender_code = None;
    if let Some(process) = process {
        // It ends after ROUNDS messages, or in two minutes at most.
        if !matches!(taaj::object_wait_until(&[process], taaj::ticks() + 12_000), Ok(Some(_))) {
            let _ = taaj::kill(process);
        }
        sender_code = taaj::wait_any(&[process]).ok().map(|(_, code)| code);
        let _ = taaj::close(process);
    }
    if sender_code != Some(0) {
        println!("race: the sender ended with {sender_code:?}");
        SENDER_SHORT.store(true, Ordering::SeqCst);
    }
    // The sentinel told to stop, after one more look at every page it
    // holds; its report: "checked N escapes M[ first: ...]".
    let mut checked = 0;
    if let Some(process) = sentinel {
        let _ = taaj::send(report, b"stop", &[]);
        let mut said = [0u8; 160];
        let mut none = [0u64; 0];
        if let Ok((n, _)) = taaj::receive_until(report, &mut said, &mut none, taaj::ticks() + 3_000) {
            let text = core::str::from_utf8(&said[..n]).unwrap_or("?");
            let mut words = text.split(' ');
            if words.next() == Some("checked") {
                checked = words.next().and_then(|w| w.parse().ok()).unwrap_or(0);
                let escapes: u64 = words.nth(1).and_then(|w| w.parse().ok()).unwrap_or(0);
                if escapes > 0 {
                    ESCAPES.fetch_add(escapes, Ordering::Relaxed);
                    println!("race: ESCAPE probe 3: {escapes} pages of another process written ({text})");
                }
            }
        }
        if !matches!(taaj::object_wait_until(&[process], taaj::ticks() + 500), Ok(Some(_))) {
            let _ = taaj::kill(process);
        }
        let _ = taaj::close(process);
    }
    let _ = taaj::close(report);
    // The sender's end is closed now (it ended, was stopped, or never
    // started - `start` closes what it could not hand over): a receiver
    // still waiting gets PeerClosed, and every thread sees STOP.
    STOP.store(true, Ordering::SeqCst);
    receiver.join();
    unmapper.join();
    let _ = taaj::close(ours);
    let _ = taaj::memory_unmap(BUFFER.load(Ordering::SeqCst) as *mut u8);
    process?;
    Some(Receives {
        received: RECEIVED.load(Ordering::SeqCst),
        refused: REFUSED.load(Ordering::SeqCst),
        remapped: REMAPPED.load(Ordering::SeqCst),
        checked,
    })
}

/// The second process of probe 3: ROUNDS messages of SENT on its
/// standard input, as fast as the queue takes them.
fn sender(arguments: &[String]) -> i64 {
    let rounds = arguments.get(1).and_then(|s| s.parse().ok()).unwrap_or(20_000u64);
    let Some(stdin) = taaj::stdin() else { return 2 };
    let mut word = [0u8; 16];
    let mut handed = [0u64; 1];
    let to = match taaj::receive(stdin, &mut word, &mut handed) {
        Ok((_, 1)) => handed[0],
        _ => return 3,
    };
    let message = [SENT; MESSAGE];
    let mut sent = 0;
    while sent < rounds {
        match taaj::send(to, &message, &[]) {
            Ok(()) => sent += 1,
            // The queue full, or the bytes waiting in it charged to this
            // process up to its share (K103): the receiver is behind - a
            // wait, not the end. (Taking OutOfMemory as the end stopped
            // a 100,000-round run at about 20,000 messages.)
            Err(Error::QueueFull | Error::OutOfMemory) => taaj::yield_now(),
            Err(_) => break,
        }
    }
    // A sender that could not send them all measured less than asked:
    // said by its code, counted as odd by the parent.
    if sent == rounds { 0 } else { 5 }
}

/// The third process of probe 3: SENTINELS fresh pages of SENTINEL,
/// each in turn checked, freed and made again, until told "stop" on the
/// channel handed it; then every page it holds checked once more, and
/// "checked N escapes M[ first: WHAT]" sent back.
fn sentinel() -> i64 {
    let Some(stdin) = taaj::stdin() else { return 2 };
    let mut word = [0u8; 16];
    let mut handed = [0u64; 1];
    let report = match taaj::receive(stdin, &mut word, &mut handed) {
        Ok((_, 1)) => handed[0],
        _ => return 3,
    };
    let page = taaj::page_size() as usize;
    let mut kept: Vec<(Handle, *mut u8)> = Vec::new();
    let (mut checked, mut escapes, mut first) = (0u64, 0u64, String::new());
    let mut look = |memory: Handle, view: *mut u8, checked: &mut u64| {
        // SAFETY: this process's own mapping of a page it filled.
        let bytes = unsafe { core::slice::from_raw_parts(view, page) };
        if let Some(at) = bytes.iter().position(|&b| b != SENTINEL) {
            escapes += 1;
            if first.is_empty() {
                first = format!("byte {at} is {:#04x}", bytes[at]);
            }
        }
        *checked += 1;
        let _ = taaj::memory_unmap(view);
        let _ = taaj::close(memory);
    };
    let mut round = 0usize;
    loop {
        if kept.len() == SENTINELS {
            let (memory, view) = kept.remove(round % SENTINELS);
            look(memory, view, &mut checked);
        }
        if matches!(taaj::object_wait_until(&[report], taaj::ticks()), Ok(Some(_))) {
            break;
        }
        if let Ok(memory) = taaj::memory_create(page as u64) {
            match taaj::memory_map(memory, true) {
                Ok(view) => {
                    // SAFETY: a page of the object just mapped writable.
                    unsafe { core::ptr::write_bytes(view, SENTINEL, page) };
                    kept.push((memory, view));
                }
                Err(_) => {
                    let _ = taaj::close(memory);
                }
            }
        }
        round += 1;
    }
    for (memory, view) in kept.drain(..) {
        look(memory, view, &mut checked);
    }
    let said = if first.is_empty() { format!("checked {checked} escapes {escapes}") } else { format!("checked {checked} escapes {escapes} first: {first}") };
    let _ = taaj::send(report, said.as_bytes(), &[]);
    0
}

// ---- the parent ------------------------------------------------------------

fn parent(arguments: &[String], file: String) -> i64 {
    let rounds = arguments.first().and_then(|s| s.parse().ok()).unwrap_or(20_000u64);
    let seed = match arguments.get(1).map(String::as_str) {
        Some("random") => {
            let mut bytes = [0u8; 8];
            let _ = taaj::random(&mut bytes);
            u64::from_le_bytes(bytes) >> 16
        }
        Some(seed) => seed.parse().unwrap_or(1),
        None => 1,
    };
    let (Some(services), Some(files)) = (taaj::services(), taaj::file_service()) else {
        println!("race: it starts a program: run it as `with programs race`");
        return 2;
    };
    let Ok(init) = services.lookup("init") else {
        println!("race: init would not be asked for");
        return 2;
    };
    let Some(image) = read(&files, file.trim_start_matches('/')) else {
        println!("race: cannot read {file}");
        return 2;
    };
    println!("race: {rounds} rounds a probe, seed {seed}");
    let mut odd: Vec<String> = Vec::new();

    match probe_sends(rounds, seed) {
        Some(s) => {
            println!(
                "race: sends: {} delivered, {} refused without TRANSFER, {} refused not held, {} otherwise",
                s.delivered, s.refused_no_transfer, s.refused_not_held, s.other
            );
            if s.delivered == 0 || s.refused_no_transfer + s.refused_not_held == 0 {
                odd.push(String::from("sends: the race was not seen both ways"));
            }
        }
        None => odd.push(String::from("sends: could not be set up")),
    }
    match probe_composes(rounds, seed) {
        Some(c) => {
            println!("race: compositions: {} made and checked, {} refused", c.made, c.refused);
            if c.made == 0 || c.refused == 0 {
                odd.push(String::from("compositions: the race was not seen both ways"));
            }
        }
        None => odd.push(String::from("compositions: could not be set up")),
    }
    match probe_receives(rounds, init, image, &file) {
        Some(r) => {
            println!(
                "race: receives: {} written, {} refused, {} buffers taken away, {} sentinel pages checked",
                r.received, r.refused, r.remapped, r.checked
            );
            if r.received == 0 || r.refused == 0 || r.remapped == 0 || r.checked == 0 {
                odd.push(String::from("receives: the race was not seen both ways"));
            }
            if SENDER_SHORT.load(Ordering::SeqCst) {
                odd.push(String::from("receives: the sender did not send every message"));
            }
        }
        None => odd.push(String::from("receives: the sender could not be started")),
    }
    for o in &odd {
        println!("race: odd: {o}");
    }
    let escapes = ESCAPES.load(Ordering::SeqCst);
    println!("race: done - 3 probes, {rounds} rounds each, {escapes} escapes, {} odd", odd.len());
    if escapes == 0 && odd.is_empty() { 0 } else { 1 }
}

/// The file `path` in a memory object of its own.
fn read(files: &taaj::files::Files, path: &str) -> Option<Handle> {
    let size = files.size(path).ok()?;
    let memory = taaj::memory_create(size).ok()?;
    match files.read_into(path, memory) {
        Ok(got) if got == size => Some(memory),
        _ => {
            let _ = taaj::close(memory);
            None
        }
    }
}

/// Asks init to start `race WORDS...` from `image`, with `stdin` as its
/// standard input - as escape's `start` does, the kernel's log passed on
/// if this program may write there.
fn start(init: Handle, image: Handle, file: &str, words: &[&str], stdin: Option<Handle>) -> Option<Handle> {
    let lent = taaj::duplicate(image, rights::READ | rights::TRANSFER).ok()?;
    let (reply, theirs) = taaj::channel_create().ok()?;
    let mut encoded = [0u8; 128];
    let length = abi::arguments::encode(words.iter().copied(), &mut encoded)?;
    let request = abi::init::Run {
        kind: abi::init::IMAGE | abi::init::REPLY | if taaj::may_log() { abi::init::LOG } else { 0 },
        flags: if stdin.is_some() { abi::startup::STDIN as u16 } else { 0 },
        name: "race",
        directory: "",
        file,
        arguments: &encoded[..length],
    };
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let size = request.encode(&mut message)?;
    let handles: Vec<Handle> = [Some(lent), stdin, Some(theirs)].into_iter().flatten().collect();
    if taaj::send(init, &message[..size], &handles).is_err() {
        for handle in handles {
            let _ = taaj::close(handle);
        }
        let _ = taaj::close(reply);
        return None;
    }
    let mut answer = [0u8; 64];
    let mut handle = [0u64; 1];
    let process = match taaj::receive(reply, &mut answer, &mut handle) {
        Ok((2, 1)) if &answer[..2] == b"ok" => Some(handle[0]),
        _ => None,
    };
    let _ = taaj::close(reply);
    process
}
