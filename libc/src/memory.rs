//! malloc, free, calloc, realloc: memory a C program asks for while it
//! runs - and strdup, the one string function that needs it.
//!
//! The heap is not new. Every Rust program on this system already has
//! one (user/src/allocator.rs, over the `heap` crate): `Vec` and
//! `String` use it. These functions are that same heap under C's names.
//!
//! One thing does not fit, and it is the interesting part. Rust's
//! allocator must be told the size of a block when the block is given
//! back - the type knows it, so it costs nothing. C's `free(p)` is told
//! only the address. So somebody has to remember the size, and here it
//! is this file: every block is asked for 16 bytes bigger than the
//! program wanted, the size is written in those first 16 bytes, and the
//! program is given the address just after them.
//!
//!     what the heap handed over
//!     |
//!     v
//!     +----------------+--------------------------------+
//!     | size (8) + pad |  the bytes the program asked for |
//!     +----------------+--------------------------------+
//!                      ^
//!                      |
//!                      what malloc returns, and free is given
//!
//! `free` steps back 16 bytes, reads the size, and can then give the
//! block back as Rust requires.
//!
//! And aligned_alloc, for a block on a stricter boundary than 16 (C++
//! asks for one for `new` of an over-aligned type). Its header is the
//! alignment's size, not 16, so that what follows it is aligned too;
//! the size and the alignment are in its last 16 bytes, just in front
//! of the address returned, where free always looks:
//!
//!     +---------------- ... --+------+-------+---------------------+
//!     |  padding              | size | align |  the program's bytes |
//!     +---------------- ... --+------+-------+---------------------+
//!     ^ the heap's block      ^ -16    ^ -8  ^ returned
//!
//! malloc's blocks keep 16 in the "align" word, so free can tell how
//! far back their start is - 16 bytes - the same way.
//!
//! Blocks of 8 KiB or less, header included, do not go to the heap at
//! all. The heap is a list of free blocks in address order (the `heap`
//! crate), simple and O(n): every allocation walks it for the first
//! block big enough, every free walks it for the place to put the block
//! back. A C or C++ program makes and frees small blocks by the million -
//! LLVM's TableGen took three minutes over work the host does in a
//! second - and the list grows with them. So each size class (16, 32,
//! ... 1024, then four steps between powers of two up to 8192) has
//! pieces of 64 KiB of its own, cut into blocks of that size
//! (heap::pieces, tested on the host): taking one or giving it back is
//! one step, however many there are.
//!
//! And each thread keeps a few free blocks of each class for itself
//! (J88): malloc takes from them and free gives to them with no lock at
//! all, and only when they run out or overflow does the thread take the
//! lock over the pieces, for a batch at a time. Four threads sharing one
//! lock for every malloc and free took twenty times as long as one
//! thread alone; the journal entry has the numbers.
//!
//! Bigger blocks are the heap's list's: first fit, but the list is
//! short - Mesa's context, 930 of them, walks about 11 free blocks for
//! each (malloc-large-1 measured it). A big calloc is asked of the heap
//! zeroed: it writes nothing where its memory was never handed out - it
//! is zero as the kernel gave it - and has the kernel zero a big block's
//! pages elsewhere (user/src/allocator.rs, alloc_zeroed; heap::fresh).
//!
//! Mistakes are caught where it costs nothing (J41): free reads the
//! header, and a block it has already freed has a mark there (FREED),
//! and a pointer malloc never returned has nonsense there. Either ends
//! the program, saying so, before the lists are spoiled. With
//! TAAJ_MALLOC_CHECK=1 in the environment the program starts with, more: every block gets 8
//! bytes after it holding a known value, and free ends the program if
//! they have changed - something wrote past the end; new blocks are
//! filled with 0xaa and freed ones with 0xdd, so a program that reads
//! memory it never wrote, or has given back, sees nonsense at once.
//!
//! The heap's regions are made of swap (K208, user/src/allocator.rs; by
//! default since swap-default-1): its pages go to /var/swap when memory
//! runs short - if the program was given "swap", as every program is but
//! those whose manifest says `swap no`. TAAJ_HEAP=reserved in the
//! environment turns it off; TAAJ_HEAP=swap, as before, on.

use alloc::alloc::{alloc, alloc_zeroed, dealloc};
use core::alloc::Layout;
use core::ffi::{c_char, c_void};
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use heap::pieces::{self, Cache, Pieces};

/// `__taaj_reserve(size)` (for mmap.c): `size` bytes of reserved memory
/// (MEMORY_RESERVE), readable and writable, each page zeroed when first
/// touched; null if the address space would not have it.
#[no_mangle]
pub extern "C" fn __taaj_reserve(size: usize) -> *mut c_void {
    taaj::memory_reserve(size as u64, true).map_or(ptr::null_mut(), |start| start.cast())
}

/// `__taaj_reserve_aligned(size, align)` (for mmap.c's
/// taaj_mmap_aligned, webkit-1): as `__taaj_reserve`, its start a
/// multiple of `align` - a power of two from 4 KiB to 64 GiB, checked by
/// the caller. Null if the kernel refused: no room, or a kernel before
/// webkit-1, which takes no alignment.
#[no_mangle]
pub extern "C" fn __taaj_reserve_aligned(size: usize, align: usize) -> *mut c_void {
    taaj::memory_reserve_aligned(size as u64, true, align as u64).map_or(ptr::null_mut(), |start| start.cast())
}

/// `__taaj_heap_regions(out)` (K208, for tests such as heapswapc): the
/// heap's regions so far - `out[0]` swap pieces, `out[1]` reserved
/// regions, `out[2]` sessions swapd gave. Nothing if `out` is null.
#[no_mangle]
pub extern "C" fn __taaj_heap_regions(out: *mut u64) {
    if out.is_null() {
        return;
    }
    let (swap, reserved, sessions) = taaj::heap_regions();
    // SAFETY: the caller gives three u64s (heapswapc.c's declaration).
    unsafe {
        *out = swap;
        *out.add(1) = reserved;
        *out.add(2) = sessions;
    }
}

/// `__taaj_unmap(start)` (for mmap.c): gives reserved memory back,
/// every page it took. 0, or -1 with errno: EACCES if the kernel keeps
/// it - a reservation with a frozen page (webkit-1) - else EINVAL, as
/// when nothing was reserved there.
#[no_mangle]
pub extern "C" fn __taaj_unmap(start: *mut c_void) -> core::ffi::c_int {
    match taaj::memory_unmap(start.cast()) {
        Ok(()) => 0,
        Err(error) => {
            let code = if error == taaj::Error::AccessDenied { crate::errno::EACCES } else { crate::errno::EINVAL };
            crate::errno::errno.store(code, Ordering::Relaxed);
            -1
        }
    }
}

/// `__taaj_protect(start, length, access)` (for mmap.c): MEMORY_PROTECT
/// - `access` 0 for none, 1 read, 2 read and write. 0, or -1 with
/// errno: EINVAL for a range not of whole pages, ENOMEM for one not all
/// in one piece of reserved memory (Linux's answer for "not mapped").
#[no_mangle]
pub extern "C" fn __taaj_protect(start: *mut c_void, length: usize, access: core::ffi::c_int) -> core::ffi::c_int {
    match taaj::memory_protect(start.cast(), length as u64, access as u64) {
        Ok(()) => 0,
        Err(error) => memory_failure(error),
    }
}

/// `__taaj_freeze(start, length, readable)` (for mmap.c's taaj_freeze,
/// webkit-1): MEMORY_PROTECT with FROZEN - the pages read-only
/// (`readable` 1) or out of reach (0) for good. 0, or -1 with errno
/// EINVAL whatever the kernel's refusal: not whole pages, not reserved
/// memory nor the program's writable image, a freeze to more than a
/// page had, or an older kernel that does not know the flag.
#[no_mangle]
pub extern "C" fn __taaj_freeze(start: *mut c_void, length: usize, readable: core::ffi::c_int) -> core::ffi::c_int {
    match taaj::memory_freeze(start.cast(), length as u64, readable != 0) {
        Ok(()) => 0,
        Err(_) => {
            crate::errno::errno.store(crate::errno::EINVAL, Ordering::Relaxed);
            -1
        }
    }
}

/// The jit handle (jit-1), once asked for: 0 not yet, NO_JIT if this
/// program was not given one.
static JIT: AtomicU64 = AtomicU64::new(0);
const NO_JIT: u64 = u64::MAX;

/// The jit handle ("jit" among the program's names: its manifest says
/// `uses jit`), asked of the registry at the first PROT_EXEC and kept;
/// None if it was not given. Two threads asking at once each get one;
/// the first kept, the other closed.
fn jit_handle() -> Option<taaj::Handle> {
    match JIT.load(Ordering::Acquire) {
        NO_JIT => return None,
        0 => {}
        jit => return Some(jit),
    }
    let found = taaj::services().and_then(|services| services.lookup("jit").ok()).unwrap_or(NO_JIT);
    match JIT.compare_exchange(0, found, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => (found != NO_JIT).then_some(found),
        Err(kept) => {
            if found != NO_JIT {
                let _ = taaj::close(found);
            }
            (kept != NO_JIT).then_some(kept)
        }
    }
}

/// `__taaj_protect_code(start, length)` (for mmap.c, jit-1): the pages
/// made code - read and run, never written again (MEMORY_PROTECT's
/// READ_EXECUTE, with the jit handle). 0, or -1 with errno: EACCES if
/// this program was not given "jit" or the kernel refused (a page with
/// no access), EINVAL, ENOMEM as for __taaj_protect.
#[no_mangle]
pub extern "C" fn __taaj_protect_code(start: *mut c_void, length: usize) -> core::ffi::c_int {
    let Some(jit) = jit_handle() else {
        crate::errno::errno.store(crate::errno::EACCES, Ordering::Relaxed);
        return -1;
    };
    match taaj::memory_protect_code(start.cast(), length as u64, jit) {
        Ok(()) => 0,
        Err(error) => memory_failure(error),
    }
}

/// `__taaj_has_jit()` (for mmap.c, jit-1): 1 if this program was given
/// the jit handle - PROT_EXEC is then passed to the kernel - else 0.
#[no_mangle]
pub extern "C" fn __taaj_has_jit() -> core::ffi::c_int {
    core::ffi::c_int::from(jit_handle().is_some())
}

/// `__taaj_discard(start, length)` (for mmap.c): MEMORY_DISCARD - the
/// pages' memory given back, each zeroed again when next touched. 0, or
/// -1 with errno as for __taaj_protect.
#[no_mangle]
pub extern "C" fn __taaj_discard(start: *mut c_void, length: usize) -> core::ffi::c_int {
    match taaj::memory_discard(start.cast(), length as u64) {
        Ok(()) => 0,
        Err(error) => memory_failure(error),
    }
}

/// `__taaj_object_begin(size, handle)` (for mmap.c, K201): a new memory
/// object of `size` bytes, mapped writable for the caller to fill; its
/// handle in `*handle`. Null if there is no memory for it.
///
/// # Safety
///
/// `handle` points to a word the caller may write.
#[no_mangle]
pub unsafe extern "C" fn __taaj_object_begin(size: usize, handle: *mut u64) -> *mut c_void {
    let Ok(object) = taaj::memory_create(size as u64) else { return ptr::null_mut() };
    match taaj::memory_map(object, true) {
        Ok(start) => {
            // SAFETY: the caller's word, as the C prototype says.
            unsafe { *handle = object };
            start.cast()
        }
        Err(_) => {
            let _ = taaj::close(object);
            ptr::null_mut()
        }
    }
}

/// `__taaj_object_private(handle, filled, writable)` (for mmap.c, K201):
/// the object `__taaj_object_begin` made, once filled through `filled`:
/// that mapping goes, the object is sealed, and it is mapped again -
/// copy-on-write if `writable`, read-only if not. Null if `filled` is
/// null or the mapping fails; `filled` is unmapped either way.
#[no_mangle]
pub extern "C" fn __taaj_object_private(handle: u64, filled: *mut c_void, writable: core::ffi::c_int) -> *mut c_void {
    if !filled.is_null() && (taaj::memory_unmap(filled.cast()).is_err() || taaj::memory_seal(handle).is_err()) {
        return ptr::null_mut();
    }
    __taaj_object_map(handle, writable)
}

/// `__taaj_object_map(handle, writable)` (for mmap.c, K201): a sealed
/// object mapped again - another private mapping of the same file
/// shares its pages until one is written. Null if it fails.
#[no_mangle]
pub extern "C" fn __taaj_object_map(handle: u64, writable: core::ffi::c_int) -> *mut c_void {
    let mapped = if writable != 0 { taaj::memory_map_private(handle) } else { taaj::memory_map(handle, false) };
    mapped.map_or(ptr::null_mut(), |start| start.cast())
}

/// `__taaj_object_close(handle)` (for mmap.c, K201): the object's
/// handle closed; its mappings keep it while they last.
#[no_mangle]
pub extern "C" fn __taaj_object_close(handle: u64) {
    let _ = taaj::close(handle);
}

fn memory_failure(error: taaj::Error) -> core::ffi::c_int {
    let code = match error {
        taaj::Error::InvalidArgument => crate::errno::EINVAL,
        // Code stays code; code only with the jit handle (jit-1); frozen
        // pages stay frozen (webkit-1).
        taaj::Error::AccessDenied => crate::errno::EACCES,
        _ => crate::errno::ENOMEM,
    };
    crate::errno::errno.store(code, Ordering::Relaxed);
    -1
}

/// `__taaj_memory_used()`: the bytes the kernel counts against this
/// program now (MEMORY_USED) - for tests and reports; getrlimit says
/// what it may.
#[no_mangle]
pub extern "C" fn __taaj_memory_used() -> u64 {
    taaj::memory_used()
}

/// `__taaj_memory_low(ms)`: 1 if memory is running low (K86: free
/// memory under twice what the kernel keeps for itself) or turns low
/// within `ms` milliseconds, 0 if not, -1 if there is no pressure handle.
/// A program keeping a cache gives some back on a 1.
#[no_mangle]
pub extern "C" fn __taaj_memory_low(ms: i64) -> i32 {
    use core::sync::atomic::AtomicU64;
    static HANDLE: AtomicU64 = AtomicU64::new(u64::MAX);
    let mut handle = HANDLE.load(Ordering::Relaxed);
    if handle == u64::MAX {
        handle = match taaj::memory_pressure() {
            Ok(handle) => handle,
            Err(_) => return -1,
        };
        HANDLE.store(handle, Ordering::Relaxed);
    }
    let ticks = (ms.max(0) as u64 * abi::TICKS_PER_SECOND).div_ceil(1000);
    match taaj::object_wait_until(&[handle], taaj::ticks() + ticks) {
        Ok(Some(_)) => 1,
        Ok(None) => 0,
        Err(_) => -1,
    }
}

/// The bytes in front of every block of malloc's, where its size and
/// alignment are kept.
const HEADER: usize = 16;
/// Every block starts on a multiple of this. C promises that what
/// malloc returns is aligned for any ordinary type; on x86-64 the
/// strictest of them (long double) wants 16. The header is the same
/// size, so the address after it is as well aligned as the block.
const ALIGNMENT: usize = pieces::ALIGNMENT;
/// The alignment word's low bit: the block has a guard after it
/// (TAAJ_MALLOC_CHECK=1). Alignments are 16 or more, so it is free.
const GUARDED: usize = 1;
/// The guard's size, and the value it holds: this, mixed with the
/// block's address, so that a guard copied from one block to another
/// is not taken for its own.
const GUARD: usize = 8;
const GUARD_VALUE: u64 = 0x6a09_e667_f3bc_c908;
/// The largest alignment free will believe a header that claims it.
const ALIGNMENT_MAX: usize = 1 << 30;

/// The pieces every thread's cache fills from and drains to, behind a
/// futex lock (taaj::sync): one that finds it taken sleeps.
struct PiecesLock {
    locked: taaj::sync::Lock,
    pieces: core::cell::UnsafeCell<Pieces>,
}

// SAFETY: `pieces` is reached only while `locked` is held.
unsafe impl Sync for PiecesLock {}

static PIECES: PiecesLock =
    PiecesLock { locked: taaj::sync::Lock::new(), pieces: core::cell::UnsafeCell::new(Pieces::new()) };

fn with_pieces<R>(f: impl FnOnce(&mut Pieces) -> R) -> R {
    PIECES.locked.lock();
    // SAFETY: the lock is held, so this is the only reference.
    let result = f(unsafe { &mut *PIECES.pieces.get() });
    PIECES.locked.unlock();
    result
}

fn piece_layout() -> Layout {
    // A power of two, so this cannot fail.
    Layout::from_size_align(pieces::PIECE, pieces::PIECE).unwrap()
}

/// A new piece from the heap, or null. Called with the pieces' lock
/// held: the heap has its own, always taken after this one, never
/// before.
fn new_piece() -> *mut u8 {
    // SAFETY: the layout is of nonzero size.
    unsafe { alloc(piece_layout()) }
}

/// A piece with no block in use, back to the heap (whose memory goes
/// back to the kernel: user/src/allocator.rs).
fn release_piece(piece: *mut u8) {
    // SAFETY: a piece from new_piece, with this layout, none of its
    // blocks in use.
    unsafe { dealloc(piece, piece_layout()) };
}

/// A block of `class`: from this thread's cache, or a batch from the
/// pieces into it. Inlined, as everything on malloc's and free's way to
/// and from the cache (mem-fast-1): libc is built for size, and the
/// calls - class_of, the cache's pop, header, release, each its own -
/// took malloc(64) and free to 9.7 ns a pair, Linux's musl 3.6.
///
/// No signal handler runs on the thread meanwhile (signal-safe-1,
/// `threads::without_handlers`): one that called malloc or free - not
/// async-signal-safe, but common - would find the cache half changed,
/// or wait for the pieces' lock its own thread held. A signal that
/// comes meanwhile is delivered as this ends.
///
/// A thread that is not the C library's (`current_or_null` null: the
/// taaj crate's, as spawn.rs's `forwarded`) has no cache: it takes from
/// the pieces under their lock (`take_foreign`). It once used the main
/// thread's cache, with no lock, while the main thread did too
/// (mem-fast-2; clib's `foreign_mallocs`).
#[inline(always)]
fn take_small(class: usize) -> *mut u8 {
    let thread = crate::threads::current_or_null();
    if thread.is_null() {
        return take_foreign(class);
    }
    handlers_wait(thread);
    let cache = crate::threads::malloc_cache_of(thread);
    // SAFETY: this thread's own cache: nothing else uses it while this
    // runs - no other thread, and no handler on this one.
    let block = unsafe {
        let block = (*cache).pop(class);
        if block.is_null() { refill(cache, class) } else { block }
    };
    handlers_go(thread);
    block
}

/// `threads::without_handlers`'s two halves, inlined here (mem-fast-1):
/// built for size, it and its closure stayed calls of their own on every
/// malloc and free. The same steps: handlers held off; then, the work
/// done, any signal that came meanwhile delivered. On `thread`, the
/// running thread's record read once for both and the cache
/// (mem-fast-2).
#[inline(always)]
fn handlers_wait(thread: *mut crate::threads::Thread) {
    crate::threads::signals_wait_on(thread);
}

#[inline(always)]
fn handlers_go(thread: *mut crate::threads::Thread) {
    if crate::threads::signals_go_noting_on(thread) == Some(true) {
        crate::threads::run_waiting();
    }
}

/// take_small's batch from the pieces, out of line: the fast path stays
/// small.
///
/// # Safety
/// `cache` is this thread's own, as in take_small.
#[inline(never)]
unsafe fn refill(cache: *mut Cache, class: usize) -> *mut u8 {
    // SAFETY: the caller's promise.
    with_pieces(|pieces| unsafe { (*cache).refill(pieces, class, new_piece) })
}

/// Gives a block of `class` back: to this thread's cache, and half of
/// that to the pieces if it is full.
///
/// # Safety
/// `block` is a block of `class` that take_small gave, not in use.
///
/// As take_small, with no handler running meanwhile.
///
/// A thread that is not the C library's gives it to the pieces, under
/// their lock (`give_foreign`), as take_small.
#[inline(always)]
unsafe fn give_small(block: *mut u8, class: usize) {
    let thread = crate::threads::current_or_null();
    if thread.is_null() {
        // SAFETY: the caller's promise.
        unsafe { give_foreign(block) };
        return;
    }
    handlers_wait(thread);
    let cache = crate::threads::malloc_cache_of(thread);
    // SAFETY: this thread's own cache, as take_small's; the caller's
    // promise for the block.
    unsafe {
        if !(*cache).push(class, block) {
            drain(cache, class);
            (*cache).push(class, block);
        }
    }
    handlers_go(thread);
}

/// take_small on a thread that is not the C library's: a block from the
/// pieces themselves, under their lock. No signal handler runs on such
/// a thread (it has no slot in signal.c's table), so none is held off.
#[cold]
#[inline(never)]
fn take_foreign(class: usize) -> *mut u8 {
    with_pieces(|pieces| pieces.take(class, new_piece))
}

/// give_small on a thread that is not the C library's: the block back to
/// its piece, under the pieces' lock; a piece left with none in use goes
/// back to the heap.
///
/// # Safety
/// As give_small's.
#[cold]
#[inline(never)]
unsafe fn give_foreign(block: *mut u8) {
    // SAFETY: the caller's promise: a block of the pieces', free, on no
    // other list.
    with_pieces(|pieces| unsafe { pieces.give(block, release_piece) });
}

/// give_small's half of a full cache back to the pieces, out of line.
///
/// # Safety
/// `cache` is this thread's own, as in give_small.
#[inline(never)]
unsafe fn drain(cache: *mut Cache, class: usize) {
    // SAFETY: the caller's promise.
    with_pieces(|pieces| unsafe { (*cache).drain(pieces, class, pieces::cache_limit(class) / 2, release_piece) });
}

/// A thread's last: its cache back to the pieces (threads.rs, from
/// pthread_exit) - with no handler running meanwhile, as take_small.
pub(crate) fn thread_ends(cache: &mut Cache) {
    crate::threads::without_handlers(|| with_pieces(|pieces| cache.drain_all(pieces, release_piece)));
}

/// Whether blocks get a guard and are filled (TAAJ_MALLOC_CHECK=1): set
/// once, by the program's start (lib.rs), before main and before any
/// malloc. Not through getenv: that would link all of unix.c, and what it
/// calls, into every C program.
static CHECKING: AtomicBool = AtomicBool::new(false);

/// lib.rs's start, given each "NAME=value" of the environment.
pub(crate) fn note_environment(entry: &[u8]) {
    if entry == b"TAAJ_MALLOC_CHECK=1" {
        CHECKING.store(true, Ordering::Relaxed);
    }
    // The heap made of swap (K208): its regions from now on swapd's
    // paged memory, if the program has "swap" among its names.
    if entry == b"TAAJ_HEAP=swap" {
        taaj::heap_from_swap(true);
    }
    if entry == b"TAAJ_HEAP=reserved" {
        taaj::heap_from_swap(false);
    }
}

fn checking() -> bool {
    CHECKING.load(Ordering::Relaxed)
}

extern "C" {
    fn abort() -> !;
    fn write(descriptor: core::ffi::c_int, bytes: *const c_void, count: usize) -> isize;
}

/// Ends the program because of a mistake with a block: `what`, and the
/// block's address, on standard error, then abort (SIGABRT).
#[cold]
#[inline(never)]
fn mistake(what: &str, pointer: *mut c_void) -> ! {
    let mut line = [0u8; 160];
    let mut length = 0;
    let mut put = |bytes: &[u8]| {
        for &byte in bytes {
            if length < line.len() {
                line[length] = byte;
                length += 1;
            }
        }
    };
    put(b"malloc: ");
    put(what.as_bytes());
    put(b" (the block at 0x");
    let address = pointer as usize;
    for shift in (0..16).rev() {
        put(&[b"0123456789abcdef"[(address >> (shift * 4)) & 15]]);
    }
    put(b")\n");
    // SAFETY: `length` bytes of `line`; abort takes nothing and does
    // not return.
    unsafe {
        write(2, line.as_ptr().cast(), length);
        abort()
    }
}

/// What the header in front of a block says: its size, its alignment
/// (the header's own size), and whether it has a guard.
struct Header {
    size: usize,
    alignment: usize,
    guarded: bool,
}

impl Header {
    /// The bytes the block takes, header and guard included - a small
    /// block's class is reckoned from this.
    fn whole(&self) -> usize {
        self.size + self.alignment + if self.guarded { GUARD } else { 0 }
    }
}

/// The header of a block the program hands back, read and believed only
/// if it makes sense: one freed already, or never malloc's, ends the
/// program here, before the lists are spoiled.
///
/// # Safety
/// The 16 bytes before `pointer` are readable: true of every block of
/// malloc's, live or freed. (A pointer from anywhere else is the
/// program's bug; it is caught if the bytes before it are nonsense, as
/// they mostly are.)
#[inline(always)]
unsafe fn header(pointer: *mut c_void) -> Header {
    // SAFETY: the caller's promise; malloc wrote both words, aligned.
    let (size, word) = unsafe {
        let at = pointer.cast::<u8>().sub(HEADER).cast::<usize>();
        (at.read(), at.add(1).read())
    };
    if word == pieces::FREED {
        mistake("free or realloc of a block already freed", pointer);
    }
    let alignment = word & !GUARDED;
    if !alignment.is_power_of_two() || !(ALIGNMENT..=ALIGNMENT_MAX).contains(&alignment) || size > isize::MAX as usize {
        mistake("free or realloc of an address malloc never returned", pointer);
    }
    Header { size, alignment, guarded: word & GUARDED != 0 }
}

/// Writes a block's header, and its guard if it has one.
///
/// # Safety
/// `start` has `size` bytes (and the guard's 8 after them, if guarded)
/// and the 16-byte header before it, all the block's own.
#[inline(always)]
unsafe fn write_header(start: *mut u8, size: usize, alignment: usize, guarded: bool) {
    // SAFETY: the caller's promise.
    unsafe {
        let at = start.sub(HEADER).cast::<usize>();
        at.write(size);
        at.add(1).write(alignment | if guarded { GUARDED } else { 0 });
        if guarded {
            start.add(size).cast::<u64>().write_unaligned(GUARD_VALUE ^ start as u64);
        }
    }
}

/// Whether a guarded block's guard is as malloc wrote it.
///
/// # Safety
/// As for `write_header`, of a guarded block.
unsafe fn guard_intact(start: *mut u8, size: usize) -> bool {
    // SAFETY: the caller's promise.
    unsafe { start.add(size).cast::<u64>().read_unaligned() == GUARD_VALUE ^ start as u64 }
}

/// A block's class, if it is one of the pieces': malloc's own alignment
/// and 8 KiB or less in all.
#[inline(always)]
fn class(whole: usize, alignment: usize) -> Option<usize> {
    if alignment == ALIGNMENT { pieces::class_of(whole) } else { None }
}

/// `size` bytes on a multiple of `alignment` (a power of two, 16 or
/// more), behind a header of `alignment` bytes whose last 16 say the
/// size and alignment; a guard after, if checking. All zero if
/// `zeroed` (calloc).
#[inline(always)]
fn allocate(size: usize, alignment: usize, zeroed: bool) -> *mut c_void {
    let guarded = checking();
    let Some(whole) = size.checked_add(alignment).and_then(|n| n.checked_add(if guarded { GUARD } else { 0 })) else {
        return no_memory();
    };
    let block = if let Some(class) = class(whole, alignment) {
        take_small(class)
    } else {
        return allocate_big(size, whole, alignment, zeroed, guarded);
    };
    finish(block, size, whole, alignment, zeroed, guarded)
}

/// allocate's block from the heap (bigger than a class), out of line.
#[inline(never)]
fn allocate_big(size: usize, whole: usize, alignment: usize, zeroed: bool, guarded: bool) -> *mut c_void {
    let block = {
        let Ok(layout) = Layout::from_size_align(whole, alignment) else {
            return no_memory();
        };
        // SAFETY: the layout is never of size zero: it includes the
        // header.
        // A zeroed one is asked of the heap zeroed (malloc-large-1):
        // the heap knows which of its memory is zero still, as the
        // kernel gave it, and has the kernel zero a big block's pages
        // rather than write them (user/src/allocator.rs, alloc_zeroed).
        // Written here, every page of the block was faulted in, charged
        // and written, though the program might use a few: 768 callocs
        // of 256 KiB, a quarter of each touched, took 2-4 times as long
        // so (the journal entry's numbers).
        unsafe { if zeroed { alloc_zeroed(layout) } else { alloc(layout) } }
    };
    finish(block, size, whole, alignment, zeroed, guarded)
}

/// allocate's end: the header written in `block` (from a class or the
/// heap, of `whole` bytes), zeroed or filled as asked; null if `block`
/// is.
#[inline(always)]
fn finish(block: *mut u8, size: usize, whole: usize, alignment: usize, zeroed: bool, guarded: bool) -> *mut c_void {
    if block.is_null() {
        return no_memory();
    }
    // SAFETY: the block has `whole` bytes, aligned to `alignment` (>= 16):
    // the address `alignment` bytes on is aligned too, the header's two
    // words just before it, and `size` bytes and the guard after.
    unsafe {
        let start = block.add(alignment);
        write_header(start, size, alignment, guarded);
        if zeroed {
            // A small block, from its class's pieces, is written here;
            // a big one came zeroed. The header and guard are outside
            // the program's bytes, so writing them spoiled nothing.
            if class(whole, alignment).is_some() {
                ptr::write_bytes(start, 0, size);
            }
        } else if guarded {
            ptr::write_bytes(start, 0xaa, size);
        }
        start.cast()
    }
}

/// Gives a block back, its header already read.
///
/// # Safety
/// `pointer` is a live block of malloc's, and `header` its header.
#[inline(always)]
unsafe fn release(pointer: *mut c_void, header: Header) {
    let start = pointer.cast::<u8>();
    // SAFETY: the caller's promise: the block has its size, its guard
    // if it has one, and its header, and the heap's (or the piece's)
    // block starts `alignment` bytes back, of `whole` bytes.
    unsafe {
        if header.guarded {
            if !guard_intact(start, header.size) {
                mistake("something wrote past the end of a block", pointer);
            }
            ptr::write_bytes(start, 0xdd, header.size);
        }
        start.sub(HEADER / 2).cast::<usize>().write(pieces::FREED);
        let block = start.sub(header.alignment);
        match class(header.whole(), header.alignment) {
            Some(class) => give_small(block, class),
            None => release_big(block, header),
        }
    }
}

/// release's block back to the heap (bigger than a class), out of line.
///
/// # Safety
/// `block` is the heap's block of a live block of malloc's whose header
/// was `header`.
#[inline(never)]
unsafe fn release_big(block: *mut u8, header: Header) {
    // SAFETY: the caller's promise: the heap's block, of this layout.
    unsafe { dealloc(block, Layout::from_size_align_unchecked(header.whole(), header.alignment)) }
}

/// The answer when there is no memory: null, and the reason in errno.
fn no_memory() -> *mut c_void {
    crate::errno::errno.store(crate::errno::ENOMEM, Ordering::Relaxed);
    ptr::null_mut()
}

/// `malloc(size)`: `size` bytes to use until they are freed, or null
/// if there is no memory. What is in them is not defined.
///
/// `malloc(0)` returns an address that is not null, holds no bytes, and
/// can be freed.
#[no_mangle]
pub extern "C" fn malloc(size: usize) -> *mut c_void {
    // The commonest malloc (ipc-fast-2): a small block, unchecked, from
    // this thread's cache - nothing called, so no register saved, where
    // `allocate`'s calls (a refill, a signal delivered after, the heap
    // for a big one) had it save four on every malloc. Anything else -
    // TAAJ_MALLOC_CHECK, a big block, a thread with no record, an empty
    // cache - `allocate`, as before, a jump.
    if !checking() && size <= ALIGNMENT_MAX {
        let thread = crate::threads::current_or_null();
        if !thread.is_null() {
            if let Some(class) = class(size + ALIGNMENT, ALIGNMENT) {
                handlers_wait(thread);
                let cache = crate::threads::malloc_cache_of(thread);
                // SAFETY: this thread's own cache, as in take_small.
                let block = unsafe { (*cache).pop(class) };
                if !block.is_null() {
                    // SAFETY: a block of the class, of `size + ALIGNMENT`
                    // bytes or more, aligned to ALIGNMENT, as `finish`
                    // writes it (unguarded, not zeroed).
                    let start = unsafe {
                        let start = block.add(ALIGNMENT);
                        write_header(start, size, ALIGNMENT, false);
                        start
                    };
                    if crate::threads::signals_go_noting_on(thread) == Some(true) {
                        return deliver_then(start.cast());
                    }
                    return start.cast();
                }
                // Empty: a batch from the pieces, out of line.
                // SAFETY: this thread's own cache, signals held off.
                return unsafe { refill_and_take(thread, cache, class, size) };
            }
        }
    }
    allocate_out_of_line(size)
}

/// malloc's way when its quick one does not do (above), out of line so
/// that malloc's own stays free of calls.
#[inline(never)]
fn allocate_out_of_line(size: usize) -> *mut c_void {
    allocate(size, ALIGNMENT, false)
}

/// malloc's quick way with its class empty in the cache: a batch from
/// the pieces (take_small's refill), the block's header written, the
/// signals held off let go - null, with errno, if there is no memory.
///
/// # Safety
/// `cache` is the running `thread`'s own, signals held off
/// (`handlers_wait`).
#[cold]
#[inline(never)]
unsafe fn refill_and_take(thread: *mut crate::threads::Thread, cache: *mut Cache, class: usize, size: usize) -> *mut c_void {
    // SAFETY: the caller's promise.
    let block = unsafe { refill(cache, class) };
    handlers_go(thread);
    finish(block, size, size + ALIGNMENT, ALIGNMENT, false, false)
}

/// The signals that came while malloc's quick way held them off
/// delivered (`handlers_go`), then its block.
#[cold]
#[inline(never)]
fn deliver_then(block: *mut c_void) -> *mut c_void {
    crate::threads::run_waiting();
    block
}

/// `aligned_alloc(alignment, size)`: as malloc, on a multiple of
/// `alignment`, which must be a power of two - or null, with errno
/// EINVAL, if it is not. Freed by free.
#[no_mangle]
pub extern "C" fn aligned_alloc(alignment: usize, size: usize) -> *mut c_void {
    if !alignment.is_power_of_two() || alignment > ALIGNMENT_MAX {
        crate::errno::errno.store(crate::errno::EINVAL, Ordering::Relaxed);
        return ptr::null_mut();
    }
    allocate(size, alignment.max(ALIGNMENT), false)
}

/// `posix_memalign(out, alignment, size)`: as aligned_alloc, the block
/// put in `*out`. The alignment must be a power of two and a multiple of
/// a pointer's size: EINVAL if not; ENOMEM if there is no room. errno is
/// left as it was (POSIX), and `*out` too on failure. For Rust's std
/// (J15), which allocates so for alignments above malloc's.
///
/// # Safety
/// `out` must be valid for writing a pointer.
#[no_mangle]
pub unsafe extern "C" fn posix_memalign(out: *mut *mut c_void, alignment: usize, size: usize) -> core::ffi::c_int {
    if out.is_null() || !alignment.is_power_of_two() || alignment % core::mem::size_of::<*mut c_void>() != 0 || alignment > ALIGNMENT_MAX {
        return crate::errno::EINVAL;
    }
    let before = crate::errno::errno.load(Ordering::Relaxed);
    let block = allocate(size, alignment.max(ALIGNMENT), false);
    crate::errno::errno.store(before, Ordering::Relaxed);
    if block.is_null() {
        return crate::errno::ENOMEM;
    }
    // SAFETY: the caller's promise.
    unsafe { out.write(block) };
    0
}

/// `free(pointer)`: gives back what malloc, calloc or realloc returned.
/// `free(NULL)` does nothing.
///
/// # Safety
/// `pointer` must be null, or have come from one of those three and
/// not have been freed already. Freeing twice is caught if the block
/// has not been handed out again since, and ends the program; using the
/// memory afterwards is caught only by TAAJ_MALLOC_CHECK's filling.
#[no_mangle]
pub unsafe extern "C" fn free(pointer: *mut c_void) {
    if pointer.is_null() {
        return;
    }
    // The commonest free (ipc-fast-2), as malloc's quick way: a small
    // unguarded block of malloc's own alignment back to this thread's
    // cache, nothing called. Its header as `header` and `release` read
    // it: a word of ALIGNMENT is no freed block's (FREED) and no guarded
    // one's; the size as `header` bounds it. Anything else - and a full
    // cache - the usual way.
    // SAFETY: by the caller's promise a block of malloc's: its header's
    // two words before it, as `header` reads them.
    let (size, word) = unsafe {
        let at = pointer.cast::<u8>().sub(HEADER).cast::<usize>();
        (at.read(), at.add(1).read())
    };
    if word == ALIGNMENT && size <= ALIGNMENT_MAX {
        let thread = crate::threads::current_or_null();
        if !thread.is_null() {
            if let Some(class) = class(size + ALIGNMENT, ALIGNMENT) {
                handlers_wait(thread);
                let cache = crate::threads::malloc_cache_of(thread);
                // SAFETY: as `release` and give_small: freed marked, and
                // the block - ALIGNMENT bytes back - to this thread's
                // own cache, if it has room.
                let given = unsafe {
                    let start = pointer.cast::<u8>();
                    start.sub(HEADER / 2).cast::<usize>().write(pieces::FREED);
                    (*cache).push(class, start.sub(ALIGNMENT))
                };
                if given {
                    if crate::threads::signals_go_noting_on(thread) == Some(true) {
                        deliver_waiting();
                    }
                    return;
                }
                // Full: the usual way's drain, out of line.
                // SAFETY: the block marked freed, of `class`, on no list.
                unsafe { drain_and_give(thread, cache, class, pointer.cast::<u8>().sub(ALIGNMENT)) };
                return;
            }
        }
    }
    // SAFETY: by the caller's promise a block of malloc's: header() reads
    // and checks its header, and release gives it back.
    unsafe { free_out_of_line(pointer) };
}

/// free's way when its quick one does not do (above), out of line so
/// that free's own stays free of calls.
///
/// # Safety
/// As free's.
#[inline(never)]
unsafe fn free_out_of_line(pointer: *mut c_void) {
    // SAFETY: the caller's promise.
    unsafe { release(pointer, header(pointer)) };
}

/// The signals that came while free's quick way held them off,
/// delivered.
#[cold]
#[inline(never)]
fn deliver_waiting() {
    crate::threads::run_waiting();
}

/// free's quick way with a full cache: half of it back to the pieces,
/// the block in, and the signals held off let go - as give_small.
///
/// # Safety
/// `cache` is the running `thread`'s own, signals held off
/// (`handlers_wait`); `block` a block of `class` not in use, on no list.
#[cold]
#[inline(never)]
unsafe fn drain_and_give(thread: *mut crate::threads::Thread, cache: *mut Cache, class: usize, block: *mut u8) {
    // SAFETY: the caller's promise.
    unsafe {
        drain(cache, class);
        (*cache).push(class, block);
    }
    handlers_go(thread);
}

/// `calloc(count, size)`: room for `count` things of `size` bytes each,
/// all zero - or null if there is no memory, or if the two multiplied
/// are more than a size can hold.
#[no_mangle]
pub extern "C" fn calloc(count: usize, size: usize) -> *mut c_void {
    // The multiplication is the reason calloc exists as well as malloc:
    // done by hand, `malloc(count * size)` can wrap round to a small
    // number, and the program then writes far past a small block.
    let Some(total) = count.checked_mul(size) else {
        return no_memory();
    };
    allocate(total, ALIGNMENT, true)
}

/// `realloc(pointer, size)`: the same bytes in a block of a new size.
/// The block may move: the old address must not be used again, only
/// the one returned. If there is no memory, returns null and the old
/// block is untouched and still the program's.
///
/// `realloc(NULL, size)` is `malloc(size)`. `realloc(pointer, 0)` frees
/// the block and returns null.
///
/// # Safety
/// As for `free`.
#[no_mangle]
pub unsafe extern "C" fn realloc(pointer: *mut c_void, size: usize) -> *mut c_void {
    if pointer.is_null() {
        return malloc(size);
    }
    if size == 0 {
        // SAFETY: the caller's promise.
        unsafe { free(pointer) };
        return ptr::null_mut();
    }
    // SAFETY: the caller's promise; header() checks it.
    let old = unsafe { header(pointer) };
    // A block of the pieces whose new size is still its class stays
    // where it is: a string or vector grown a little at a time mostly
    // is.
    let class_now = class(old.whole(), old.alignment);
    let new_whole = size.saturating_add(old.whole() - old.size);
    if class_now.is_some() && class(new_whole, old.alignment) == class_now {
        // SAFETY: the block's class has room for `new_whole` bytes; its
        // header is in front of `pointer`.
        unsafe {
            if old.guarded {
                if !guard_intact(pointer.cast(), old.size) {
                    mistake("something wrote past the end of a block", pointer);
                }
                if size > old.size {
                    ptr::write_bytes(pointer.cast::<u8>().add(old.size), 0xaa, size - old.size);
                }
            }
            write_header(pointer.cast(), size, old.alignment, old.guarded);
        }
        return pointer;
    }
    // Otherwise a new block, a copy, and the old one freed.
    let new = malloc(size);
    if new.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: the old block holds `old.size` bytes and the new one
    // `size`; the smaller of the two is in both. They are different
    // blocks, so they do not overlap. Then the old one is given back.
    unsafe {
        ptr::copy_nonoverlapping(pointer.cast::<u8>(), new.cast::<u8>(), old.size.min(size));
        release(pointer, old);
    }
    new
}

/// `strndup(s, n)`: strdup of at most `n` bytes of `s`, and a zero.
///
/// # Safety
/// `s` must be a string, or `n` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn strndup(s: *const c_char, n: usize) -> *mut c_char {
    // SAFETY: the caller's promise.
    let length = unsafe { crate::string::strnlen(s, n) };
    let copy = malloc(length + 1).cast::<c_char>();
    if !copy.is_null() {
        // SAFETY: `length` bytes are readable at `s`; the new block has
        // room for them and the zero.
        unsafe {
            ptr::copy_nonoverlapping(s, copy, length);
            copy.add(length).write(0);
        }
    }
    copy
}

/// `strdup(s)`: a copy of the string in memory from malloc, for the
/// program to free - or null if there is no memory.
///
/// # Safety
/// `s` must point to a string that ends in a zero byte.
#[no_mangle]
pub unsafe extern "C" fn strdup(s: *const c_char) -> *mut c_char {
    // SAFETY: the caller's promise.
    let length = unsafe { crate::string::strnlen(s, usize::MAX) };
    let copy = malloc(length + 1).cast::<c_char>();
    if !copy.is_null() {
        // SAFETY: `length` bytes and the zero are readable at `s`, and
        // the new block has room for exactly that.
        unsafe { ptr::copy_nonoverlapping(s, copy, length + 1) };
    }
    copy
}

/// `__taaj_test_foreign_malloc(rounds)`, for clib's checks only
/// (mem-fast-2): two threads that are not the C library's (the taaj
/// crate's, as spawn.rs's `forwarded`: no record, `current_or_null`
/// null) and the calling thread each malloc and free `rounds` times at
/// once, each block filled with its own thread's mark and checked
/// before it is freed. 0 if every block held only its mark; the number
/// that did not, else. A block handed to two threads at once shows here,
/// or as free's "freed twice".
#[no_mangle]
pub extern "C" fn __taaj_test_foreign_malloc(rounds: core::ffi::c_int) -> core::ffi::c_int {
    let rounds = rounds.max(0) as u32;
    let mut threads = [None, None];
    for (seed, slot) in threads.iter_mut().enumerate() {
        *slot = taaj::thread::spawn_with(64 * 1024, move || { foreign_hammer(seed as u32 + 1, rounds); }).ok();
    }
    let mut wrong = foreign_hammer(0, rounds);
    for thread in threads {
        match thread {
            Some(thread) => thread.join(),
            None => wrong += 1_000_000,
        }
    }
    wrong += FOREIGN_WRONG.swap(0, Ordering::Relaxed);
    wrong.min(i32::MAX as u32) as core::ffi::c_int
}

/// What `foreign_hammer`'s threads found wrong.
static FOREIGN_WRONG: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// One thread's part of `__taaj_test_foreign_malloc`: what it found
/// wrong (the taaj threads add theirs to FOREIGN_WRONG too).
fn foreign_hammer(seed: u32, rounds: u32) -> u32 {
    const HELD: usize = 32;
    let mut held = [(ptr::null_mut::<u8>(), 0usize); HELD];
    let mut state = (0x9e37_79b9u32 ^ seed.wrapping_mul(0x85eb_ca6b)) | 1;
    let mut wrong = 0;
    // A mark no other thread uses (seed 0..2, slot 0..31): seed in bits
    // 5-6, the slot below (second review: seed * 61 + slot met another
    // thread's marks).
    let mark = |slot: usize| 0x80 | ((seed as u8 & 3) << 5) | slot as u8;
    let look = |block: *mut u8, size: usize, slot: usize| {
        // SAFETY: `size` bytes this thread was given and has not freed.
        let bytes = unsafe { core::slice::from_raw_parts(block, size) };
        bytes.iter().filter(|&&b| b != mark(slot)).count() as u32
    };
    for _ in 0..rounds {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let slot = state as usize % HELD;
        let (block, size) = held[slot];
        if block.is_null() {
            let size = 1 + (state >> 8) as usize % 200;
            let block = malloc(size).cast::<u8>();
            if block.is_null() {
                wrong += 1;
                continue;
            }
            // SAFETY: `size` bytes just given.
            unsafe { ptr::write_bytes(block, mark(slot), size) };
            held[slot] = (block, size);
        } else {
            wrong += look(block, size, slot);
            // SAFETY: malloc's, not freed.
            unsafe { free(block.cast()) };
            held[slot] = (ptr::null_mut(), 0);
        }
    }
    for (slot, &(block, size)) in held.iter().enumerate() {
        if !block.is_null() {
            wrong += look(block, size, slot);
            // SAFETY: malloc's, not freed.
            unsafe { free(block.cast()) };
        }
    }
    if seed != 0 {
        FOREIGN_WRONG.fetch_add(wrong, Ordering::Relaxed);
        0
    } else {
        wrong
    }
}
