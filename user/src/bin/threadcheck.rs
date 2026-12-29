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
//! busy. Nice 19 is the background class (K99): asked by a plain send,
//! it never runs to answer (the answer is waited for 200 ms). Asked by
//! `channel_call`, it is lent its client's nice 0 - woken at it, and
//! kept at it while requests wait - and a fair thread of that weight,
//! owed time, takes a CPU from a nice-5 one at once: it answers the
//! waiting request, then the call's, and then each call.
//!
//! Then the classes and budgets (K97-K100), on one CPU that the threads
//! compete for:
//! - nice 0 against nice 5 shares it about 3 to 1 (their weights), not
//!   all to nothing; nice 19 (background) gets nothing beside nice 0;
//! - a thread on a scheduling context of 2 ms in 10 gets about a
//!   quarter of what a thread beside it with no budget gets (20% to
//!   80%); contexts more important than the ceiling are refused;
//! - a client on a context of 5 ms in 50 that calls a server doing 12.5
//!   ms of work per call pays for it: three calls take 350 ms, where
//!   without the context they take 38 (K98).
//!
//! Then the program's own data copied on write under readers
//! (cow-race-1): 64 blocks of 4 KiB of an initialised static - its
//! file's pages until written (K87) - each written once by the main
//! thread while three threads read every block in turn. The line counts
//! the machine's pages they lie in: 64 with 4 KiB pages, 16 or 17 with
//! 16 KiB, 4 or 5 with 64 KiB (k161-pagesize-2). A read that met a page between
//! its entry's taking away and its copy's mapping was a fault the kernel
//! took for the program's, and killed it.
//!
//! `threadcheck share N` (K100): N busy threads, all on CPU 1, for ten
//! seconds, counting what they get through in each tenth of a second
//! (by the clock, so that two such programs' counts line up). Two run
//! side by side by thread-test.sh, with 3 threads and with 1, get about
//! the same: a process has one share, however many threads it has.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use taaj::println;
use taaj::sync::Mutex;

taaj::program!(main);

const THREADS: u64 = 4;
const ROUNDS: u64 = 5000;

fn main() -> i64 {
    let arguments = taaj::arguments();
    if arguments.first().map(|a| a.as_str()) == Some("share") {
        share(arguments.get(1).and_then(|n| n.parse().ok()).unwrap_or(1));
        return 0;
    }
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
    cow_reads();
    discarded_reads();
    // Before the timing checks: a K98 bound missed on a loaded host
    // must not hide it.
    shared_futexes();
    robust_lists();
    call_reply();
    wait_unless();
    lent_priority();
    classes();
    client_pays();
    0
}

/// OBJECT_WAIT_UNLESS (wait-unless-1): the object wait, unless a word
/// has moved - each way it can end. The word moved wins over a ready
/// channel (it is read before anything is looked at), a word in place
/// leaves the wait as OBJECT_WAIT_FOR_NS's, and a bad word or request is
/// refused, not waited on.
fn wait_unless() {
    use taaj::Error;
    let (tx, rx) = taaj::channel_create().expect("a channel");
    let entries = [[rx, abi::wait::READY]];
    let word = 7u32;
    let soon = || Some(taaj::monotonic_ns() + 2_000_000);
    // Nothing ready, the word in place: a wait to the deadline.
    assert_eq!(taaj::object_wait_unless_ns(&entries, soon(), &word, 7), Ok(None), "a word in place waits");
    // The word moved: Changed at once, with no deadline at all.
    assert_eq!(taaj::object_wait_unless_ns(&entries, None, &word, 6), Err(Error::Changed), "a moved word ends it at once");
    taaj::send(tx, b"x", &[]).expect("a message");
    // A message ready, the word in place: its index, as any wait's.
    assert_eq!(taaj::object_wait_unless_ns(&entries, None, &word, 7), Ok(Some(0)), "a ready channel");
    // A message ready, the word moved: Changed all the same.
    assert_eq!(taaj::object_wait_unless_ns(&entries, None, &word, 8), Err(Error::Changed), "the word before the channel");
    // Not aligned, a value past u32, and an address with nothing there.
    let unaligned = (&word as *const u32 as usize + 1) as *const u32;
    assert_eq!(taaj::object_wait_unless_ns(&entries, None, unaligned, 7), Err(Error::InvalidArgument));
    let far = taaj::syscall(abi::call::OBJECT_WAIT_UNLESS, entries.as_ptr() as u64, 1, [0u64, &word as *const u32 as u64, 1 << 32].as_ptr() as u64);
    assert_eq!(abi::decode(far), Err(Error::InvalidArgument), "an expected value past u32");
    assert!(taaj::object_wait_unless_ns(&entries, None, 16 as *const u32, 7).is_err(), "a word nobody mapped");
    // No entries (ppoll with no descriptors, TheJat-WSL's mail 288): a
    // wait for the deadline or a signal only. libc's clib check covers
    // the signal; here, the deadline and the word.
    let none: [[taaj::Handle; 2]; 0] = [];
    let started = taaj::monotonic_ns();
    assert_eq!(taaj::object_wait_unless_ns(&none, Some(started + 2_000_000), &word, 7), Ok(None), "no entries: a wait to the deadline");
    assert!(taaj::monotonic_ns() >= started + 2_000_000, "no entries: it waited until the deadline");
    assert_eq!(taaj::object_wait_unless_ns(&none, None, &word, 9), Err(Error::Changed), "no entries, the word moved: at once");
    let _ = taaj::close(tx);
    let _ = taaj::close(rx);
    println!("threadcheck: OBJECT_WAIT_UNLESS: a moved word ends the wait at once, before a ready channel; a word in place waits as OBJECT_WAIT_FOR_NS; no entries waits for the deadline; bad words refused");
}

/// CHANNEL_CALL_REPLY (call-reply-1): a request on a channel every
/// client shares, its answer at an end of the caller's own whose far end
/// the request carries - as libc asks init. Every way it can end, each
/// against what a send and then a receive would do (TheJat-WSL's rules,
/// mailbox 244): a send that fails waits for nothing and leaves the
/// handles with the caller; a request sent stays sent whatever the wait
/// does, and says so.
fn call_reply() {
    use taaj::{CallReplyError as Failed, Error};
    let ticks = || taaj::ticks();
    // Nothing waiting at `end`, now.
    let empty = |end: taaj::Handle| matches!(taaj::object_wait_until(&[end], ticks()), Ok(None));
    let (shared, server) = taaj::channel_create().expect("the shared channel");
    let mut reply = [0u8; 16];
    let mut got = [0u64; 1];

    // 1. Answered: the server takes the request and its handle, and
    // answers on that handle.
    let serving = taaj::thread::spawn(move || {
        let mut request = [0u8; 16];
        let mut handles = [0u64; 1];
        for _ in 0..2 {
            let (n, count) = taaj::receive(server, &mut request, &mut handles).expect("a request");
            assert_eq!((&request[..n], count), (&b"Q"[..], 1), "the request and its answer channel");
            taaj::send(handles[0], b"A", &[]).expect("the answer");
            taaj::close(handles[0]).expect("closed");
        }
    })
    .expect("the server");
    let (mine, theirs) = taaj::channel_create().expect("an answer channel");
    assert_eq!(taaj::call_reply(shared, b"Q", &[theirs], mine, &mut reply, &mut got, None), Ok((1, 0)));
    assert_eq!(reply[0], b'A');
    // The same through a send and a receive.
    let (mine2, theirs2) = taaj::channel_create().expect("an answer channel");
    taaj::send(shared, b"Q", &[theirs2]).expect("sent");
    assert_eq!(taaj::receive(mine2, &mut reply, &mut got), Ok((1, 0)));
    assert_eq!(reply[0], b'A', "a send and a receive answered the same");
    serving.join();
    taaj::close(mine2).expect("closed");

    // 2. Refused before anything is sent: a channel without SEND, a reply
    // end without RECEIVE, a number that is no handle. The handle the
    // request would carry is still the caller's, and the server has
    // nothing.
    // (Case 1's handle went with its request: a new pair here.)
    let (mine, theirs) = taaj::channel_create().expect("an answer channel");
    let receive_only = taaj::duplicate(shared, taaj::rights::RECEIVE).expect("a copy that cannot send");
    let send_only = taaj::duplicate(mine, taaj::rights::SEND).expect("a copy that cannot receive");
    for (what, channel, end, error) in [
        ("a channel it cannot send on", receive_only, mine, Error::AccessDenied),
        ("a reply end it cannot receive at", shared, send_only, Error::AccessDenied),
        ("a channel that is no handle", 0x7777_0001, mine, Error::InvalidHandle),
        ("a reply end that is no handle", shared, 0x7777_0001, Error::InvalidHandle),
    ] {
        let made = taaj::call_reply(channel, b"Q", &[theirs], end, &mut reply, &mut got, None);
        assert_eq!(made, Err(Failed { error, sent: false }), "{what}");
        assert!(empty(server), "{what}: a request was left behind");
    }
    // The two-call form: the send fails the same way...
    assert_eq!(taaj::send(receive_only, b"Q", &[]), Err(Error::AccessDenied));
    // ...but a reply end that cannot receive is found only after the
    // send there; call_reply finds it first, and sends nothing.
    taaj::close(receive_only).expect("closed");
    taaj::close(send_only).expect("closed");

    // 3. The server gone: PeerClosed, not sent, as a send's.
    let (gone, far) = taaj::channel_create().expect("a channel");
    taaj::close(far).expect("closed");
    assert_eq!(taaj::send(gone, b"Q", &[]), Err(Error::PeerClosed));
    assert_eq!(taaj::call_reply(gone, b"Q", &[theirs], mine, &mut reply, &mut got, None), Err(Failed { error: Error::PeerClosed, sent: false }));
    taaj::close(gone).expect("closed");

    // 4. The server's queue full: QueueFull, not sent.
    let (full, far) = taaj::channel_create().expect("a channel");
    while taaj::send(full, b"x", &[]).is_ok() {}
    assert_eq!(taaj::send(full, b"Q", &[]), Err(Error::QueueFull));
    assert_eq!(taaj::call_reply(full, b"Q", &[theirs], mine, &mut reply, &mut got, None), Err(Failed { error: Error::QueueFull, sent: false }));
    taaj::close(full).expect("closed");
    taaj::close(far).expect("closed");
    // After all the refusals the handle is still the caller's, and works.
    taaj::send(theirs, b"still mine", &[]).expect("the handle a refused call would have carried");
    assert_eq!(taaj::receive(mine, &mut reply, &mut got), Ok((10, 0)));

    // 5. No answer by the deadline: TimedOut, sent - and the request is
    // there for the server, with its handle.
    assert_eq!(taaj::call_reply(shared, b"Q", &[theirs], mine, &mut reply, &mut got, Some(ticks() + 3)), Err(Failed { error: Error::TimedOut, sent: true }));
    let mut request = [0u8; 16];
    let mut carried = [0u64; 1];
    assert_eq!(taaj::receive_until(server, &mut request, &mut carried, ticks()), Ok((1, 1)), "the request stayed sent");
    // Answered late: the answer waits at the reply end, received there.
    taaj::send(carried[0], b"late", &[]).expect("a late answer");
    assert_eq!(taaj::receive(mine, &mut reply, &mut got), Ok((4, 0)));
    // The same through a send and a receive with a deadline.
    taaj::send(shared, b"Q", &[carried[0]]).expect("sent");
    assert_eq!(taaj::receive_until(mine, &mut reply, &mut got, ticks() + 3), Err(Error::TimedOut));
    assert_eq!(taaj::receive_until(server, &mut request, &mut carried, ticks()), Ok((1, 1)));

    // 6. The server takes the request and drops its answer channel:
    // PeerClosed, sent.
    let dropping = taaj::thread::spawn(move || {
        let mut request = [0u8; 16];
        let mut handles = [0u64; 1];
        taaj::receive(server, &mut request, &mut handles).expect("a request");
        taaj::close(handles[0]).expect("dropped, unanswered");
    })
    .expect("a server that drops it");
    let (lone, lone_far) = taaj::channel_create().expect("an answer channel");
    assert_eq!(taaj::call_reply(shared, b"Q", &[lone_far], lone, &mut reply, &mut got, None), Err(Failed { error: Error::PeerClosed, sent: true }));
    dropping.join();
    taaj::close(lone).expect("closed");

    // 7. An answer bigger than the buffer: BufferTooSmall, sent - and the
    // answer stays, for a receive with room.
    let big = taaj::thread::spawn(move || {
        let mut request = [0u8; 16];
        let mut handles = [0u64; 1];
        taaj::receive(server, &mut request, &mut handles).expect("a request");
        taaj::send(handles[0], &[7u8; 64], &[]).expect("a big answer");
        taaj::close(handles[0]).expect("closed");
    })
    .expect("a server with a big answer");
    let mut small = [0u8; 8];
    assert_eq!(taaj::call_reply(shared, b"Q", &[carried[0]], mine, &mut small, &mut got, None), Err(Failed { error: Error::BufferTooSmall, sent: true }));
    big.join();
    let mut room = [0u8; 64];
    assert_eq!(taaj::receive(mine, &mut room, &mut got), Ok((64, 0)), "the answer kept");

    taaj::close(mine).expect("closed");
    taaj::close(shared).expect("closed");
    taaj::close(server).expect("closed");
    println!("threadcheck: call_reply - answered, refused before sending (4 ways), peer gone, queue full, timed out, dropped, too big: all as a send and a receive, all passed");
}

/// The blocks of `COW`: a program's initialised data, in its file. A
/// block is 4 KiB, the smallest page: with 4 KiB pages each block is a
/// page of its own; with 16 or 64 KiB pages 4 or 16 blocks share one,
/// and the first write to any of them makes that page's copy. Blocks of
/// the largest page would put 4 MiB of data in the file (k161-pagesize-1
/// left it so); the line counts the real pages instead.
const COW_PAGES: usize = 64;
/// What each byte of them holds until written.
const COW_MARK: u8 = 0x5A;

#[repr(C, align(4096))]
struct Pages([[u8; 4096]; COW_PAGES]);

/// How many of the machine's pages `blocks` blocks of 4096 bytes from
/// `start` touch: the pages their first and last bytes are in, and every
/// page between.
fn pages_touched(start: usize, blocks: usize, page_size: usize) -> usize {
    if blocks == 0 {
        return 0;
    }
    let end = start + blocks * 4096 - 1;
    end / page_size - start / page_size + 1
}

/// Initialised, so in .data - the file's pages, shared until written -
/// not .bss, which is the kernel's zeroed pages.
static mut COW: Pages = Pages([[COW_MARK; 4096]; COW_PAGES]);

/// cow-race-1: each page of `COW` written once - its copy made, its
/// entry taken away and the copy's put in (`own_copy`) - while three
/// threads read every page, over and over. Each read finds the mark, and
/// none is taken for the program's own fault.
fn cow_reads() {
    const READERS: usize = 3;
    let stop = Arc::new(AtomicBool::new(false));
    let reads = Arc::new(AtomicU64::new(0));
    let mut readers = Vec::new();
    for _ in 0..READERS {
        let (stop, reads) = (stop.clone(), reads.clone());
        readers.push(
            taaj::thread::spawn(move || {
                let mut count = 0u64;
                while !stop.load(Ordering::Relaxed) {
                    for page in 0..COW_PAGES {
                        // SAFETY: a byte of a static nobody writes (only
                        // byte 0 of each page is written), read through
                        // a raw pointer.
                        let byte = unsafe { (&raw const COW.0[page][8]).read_volatile() };
                        assert_eq!(byte, COW_MARK, "page {page} read its mark");
                    }
                    count += 1;
                }
                reads.fetch_add(count, Ordering::Relaxed);
            })
            .expect("a reader"),
        );
    }
    // Every reader at work before the first copy.
    taaj::sleep(2);
    for page in 0..COW_PAGES {
        // SAFETY: byte 0 of each page is this thread's alone.
        unsafe { (&raw mut COW.0[page][0]).write_volatile(!COW_MARK) };
        // A moment between copies, for the readers to come round.
        core::hint::spin_loop();
    }
    taaj::sleep(1);
    stop.store(true, Ordering::Relaxed);
    for reader in readers {
        reader.join();
    }
    for page in 0..COW_PAGES {
        // SAFETY: the readers have ended.
        let (written, kept) = unsafe { ((&raw const COW.0[page][0]).read_volatile(), (&raw const COW.0[page][8]).read_volatile()) };
        assert_eq!((written, kept), (!COW_MARK, COW_MARK), "page {page} kept what was written and what was not");
    }
    // The machine's pages copied, not the 4 KiB blocks: with bigger
    // pages the blocks share pages, and "64 pages" was untrue (k161-pagesize-2).
    let start = (&raw const COW) as usize;
    let pages = pages_touched(start, COW_PAGES, taaj::page_size() as usize);
    println!(
        "threadcheck: {pages} pages of the program's own data ({COW_PAGES} blocks of 4 KiB) copied on write while {READERS} threads read them ({} rounds), all passed (cow-race-1)",
        reads.load(Ordering::Relaxed)
    );
}

/// unmap-walk-1's bug 1: a page of reserved memory only read maps the
/// zero page (K92). Given back (`memory_discard`, MADV_DONTNEED) and
/// then written, it maps a frame of its own - and a thread on another
/// CPU that read it before must read what was written, not the zero
/// page its CPU remembered. The kernel made the CPUs forget a discarded
/// range only when a frame came back, and the zero page is nobody's to
/// give back, so the reader went on reading zeros.
///
/// Each round: the page given back (its frame, if any) and read by the
/// reader - the zero page now in its CPU's TLB; given back again (only
/// the zero page in it) and written; then the reader reads it, and must
/// find the round's number. It does not touch the page between, so
/// nothing but the kernel's shootdown makes its CPU forget.
fn discarded_reads() {
    const ROUNDS: u64 = 200;
    /// Reads of the written page per round: one stale one is enough.
    const LOOKS: u32 = 64;
    // What the threads say to each other: 1 read it (expect 0), 2 read,
    // 3 written (read it, expect the round), 4 checked, 5 stop.
    let phase = Arc::new(AtomicU64::new(0));
    let stale = Arc::new(AtomicU64::new(0));
    let page = taaj::memory_reserve(taaj::page_size(), true).expect("a page of reserved memory") as usize;
    let wait = |phase: &AtomicU64, want: u64| {
        let mut spins = 0u64;
        while phase.load(Ordering::SeqCst) != want {
            core::hint::spin_loop();
            spins += 1;
            assert!(spins < 4_000_000_000, "threadcheck: discarded reads: no answer in phase {want}");
        }
    };
    let reader = {
        let (phase, stale) = (phase.clone(), stale.clone());
        taaj::thread::spawn(move || {
            let page = page as *const u64;
            loop {
                let mut spins = 0u64;
                let now = loop {
                    match phase.load(Ordering::SeqCst) {
                        n @ (1 | 3 | 5) => break n,
                        _ => {
                            core::hint::spin_loop();
                            spins += 1;
                            assert!(spins < 4_000_000_000, "threadcheck: discarded reads: the reader was never told");
                        }
                    }
                };
                match now {
                    1 => {
                        // SAFETY: the reserved page, mapped for the whole
                        // check; only main writes it, and not now.
                        assert_eq!(unsafe { page.read_volatile() }, 0, "a page given back reads as zeros");
                        phase.store(2, Ordering::SeqCst);
                    }
                    3 => {
                        let round = ROUND.load(Ordering::SeqCst);
                        for _ in 0..LOOKS {
                            // SAFETY: as above; main wrote it before phase 3.
                            if unsafe { page.read_volatile() } != round {
                                stale.fetch_add(1, Ordering::Relaxed);
                                break;
                            }
                        }
                        phase.store(4, Ordering::SeqCst);
                    }
                    _ => return,
                }
            }
        })
        .expect("a reader")
    };
    for round in 1..=ROUNDS {
        // Its frame from the round before goes, and the reader reads the
        // zero page.
        taaj::memory_discard(page as *mut u8, taaj::page_size()).expect("the page given back");
        phase.store(1, Ordering::SeqCst);
        wait(&phase, 2);
        // Only the zero page in it now: given back, then written.
        taaj::memory_discard(page as *mut u8, taaj::page_size()).expect("the page given back again");
        // SAFETY: the reserved page; the reader does not read it until
        // phase 3.
        unsafe { (page as *mut u64).write_volatile(round) };
        ROUND.store(round, Ordering::SeqCst);
        phase.store(3, Ordering::SeqCst);
        wait(&phase, 4);
    }
    phase.store(5, Ordering::SeqCst);
    reader.join();
    let stale = stale.load(Ordering::Relaxed);
    assert_eq!(stale, 0, "threadcheck: {stale} of {ROUNDS} rounds read the zero page after a discarded page was written (unmap-walk-1)");
    println!("threadcheck: a page given back while only read, then written, is read as written on another CPU ({ROUNDS} rounds), all passed (unmap-walk-1)");
}

/// The round `discarded_reads` wrote.
static ROUND: AtomicU64 = AtomicU64::new(0);

/// K211: a futex word in a memory object mapped twice is one word -
/// a thread asleep on it through one mapping is woken through the
/// other by `futex_wake_shared`, as a thread of another program that
/// maps the object would wake it. A private wake there finds nobody.
fn shared_futexes() {
    use core::sync::atomic::AtomicU32;
    let memory = taaj::memory_create(taaj::page_size()).expect("a memory object");
    let one = taaj::memory_map(memory, true).expect("the object mapped") as usize;
    let two = taaj::memory_map(memory, true).expect("the object mapped again") as usize;
    assert_ne!(one, two, "two mappings at two addresses");
    // SAFETY: the object's first word, through its second mapping,
    // which stays mapped while this runs.
    let b = unsafe { &*(two as *const AtomicU32) };
    let asleep = taaj::thread::spawn(move || {
        // SAFETY: the same word, through the first mapping.
        let a = unsafe { &*(one as *const AtomicU32) };
        while a.load(Ordering::SeqCst) == 0 {
            let _ = taaj::futex_wait_shared(a, 0, 0);
        }
    })
    .expect("a thread");
    // Until it is asleep: each try wakes it if it is, and it goes back
    // to sleep while the word is 0. A private wake never finds it.
    let mut woken = 0;
    for _ in 0..500 {
        taaj::sleep(1);
        assert_eq!(taaj::futex_wake(b, 1), 0, "a private wake through another mapping woke a shared waiter");
        woken = taaj::futex_wake_shared(b, 1);
        if woken == 1 {
            break;
        }
    }
    assert_eq!(woken, 1, "a shared waiter through one mapping was not woken through the other (K211)");
    b.store(1, Ordering::SeqCst);
    taaj::futex_wake_shared(b, 1);
    asleep.join();
    // A deadline: no one wakes it, and it gives up.
    let at = taaj::monotonic_ns() + 20_000_000;
    assert_eq!(taaj::futex_wait_shared(b, 1, at), Err(taaj::Error::TimedOut), "a shared wait's deadline");
    let _ = taaj::memory_unmap(one as *mut u8);
    let _ = taaj::memory_unmap(two as *mut u8);
    let _ = taaj::close(memory);
    println!("threadcheck: a futex word met through two mappings of one object, all passed (K211)");
}

/// K211: a thread's robust list walked by the kernel as the thread
/// ends - here by THREAD_EXIT, with no C library to mark anything. Its
/// words are in a memory object mapped twice, as a mutex shared with
/// another program would be; the waiter sleeps through the other
/// mapping, so the kernel's wake meets it by the object.
/// - a word it owns, waited on: marked "owner died", the waiter woken;
/// - a word another thread owns: untouched;
/// - the pending slot, owned (taken, not yet on the list): marked;
/// - a list that loops, and one with a bad pointer: walked as far as it
///   goes, the thread and the program none the worse.
fn robust_lists() {
    use abi::robust::{owner_of, OWNER_DIED, WAITING};
    use core::sync::atomic::AtomicU32;
    let memory = taaj::memory_create(taaj::page_size()).expect("a memory object");
    let one = taaj::memory_map(memory, true).expect("the object mapped") as usize;
    let two = taaj::memory_map(memory, true).expect("the object mapped again") as usize;
    /// Word `n` of the object, through the mapping at `base`.
    fn word(base: usize, n: usize) -> &'static AtomicU32 {
        // SAFETY: the object's words, through one of its mappings, which
        // stay mapped while the checks run.
        unsafe { &*((base + 4 * n) as *const AtomicU32) }
    }
    let main_owner = owner_of(taaj::sched_get(abi::sched::THREAD, 0, abi::sched::THREAD_ID).expect("this thread's number"));

    /// A list as abi::robust lays it out: the head, then the entries.
    #[repr(C)]
    struct List {
        first: u64,
        pending: u64,
        entries: [[u64; 2]; 4],
    }

    // One thread's end, its list made by `make` (given its owner, the
    // list's address, and its words' base): Some(the waiter's wait) if
    // `waited`, a word the thread owns that someone sleeps on.
    let ends = |make: fn(u32, u64, usize) -> List, waited: Option<usize>| {
        let ready = Arc::new(AtomicBool::new(false));
        let go = Arc::new(AtomicBool::new(false));
        let (r, g) = (ready.clone(), go.clone());
        let make_list = move |owner: u32| {
            let mut list = alloc::boxed::Box::new(List { first: 0, pending: 0, entries: [[0; 2]; 4] });
            let at = &*list as *const List as u64;
            *list = make(owner, at, one);
            list
        };
        let dying = taaj::thread::spawn(move || {
            let tid = taaj::sched_get(abi::sched::THREAD, 0, abi::sched::THREAD_ID).expect("its number");
            let list = make_list(owner_of(tid));
            taaj::robust_list_set(&*list as *const List as u64).expect("ROBUST_LIST_SET");
            r.store(true, Ordering::SeqCst);
            while !g.load(Ordering::SeqCst) {
                taaj::sleep(1);
            }
            // Ends here, by THREAD_EXIT, its list still set: the kernel
            // walks it. The list is leaked, as a killed thread's is.
            core::mem::forget(list);
        })
        .expect("a thread");
        while !ready.load(Ordering::SeqCst) {
            taaj::sleep(1);
        }
        let woken = Arc::new(AtomicBool::new(false));
        let waiter = waited.map(|n| {
            let woken = woken.clone();
            taaj::thread::spawn(move || {
                let w = word(two, n);
                let deadline = taaj::monotonic_ns() + 5_000_000_000;
                loop {
                    let value = w.load(Ordering::SeqCst);
                    if value & OWNER_DIED != 0 {
                        woken.store(true, Ordering::SeqCst);
                        return;
                    }
                    if taaj::futex_wait_shared(w, value, deadline) == Err(taaj::Error::TimedOut) {
                        return;
                    }
                }
            })
            .expect("a thread")
        });
        taaj::sleep(20); // the waiter asleep, as far as can be told
        go.store(true, Ordering::SeqCst);
        dying.join();
        waiter.map(|w| {
            w.join();
            woken.load(Ordering::SeqCst)
        })
    };

    // 1. Owned and waited on, another's, and pending.
    for n in 0..4 {
        word(one, n).store(0, Ordering::SeqCst);
    }
    word(one, 1).store(main_owner, Ordering::SeqCst);
    let woken = ends(
        |owner, at, base| {
            word(base, 0).store(owner | WAITING, Ordering::SeqCst);
            word(base, 2).store(owner, Ordering::SeqCst);
            let entry = |n: usize| at + 16 + 16 * n as u64;
            List {
                first: entry(0),
                pending: (base + 8) as u64,
                entries: [[entry(1), (base) as u64], [at, (base + 4) as u64], [0; 2], [0; 2]],
            }
        },
        Some(0),
    );
    assert_eq!(woken, Some(true), "the waiter on a robust word was not woken by its owner's end (K211)");
    assert_eq!(word(two, 0).load(Ordering::SeqCst), OWNER_DIED | WAITING, "an owned robust word marked");
    assert_eq!(word(two, 1).load(Ordering::SeqCst), main_owner, "another thread's word touched");
    assert_eq!(word(two, 2).load(Ordering::SeqCst), OWNER_DIED, "the pending slot's word marked");

    // 2. A loop: the two entries point at each other.
    word(one, 3).store(0, Ordering::SeqCst);
    ends(
        |owner, at, base| {
            word(base, 3).store(owner, Ordering::SeqCst);
            let entry = |n: usize| at + 16 + 16 * n as u64;
            List { first: entry(0), pending: 0, entries: [[entry(1), (base + 12) as u64], [entry(0), (base + 12) as u64], [0; 2], [0; 2]] }
        },
        None,
    );
    assert_eq!(word(two, 3).load(Ordering::SeqCst), OWNER_DIED, "a looping list's word marked once, the walk ended");

    // 3. A bad pointer after the first entry: what came before is done.
    word(one, 3).store(0, Ordering::SeqCst);
    word(one, 1).store(0, Ordering::SeqCst);
    ends(
        |owner, at, base| {
            word(base, 3).store(owner, Ordering::SeqCst);
            word(base, 1).store(owner, Ordering::SeqCst);
            let entry = |n: usize| at + 16 + 16 * n as u64;
            List { first: entry(0), pending: 0, entries: [[0xDEAD_0000, (base + 12) as u64], [at, (base + 4) as u64], [0; 2], [0; 2]] }
        },
        None,
    );
    assert_eq!(word(two, 3).load(Ordering::SeqCst), OWNER_DIED, "before the bad pointer: marked");
    assert_ne!(word(two, 1).load(Ordering::SeqCst) & OWNER_DIED, OWNER_DIED, "past the bad pointer: untouched");

    let _ = taaj::memory_unmap(one as *mut u8);
    let _ = taaj::memory_unmap(two as *mut u8);
    let _ = taaj::close(memory);
    println!("threadcheck: robust lists walked as their threads ended - owned words marked, a waiter woken, another's word kept, a loop and a bad pointer survived (K211)");
}

/// What a busy thread in `compete` runs as.
#[derive(Clone, Copy)]
enum As {
    Nice(i64),
    Context(taaj::Handle),
}

/// The CPU the class checks use: 1, not the one that keeps the time -
/// or 0 if it is the only one.
fn test_cpu() -> u64 {
    let cpus = taaj::sched_get(abi::sched::PROCESS, 0, abi::sched::AFFINITY).expect("the CPUs").count_ones();
    if cpus > 1 { 1 } else { 0 }
}

/// Threads as `threads` says, all on CPU `cpu`, busy together for `ms`:
/// how many rounds each got through.
fn compete(cpu: u64, threads: &[As], ms: u64) -> Vec<u64> {
    let go = Arc::new(AtomicBool::new(false));
    let stop = Arc::new(AtomicBool::new(false));
    let ready = Arc::new(AtomicU64::new(0));
    let counts: Vec<Arc<AtomicU64>> = threads.iter().map(|_| Arc::new(AtomicU64::new(0))).collect();
    let handles: Vec<_> = threads
        .iter()
        .zip(&counts)
        .map(|(&what, count)| {
            let (go, stop, ready, count) = (go.clone(), stop.clone(), ready.clone(), count.clone());
            taaj::thread::spawn(move || {
                taaj::sched_set(abi::sched::THREAD, 0, abi::sched::AFFINITY, 1 << cpu).expect("on the one CPU");
                // Ready first: a thread that makes itself background may
                // never run again beside a busy one, to say so.
                ready.fetch_add(1, Ordering::SeqCst);
                match what {
                    As::Nice(value) => nice(value),
                    As::Context(context) => taaj::sched_context_bind(context).expect("on the context"),
                }
                while !go.load(Ordering::Relaxed) {
                    core::hint::spin_loop();
                }
                let mut rounds = 0u64;
                while !stop.load(Ordering::Relaxed) {
                    rounds += 1;
                    if rounds % 1024 == 0 {
                        count.store(rounds, Ordering::Relaxed);
                    }
                    core::hint::spin_loop();
                }
            })
            .expect("a busy thread")
        })
        .collect();
    while ready.load(Ordering::SeqCst) < threads.len() as u64 {
        taaj::sleep_until_ns(taaj::monotonic_ns() + 1_000_000);
    }
    go.store(true, Ordering::Relaxed);
    taaj::sleep_until_ns(taaj::monotonic_ns() + ms * 1_000_000);
    // Read at the end of the time, before they are stopped: a starved
    // thread would otherwise count while the others wind down.
    let got: Vec<u64> = counts.iter().map(|c| c.load(Ordering::Relaxed)).collect();
    stop.store(true, Ordering::Relaxed);
    for handle in handles {
        handle.join();
    }
    got
}

/// K97, K99: see the top of the file.
fn classes() {
    let cpu = test_cpu();
    let got = compete(cpu, &[As::Nice(0), As::Nice(5)], 1000);
    let ratio = got[0] * 100 / got[1].max(1);
    println!("threadcheck: on one CPU, nice 0 and nice 5 got {} and {} rounds: {}.{:02} to 1 (their weights 3.06 to 1)", got[0], got[1], ratio / 100, ratio % 100);
    assert!(got[1] > 0, "a thread at nice 5 got nothing beside one at nice 0: priorities still strict (K99)");
    assert!((180..=500).contains(&ratio), "nice 0 and nice 5 shared a CPU {ratio}/100 to 1, not about 3 to 1 (K99)");

    let got = compete(cpu, &[As::Nice(0), As::Nice(19)], 500);
    println!("threadcheck: nice 0 and nice 19 (background) got {} and {} rounds", got[0], got[1]);
    assert!(got[1] * 20 < got[0], "a background thread (nice 19) ran beside a busy one at nice 0 (K99)");

    // A context of 2 ms in 10: a fifth of the CPU, beside a thread with
    // none that gets the rest - a quarter of its rounds.
    let context = taaj::sched_context_create(0, 2_000_000, 10_000_000).expect("a scheduling context");
    let got = compete(cpu, &[As::Context(context), As::Nice(0)], 1000);
    let ratio = got[0] * 100 / got[1].max(1);
    println!("threadcheck: on a context of 2 ms in 10, beside a thread with none: {} and {} rounds, {ratio}% (about 25)", got[0], got[1]);
    assert!((10..=45).contains(&ratio), "a thread on a budget of 2 ms in 10 got {ratio}% of an unlimited one's rounds, not about 25 (K97)");
    taaj::close(context).expect("closed");

    assert_eq!(taaj::sched_context_create(-5, 1_000_000, 10_000_000).err(), Some(taaj::Error::AccessDenied), "a context above the ceiling");
    assert_eq!(taaj::sched_context_create(0, 0, 10_000_000).err(), Some(taaj::Error::InvalidArgument), "a context of no time");
    assert_eq!(taaj::sched_context_create(0, 2, 1).err(), Some(taaj::Error::InvalidArgument), "more time than the period");
    let (one, other) = taaj::channel_create().expect("a channel");
    assert_eq!(taaj::sched_context_bind(one).err(), Some(taaj::Error::WrongType), "a channel taken as a context");
    taaj::close(one).expect("closed");
    taaj::close(other).expect("closed");
    println!("threadcheck: classes and budgets, all passed");
}

/// Busy for `us` microseconds by the clock.
fn busy_for_us(us: u64) {
    let until = taaj::monotonic_ns() + us * 1_000;
    while taaj::monotonic_ns() < until {
        core::hint::spin_loop();
    }
}

/// K98: see the top of the file. How long three calls take, from a
/// thread on `context` (or none), to a server doing `SERVED_US` for each.
fn three_calls(context: Option<taaj::Handle>) -> u64 {
    let (client, server_end) = taaj::channel_create().expect("a channel");
    let server = taaj::thread::spawn(move || {
        let mut request = [0u8; 8];
        loop {
            let (length, _) = taaj::receive(server_end, &mut request, &mut []).expect("a request");
            if request[0] == b'Q' {
                break;
            }
            busy_for_us(SERVED_US);
            taaj::send(server_end, &request[..length], &[]).expect("an answer");
        }
    })
    .expect("the server");
    let took = Arc::new(AtomicU64::new(0));
    let caller = {
        let took = took.clone();
        taaj::thread::spawn(move || {
            if let Some(context) = context {
                taaj::sched_context_bind(context).expect("on the context");
            }
            let mut reply = [0u8; 8];
            let start = taaj::monotonic_ns();
            for _ in 0..3 {
                taaj::call(client, b"C", &[], &mut reply, &mut [], None).expect("an answer");
            }
            took.store((taaj::monotonic_ns() - start) / 1_000_000, Ordering::SeqCst);
            taaj::send(client, b"Q", &[]).expect("the last request");
        })
        .expect("the caller")
    };
    caller.join();
    server.join();
    taaj::close(client).expect("closed");
    taaj::close(server_end).expect("closed");
    took.load(Ordering::SeqCst)
}

/// The server's work for each of the three calls: 12.5 ms, on a client's
/// budget of 5 ms in 50.
///
/// Not 10. A budget is paid in whole periods: the client, back from a
/// call, waits until the refill that pays what it owes and leaves it
/// something (`policy::Budget::throttled_until`, owed / capacity rounded
/// down). Interrupt time is not charged to anyone (`threads::charge`), so
/// a call of 10 ms is charged a few us less: the client owes just under
/// 5 ms, is let out at the next refill, and the three calls took 250 ms
/// where a call charged 10 ms exactly gave 300. Which one depended on
/// microseconds, and the bound of 270 failed now and then with every
/// call charged right (sched-31's bug 1, measured: back at 50, 150, 250
/// ms on the context's clock, or at 100, 200, 300). A call of 12.5 ms
/// leaves 7.5 ms owed, half way between two refills: charged anywhere
/// from 12.0 to 12.6 ms, the three calls take 350 ms every time, and a
/// call charged three quarters or less of its work brings them down to
/// 300 or less (the kernel's Budget simulated for every mix: the
/// journal entry).
const SERVED_US: u64 = 12_500;

fn client_pays() {
    let free = three_calls(None);
    let context = taaj::sched_context_create(0, 5_000_000, 50_000_000).expect("a scheduling context");
    let paying = three_calls(Some(context));
    taaj::close(context).expect("closed");
    println!("threadcheck: three calls of 12.5 ms of a server's work: {free} ms; from a client on 5 ms in 50: {paying} ms (350)");
    assert!(free < 150, "three calls of 12.5 ms took {free} ms with no budget");
    // 37.5 ms of the server's work on 5 ms in 50: back at 100, 250 and
    // 350 ms. At least 330: with any call charged three quarters of its
    // work or less, 300 at most (SERVED_US). 150 at first let a call
    // charged in part through; 270 (test-day-fixes) failed now and then
    // on calls charged right.
    assert!(paying >= 330, "a client on 5 ms in 50 made three calls of 12.5 ms in {paying} ms: the server's time was not all charged to it (K98)");
    println!("threadcheck: a server's time is charged to its client's budget, all passed");
}

/// How long each count covers, and how many there are: ten seconds.
/// The test types the second program's name while the first counts,
/// and the harness types a key in 80 to 300 ms (a QMP connection, then
/// a pause): up to 6 s for "threadcheck share 1". Four seconds, as at
/// first, left the two side by side only when typing was quick - and
/// often not at all (boot-3's journal, bug 2).
const BUCKET_NS: u64 = 100_000_000;
const BUCKETS: usize = 100;

/// K100: `threadcheck share N` - see the top of the file. Prints the
/// counts with the clock's tenth of a second of the first.
fn share(threads: usize) {
    taaj::sched_set(abi::sched::PROCESS, 0, abi::sched::AFFINITY, 1 << test_cpu()).expect("on the one CPU");
    let first = taaj::monotonic_ns() / BUCKET_NS + 1;
    let counts: Arc<Vec<AtomicU64>> = Arc::new((0..BUCKETS).map(|_| AtomicU64::new(0)).collect());
    let handles: Vec<_> = (0..threads)
        .map(|_| {
            let counts = counts.clone();
            taaj::thread::spawn(move || loop {
                let mut rounds = 0u64;
                while rounds < 4096 {
                    rounds += 1;
                    core::hint::spin_loop();
                }
                let now = taaj::monotonic_ns() / BUCKET_NS;
                if now >= first + BUCKETS as u64 {
                    break;
                }
                if now >= first {
                    counts[(now - first) as usize].fetch_add(rounds, Ordering::Relaxed);
                }
            })
            .expect("a busy thread")
        })
        .collect();
    for handle in handles {
        handle.join();
    }
    let mut line = alloc::format!("threadcheck share {threads}: from {first}:");
    for count in counts.iter() {
        line.push_str(&alloc::format!(" {}", count.load(Ordering::Relaxed) / 4096));
    }
    println!("{line}");
}

/// This thread's priority, as a nice value.
fn nice(value: i64) {
    taaj::sched_set(abi::sched::THREAD, 0, abi::sched::PRIORITY, abi::sched::level(value)).expect("a priority");
}

fn median(mut times: Vec<u64>) -> u64 {
    times.sort_unstable();
    times[times.len() / 2]
}

/// What the server of `lent_priority` says of itself, for the stall dump
/// of its loop of many calls (gaps-1): lend-race-1's "call N of many was
/// not answered in 2 s" was seen once in 10 loaded boots, and nothing
/// told a lost wake-up from a server that had the request and was not
/// run, or from the whole machine stopped by its host. Relaxed atomics
/// only: nothing here waits, and the loop's timing is not changed.
struct Probe {
    /// The "M" requests the server has received, and answered.
    received: AtomicU64,
    answered: AtomicU64,
    /// Whether it is at (or on its way to) its receive - else it holds a
    /// request, not answered yet - and when that last changed (ns).
    waiting: AtomicBool,
    changed_ns: AtomicU64,
}

impl Probe {
    fn new() -> Probe {
        Probe { received: AtomicU64::new(0), answered: AtomicU64::new(0), waiting: AtomicBool::new(false), changed_ns: AtomicU64::new(0) }
    }

    fn set(&self, waiting: bool) {
        self.waiting.store(waiting, Ordering::Relaxed);
        self.changed_ns.store(taaj::monotonic_ns(), Ordering::Relaxed);
    }

    /// (received, answered, waiting, ms since its state changed).
    fn read(&self) -> (u64, u64, bool, u64) {
        let since = taaj::monotonic_ns().saturating_sub(self.changed_ns.load(Ordering::Relaxed)) / 1_000_000;
        (self.received.load(Ordering::Relaxed), self.answered.load(Ordering::Relaxed), self.waiting.load(Ordering::Relaxed), since)
    }
}

/// The stall dump (gaps-1), for call `many` (0-based) of the loop, not
/// answered in time: the server's state and the channel's queue (the
/// "M" requests sent and not received), then again a second later, and
/// how far the busy threads got in that second - and what that points
/// to. Said on the log before the test fails.
fn stall_dump(probe: &Probe, many: u64, spins: &[Arc<AtomicU64>]) -> alloc::string::String {
    let sent = many + 1;
    let spun = || spins.iter().map(|spin| spin.load(Ordering::Relaxed)).sum::<u64>();
    let (received, answered, waiting, since) = probe.read();
    let before = spun();
    taaj::sleep_until_ns(taaj::monotonic_ns() + 1_000_000_000);
    let (received_later, answered_later, waiting_later, since_later) = probe.read();
    let spun_then = spun() - before;
    // Not at its receive, it holds a request (received more than it
    // answered) or is between an answer and its next receive (as many):
    // lend-race-1's moment - its loan given back, its CPU taken there.
    let state = |waiting: bool, received: u64, answered: u64| match (waiting, received > answered) {
        (true, _) => "at its receive (or on its way there)",
        (false, true) => "holding a request, not answered",
        (false, false) => "between its answer and its next receive",
    };
    // A call that timed out leaves its request sent (`taaj::call`).
    let queued = sent.saturating_sub(received);
    let verdict = if spun_then == 0 {
        "nothing ran for a second, not even the busy threads: the whole machine stalled (its host)"
    } else if received_later > received || answered_later > answered {
        "the server went on a second later: late, not lost - held back, not left asleep"
    } else if waiting && queued > 0 {
        "the server was at its receive with a request in its queue for a second more: a lost wake-up (or a server preempted on its way there and never run again)"
    } else if received > answered {
        "the server had the request and was not run: not a wake-up - no CPU given to it (its loan)"
    } else if queued > 0 {
        "the server was between its answer and its next receive, the request in its queue, and not run for a second more: its loan given back and its CPU taken there (lend-race-1's moment), not a wake-up"
    } else {
        "the server received the request and answered it before the dump: its caller was not woken in time (the answer came after the 2 s, or the caller's wake-up was lost)"
    };
    alloc::format!(
        "threadcheck: stall dump, call {many}: the server {} ({since} ms), {received} of {sent} requests received, {answered} answered, {queued} in the channel's queue; a second later {} ({since_later} ms), {received_later} received, {answered_later} answered; the busy threads spun {spun_then} rounds of 4096 in that second - {verdict}",
        state(waiting, received, answered),
        state(waiting_later, received_later, answered_later)
    )
}

/// K65: see the top of the file.
fn lent_priority() {
    const BUSY: usize = 4;
    const CALL_ROUNDS: usize = 21;
    let (client, server_end) = taaj::channel_create().expect("a channel");
    let probe = Arc::new(Probe::new());
    let served = probe.clone();
    let server = taaj::thread::spawn(move || {
        nice(19);
        let mut request = [0u8; 8];
        // The first request, the test's hello (below): answered, and the
        // next waited for, in one call (CHANNEL_REPLY_RECEIVE). Lent
        // nice 0 by the hello, this thread keeps that loan until it is in
        // its channel's queue of waiters (ipc.rs `receive_serving`), so
        // the busy threads cannot starve it before every later call can
        // find it. With the answer copied straight to the waiting caller
        // - the usual way - the kernel also joins the queue before the
        // caller is woken and gives the loan back with interrupts off
        // right after (threads.rs `wake_and_wait`): when the hello's call
        // returns, the server is back at its own nice 19 for the plain
        // request. (An answer queued because the caller was not yet
        // waiting wakes it at once; the server, still lent, gets there a
        // moment later - well before the plain request, 50 ms on.)
        // Answered by a send and then a receive, the server could lose
        // its CPU between the two still lent nice 0 and in no queue, and
        // take the plain request with that loan: held back 100 ms there,
        // it did (lend-stall-1).
        let (length, _) = taaj::receive(server_end, &mut request, &mut []).expect("the hello");
        assert_eq!(&request[..length], b"H", "the hello first");
        let (mut length, _) = taaj::reply_receive(server_end, server_end, b"H", &[], &mut request, &mut [], None).map_err(|e| e.error).expect("a request");
        loop {
            // Its own priority is its own while it serves: a loan is
            // not a change anyone else sees.
            let level = taaj::sched_get(abi::sched::THREAD, 0, abi::sched::PRIORITY).expect("its priority");
            assert_eq!(abi::sched::priority(level), 19, "the server's own priority stays nice 19");
            taaj::send(server_end, &request[..length], &[]).expect("an answer");
            if request[0] == b'M' {
                served.answered.fetch_add(1, Ordering::Relaxed);
            }
            if request[0] == b'Q' {
                break;
            }
            served.set(true);
            length = taaj::receive(server_end, &mut request, &mut []).expect("a request").0;
            if request[0] == b'M' {
                served.received.fetch_add(1, Ordering::Relaxed);
            }
            served.set(false);
        }
    })
    .expect("the server");
    // The server waiting for requests first, before the busy threads
    // take every CPU: at nice 19 it would otherwise never run to wait at
    // all, and a call lends only to a server that waits at its end - a
    // thread that has not yet is nobody the channel knows (lend-stall-1).
    // A sleep of 20 ms was the wait once; on a busy host the server had
    // not got to its receive by then, and the first call below stalled
    // until something let a background thread run (30 s in one run, 282
    // s with the server held back 100 ms). A call is the wait now, its
    // answer a reply_receive (above): however late the server runs, it
    // stays lent nice 0 until it is in its queue of waiters - in it
    // already when this returns, as a rule (see the server).
    let mut hello = [0u8; 8];
    taaj::call(client, b"H", &[], &mut hello, &mut [], None).expect("the server's first answer");
    assert_eq!(hello[0], b'H', "the server's first answer");
    let stop = Arc::new(AtomicBool::new(false));
    let mut busy = Vec::new();
    // How far each busy thread got, in rounds of 4096 spins: for the
    // stall dump only (a store per round, to a counter of its own).
    let spins: Vec<Arc<AtomicU64>> = (0..BUSY).map(|_| Arc::new(AtomicU64::new(0))).collect();
    for spin in &spins {
        let stop = stop.clone();
        let spin = spin.clone();
        busy.push(
            taaj::thread::spawn(move || {
                nice(5);
                let mut rounds = 0u64;
                while !stop.load(Ordering::Relaxed) {
                    for _ in 0..4096 {
                        core::hint::spin_loop();
                    }
                    rounds += 1;
                    spin.store(rounds, Ordering::Relaxed);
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
    // And many, one after the other (lend-race-1): between an answer and
    // the next request the server gives its loan back, and a tick may
    // take its CPU for a busy thread just then. It must be where the next
    // call finds it, to be lent to: given back too early, about one such
    // moment in many was never answered. With a deadline, so a lost one
    // is said here, not waited for until the test's end.
    let started = taaj::monotonic_ns();
    let mut many = 0;
    while taaj::monotonic_ns() - started < 1_500_000_000 {
        let answered = taaj::call(client, b"M", &[], &mut reply, &mut [], Some(taaj::ticks() + 200));
        if !(answered.is_ok() && reply[0] == b'M') {
            println!("{}", stall_dump(&probe, many, &spins));
        }
        assert!(answered.is_ok() && reply[0] == b'M', "call {many} of many was not answered in 2 s: its server, between two requests, was lent nothing");
        many += 1;
    }
    println!("threadcheck: {many} calls one after the other to a server at nice 19, every one answered");
    taaj::call(client, b"Q", &[], &mut reply, &mut [], None).expect("the server's last answer");
    stop.store(true, Ordering::Relaxed);
    server.join();
    for thread in busy {
        thread.join();
    }
    let called = median(called) / 1000;
    println!("threadcheck: a server at nice 19, {BUSY} threads busy at nice 5: a plain request not answered in 200 ms; with a call, both in {first} us; then calls {called} us (median)");
    // Lent nice 0 it is in the fair class with the busy threads, but of
    // three times their weight, and woken owed time: its deadline is the
    // earliest, and it takes a CPU at once (K99's wake-up preemption) -
    // a round trip is two switches, tens of microseconds
    // (a millisecond or so emulated). Not lent, it never runs at all
    // (the plain request above). The limit is loose, for a loaded host:
    // anything finite is the loan working.
    assert!(first < 50_000 && called < 50_000, "channel_call took {first} us, then {called} us: the server was not lent its client's priority");
    println!("threadcheck: a server is lent its client's priority, all passed");
}
