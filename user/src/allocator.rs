//! The heap of a user program: `Box`, `Vec`, `String`, `BTreeMap`.
//!
//! The allocator is the kernel's own (the `heap` crate); only where its
//! memory comes from differs. The kernel maps frames into its heap area
//! itself. A user program asks for memory the way it asks for anything:
//! a system call. It reserves address space (MEMORY_RESERVE) and hands
//! it to the heap as a new region; the kernel gives each page a frame
//! when it is first touched, so a region costs what is used of it.
//!
//! Each region is a separate reservation, and the kernel puts a guard
//! page after every one, so regions never touch and never merge. To
//! keep their number small, each one is at least as big as the heap
//! already is (doubling it), between 1 MiB and 4 GiB.
//!
//! Small blocks - 8 KiB or less, aligned to 16 or less - are not the
//! list's (j115-11). The heap is a first-fit list, O(n) in its free
//! blocks, and a program holding hundreds of thousands of small blocks
//! (fs, its block cache's maps, with a cache of a quarter of its memory)
//! walked a list fragmented by them on every allocation: fs spent 12.6 s
//! of CPU in a 13.9 s cargo build. They are cut instead from pieces of
//! 64 KiB, one size class each (`heap::pieces`, as libc's malloc has
//! since J88): a block taken or given back is O(1). A piece is taken
//! from the list, and goes back to it when all its blocks are free and
//! its class has another; each class keeps one, so a program taking and
//! freeing one block over and over does not make and break a piece each
//! time. Which way a block went is decided by its layout alone, which
//! `dealloc` is given too.
//!
//! Since pages are taken only when touched, running out shows then, not
//! here: a program past its memory limit is ended at the page that
//! would pass it (with "out of memory" in the log), as Linux does with
//! overcommitted memory. What fails here is only address space.
//! Freeing 64 KiB or more gives the whole pages it frees back to the
//! kernel (MEMORY_DISCARD, entry 102): they stop counting against the
//! program's limit, and the address space stays the heap's, each page
//! zeroed again when next used. Smaller frees keep their pages - one
//! system call per free would cost more than the memory is worth - but
//! libc's small blocks come back in 64 KiB pieces when a piece empties
//! (libc/src/memory.rs), and so are given back then. Everything goes
//! back when the program exits, with its address space.
//!
//! A zeroed allocation (`alloc_zeroed`: calloc, `vec![0; n]`) writes
//! only where it must (malloc-large-1). Memory a region has never handed
//! out is zero still, as the kernel gave it (`heap::fresh` follows a mark
//! per region), so a block cut from there is written nothing but its
//! first 16 bytes; a big one cut where blocks were before has the kernel
//! zero its whole pages (MEMORY_DISCARD, ZERO_BY_PAGES) and only its two
//! ends written. Written whole, a big block's every page was faulted in
//! and charged, though the program might touch a few of them - and then
//! written a second time.
//!
//! A heap may be swapped (K208): with the switch on - by default since
//! swap-default-1; `heap_from_swap(false)`, or TAAJ_HEAP=reserved for a
//! C program, turns it off - and "swap" among the program's names (every
//! program and service is given it, but those swapd works through), each
//! new region is a piece made of swapd's paged memory - a
//! swap object (E5) the program makes itself, so its pages count against
//! it, asking on a pager channel swapd gave its heap's session. When
//! memory runs short the kernel sends such pages to swapd, which keeps
//! them in /var/swap. A piece is at most 64 MiB (the kernel keeps 16
//! bytes a page of a paged object from the start). Anything missing -
//! the name, swapd, room in its file - and the region is reserved memory,
//! as without the switch.

use core::alloc::{GlobalAlloc, Layout};
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering};

use crate::sync::Lock;

use heap::fresh::Fresh;
use heap::pieces::{self, Pieces};
use heap::Heap;

const REGION_MIN: u64 = 1 << 20;
const REGION_MAX: u64 = 4 << 30;
/// The smallest free whose pages go back to the kernel.
const GIVE_BACK_MIN: usize = 64 << 10;
/// The smallest zeroed block, not fresh, whose whole pages the kernel
/// zeroes (MEMORY_DISCARD: each zero at its next touch, nothing until
/// then) rather than this writing them (malloc-large-1). Writing every
/// page of a big block faults in those the program never touches, and
/// a page freed with a free of GIVE_BACK_MIN or more is gone already,
/// so writing it is a fault and a page zeroed twice; one system call
/// costs less than that from 64 KiB. Below, writing wins. A region that
/// refuses the discard (a swap piece without ZERO) is written as before.
const ZERO_BY_PAGES: usize = 64 << 10;

/// The biggest piece of a swapped heap (K208); a block bigger than this
/// has a piece of its own, its size.
const PIECE_MAX: u64 = 64 << 20;


/// Whether the heap is to grow from swap (K208): `heap_from_swap`. On
/// by default (swap-default-1): a program not given "swap" finds so at
/// its first growth - one lookup - and the switch is off for good.
static SWAP_WANTED: AtomicBool = AtomicBool::new(true);
/// A channel to ask for a session on instead of the registry's "swap"
/// (0: none): `heap_swap_service`, for tests.
static SWAP_SERVICE: AtomicU64 = AtomicU64::new(0);
/// Regions made of swap pieces, and of reserved memory, so far: for
/// tests and measurements (`heap_regions`).
static SWAP_PIECES: AtomicU64 = AtomicU64::new(0);
static RESERVED_REGIONS: AtomicU64 = AtomicU64::new(0);
/// Heap sessions swapd gave: more than one if swapd ended and was
/// started again.
static SESSIONS: AtomicU64 = AtomicU64::new(0);

/// A swapped heap's session with swapd (K208): both 0 until asked for.
struct SwapSession {
    /// The program's end of the session: pieces are registered on it.
    session: crate::Handle,
    /// The sending end of the session's pager channel, which each piece
    /// is made to ask on.
    pager: crate::Handle,
    /// The next piece's key: each is new in the session.
    next_key: u64,
    /// swapd will not be had (no "swap" given, or it refused): not asked
    /// again - the heap reserves memory as it always has.
    off: bool,
    /// swapd could not be had just now (no answer in ANSWER_WAIT, gone
    /// while it restarts, full): not asked again before this tick (0:
    /// not waiting). Before K293 that was off for good, so a program
    /// started while swapd was slow never got a swapped heap.
    again_at: u64,
    /// The wait before the next ask, doubled at each failure from
    /// AGAIN_FIRST up to AGAIN_MOST; back to the first when one works.
    again_wait: u64,
    /// A piece swapd did not answer for in time: still mapped, its answer
    /// channel still open, the answer taken when it comes (`late_piece`).
    /// Before, it was unmapped and forgotten - but swapd reads the Piece
    /// later all the same and keeps it, its file stretch and a slot of
    /// the machine's 256 (the review of k293-1): each slow time leaked
    /// one, and with K293's asking again, again and again. No other piece
    /// is asked for while one is late: at most one at a time.
    late: Option<Late>,
}

/// A piece asked for, not yet answered (see `SwapSession::late`).
struct Late {
    answer: crate::Handle,
    start: *mut u8,
    size: u64,
}

/// The first wait before swapd is asked again after it could not be had
/// (K293): 10 s, then twice as long each time, up to 10 minutes. Each
/// ask may wait ANSWER_WAIT under the heap's lock, so not often.
const AGAIN_FIRST: u64 = 10 * abi::TICKS_PER_SECOND;
const AGAIN_MOST: u64 = 600 * abi::TICKS_PER_SECOND;

/// Why swapd could not be had: for good, or for now (K293).
enum NotHad {
    ForGood,
    ForNow,
}

impl NotHad {
    /// An error from asking swapd: lasting (it refused the request, or
    /// the name is not given) or passing (no answer in time, swapd gone
    /// - restarted on the same name - or out of room).
    fn of(error: crate::Error) -> NotHad {
        match error {
            crate::Error::TimedOut | crate::Error::PeerClosed | crate::Error::OutOfMemory | crate::Error::Interrupted => NotHad::ForNow,
            _ => NotHad::ForGood,
        }
    }
}

impl SwapSession {
    /// swapd not had: off for good, or until `again_at`.
    fn not_had(&mut self, why: NotHad) {
        match why {
            NotHad::ForGood => self.off = true,
            NotHad::ForNow => {
                let wait = self.again_wait.clamp(AGAIN_FIRST, AGAIN_MOST);
                self.again_at = crate::ticks().saturating_add(wait).max(1);
                self.again_wait = (wait * 2).min(AGAIN_MOST);
            }
        }
    }
}

struct UserHeap {
    /// One thread at a time. A futex lock (sync.rs): taking it when
    /// nobody else wants it is one atomic instruction; a thread that
    /// finds it taken sleeps instead of spinning.
    locked: Lock,
    heap: core::cell::UnsafeCell<Heap>,
    /// Reached under `locked` too.
    swap: core::cell::UnsafeCell<SwapSession>,
    /// The small blocks' pieces (j115-11), under `locked` too.
    pieces: core::cell::UnsafeCell<Pieces>,
    /// Bytes of small blocks in use, and of pieces the list has given:
    /// `heap_usage` counts the blocks, not the pieces around them.
    /// Under `locked` too.
    small: core::cell::UnsafeCell<Small>,
    /// What of each region has never been handed out, and is zero
    /// still (malloc-large-1): `alloc_zeroed` writes nothing there.
    /// Under `locked` too.
    fresh: core::cell::UnsafeCell<Fresh>,
}

/// What the pieces hold (j115-11).
struct Small {
    in_use: usize,
    pieces: usize,
}

// SAFETY: `heap` is reached only while `locked` is held.
unsafe impl Sync for UserHeap {}

#[global_allocator]
static HEAP: UserHeap = UserHeap {
    locked: Lock::new(),
    heap: core::cell::UnsafeCell::new(Heap::empty()),
    swap: core::cell::UnsafeCell::new(SwapSession { session: 0, pager: 0, next_key: 0, off: false, again_at: 0, again_wait: AGAIN_FIRST, late: None }),
    pieces: core::cell::UnsafeCell::new(Pieces::new()),
    small: core::cell::UnsafeCell::new(Small { in_use: 0, pieces: 0 }),
    fresh: core::cell::UnsafeCell::new(Fresh::new()),
};

/// A piece's layout: PIECE bytes, aligned to PIECE.
const PIECE_LAYOUT: Layout = match Layout::from_size_align(pieces::PIECE, pieces::PIECE) {
    Ok(layout) => layout,
    Err(_) => panic!("a piece's layout"),
};

/// The class a block of `layout` is cut from, or None if it is the
/// list's: bigger than the largest class, or aligned to more than 16.
/// Decided by the layout alone, so `dealloc` finds the same answer.
fn small_class(layout: Layout) -> Option<usize> {
    if layout.align() > pieces::ALIGNMENT {
        return None;
    }
    pieces::class_of(layout.size().max(1))
}

/// A block of `layout` from the list, growing the heap when it has no
/// room: null if no region can be had. And whether it is fresh - never
/// handed out before, so zero but for its first UNIT bytes
/// (malloc-large-1, `heap::fresh`); every block from the list is noted
/// there, or the marks would be wrong.
fn from_list(heap: &mut Heap, swap: &mut SwapSession, fresh: &mut Fresh, layout: Layout) -> (*mut u8, bool) {
    loop {
        if let Some(pointer) = heap.allocate(layout) {
            return (pointer, fresh.take(pointer as usize, heap::block_bytes(&layout)));
        }
        // Room for this request even at its worst alignment.
        let needed = layout.size() as u64 + layout.align() as u64;
        if !grow(heap, swap, fresh, needed) {
            return (ptr::null_mut(), false); // `alloc` turns this into a panic
        }
    }
}

/// Gives a block of `layout` back to the list - and, for 64 KiB or more,
/// the whole pages it frees back to the kernel. Under the lock: once it
/// is let go, another thread may be handed these pages, and what it
/// wrote would be lost.
///
/// # Safety
/// `pointer` came from the list with this layout and is not in use.
unsafe fn to_list(heap: &mut Heap, pointer: *mut u8, layout: Layout) {
    // SAFETY: the caller's promise is the heap's requirement too.
    let merged = unsafe { heap.deallocate(pointer, layout) };
    if layout.size() >= GIVE_BACK_MIN {
        let freed = (pointer as usize, layout.size());
        if let Some((start, length)) = heap::pages_to_give_back(merged, freed, crate::page_size() as usize) {
            let _ = crate::memory_discard(start as *mut u8, length as u64);
        }
    }
}

impl UserHeap {
    fn with_all<R>(&self, f: impl FnOnce(&mut Heap, &mut SwapSession, &mut Pieces, &mut Small, &mut Fresh) -> R) -> R {
        // Read once: the same hooks end the part as began it.
        // SAFETY: null, or a `&'static HeapRegion` (`heap_region`).
        let region = unsafe { REGION.load(Ordering::Acquire).as_ref() };
        if let Some(region) = region {
            (region.enter)();
        }
        self.locked.lock();
        // SAFETY: the lock is held, so these are the only references.
        let result = unsafe { f(&mut *self.heap.get(), &mut *self.swap.get(), &mut *self.pieces.get(), &mut *self.small.get(), &mut *self.fresh.get()) };
        self.locked.unlock();
        if let Some(region) = region {
            (region.leave)();
        }
        result
    }
}

/// What a program with signal handlers runs around the heap's lock
/// (signal-safe-1; libc's threads.rs): `enter` before it is taken, so
/// that no handler runs on the thread while it is held, and `leave`
/// after it is let go - which delivers what came meanwhile. A handler
/// runs wherever its thread was, inside alloc or dealloc too: one that
/// allocated (a write() once did, cmake-hang-1; malloc in a handler is
/// common) waited for the lock its own thread held, for ever. Nothing
/// else here knows of signals - a program of this crate's alone has no
/// handlers, and pays one load and a branch.
pub struct HeapRegion {
    pub enter: fn(),
    pub leave: fn(),
}

static REGION: AtomicPtr<HeapRegion> = AtomicPtr::new(ptr::null_mut());

/// Sets the heap's `HeapRegion`: from a program's start (libc's), before
/// any handler is installed and once whatever `enter` and `leave` need
/// is there (libc's thread pointer). The heap's lock is not held then,
/// so no part began with other hooks or none.
pub fn heap_region(region: &'static HeapRegion) {
    REGION.store(ptr::from_ref(region).cast_mut(), Ordering::Release);
}

/// Makes a new region of at least `bytes` and gives it to `heap`: a
/// swap piece if the switch is on and one can be had (K208), else
/// reserved memory.
fn grow(heap: &mut Heap, swap: &mut SwapSession, fresh: &mut Fresh, bytes: u64) -> bool {
    let Some(rounded) = bytes.checked_next_multiple_of(crate::page_size()) else { return false };
    let size = rounded.max(heap.total() as u64).clamp(REGION_MIN, REGION_MAX).max(rounded);
    if let Some((start, piece)) = late_piece(swap) {
        SWAP_PIECES.fetch_add(1, Ordering::Relaxed);
        // SAFETY: mapped when it was asked for, writable, `piece` bytes,
        // untouched since (not registered until now); kept for good.
        unsafe { heap.add_region(start as usize, piece as usize) };
        fresh.add(start as usize, piece as usize);
        if piece >= rounded {
            return true;
        }
    }
    if SWAP_WANTED.load(Ordering::Relaxed) && rounded <= abi::MEMORY_MAX && swap.late.is_none() {
        let piece = size.min(PIECE_MAX).max(rounded);
        if let Some(start) = swap_piece(swap, piece) {
            SWAP_PIECES.fetch_add(1, Ordering::Relaxed);
            // SAFETY: just mapped, writable, `piece` bytes, used by
            // nothing else; the mapping lasts as long as the program.
            unsafe { heap.add_region(start as usize, piece as usize) };
            fresh.add(start as usize, piece as usize);
            return true;
        }
    }
    if size > abi::RESERVE_MAX {
        return false; // bigger than any reservation can be
    }
    let Ok(start) = crate::memory_reserve(size, true) else { return false };
    RESERVED_REGIONS.fetch_add(1, Ordering::Relaxed);
    // SAFETY: just reserved, writable, `size` bytes, used by nothing else.
    unsafe { heap.add_region(start as usize, size as usize) };
    fresh.add(start as usize, size as usize);
    true
}

/// A swap piece of `size` bytes (a whole number of pages), mapped
/// writable: None if none can be had - and, if swapd cannot be had at
/// all, the switch is off for good. Called under the heap's lock: it
/// allocates nothing.
fn swap_piece(swap: &mut SwapSession, size: u64) -> Option<*mut u8> {
    // Twice: a session whose swapd has ended (it is restarted on the same
    // name) is asked for again, once.
    // A service given for a test (`heap_swap_service`): a new session
    // on it. The one there was is never closed - its pieces are mapped,
    // and swapd serves them while its handles are open - only no longer
    // the one new pieces come from.
    if SWAP_SERVICE.load(Ordering::Relaxed) != 0 {
        swap.session = 0;
        swap.pager = 0;
        swap.off = false;
        swap.again_at = 0;
    }
    for _ in 0..2 {
        if swap.off {
            return None;
        }
        // Waiting before asking again: reserved memory meanwhile. A tick
        // read only on this path, the heap growing.
        if swap.again_at != 0 {
            if crate::ticks() < swap.again_at {
                return None;
            }
            swap.again_at = 0;
        }
        if swap.session == 0 {
            // No names known yet - libc's start allocates before it has
            // its startup handles (`__taaj_c_start`: threads::init, then
            // set_startup) - or none given: reserved memory this time,
            // and the switch left on. Turned off for good here, a C
            // program given "swap" never had a swapped heap (heapswapc,
            // swap-default-1's second boot: 0 sessions). Nothing asked:
            // `services` only reads the startup handles' count.
            if SWAP_SERVICE.load(Ordering::Relaxed) == 0 && crate::heap_names().is_none() {
                return None;
            }
            match open_session() {
                Ok((session, pager)) => {
                    SESSIONS.fetch_add(1, Ordering::Relaxed);
                    swap.session = session;
                    swap.pager = pager;
                    swap.again_wait = AGAIN_FIRST;
                }
                Err(why) => {
                    swap.not_had(why);
                    return None;
                }
            }
        }
        match add_piece(swap, size) {
            Err(crate::Error::PeerClosed) => {
                let _ = crate::close(swap.session);
                let _ = crate::close(swap.pager);
                swap.session = 0;
                swap.pager = 0;
            }
            // No answer in time: this piece is not had, nor are others
            // asked for until the wait (K293); the session is kept - a
            // slow swapd is not a gone one.
            Err(crate::Error::TimedOut) => {
                swap.not_had(NotHad::ForNow);
                return None;
            }
            Err(_) => return None,
            Ok(start) => return Some(start),
        }
    }
    None
}

/// The answer on `answer`: OK, Err(OutOfMemory) for FULL, or the error.
/// One handle with it, if one came.
pub(crate) fn given(answer: crate::Handle) -> Result<Option<crate::Handle>, crate::Error> {
    // Not for ever: this waits under the heap's lock, and every thread
    // that allocates would wait with it (k208-1 review, 6). A swapd that
    // does not answer in ANSWER_WAIT is TimedOut.
    let result = answer_within(answer, crate::ticks() + crate::ANSWER_WAIT);
    let _ = crate::close(answer);
    result
}

/// As `given`, waiting until `deadline`, and `answer` left open.
fn answer_within(answer: crate::Handle, deadline: u64) -> Result<Option<crate::Handle>, crate::Error> {
    let mut reply = [0u8; 8];
    let mut handles = [0u64; 1];
    let (n, count) = crate::receive_until(answer, &mut reply, &mut handles, deadline)?;
    let handle = (count == 1).then_some(handles[0]);
    match protocols::swap::Given::decode(&reply[..n]) {
        Some(protocols::swap::Given { status: 0 }) => Ok(handle),
        status => {
            if let Some(handle) = handle {
                let _ = crate::close(handle);
            }
            Err(if status == Some(protocols::swap::Given { status: 1 }) { crate::Error::OutOfMemory } else { crate::Error::InvalidArgument })
        }
    }
}

/// A Kept answer on `answer` (swap 2): OK and its two handles,
/// Err(OutOfMemory) for FULL, or the error. Not for ever, as `given`.
pub(crate) fn kept(answer: crate::Handle) -> Result<(crate::Handle, crate::Handle), crate::Error> {
    let mut reply = [0u8; 8];
    let mut handles = [0u64; 2];
    let received = crate::receive_until(answer, &mut reply, &mut handles, crate::ticks() + crate::ANSWER_WAIT);
    let _ = crate::close(answer);
    let (n, count) = received?;
    match (protocols::swap::Kept::decode(&reply[..n]), count) {
        (Some(protocols::swap::Kept { status: 0 }), 2) => Ok((handles[0], handles[1])),
        (status, _) => {
            for &handle in &handles[..count.min(2)] {
                let _ = crate::close(handle);
            }
            Err(if status == Some(protocols::swap::Kept { status: 1 }) { crate::Error::OutOfMemory } else { crate::Error::InvalidArgument })
        }
    }
}

/// A heap's session asked of swapd on "swap": (the session's sending
/// end, the pager channel's sending end). HeapSession (swap 2): swapd
/// makes both channels and keeps their receiving ends - this program
/// holds no end swapd reads (swapd-hostile-1).
fn open_session() -> Result<(crate::Handle, crate::Handle), NotHad> {
    // A small buffer for the name: this runs inside `alloc`, on whatever
    // stack the allocating thread has (k208-1 review).
    let service = match SWAP_SERVICE.swap(0, Ordering::Relaxed) {
        // No names: given nothing, for good. "swap" not found: not given,
        // or not there yet - a service started before swapd (every
        // service's heap may be swapped since k286-2, and most start
        // first), or swapd being started again - so asked again after a
        // while (K293's AGAIN_FIRST, doubling to AGAIN_MOST): a lookup
        // then, which the registry does not log for "swap".
        0 => crate::heap_names().ok_or(NotHad::ForGood)?.lookup_short(protocols::swap::NAME).map_err(|error| match error {
            crate::services::ServiceError::NotFound => NotHad::ForNow,
            crate::services::ServiceError::Unreachable(error) => NotHad::of(error),
        })?,
        given => given,
    };
    let mut message = [0u8; 8];
    let sent = crate::channel_create().and_then(|(answer, answer_theirs)| {
        let length = protocols::swap::HeapSession.encode(&mut message).ok_or(crate::Error::InvalidArgument)?;
        match crate::send(service, &message[..length], &[answer_theirs]) {
            Ok(()) => Ok(answer),
            Err(error) => {
                let _ = crate::close(answer);
                let _ = crate::close(answer_theirs);
                Err(error)
            }
        }
    });
    let _ = crate::close(service);
    let answer = sent.map_err(NotHad::of)?;
    // Kept's handles: `memory` the pager channel's end, `channel` the
    // session's.
    kept(answer).map(|(pager, session)| (session, pager)).map_err(NotHad::of)
}

/// A piece made, registered on the session and mapped. PeerClosed if
/// swapd has ended.
fn add_piece(swap: &mut SwapSession, size: u64) -> Result<*mut u8, crate::Error> {
    let key = swap.next_key;
    swap.next_key += 1;
    // Zero-filled by the kernel (ZERO, k208-zero-1): a page never stored
    // is not asked of swapd. A kernel without it refuses the flag, and
    // swapd then answers every first touch with zeros.
    let memory = match crate::memory_paged_flags(size, swap.pager, key, abi::pager::SWAP | abi::pager::ZERO) {
        Err(crate::Error::InvalidArgument) => crate::memory_paged(size, swap.pager, key, true)?,
        made => made?,
    };
    // Mapped before it is registered: a piece swapd keeps a stretch for
    // is then never one the heap cannot use (k208-1 review). Nothing
    // touches it until it is registered.
    let start = match crate::memory_map(memory, true) {
        Ok(start) => start,
        Err(error) => {
            let _ = crate::close(memory);
            return Err(error);
        }
    };
    let registered = crate::duplicate(memory, abi::rights::WRITE | abi::rights::TRANSFER).and_then(|theirs| {
        let (answer, answer_theirs) = match crate::channel_create() {
            Ok(ends) => ends,
            Err(error) => {
                let _ = crate::close(theirs);
                return Err(error);
            }
        };
        let mut message = [0u8; 24];
        let length = protocols::swap::Piece { key, size }.encode(&mut message).ok_or(crate::Error::InvalidArgument)?;
        if let Err(error) = crate::send(swap.session, &message[..length], &[answer_theirs, theirs]) {
            for handle in [answer, answer_theirs, theirs] {
                let _ = crate::close(handle);
            }
            return Err(error);
        }
        // No answer in time: late, kept to be answered (`late_piece`).
        match answer_within(answer, crate::ticks() + crate::ANSWER_WAIT) {
            Err(crate::Error::TimedOut) => Err(crate::Error::TimedOut).inspect_err(|_| swap.late = Some(Late { answer, start, size })),
            done => {
                let _ = crate::close(answer);
                done.map(|_| ())
            }
        }
    });
    // The mapping holds the piece (swapd's copy does not: swap-restart-1,
    // the piece goes with this program): the handle is not
    // needed again. Not registered: not used either - unless late, then
    // kept mapped until swapd says.
    let _ = crate::close(memory);
    match registered {
        Ok(()) => {
            swap.again_wait = AGAIN_FIRST;
            Ok(start)
        }
        Err(error) => {
            if swap.late.is_none() {
                let _ = crate::memory_unmap(start);
            }
            Err(error)
        }
    }
}

/// The late piece's answer, if it has come (k293 review): Some((start,
/// size)) if swapd took it - the heap's now; else, if swapd refused it or
/// is gone, unmapped and forgotten. While no answer: None, and it waits.
fn late_piece(swap: &mut SwapSession) -> Option<(*mut u8, u64)> {
    let late = swap.late.as_ref()?;
    if !matches!(crate::poll(&[late.answer]), Ok(Some(_))) {
        return None;
    }
    let late = swap.late.take()?;
    let answer = answer_within(late.answer, crate::ticks());
    let _ = crate::close(late.answer);
    match answer {
        Ok(_) => {
            swap.again_wait = AGAIN_FIRST;
            Some((late.start, late.size))
        }
        Err(_) => {
            let _ = crate::memory_unmap(late.start);
            None
        }
    }
}

// SAFETY: `alloc` returns null or a block of the heap of at least
// `layout`'s size and alignment, handed to no one else until `dealloc`
// gives it back (heap crate, tested on the host); `dealloc` is given only
// what `alloc` returned, with its layout - GlobalAlloc's contract on the
// caller. `with` keeps two threads out of the heap at once.
unsafe impl GlobalAlloc for UserHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.with_all(|heap, swap, pieces, small, fresh| match small_class(layout) {
            Some(class) => {
                let block = pieces.take(class, || {
                    let (piece, _) = from_list(heap, swap, fresh, PIECE_LAYOUT);
                    if !piece.is_null() {
                        small.pieces += pieces::PIECE;
                    }
                    piece
                });
                if !block.is_null() {
                    small.in_use += pieces::class_size(class);
                }
                block
            }
            None => from_list(heap, swap, fresh, layout).0,
        })
    }

    /// As `alloc`, all of it zero (calloc, `vec![0; n]`): written only
    /// where it may not be (malloc-large-1). A block of the list never
    /// handed out before is zero already, as the kernel gave it, but for
    /// a free block's header in its first UNIT bytes (`heap::fresh`);
    /// one that was, of ZERO_BY_PAGES or more, has the kernel zero its
    /// whole pages (`heap::zero`); the rest is written.
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let (block, fresh) = match small_class(layout) {
            // SAFETY: GlobalAlloc's contract, passed on.
            Some(_) => (unsafe { self.alloc(layout) }, false),
            None => self.with_all(|heap, swap, _, _, fresh| from_list(heap, swap, fresh, layout)),
        };
        if block.is_null() {
            return block;
        }
        let size = layout.size();
        // SAFETY: the block is `size` bytes, this caller's alone; the
        // pages heap::zero hands MEMORY_DISCARD lie inside it (tested on
        // the host). Outside the lock: no other thread has these bytes.
        unsafe {
            if fresh {
                block.write_bytes(0, size.min(Fresh::HEADER));
            } else if size >= ZERO_BY_PAGES {
                heap::zero(block, size, crate::page_size() as usize, |start, length| {
                    crate::memory_discard(start as *mut u8, length as u64).is_ok()
                });
            } else {
                block.write_bytes(0, size);
            }
        }
        block
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        self.with_all(|heap, _, pieces, small, _| match small_class(layout) {
            Some(class) => {
                small.in_use -= pieces::class_size(class);
                // SAFETY: the caller's promise - `pointer` came from
                // `alloc` with this layout, so from `take` of this class -
                // is give's; a piece released came from the list with
                // PIECE_LAYOUT.
                unsafe {
                    pieces.give(pointer, |piece| {
                        small.pieces -= pieces::PIECE;
                        // Back to the list only, its pages kept, as a
                        // small free's always were: one at a class's
                        // edge, taken and given over and over, would
                        // otherwise be a system call and a page fault
                        // each time.
                        heap.deallocate(piece, PIECE_LAYOUT);
                    })
                }
            }
            // SAFETY: as above, from the list.
            None => unsafe { to_list(heap, pointer, layout) },
        });
    }
}

/// Whether the heap's new regions are to be swap pieces (K208): on by
/// default (swap-default-1). It takes effect at the heap's next growth;
/// regions already made stay what they are. On, it needs "swap" among
/// the program's names; without it, or swapd, the heap goes on as if
/// it were off.
pub fn heap_from_swap(on: bool) {
    SWAP_WANTED.store(on, Ordering::Relaxed);
}

/// For tests (heapswap's `deaf`): the heap's next session is asked for
/// on `service` - which it then owns - not on the registry's "swap"; at
/// its next growth, even if it has a session already (swap-default-1:
/// the program's start made one), whose handles are then kept open, so
/// what it holds is still served, and the switch on again if it was off.
#[doc(hidden)]
pub fn heap_swap_service(service: crate::Handle) {
    SWAP_SERVICE.store(service, Ordering::Relaxed);
}

/// (regions made of swap pieces, regions of reserved memory, sessions
/// swapd gave) so far (K208): for tests and measurements.
pub fn heap_regions() -> (u64, u64, u64) {
    (SWAP_PIECES.load(Ordering::Relaxed), RESERVED_REGIONS.load(Ordering::Relaxed), SESSIONS.load(Ordering::Relaxed))
}

/// (bytes in use, bytes the heap holds), for programs that report it.
/// A small block counts its class's size; the free room in pieces
/// (j115-11) is not in use.
pub fn heap_usage() -> (usize, usize) {
    HEAP.with_all(|heap, _, _, small, _| (heap.used() - small.pieces + small.in_use, heap.total()))
}

/// How many free blocks the heap's list holds: what each allocation may
/// walk (first fit). For programs that report it (the file service's
/// times, smallfiles-3).
pub fn heap_free_blocks() -> usize {
    HEAP.with_all(|heap, _, _, _, _| heap.free_blocks())
}
