//! POSIX threads: pthread_create and the rest of pthread.h, errno for
//! each thread, and C++'s emulated thread-local variables.
//!
//! The kernel gives a program threads (THREAD_CREATE), a thread pointer
//! for each (THREAD_POINTER) and futexes (FUTEX_WAIT, FUTEX_WAKE).
//! Everything else is here, in the program's own memory.
//!
//! **A thread** is a `Thread` record, and an area of its own for its
//! thread-local variables (C's `_Thread_local`, C++'s `thread_local`
//! when not emulated, Rust's `#[thread_local]`). The program's file
//! has a template for them - a PT_TLS program header: the initial
//! bytes of `.tdata`, then the zeros of `.tbss` - which the compiler
//! and linker placed relative to the thread pointer, each CPU's ELF ABI
//! its own way:
//!
//! ```text
//!  x86_64 (variant II)   [ TLS block ][ TCB: self, record ]
//!                                     ^ FS base: `mov rax, fs:0` gives it back
//!  i686 (variant II)     [ TLS block ][ TCB: self, record ]
//!                                     ^ GS base: `mov eax, gs:0` gives it back
//!  AArch64 (variant I)   [ TCB: record, 0 ][ padding ][ TLS block ]
//!                        ^ TPIDR_EL0
//!  RISC-V (variant I,    [ TCB: record, 0 ][ padding ][ TLS block ]
//!   no gap)                               ^ tp
//! ```
//!
//! K166's CPUs each take one of those: s390x (access registers a0:a1)
//! and SPARC64 (%g7) x86's; ARMv7-A (TPIDRURO) AArch64's, its TCB two
//! 4-byte words; RISC-V 32 (tp) and LoongArch64 ($tp) RISC-V 64's; and
//! PowerPC64 (r13) and MIPS64 (UserLocal) RISC-V's with tp 0x7000
//! further on (`TP_BIAS`).
//!
//! The TCB (thread control block) is two words. On x86_64 its first
//! word holds its own address, which the x86_64 ABI asks for at FS:0,
//! and the second the record's; i686 the same through GS (i386's ABI
//! asks for the address at GS:0: K175, the k175-6b journal entry says
//! what the kernel keeps in GS); on AArch64 the first holds the record's
//! (the ABI keeps both for the system); on RISC-V, whose ABI puts the
//! block itself at tp (aligned as its address is), the TCB is the two
//! words below tp, the first the record's. So the running thread finds
//! its record in one or two instructions (`current`). The kernel tells
//! where the template is (PROGRAM_HEADERS); `tls_area` makes a thread's
//! area from it. A `pthread_t` is the record's address.
//!
//! A thread's stack is memory reserved for it (MEMORY_RESERVE): a page
//! takes memory only once touched, and the unmapped page the kernel
//! leaves below every reservation makes an overflow fault instead of
//! running into whatever lies under it. The thread ends
//! with THREAD_EXIT naming its record's `running` word, which the
//! kernel sets to 0 and wakes once the thread will run no more:
//! `pthread_join` sleeps on that word, then unmaps the stack. A detached
//! thread can't free its own stack while it is on it, so it is put on a
//! list instead, and the next `pthread_create` or `pthread_detach`
//! frees whatever on the list has ended.
//!
//! **The locks** are futex locks that fit the sizes pthread.h has had
//! since TheTaaJ had one thread (libc++ was compiled with them):
//!
//! ```text
//!  pthread_mutex_t   [kind | depth << 8][owner's id | WAITING]   8 bytes
//!  pthread_cond_t    [sequence][clock][mutex]                    16 bytes, 12 on i686
//!  pthread_rwlock_t  [readers, or WRITER][sequence]              8 bytes
//!  pthread_once_t    [0 not run, 1 running, 2 done]              4 bytes
//! ```
//!
//! A mutex nobody else wants is taken and given back with one atomic
//! instruction each; the kernel is asked only to sleep and to wake.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::alloc::Layout;
use core::cell::UnsafeCell;
use core::ffi::{c_int, c_long, c_void};
use core::ptr;
use core::sync::atomic::{compiler_fence, AtomicPtr, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use taaj::sync::Mutex;

use crate::errno::{EAGAIN, EBUSY, EDEADLK, EINVAL, ENOTRECOVERABLE, EOWNERDEAD, EPERM, ESRCH, ETIMEDOUT};

/// pthread.h's PTHREAD_KEYS_MAX.
const KEYS_MAX: usize = 128;
/// How many times destructors are run at a thread's end while values
/// remain (PTHREAD_DESTRUCTOR_ITERATIONS).
const DESTRUCTOR_ROUNDS: usize = 4;
/// pthread.h's PTHREAD_STACK_MIN, and the stack a thread gets if its
/// attributes don't say: 8 MiB, as glibc gives - reserved, so a thread
/// that uses 20 KiB of it takes 20 KiB.
const STACK_MIN: usize = 16 * 1024;
const STACK_DEFAULT: usize = 8 * 1024 * 1024;
/// The guard a thread's stack has below it: the page under every
/// reservation is left unmapped (the kernel's memory_reserve), so
/// running off the end faults. pthread_attr_setguardsize is remembered
/// and said back, but the guard is always that page.
/// The guard asked for by default: a page, whatever its size (K161) -
/// told as the page size when asked.
const GUARD_DEFAULT: usize = usize::MAX;

/// A guard size as told: the default as a page's bytes.
fn guard_told(size: usize) -> usize {
    if size == GUARD_DEFAULT { crate::system::page_size() } else { size }
}

type Start = extern "C" fn(*mut c_void) -> *mut c_void;
type Destructor = unsafe extern "C" fn(*mut c_void);

/// A thread, as the C library knows it.
#[repr(C)]
pub struct Thread {
    /// Its thread-local area, with the TCB the thread pointer points at
    /// (`tls_area`); null for none.
    tls: *mut u8,
    /// The area's layout, to give it back.
    tls_layout: Layout,
    /// errno, this thread's.
    errno: c_int,
    /// sigaltstack's stack: base and size; size 0, none.
    signal_stack: (usize, usize),
    /// What a mutex holds as its owner: the kernel's number for the
    /// thread, as abi::robust::owner_of makes it fit (K211) - so that the
    /// kernel, ending a thread, knows the robust mutexes it still holds,
    /// in this program or shared with others. Set as the thread starts
    /// (`record_kernel_id`), before it can lock anything.
    id: u32,
    /// 1 while the thread runs; the kernel sets it to 0 at its end.
    running: AtomicU32,
    /// The kernel's number for the thread (THREAD_CREATE's, or
    /// SCHED_GET's THREAD_ID), for pthread_setaffinity_np and the like on
    /// another thread; 0 until known. The thread writes it itself as it
    /// starts, and pthread_create when the kernel says it: whichever is
    /// first, the same number (journal entry 124).
    kernel: AtomicU64,
    /// What its start function returned, or pthread_exit was given.
    result: *mut c_void,
    /// pthread_cancel asked it to end (J59): it does at its next
    /// cancellation point, unless it said it may not be cancelled.
    cancel_asked: AtomicU32,
    /// pthread_setcancelstate: PTHREAD_CANCEL_ENABLE (0) or DISABLE.
    cancel_state: AtomicU32,
    /// pthread_cleanup_push's handlers (J59), the last pushed first: a
    /// list through records on the thread's own stack, each the frame of
    /// the push/pop pair that made it. pthread_exit - and so a cancel -
    /// runs them all.
    cleanup: *mut Cleanup,
    start: Option<Start>,
    argument: *mut c_void,
    /// Its stack, a mapping of its own; null for the main thread, whose
    /// stack is the program's, and for a stack the program gave
    /// (pthread_attr_setstack), which stays the program's to free.
    stack: *mut u8,
    /// Where its stack is, whoever made it: the lowest address and the
    /// size (pthread_getattr_np). (0, 0) for the main thread: worked
    /// out when asked.
    stack_area: (usize, usize),
    /// The guard size its attributes asked for, to say it back.
    guard: usize,
    /// pthread_setspecific's values, one per key.
    values: [*mut c_void; KEYS_MAX],
    /// C++'s thread_local variables: this thread's copy of each, by
    /// index (see `__emutls_get_address`).
    copies: Vec<*mut c_void>,
    /// The robust mutexes it holds (J59, K211): marked "owner died", and
    /// a waiter of each woken, if it ends holding them - by this library
    /// at pthread_exit, or by the kernel however the thread ends (killed,
    /// faulted, replaced by an exec), which is told where the list is
    /// (ROBUST_LIST_SET) when the thread first takes a robust mutex.
    robust: RobustHead,
    /// Whether `robust` is set up, and the kernel told.
    robust_on: bool,
    /// malloc's free blocks kept for this thread alone (memory.rs, J88):
    /// taken and given without a lock. Given back at its end.
    cache: heap::pieces::Cache,
    /// uselocale's locale for this thread (locale.c): LC_GLOBAL_LOCALE,
    /// the program's, until it says another. Here, not in C's
    /// _Thread_local, which tcc's AArch64 linker cannot place.
    locale: *mut c_void,
    /// Its slot in signal.c's table of threads' signals - its mask, and
    /// what is pending for it (sigmask-thread-1). 0 for the main thread.
    signal_slot: c_int,
    /// The thread as signal.c names it (`__taaj_signal_target`): its
    /// slot and that slot's generation, so that pthread_kill after its
    /// end does not signal a new thread given the slot (sigqueue-1, the
    /// second review, finding 10). 0 for the main thread (slot 0, never
    /// given before).
    signal_target: i64,
    /// How deep it is in parts where no signal handler may run on it
    /// (`signals_wait`): the descriptor table's lock (descriptors.rs),
    /// the heap's and malloc's (signal-safe-1), spawn.rs's lists of
    /// children, the timers'. A signal that comes then waits in
    /// signal.c's `deferred` until the part is left (wake-lost-1).
    /// Only this thread touches it - and signal.c's dispatch, which runs
    /// on this thread, between two of its instructions - so a plain load
    /// and store change it (`signals_wait`), no locked instruction.
    signals_wait: AtomicU32,
    /// 1 once a signal was deferred while `signals_wait` was above 0
    /// (`__taaj_signals_must_wait`), until the part's end sees to it
    /// (`signals_go_noting`): a part that is left with nothing deferred -
    /// nearly every malloc - calls nothing of signal.c's.
    signals_deferred: AtomicU32,
    /// Whether it may run its start function yet (threads-sched-1): 0
    /// (no wait), GATE_WAIT while pthread_create gives it the policy its
    /// attributes ask, GATE_GO once given, GATE_DROP if the kernel would
    /// not - then it ends without running a line of the program's.
    gate: AtomicU32,
    /// 1 while pthread_create still touches the record after starting
    /// its thread (the kernel number stored, the gate opened or closed
    /// and woken), 0 once it never will again. The thread may end - and
    /// another thread's free_ended or pthread_join reach for the record
    /// - before that: neither frees it while this is 1, so the creator
    /// never writes or wakes freed memory (the independent review of
    /// threads-sched-1; `kernel`'s store had the same window before).
    creator: AtomicU32,
    /// A gated thread's signal mask to be (threads-sched-2): its
    /// creator's at pthread_create. It waits at the gate with every
    /// signal blocked, and takes this as its mask at GATE_GO
    /// (`__taaj_signal_thread_new`'s comment says why).
    start_mask: u64,
}

const GATE_WAIT: u32 = 1;
const GATE_GO: u32 = 2;
const GATE_DROP: u32 = 3;

/// locale.h's LC_GLOBAL_LOCALE: ((locale_t)-1).
const LC_GLOBAL_LOCALE: *mut c_void = usize::MAX as *mut c_void;

impl Thread {
    const fn new(id: u32) -> Thread {
        Thread {
            tls: ptr::null_mut(),
            tls_layout: Layout::new::<u8>(),
            errno: 0,
            signal_stack: (0, 0),
            id,
            running: AtomicU32::new(1),
            kernel: AtomicU64::new(0),
            result: ptr::null_mut(),
            cancel_asked: AtomicU32::new(0),
            cancel_state: AtomicU32::new(0),
            cleanup: core::ptr::null_mut(),
            start: None,
            argument: ptr::null_mut(),
            stack: ptr::null_mut(),
            stack_area: (0, 0),
            guard: GUARD_DEFAULT,
            values: [ptr::null_mut(); KEYS_MAX],
            copies: Vec::new(),
            robust: RobustHead { first: AtomicU64::new(0), pending: AtomicU64::new(0) },
            robust_on: false,
            cache: heap::pieces::Cache::new(),
            locale: LC_GLOBAL_LOCALE,
            signal_slot: 0,
            signal_target: 0,
            signals_wait: AtomicU32::new(0),
            signals_deferred: AtomicU32::new(0),
            gate: AtomicU32::new(0),
            creator: AtomicU32::new(0),
            start_mask: 0,
        }
    }
}

/// The main thread's record: not made by pthread_create, so it lives
/// here.
struct MainThread(UnsafeCell<Thread>);
// SAFETY: the record is the main thread's; other threads reach it only
// through a pthread_t, as they do every other thread's.
unsafe impl Sync for MainThread {}
static MAIN: MainThread = MainThread(UnsafeCell::new(Thread::new(0)));
/// Threads that have not ended, the main thread among them. The last to
/// call pthread_exit ends the program as `exit(0)` would - with atexit's
/// functions and stdio's buffers - which the kernel, ending the process
/// at its last thread, would not do.
static LIVE: AtomicUsize = AtomicUsize::new(1);

/// Every thread's record but the main thread's, for what must reach
/// all of them (a new key starts as null in every thread).
struct Records(Vec<*mut Thread>);
// SAFETY: the pointers are only followed with the list locked.
unsafe impl Send for Records {}
static THREADS: Mutex<Records> = Mutex::new(Records(Vec::new()));
/// Detached threads, freed once they have ended.
static DETACHED: Mutex<Records> = Mutex::new(Records(Vec::new()));

// ---- thread-local storage ---------------------------------------------

/// The program's thread-local template (its PT_TLS program header):
/// where the initial bytes are, how many, the whole block's size, and
/// its alignment. All 0 for a program with no thread-local variables.
/// Set once, by `init`, before any other thread exists.
struct Template {
    address: usize,
    file_size: usize,
    memory_size: usize,
    align: usize,
    /// The static reserve's bytes (shlib-9): RESERVE in a program imaged
    /// linked (it may load a library later), 0 in one linked whole.
    reserve: usize,
}

struct TemplateCell(UnsafeCell<Template>);
// SAFETY: written only by `init`, before a second thread can exist.
unsafe impl Sync for TemplateCell {}
static TEMPLATE: TemplateCell = TemplateCell(UnsafeCell::new(Template { address: 0, file_size: 0, memory_size: 0, align: 1, reserve: 0 }));

const PT_TLS: u32 = 7;
/// imaged's table of an image's objects (shlib-6): its program may load
/// libraries later, so its threads keep the reserve.
const PT_TAAJ_OBJECTS: u32 = 0x6000_7a03;

/// The static reserve (shlib-9): room in every thread's area for the
/// thread-locals of libraries loaded later, as glibc keeps a "static TLS
/// surplus" (1664 bytes). Measured before it was chosen (shlib-9's
/// journal): real libraries' parts are small - libstdc++ 32 bytes,
/// glibc 128, libpython 25, libLLVM 48, libgomp 136. 1 KiB a thread,
/// in a program imaged linked only.
const RESERVE: usize = 1024;
/// The thread pointer's alignment when there is a reserve: a late
/// library's part may ask for up to this (imaged refuses more).
const RESERVE_ALIGN: usize = 64;
/// The most late libraries with thread-locals (their parts' records).
pub(crate) const LATE_PARTS_MAX: usize = 64;

/// The late libraries' parts (shlib-9), each (its place from the thread
/// pointer, its template's address, the template's bytes), and the
/// reserve's free range from the thread pointer. Written with THREADS
/// held (dlopen, under its lock), read with it held (pthread_create), so
/// a thread is either in THREADS when a part is added - and gets it
/// copied - or made after, and copies it itself.
struct LateParts {
    parts: [(i64, usize, usize); LATE_PARTS_MAX],
    count: usize,
    free: Option<(i64, i64)>,
}
static LATE_PARTS: Mutex<LateParts> = Mutex::new(LateParts { parts: [(0, 0, 0); LATE_PARTS_MAX], count: 0, free: None });
/// The TCB's size: two words (16 bytes on the 64-bit CPUs, 8 on i686).
#[cfg(not(target_arch = "s390x"))]
const TCB: usize = 2 * core::mem::size_of::<usize>();
/// s390x (k172-4): six words. The stack protector's code reads the guard
/// at the thread pointer plus 40 (clang's and GCC's SystemZ code, glibc's
/// tcbhead_t.stack_guard), not from `__stack_chk_guard`: the TCB holds
/// it, `STACK_GUARD_WORD` words in, beside the two the other CPUs keep.
/// With a TCB of two words the guard was the word after the area - the
/// heap's - and a function returned to `__stack_chk_fail` whenever that
/// word changed under it (cmem's first boot on s390x).
#[cfg(target_arch = "s390x")]
const TCB: usize = 6 * core::mem::size_of::<usize>();
/// s390x: where in the TCB, in words from the thread pointer, the
/// stack protector's guard is (byte 40).
#[cfg(target_arch = "s390x")]
pub(crate) const STACK_GUARD_WORD: usize = 5;
/// PowerPC64 and MIPS64 (K166): their ABIs put the thread pointer
/// 0x7000 past the TLS block's start, so that a signed 16-bit offset
/// from it reaches 60 KiB of thread-locals (lld's "adjusted variant I").
#[cfg(any(target_arch = "powerpc64", target_arch = "mips64"))]
const TP_BIAS: usize = 0x7000;

/// A program header's size as the kernel copies them (PROGRAM_HEADERS:
/// the file's own) - ELF64's 56 bytes, ELF32's 32 on i686 (k175-3).
const PHENT: usize = if cfg!(target_pointer_width = "32") { 32 } else { 56 };

/// The fields of a program header read here: (p_type, p_vaddr,
/// p_filesz, p_memsz, p_align). ELF32 has them at other places, each a
/// word of 4 bytes (p_flags after p_memsz), ELF64 a word of 8. In the
/// CPU's own byte order: the headers are the file's, and a program's
/// file is in its machine's order (K166: s390x, SPARC64 and PowerPC64's
/// big-endian build read theirs big-endian; the same on the others).
fn header_fields(h: &[u8]) -> (u32, u64, u64, u64, u64) {
    let kind = u32::from_ne_bytes([h[0], h[1], h[2], h[3]]);
    if PHENT == 32 {
        let word = |at: usize| u64::from(u32::from_ne_bytes(h[at..at + 4].try_into().unwrap_or([0; 4])));
        (kind, word(8), word(16), word(20), word(28))
    } else {
        let word = |at: usize| u64::from_ne_bytes(h[at..at + 8].try_into().unwrap_or([0; 8]));
        (kind, word(16), word(32), word(40), word(48))
    }
}

/// Finds PT_TLS among the program's headers (the kernel copies them).
fn read_template() -> Template {
    let mut headers = [0u8; PHENT * 32];
    let mut found = Template { address: 0, file_size: 0, memory_size: 0, align: 1, reserve: 0 };
    let Ok(total) = taaj::program_headers(&mut headers) else { return found };
    let mut reserve = 0;
    for h in headers[..total.min(headers.len())].chunks_exact(PHENT) {
        let (kind, address, file_size, memory_size, align) = header_fields(h);
        match kind {
            PT_TLS => {
                found = Template {
                    address: address as usize,
                    file_size: file_size as usize,
                    memory_size: memory_size as usize,
                    align: (align as usize).max(1),
                    reserve: 0,
                }
            }
            PT_TAAJ_OBJECTS => reserve = RESERVE,
            _ => {}
        }
    }
    found.reserve = reserve;
    found
}

/// Where things go in a thread-local area for template `t`: (its size,
/// its alignment, the thread pointer's offset in it, the block's).
fn area_layout(t: &Template) -> (usize, usize, usize, usize) {
    // The alignment the block needs, and the TCB's (two words, kept at
    // 16) - and with a reserve, RESERVE_ALIGN, so that a late library's
    // part, placed by imaged from the thread pointer, is on its own.
    let align = t.align.max(16).max(if t.reserve > 0 { RESERVE_ALIGN } else { 1 }).next_power_of_two();
    // x86_64 and i686: the block ends where the TCB begins, the thread pointer;
    // the linker placed each variable at a negative offset from it of
    // the block's size rounded up to its alignment. AArch64: the block
    // begins after the TCB, at 16 rounded up to its alignment. RISC-V:
    // below.
    #[cfg(not(any(target_arch = "x86_64", target_arch = "x86", target_arch = "s390x", target_arch = "sparc64")))]
    let block = t.memory_size.next_multiple_of(t.align);
    // The reserve (shlib-9) below the block on x86_64 (and i686).
    // The block's start is where the template's own address puts it
    // modulo its alignment, as lld counts for x86 (its getTlsTpOffset:
    // memsz, plus (-address - memsz) mod align, below tp) - the same as
    // `block` when the template is on its alignment, as user.ld puts it;
    // RISC-V's ctls check, built for i686 too (k175-5b-2), puts it 32
    // past a multiple of 64, and every thread-local was then 32 bytes off.
    // K166: s390x and SPARC64 are variant II too, laid out as x86's
    // (lld counts their offsets the same way).
    #[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "s390x", target_arch = "sparc64"))]
    let (size, tp_offset, block_offset) = {
        let block = t.memory_size + (t.address.wrapping_neg().wrapping_sub(t.memory_size) & (t.align - 1));
        let tp = (block + t.reserve).next_multiple_of(align);
        (tp + TCB, tp, tp - block)
    };
    // The block starts where the template's own address puts it modulo
    // its alignment, as lld (and musl) count: 16 plus (address - 16) mod
    // align - not 16 rounded up to the alignment. The two agree when the
    // template is on its alignment; since K205 an AArch64 program's
    // segments keep their place in a 4 KiB page, not their alignment, and
    // ground.c's 64-byte-aligned template at 0x440de0 had its variables
    // at TP+32 while this put the block at TP+64 (desktop-2's night test,
    // 2026-12-07: "the main thread's thread-locals start as the template
    // says" and three more failed).
    // The reserve (shlib-9) after the block on AArch64.
    // ARMv7-A (K166) the same, its TCB two 4-byte words as lld counts.
    #[cfg(any(target_arch = "aarch64", target_arch = "arm"))]
    let (size, tp_offset, block_offset) = {
        let start = TCB + (t.address.wrapping_sub(TCB) & (t.align - 1));
        (start + block + t.reserve, 0, start)
    };
    // RISC-V (K169): variant I as well, but with no gap - the thread
    // pointer is where the block's alignment is counted from, and the
    // block starts at tp + (its address modulo its alignment), as lld
    // counts for RISC-V. The TCB goes below tp instead: tp is `align`
    // into the area (at least 16, so the TCB's two words fit before it),
    // and the area is aligned to `align`, so tp is too.
    // RISC-V 32 and LoongArch64 (K166) the same: lld counts theirs as
    // RISC-V 64's.
    #[cfg(any(target_arch = "riscv64", target_arch = "riscv32", target_arch = "loongarch64"))]
    let (size, tp_offset, block_offset) = {
        let start = align + (t.address & (t.align - 1));
        (start + block, align, start)
    };
    // PowerPC64 and MIPS64 (K166): RISC-V's area, with the thread
    // pointer TP_BIAS past where the block's alignment is counted from -
    // outside the area when the block is smaller than that, which is
    // only an address: nothing is read or written through tp itself.
    // The TCB is the two words below that place, as on RISC-V.
    #[cfg(any(target_arch = "powerpc64", target_arch = "mips64"))]
    let (size, tp_offset, block_offset) = {
        let start = align + (t.address & (t.align - 1));
        (start + block, align + TP_BIAS, start)
    };
    (size, align, tp_offset, block_offset)
}

/// The reserve's range from the thread pointer (shlib-9), as
/// `area_layout` lays it out: x86_64, from the area's start up to the
/// block; AArch64, from the block's end to the area's. None without one,
/// and none on RISC-V: its area has no reserve (no shared libraries are
/// built for it yet), so a late library with thread-locals is refused.
fn reserve_range(t: &Template) -> Option<(i64, i64)> {
    if t.reserve == 0 {
        return None;
    }
    let (size, _, tp_offset, block_offset) = area_layout(t);
    #[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "s390x", target_arch = "sparc64"))]
    let range = Some((-(tp_offset as i64), block_offset as i64 - tp_offset as i64));
    #[cfg(any(target_arch = "aarch64", target_arch = "arm"))]
    let range = Some(((size - t.reserve) as i64, size as i64));
    #[cfg(any(target_arch = "riscv64", target_arch = "riscv32", target_arch = "loongarch64", target_arch = "powerpc64", target_arch = "mips64"))]
    let range = None;
    let _ = (size, tp_offset, block_offset);
    range
}

/// What is still free of the reserve, for imaged (dlopen, under its
/// lock): None in a program with no reserve.
pub(crate) fn reserve_free() -> Option<(i64, i64)> {
    // SAFETY: set before any thread but the first existed; read-only since.
    let t = unsafe { &*TEMPLATE.0.get() };
    let mut late = LATE_PARTS.lock();
    if late.free.is_none() {
        late.free = reserve_range(t);
    }
    late.free
}

/// How many more late parts can be recorded.
pub(crate) fn late_parts_left() -> usize {
    LATE_PARTS_MAX - LATE_PARTS.lock().count
}

/// Copies every late part's template into the area whose thread pointer
/// is `tp`. The rest of each part is zero already: the area was made
/// zeroed, and nothing else writes the reserve.
///
/// # Safety
/// `tp` is a live thread's, its area made by `tls_area` with a reserve
/// holding every part; `parts` the recorded ones.
unsafe fn copy_parts(tp: usize, parts: &[(i64, usize, usize)]) {
    for &(at, template, bytes) in parts {
        if bytes > 0 {
            // SAFETY: the caller's promise; the template is the late
            // image's, mapped for the program's life.
            unsafe { ptr::copy_nonoverlapping(template as *const u8, (tp as isize + at as isize) as *mut u8, bytes) };
        }
    }
}

/// A thread's thread pointer, from its record's area.
///
/// # Safety
/// `thread` is a live record with its area made.
unsafe fn tp_of(thread: *mut Thread, t: &Template) -> usize {
    // SAFETY: the caller's promise.
    unsafe { (*thread).tls as usize + area_layout(t).2 }
}

/// A late image's thread-local parts (shlib-9), each (its place from the
/// thread pointer, its template's address - moved -, the template's
/// bytes, the part's bytes): recorded, the free range shrunk, and each
/// template copied into every thread's reserve - the main thread's and
/// every one in THREADS - before the image's constructors run. Never
/// fails: dlopen checked `late_parts_left` before the map, and imaged
/// placed the parts inside the free range it was given.
pub(crate) fn add_late_parts(new: &[(i64, usize, usize, usize)]) {
    // SAFETY: set before any thread but the first existed; read-only since.
    let t = unsafe { &*TEMPLATE.0.get() };
    let threads = THREADS.lock();
    let mut late = LATE_PARTS.lock();
    let first = late.count;
    for &(at, template, bytes, size) in new.iter().take(LATE_PARTS_MAX - first) {
        let n = late.count;
        late.parts[n] = (at, template, bytes);
        late.count += 1;
        if let Some((low, high)) = late.free.as_mut() {
            if cfg!(any(target_arch = "x86_64", target_arch = "x86", target_arch = "s390x", target_arch = "sparc64")) {
                *high = (*high).min(at);
            } else {
                *low = (*low).max(at + size as i64);
            }
        }
    }
    let added = &late.parts[first..late.count];
    // SAFETY: every record in THREADS is live while the list is held
    // (free_thread takes it out first), and MAIN lives for the program;
    // each area has the reserve (the template says so for all).
    unsafe {
        copy_parts(tp_of(MAIN.0.get(), t), added);
        for &thread in &threads.0 {
            copy_parts(tp_of(thread, t), added);
        }
    }
}

/// This thread's thread pointer (what `__tls_get_addr` counts a late
/// library's offsets from, shlib-9).
pub(crate) fn thread_pointer() -> usize {
    let tp: usize;
    // SAFETY: reads the thread pointer: on x86_64 the TCB's first word
    // is its own address (see the top of this file).
    #[cfg(target_arch = "x86_64")]
    unsafe {
        core::arch::asm!("mov {}, fs:0", out(reg) tp, options(nostack, readonly, preserves_flags))
    };
    // SAFETY: i686 the same through GS (its base the thread pointer).
    #[cfg(target_arch = "x86")]
    unsafe {
        core::arch::asm!("mov {}, gs:0", out(reg) tp, options(nostack, readonly, preserves_flags))
    };
    // SAFETY: reading TPIDR_EL0.
    #[cfg(target_arch = "aarch64")]
    unsafe {
        core::arch::asm!("mrs {}, tpidr_el0", out(reg) tp, options(nomem, nostack, preserves_flags))
    };
    // SAFETY: reading tp.
    #[cfg(target_arch = "riscv64")]
    unsafe {
        core::arch::asm!("mv {}, tp", out(reg) tp, options(nomem, nostack, preserves_flags))
    };
    #[cfg(not(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64", target_arch = "riscv64")))]
    {
        tp = tp_register();
    }
    tp
}

/// The thread pointer register of K166's CPUs (thread_pointer and
/// current): LoongArch's $tp (r2), PowerPC64's r13, s390x's access
/// registers a0 (the high half) and a1, MIPS64's UserLocal (hardware
/// register 29, read by rdhwr: the kernel enables it, or emulates the
/// instruction where the CPU has none), SPARC64's %g7, ARMv7-A's
/// TPIDRURO (user read-only, written by the kernel), RISC-V 32's tp.
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64", target_arch = "riscv64")))]
#[inline(always)]
pub(crate) fn tp_register() -> usize {
    let tp: usize;
    // SAFETY: reads a register, nothing else (and so each below).
    #[cfg(target_arch = "loongarch64")]
    unsafe {
        core::arch::asm!("move {}, $tp", out(reg) tp, options(nomem, nostack, preserves_flags))
    };
    // SAFETY: reads a register, nothing else.
    #[cfg(target_arch = "powerpc64")]
    unsafe {
        core::arch::asm!("mr {}, 13", out(reg) tp, options(nomem, nostack, preserves_flags))
    };
    // SAFETY: reads a register, nothing else.
    #[cfg(target_arch = "s390x")]
    unsafe {
        core::arch::asm!("ear {0}, %a0", "sllg {0}, {0}, 32", "ear {0}, %a1", out(reg) tp,
                         options(nomem, nostack, preserves_flags))
    };
    // SAFETY: reads a register, nothing else.
    #[cfg(target_arch = "mips64")]
    unsafe {
        // Into $3 (v1), the register Linux's emulation of rdhwr is fast
        // for: a CPU without UserLocal traps here, and its kernel may
        // emulate only that form.
        core::arch::asm!("rdhwr $3, $29", out("$3") tp, options(nomem, nostack, preserves_flags))
    };
    // SAFETY: reads a register, nothing else.
    #[cfg(target_arch = "sparc64")]
    unsafe {
        core::arch::asm!("mov %g7, {}", out(reg) tp, options(nomem, nostack, preserves_flags))
    };
    // SAFETY: reads a register, nothing else.
    #[cfg(target_arch = "arm")]
    unsafe {
        core::arch::asm!("mrc p15, 0, {}, c13, c0, 3", out(reg) tp, options(nomem, nostack, preserves_flags))
    };
    // SAFETY: reads a register, nothing else.
    #[cfg(target_arch = "riscv32")]
    unsafe {
        core::arch::asm!("mv {}, tp", out(reg) tp, options(nomem, nostack, preserves_flags))
    };
    tp
}

/// This thread's thread-local block - what dl_iterate_phdr calls
/// dlpi_tls_data; null if the program has none.
pub(crate) fn tls_block() -> *mut u8 {
    // SAFETY: as in tls_area.
    let t = unsafe { &*TEMPLATE.0.get() };
    // SAFETY: current() is this thread's record, alive while it runs.
    let area = unsafe { (*current()).tls };
    if t.memory_size == 0 || area.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: inside the area tls_area made.
    unsafe { area.add(area_layout(t).3) }
}

/// A new thread-local area for `record`: the TCB filled in and the
/// template copied. (the area, its layout, the thread pointer), or None
/// with no memory for it.
fn tls_area(record: *mut Thread) -> Option<(*mut u8, Layout, usize)> {
    // SAFETY: set before any thread but the first existed; read-only since.
    let t = unsafe { &*TEMPLATE.0.get() };
    let (size, align, tp_offset, block_offset) = area_layout(t);
    let layout = Layout::from_size_align(size, align).ok()?;
    // SAFETY: a non-zero size (the TCB at least).
    let area = unsafe { alloc::alloc::alloc_zeroed(layout) };
    if area.is_null() {
        return None;
    }
    // SAFETY: the area is `size` bytes; the TCB and the block lie in it,
    // and the template's bytes are the program's own, mapped.
    unsafe {
        if t.file_size > 0 {
            ptr::copy_nonoverlapping(t.address as *const u8, area.add(block_offset), t.file_size);
        }
        // PowerPC64 and MIPS64: the TCB is below the place TP_BIAS
        // under tp, which is in the area; tp itself may not be.
        #[cfg(any(target_arch = "powerpc64", target_arch = "mips64"))]
        area.add(tp_offset - TP_BIAS).cast::<usize>().sub(2).write(record as usize);
        #[cfg(not(any(target_arch = "powerpc64", target_arch = "mips64")))]
        let tp = area.add(tp_offset).cast::<usize>();
        #[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "s390x", target_arch = "sparc64"))]
        {
            tp.write(tp as usize);
            tp.add(1).write(record as usize);
        }
        // s390x: the stack protector's guard, as every thread's TCB has
        // it (`STACK_GUARD_WORD`).
        #[cfg(target_arch = "s390x")]
        tp.add(STACK_GUARD_WORD).write(crate::stack::__stack_chk_guard.load(core::sync::atomic::Ordering::Relaxed));
        #[cfg(any(target_arch = "aarch64", target_arch = "arm"))]
        tp.write(record as usize);
        // RISC-V: the TCB is the two words below tp; its first says
        // where the record is. RISC-V 32 and LoongArch64 the same.
        #[cfg(any(target_arch = "riscv64", target_arch = "riscv32", target_arch = "loongarch64"))]
        tp.sub(2).write(record as usize);
    }
    Some((area, layout, area as usize + tp_offset))
}

/// Called by `_start` before anything else: the program's thread-local
/// template, and the main thread's area and thread pointer, so that
/// `current` - errno - and the program's thread-local variables work
/// from the first line.
pub(crate) fn init() {
    let main = MAIN.0.get();
    // SAFETY: nothing else runs yet.
    unsafe { *TEMPLATE.0.get() = read_template() };
    match tls_area(main) {
        Some((area, layout, tp)) => {
            // SAFETY: nothing else runs yet.
            unsafe {
                (*main).tls = area;
                (*main).tls_layout = layout;
            }
            let _ = taaj::set_thread_pointer(tp as u64);
            // SAFETY: nothing else runs yet.
            unsafe { record_kernel_id(main) };
        }
        // No memory at all: the program cannot run, and saying so needs
        // nothing thread-local.
        None => taaj::exit(127),
    }
}

/// Writes the running thread's kernel number into its record.
///
/// # Safety
/// `thread` must be the running thread's record.
unsafe fn record_kernel_id(thread: *mut Thread) {
    let id = taaj::sched_get(abi::sched::THREAD, 0, abi::sched::THREAD_ID).unwrap_or(0);
    // SAFETY: the caller's promise.
    unsafe {
        (*thread).kernel.store(id, Ordering::Release);
        // A mutex's owner (K211): the kernel's number, never 0.
        (*thread).id = abi::robust::owner_of(id);
    }
}

/// The kernel's number for the thread `pthread`, one of the program's
/// own; None if it is not, or has not started (sched.rs).
pub(crate) fn kernel_id(pthread: usize) -> Option<u64> {
    let thread = pthread as *mut Thread;
    let known = thread == MAIN.0.get() || THREADS.lock().0.contains(&thread);
    if !known {
        return None;
    }
    // SAFETY: one of the program's records, alive until joined.
    let id = unsafe { (*thread).kernel.load(Ordering::Acquire) };
    (id != 0).then_some(id)
}

extern "C" {
    /// signal.c: a slot for a thread about to start, with the caller's
    /// mask - or, `hold` non-null (a gated thread), with every signal
    /// blocked and the caller's mask in *hold; -1 if there is none.
    fn __taaj_signal_thread_new(hold: *mut u64) -> c_int;
    /// signal.c: the running thread's mask set to `mask`, as it leaves
    /// its gate; what is pending and now unblocked runs.
    fn __taaj_signal_thread_go(mask: u64);
    /// signal.c: a slot given back, its thread never started.
    fn __taaj_signal_thread_free(slot: c_int);
    /// signal.c: the running thread's slot given back as it ends.
    fn __taaj_signal_thread_end();
    /// signal.c: `signal` to the thread `target` names; 0, EINVAL,
    /// ESRCH (it has ended) or EAGAIN.
    fn __taaj_signal_thread(target: i64, signal: c_int) -> c_int;
    /// signal.c: the thread in `slot` now, as `__taaj_signal_thread`
    /// names it.
    fn __taaj_signal_target(slot: c_int) -> i64;
}

/// `__taaj_signal_slot()`: the running thread's slot in signal.c's
/// table - asked by signal.c, a handler too.
#[no_mangle]
pub extern "C" fn __taaj_signal_slot() -> c_int {
    // SAFETY: the running thread's record is live while it runs.
    unsafe { (*current()).signal_slot }
}

/// The running thread's record.
pub(crate) fn current() -> *mut Thread {
    let pointer = record_word();
    if pointer == 0 { MAIN.0.get() } else { pointer as *mut Thread }
}

/// The running thread's record, or null on a thread that is not the C
/// library's (signal-safe-1): a thread of the taaj crate's
/// (`taaj::thread::spawn_with`, as spawn.rs's `forwarded`), whose
/// thread pointer is 0 - or, on x86 and x86-64, a zeroed block - and so
/// names no record. Its allocations run the heap's hooks too; it has no
/// record of its own, and `current`'s MAIN would be the main thread's,
/// changed with plain stores from two threads. After `init` the main
/// thread's TCB names MAIN, so a 0 here is never the main thread.
#[inline]
pub(crate) fn current_or_null() -> *mut Thread {
    record_word() as *mut Thread
}

/// The record's address in the running thread's TCB; 0 if it has none.
#[inline(always)]
fn record_word() -> usize {
    let pointer: usize;
    // SAFETY: reads the thread pointer, which `init` and
    // `pthread_create` point at a live TCB, whose word says where the
    // record is (see the top of this file).
    #[cfg(target_arch = "x86_64")]
    unsafe {
        core::arch::asm!("mov {}, fs:8", out(reg) pointer, options(nostack, readonly, preserves_flags))
    };
    // SAFETY: i686's way of the same: GS's base is the TCB, whose second
    // word (gs:4) says where the record is.
    #[cfg(target_arch = "x86")]
    unsafe {
        core::arch::asm!("mov {}, gs:4", out(reg) pointer, options(nostack, readonly, preserves_flags))
    };
    // SAFETY: AArch64's way of the same: TPIDR_EL0 is 0 or a live TCB,
    // whose first word says where the record is.
    #[cfg(target_arch = "aarch64")]
    unsafe {
        let tp: usize;
        core::arch::asm!("mrs {}, tpidr_el0", out(reg) tp, options(nomem, nostack, preserves_flags));
        pointer = if tp == 0 { 0 } else { *(tp as *const usize) };
    }
    // SAFETY: RISC-V's way (K169): tp is 0 or 16 bytes past a live TCB
    // (`tls_area`), whose first word says where the record is.
    #[cfg(target_arch = "riscv64")]
    unsafe {
        let tp: usize;
        core::arch::asm!("mv {}, tp", out(reg) tp, options(nomem, nostack, preserves_flags));
        pointer = if tp == 0 { 0 } else { *((tp - TCB) as *const usize) };
    }
    // SAFETY: K166's CPUs, each as its layout (`tls_area`): tp is 0 or
    // a live area's - RISC-V 32 and LoongArch64 as RISC-V 64, the TCB
    // below tp; PowerPC64 and MIPS64 the same TP_BIAS lower; s390x and
    // SPARC64 as x86 (the TCB at tp, the record its second word);
    // ARMv7-A as AArch64 (the record the TCB's first word, at tp).
    #[cfg(not(any(target_arch = "x86_64", target_arch = "x86", target_arch = "aarch64", target_arch = "riscv64")))]
    unsafe {
        let tp = tp_register();
        #[cfg(any(target_arch = "riscv32", target_arch = "loongarch64"))]
        let tcb = tp.wrapping_sub(TCB);
        #[cfg(any(target_arch = "powerpc64", target_arch = "mips64"))]
        let tcb = tp.wrapping_sub(TP_BIAS + TCB);
        #[cfg(any(target_arch = "s390x", target_arch = "sparc64"))]
        let tcb = tp + core::mem::size_of::<usize>();
        #[cfg(target_arch = "arm")]
        let tcb = tp;
        pointer = if tp == 0 { 0 } else { *(tcb as *const usize) };
    }
    pointer
}

/// Signal handlers wait on the running thread until the matching
/// `signals_go` (wake-lost-1, TheJat-WSL's mailbox 37). For the parts of
/// the library a handler would need too: a signal is delivered wherever
/// the thread is - at the end of any system call, or of an interrupt
/// that came while it ran its own code - so a handler that calls write()
/// (async-signal-safe: libuv's handler writes to its signal pipe) would
/// wait for a lock its own thread holds, for ever. ctest did, about once
/// in 247 children, its only thread in FUTEX_WAIT on the descriptor
/// table's lock and both CPUs idle.
///
/// A plain load and store, not a locked add (signal-safe-1): every
/// malloc and free comes here now, and a locked instruction costs as
/// much as the rest of a small malloc. Nothing else changes the count
/// between the two but a handler run on this thread, and a handler
/// leaves the count as it found it (its own parts end before it does;
/// none runs while the count is above 0, so none starts inside a part
/// it could leave by longjmp). The fences keep the compiler from moving
/// the count past the lock taken after it.
///
/// On a thread that is not the C library's (`current_or_null`) nothing:
/// no handler of the program's runs there, and it has no count of its
/// own.
#[inline]
pub(crate) fn signals_wait() {
    signals_wait_on(current_or_null());
}

/// `signals_wait` on `thread`, the running thread's `current_or_null`,
/// read once by a caller that needs it more than once (memory.rs's
/// malloc and free, mem-fast-2): the fences made each of the three
/// reads its own.
#[inline(always)]
pub(crate) fn signals_wait_on(thread: *mut Thread) {
    if thread.is_null() {
        return;
    }
    // SAFETY: the running thread's own record, alive while it runs.
    let count = unsafe { &(*thread).signals_wait };
    count.store(count.load(Ordering::Relaxed) + 1, Ordering::Relaxed);
    compiler_fence(Ordering::SeqCst);
}

/// Ends a `signals_wait`; whether the thread is out of every such part
/// (the caller then delivers what came meanwhile).
pub(crate) fn signals_go() -> bool {
    signals_go_noting().is_some()
}

/// Ends a `signals_wait`: None while still inside another such part;
/// out of the last, Some(whether a signal was deferred meanwhile) - and
/// the note of it taken back, so the caller must see to it then
/// (`__taaj_signal_run_waiting`).
///
/// A signal that comes before the count is down to 0 is deferred and
/// noted, and the note is read after: seen. One that comes after finds
/// the count 0 and is delivered there and then. The note's clearing can
/// only race with a handler run between its load and its store - which
/// finds the count 0, so it defers nothing itself, and any part it
/// enters sees to its own deferrals as it ends.
///
/// On a thread that is not the C library's, None: `signals_wait` counted
/// nothing there, and nothing waits.
#[inline]
pub(crate) fn signals_go_noting() -> Option<bool> {
    signals_go_noting_on(current_or_null())
}

/// `signals_go_noting` on `thread`, as `signals_wait_on`.
#[inline(always)]
pub(crate) fn signals_go_noting_on(thread: *mut Thread) -> Option<bool> {
    compiler_fence(Ordering::SeqCst);
    if thread.is_null() {
        return None;
    }
    // SAFETY: as above.
    let (count, deferred) = unsafe { (&(*thread).signals_wait, &(*thread).signals_deferred) };
    let left = count.load(Ordering::Relaxed) - 1;
    count.store(left, Ordering::Relaxed);
    compiler_fence(Ordering::SeqCst);
    if left != 0 {
        return None;
    }
    let noted = deferred.load(Ordering::Relaxed) != 0;
    if noted {
        deferred.store(0, Ordering::Relaxed);
    }
    Some(noted)
}

/// Runs `f` where no signal handler runs on this thread (`signals_wait`),
/// and then sees to any signal that came meanwhile - delivered as the
/// part ends, not lost (signal-safe-1). For short parts that hold a lock
/// a handler could want too; never for one that waits for something a
/// handler might bring about.
#[inline]
pub(crate) fn without_handlers<R>(f: impl FnOnce() -> R) -> R {
    signals_wait();
    let result = f();
    if signals_go_noting() == Some(true) {
        run_waiting();
    }
    result
}

/// Delivers what was deferred (signal.c).
#[cold]
#[inline(never)]
pub(crate) fn run_waiting() {
    extern "C" {
        fn __taaj_signal_run_waiting();
    }
    // SAFETY: signal.c's; delivers what came while handlers waited.
    unsafe { __taaj_signal_run_waiting() };
}

/// The heap's lock (taaj's allocator) as a part where no handler runs
/// (signal-safe-1): `HEAP_REGION`, set by the program's start. A
/// handler that calls malloc - not async-signal-safe, but common - or a
/// libc function that allocates no longer finds the heap's lock held by
/// its own thread. A thread of the taaj crate's allocates here too
/// (spawn.rs's `forwarded`): for it both do nothing (`signals_wait`).
fn heap_enter() {
    signals_wait();
}

fn heap_leave() {
    if signals_go_noting() == Some(true) {
        run_waiting();
    }
}

static HEAP_REGION: taaj::HeapRegion = taaj::HeapRegion { enter: heap_enter, leave: heap_leave };

/// Tells taaj's allocator to hold handlers off while it holds the heap's
/// lock: from the program's start, once the thread pointer is set
/// (`init`) - `current` needs it.
pub(crate) fn hold_handlers_in_heap() {
    taaj::heap_region(&HEAP_REGION);
}

/// A lock whose holder runs no signal handler (signal-safe-1): a
/// taaj::sync::Mutex taken in a `signals_wait` part, which ends when the
/// guard goes - and what came meanwhile is delivered then. For the
/// lists async-signal-safe calls need (waitpid's, timer_settime's), so a
/// handler that makes one never waits for its own thread. Held only to
/// look or change, never over a wait.
pub(crate) struct QuietMutex<T> {
    inner: Mutex<T>,
}

impl<T> QuietMutex<T> {
    pub(crate) const fn new(value: T) -> QuietMutex<T> {
        QuietMutex { inner: Mutex::new(value) }
    }

    pub(crate) fn lock(&self) -> QuietGuard<'_, T> {
        signals_wait();
        QuietGuard { guard: core::mem::ManuallyDrop::new(self.inner.lock()) }
    }
}

pub(crate) struct QuietGuard<'a, T> {
    guard: core::mem::ManuallyDrop<taaj::sync::MutexGuard<'a, T>>,
}

impl<T> core::ops::Deref for QuietGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.guard
    }
}

impl<T> core::ops::DerefMut for QuietGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.guard
    }
}

impl<T> Drop for QuietGuard<'_, T> {
    fn drop(&mut self) {
        // SAFETY: dropped once, here; the lock let go before handlers may
        // run again.
        unsafe { core::mem::ManuallyDrop::drop(&mut self.guard) };
        if signals_go_noting() == Some(true) {
            run_waiting();
        }
    }
}

/// For signal.c's dispatch: whether a signal must wait now, the running
/// thread in a part where no handler may run (1) or not (0). It will be
/// deferred then: noted, so that the part's end sees to it.
#[no_mangle]
pub extern "C" fn __taaj_signals_must_wait() -> core::ffi::c_int {
    let thread = current();
    // SAFETY: the running thread's own record, alive while it runs.
    let (count, deferred) = unsafe { (&(*thread).signals_wait, &(*thread).signals_deferred) };
    if count.load(Ordering::Relaxed) == 0 {
        return 0;
    }
    deferred.store(1, Ordering::Relaxed);
    1
}

/// How many bytes of stack are left below the caller (signal-safe-1):
/// on the signal stack (sigaltstack) when it runs there - MINSIGSTKSZ is
/// 4 KiB - or on a thread's stack whose bounds are known (a thread's of
/// pthread_create: 16 KiB at least); usize::MAX where they are not (the
/// main thread's, megabytes). For the calls that put a message of
/// MESSAGE_MAX (16 KiB) on the stack: a handler on a small signal stack
/// would run past its end. 0 on a thread that is not the C library's
/// (`current_or_null`): its stack's size is not known here.
#[inline(never)]
pub(crate) fn stack_room() -> usize {
    let probe = 0u8;
    let here = core::hint::black_box(&raw const probe) as usize;
    let thread = current_or_null();
    if thread.is_null() {
        return 0;
    }
    // SAFETY: the running thread's own record.
    let (signal, area) = unsafe { ((*thread).signal_stack, (*thread).stack_area) };
    for (low, size) in [signal, area] {
        if size != 0 && here > low && here - low <= size {
            return here - low;
        }
    }
    usize::MAX
}

/// `__taaj_signals_wait_test(on)`, for clib's checks only (sigqueue-1,
/// TheJat-WSL's review, mail 350): 1 puts the running thread where no
/// handler may run, as `descriptors::with` does around the table's lock
/// (`signals_wait`) - a signal that comes meanwhile waits, deferred; 0
/// ends that, and what came is seen to, as `with` does. No descriptor
/// operation holds the lock long enough for a test to send a thread
/// signals while it is there.
#[no_mangle]
pub extern "C" fn __taaj_signals_wait_test(on: core::ffi::c_int) {
    if on != 0 {
        signals_wait();
    } else if signals_go() {
        run_waiting();
    }
}

/// The running thread's malloc cache (memory.rs): its own, so used
/// with no lock - by this thread alone, and with no signal handler
/// running on it meanwhile (memory.rs's `handlers_wait`). From
/// `thread`, the running thread's `current_or_null`, read once by the
/// caller (mem-fast-2, as `signals_wait_on`), never null: a thread
/// that is not the C library's has no cache, and memory.rs takes from
/// the pieces under their lock for it (`take_foreign`). It once had
/// MAIN's - with the main thread using it too, unlocked.
#[inline(always)]
pub(crate) fn malloc_cache_of(thread: *mut Thread) -> *mut heap::pieces::Cache {
    debug_assert!(!thread.is_null(), "malloc_cache_of: a thread with no record has no cache");
    // SAFETY: the running thread's own record, alive while it runs.
    unsafe { &raw mut (*thread).cache }
}

/// The running thread's signal stack (sigaltstack): base and size.
pub(crate) fn signal_stack() -> (usize, usize) {
    // SAFETY: the running thread's own record.
    unsafe { (*current()).signal_stack }
}

/// Records the running thread's signal stack.
pub(crate) fn set_signal_stack(stack: (usize, usize)) {
    // SAFETY: the running thread's own record; only it writes this.
    unsafe { (*current()).signal_stack = stack };
}

/// errno's home: the running thread's (errno.h:
/// `#define errno (*__errno_location())`). On a thread that is not the
/// C library's (`current_or_null`), FOREIGN_ERRNO - never the main
/// thread's, as `current`'s MAIN would be (mem-fast-2, second review):
/// a malloc failing there, or posix_memalign keeping errno as it was,
/// wrote the main thread's errno under it.
#[no_mangle]
pub extern "C" fn __errno_location() -> *mut c_int {
    let thread = current_or_null();
    if thread.is_null() {
        return FOREIGN_ERRNO.as_ptr();
    }
    // SAFETY: the running thread's own record, which lives as long as it.
    unsafe { &raw mut (*thread).errno }
}

/// errno for threads that are not the C library's (`__errno_location`):
/// one for all of them, since they have no record - only spawn.rs's
/// `forwarded` is one in a C program, and it reads no errno. `init`
/// gives the main thread its record before anything runs, so the main
/// thread never uses it.
static FOREIGN_ERRNO: core::sync::atomic::AtomicI32 = core::sync::atomic::AtomicI32::new(0);

/// Threads that were detached and have ended: their stacks unmapped,
/// their records freed.
fn free_ended() {
    let ended: Vec<*mut Thread> = {
        let mut detached = DETACHED.lock();
        // SAFETY: a detached record lives until this frees it.
        let (gone, left): (Vec<_>, Vec<_>) =
            detached.0.iter().partition(|&&t| unsafe { (*t).running.load(Ordering::Acquire) == 0 && (*t).creator.load(Ordering::Acquire) == 0 });
        detached.0 = left;
        gone
    };
    for thread in ended {
        // SAFETY: it has ended; nothing uses its stack or record.
        unsafe { free_thread(thread) };
    }
}

/// Unmaps an ended thread's stack and frees its record.
///
/// # Safety
/// The thread must have ended (`running` 0), and nobody else may still
/// use the record.
unsafe fn free_thread(thread: *mut Thread) {
    THREADS.lock().0.retain(|&t| t != thread);
    // SAFETY: the caller's promise.
    let record = unsafe { Box::from_raw(thread) };
    if !record.stack.is_null() {
        let _ = taaj::memory_unmap(record.stack);
    }
    if !record.tls.is_null() {
        // SAFETY: made by tls_area with this layout; the thread has ended.
        unsafe { alloc::alloc::dealloc(record.tls, record.tls_layout) };
    }
}

// ---- threads ------------------------------------------------------------

/// pthread_attr_t, laid out in glibc's 56 bytes (pthread.h): whether
/// the thread starts detached, its stack's size (0: the default), the
/// stack itself if the program gives one (pthread_attr_setstack), and
/// the guard size asked for.
#[repr(C)]
pub struct Attributes {
    detached: c_int,
    /// PTHREAD_INHERIT_SCHED (0, the default) or PTHREAD_EXPLICIT_SCHED
    /// (threads-sched-1).
    inherit: c_int,
    stack_size: usize,
    /// The lowest address of a stack the program gave; 0 for none.
    stack_address: usize,
    guard_size: usize,
    /// With PTHREAD_EXPLICIT_SCHED: the policy and priority the thread
    /// starts with (pthread_attr_setschedpolicy, -setschedparam).
    policy: c_int,
    priority: c_int,
    _spare: [usize; 2],
}


impl Attributes {
    const fn new() -> Attributes {
        Attributes {
            detached: 0,
            inherit: crate::sched::INHERIT_SCHED,
            stack_size: 0,
            stack_address: 0,
            guard_size: GUARD_DEFAULT,
            policy: 0,
            priority: 0,
            _spare: [0; 2],
        }
    }

    fn detached(&self) -> bool {
        self.detached != 0
    }

    fn stack_size(&self) -> usize {
        match self.stack_size {
            0 => STACK_DEFAULT,
            size => size,
        }
    }
}

/// # Safety
/// `attr` must point to writable room for a `pthread_attr_t`.
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_init(attr: *mut Attributes) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { attr.write(Attributes::new()) };
    0
}

#[no_mangle]
pub extern "C" fn pthread_attr_destroy(_attr: *mut Attributes) -> c_int {
    0
}

/// # Safety
/// `attr` must point to an attributes object from `pthread_attr_init`, not yet destroyed.
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setdetachstate(attr: *mut Attributes, state: c_int) -> c_int {
    // SAFETY: the caller's promise.
    let attr = unsafe { &mut *attr };
    match state {
        0 | 1 => attr.detached = state,
        _ => return EINVAL,
    }
    0
}

/// # Safety
/// `attr` must point to an attributes object from `pthread_attr_init`, not yet destroyed; `state` must be writable.
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getdetachstate(attr: *const Attributes, state: *mut c_int) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { *state = c_int::from((*attr).detached()) };
    0
}

/// # Safety
/// `attr` must point to an attributes object from `pthread_attr_init`, not yet destroyed.
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setstacksize(attr: *mut Attributes, size: usize) -> c_int {
    if size < STACK_MIN {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    unsafe { (*attr).stack_size = size };
    0
}

/// # Safety
/// `attr` must point to an attributes object from `pthread_attr_init`, not yet destroyed; `size` must be writable.
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getstacksize(attr: *const Attributes, size: *mut usize) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { *size = (*attr).stack_size() };
    0
}

/// `pthread_attr_setstack(attr, address, size)`: the thread runs on
/// the program's own memory, `size` bytes from `address` (its lowest),
/// which the program frees after the thread has ended. EINVAL below
/// PTHREAD_STACK_MIN.
///
/// # Safety
/// `attr` must point to an attributes object from `pthread_attr_init`, not yet destroyed; `address` must be the lowest of `size` bytes the program owns and keeps until the thread made with them has ended.
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setstack(attr: *mut Attributes, address: *mut c_void, size: usize) -> c_int {
    if size < STACK_MIN || address.is_null() {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    let attr = unsafe { &mut *attr };
    attr.stack_address = address as usize;
    attr.stack_size = size;
    0
}

/// `pthread_attr_getstack(attr, address, size)`: the stack's lowest
/// address and size - 0 and the size for a stack pthread_create is to
/// make; the thread's own, from pthread_getattr_np.
///
/// # Safety
/// `attr` must point to an attributes object from `pthread_attr_init`, not yet destroyed; `address` and `size` must be writable.
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getstack(attr: *const Attributes, address: *mut *mut c_void, size: *mut usize) -> c_int {
    // SAFETY: the caller's promise.
    unsafe {
        *address = (*attr).stack_address as *mut c_void;
        *size = (*attr).stack_size();
    }
    0
}

/// # Safety
/// `attr` must point to an attributes object from `pthread_attr_init`, not yet destroyed.
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setguardsize(attr: *mut Attributes, size: usize) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { (*attr).guard_size = size };
    0
}

/// # Safety
/// `attr` must point to an attributes object from `pthread_attr_init`, not yet destroyed; `size` must be writable.
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getguardsize(attr: *const Attributes, size: *mut usize) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { *size = guard_told((*attr).guard_size) };
    0
}

/// `pthread_attr_setinheritsched(attr, inherit)` (threads-sched-1):
/// PTHREAD_INHERIT_SCHED (the creator's policy, the default) or
/// PTHREAD_EXPLICIT_SCHED (the attributes'); EINVAL for anything else.
///
/// # Safety
/// `attr` from `pthread_attr_init`.
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setinheritsched(attr: *mut Attributes, inherit: c_int) -> c_int {
    if inherit != crate::sched::INHERIT_SCHED && inherit != crate::sched::EXPLICIT_SCHED {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    unsafe { (*attr).inherit = inherit };
    0
}

/// `pthread_attr_getinheritsched(attr, inherit)`.
///
/// # Safety
/// `attr` from `pthread_attr_init`; `inherit` writable.
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getinheritsched(attr: *const Attributes, inherit: *mut c_int) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { *inherit = (*attr).inherit };
    0
}

/// `pthread_attr_setschedpolicy(attr, policy)`: SCHED_OTHER, SCHED_FIFO
/// or SCHED_RR (used with PTHREAD_EXPLICIT_SCHED); EINVAL for others.
///
/// # Safety
/// `attr` from `pthread_attr_init`.
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setschedpolicy(attr: *mut Attributes, policy: c_int) -> c_int {
    if !crate::sched::policy_known(policy) {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    unsafe { (*attr).policy = policy };
    0
}

/// `pthread_attr_getschedpolicy(attr, policy)`.
///
/// # Safety
/// `attr` from `pthread_attr_init`; `policy` writable.
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getschedpolicy(attr: *const Attributes, policy: *mut c_int) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { *policy = (*attr).policy };
    0
}

/// `pthread_attr_setschedparam(attr, param)`: the priority (with
/// PTHREAD_EXPLICIT_SCHED). Whether it suits the policy is checked when
/// the thread is made (pthread_create's EINVAL), as glibc does.
///
/// # Safety
/// `attr` from `pthread_attr_init`; `param` null or a `struct sched_param`.
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_setschedparam(attr: *mut Attributes, param: *const c_int) -> c_int {
    if param.is_null() {
        return EINVAL;
    }
    // SAFETY: the caller's promise; struct sched_param's one int.
    unsafe { (*attr).priority = *param };
    0
}

/// `pthread_attr_getschedparam(attr, param)`.
///
/// # Safety
/// `attr` from `pthread_attr_init`; `param` a writable `struct sched_param`.
#[no_mangle]
pub unsafe extern "C" fn pthread_attr_getschedparam(attr: *const Attributes, param: *mut c_int) -> c_int {
    if param.is_null() {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    unsafe { *param = (*attr).priority };
    0
}

/// Where the main thread's stack ends: the page boundary above `_start`'s
/// frame (K25: the kernel lowers it by a random number of pages). 0 until
/// `_start` says.
static STACK_TOP: AtomicUsize = AtomicUsize::new(0);

/// `_start`: where the stack ends.
pub(crate) fn stack_top(top: usize) {
    STACK_TOP.store(top, Ordering::Relaxed);
}

/// The main thread's stack, (lowest address, size): it ends where
/// `_start` found (K25; abi::stack::TOP if it did not), and is as big as
/// the program's PT_GNU_STACK asked (the kernel's rule, abi::stack::size).
fn main_stack() -> (usize, usize) {
    let mut headers = [0u8; PHENT * 32];
    let total = taaj::program_headers(&mut headers).unwrap_or(0).min(headers.len());
    let mut wanted = 0;
    for h in headers[..total].chunks_exact(PHENT) {
        let (kind, _, _, memory_size, _) = header_fields(h);
        if kind == 0x6474_e551 {
            wanted = memory_size;
        }
    }
    // Whole pages of the machine's, as the kernel rounds it (elf.rs):
    // `stack::size` rounds to 4 KiB only, which with 16 or 64 KiB pages
    // said a stack up to a page smaller than the one mapped
    // (k161-pagesize-2).
    let size = abi::stack::size(wanted).unwrap_or(abi::stack::DEFAULT).next_multiple_of(taaj::page_size());
    let top = match STACK_TOP.load(Ordering::Relaxed) {
        0 => abi::stack::TOP as usize,
        top => top,
    };
    (top - size as usize, size as usize)
}

/// `pthread_getattr_np(thread, attr)`: `thread`'s attributes as they
/// are now - detached or not, and where its stack is: what Rust's std
/// asks to find the bottom of the main thread's stack, for its overflow
/// message. ESRCH for a thread that is not one of the program's.
///
/// # Safety
/// `thread` must be a `pthread_t` this program got from `pthread_create` (or `pthread_self`) that is still running; `attr` must point to writable room for a `pthread_attr_t`.
#[no_mangle]
pub unsafe extern "C" fn pthread_getattr_np(thread: usize, attr: *mut Attributes) -> c_int {
    let thread = thread as *mut Thread;
    let known = thread == MAIN.0.get() || THREADS.lock().0.contains(&thread);
    if !known {
        return ESRCH;
    }
    let detached = DETACHED.lock().0.contains(&thread);
    // SAFETY: one of the program's records, alive until joined or freed.
    let (area, guard) = unsafe { ((*thread).stack_area, (*thread).guard) };
    let (address, size) = if area.1 == 0 { main_stack() } else { area };
    let mut made = Attributes::new();
    made.detached = c_int::from(detached);
    made.stack_address = address;
    made.stack_size = size;
    made.guard_size = guard;
    // SAFETY: the caller's promise.
    unsafe { attr.write(made) };
    0
}

/// Where every thread pthread_create makes begins.
extern "C" fn begin(thread: *mut Thread) -> ! {
    // SAFETY: the record is this thread's own.
    unsafe { record_kernel_id(thread) };
    // Its policy first, if its attributes asked one (threads-sched-1):
    // pthread_create gives it and says go - or drop, if the kernel would
    // not, and then nothing of the program's runs on this thread. While
    // it waits, every signal is blocked (threads-sched-2), so no handler
    // of the program's runs on it either; at go it takes its creator's
    // mask, and only then may one.
    // SAFETY: the record is this thread's own, alive until it ends.
    let gate = unsafe { &(*thread).gate };
    loop {
        match gate.load(Ordering::Acquire) {
            GATE_WAIT => {
                let _ = taaj::futex_wait(gate, GATE_WAIT, 0);
            }
            // SAFETY: a thread may always end itself; it ran nothing,
            // and blocked every signal to its end.
            GATE_DROP => unsafe { pthread_exit(ptr::null_mut()) },
            GATE_GO => {
                // SAFETY: written by pthread_create before the thread
                // started; signal.c's function takes a plain mask.
                unsafe { __taaj_signal_thread_go((*thread).start_mask) };
                break;
            }
            _ => break,
        }
    }
    // SAFETY: pthread_create made the record for this thread.
    let (start, argument) = unsafe { ((*thread).start, (*thread).argument) };
    let result = start.map_or(ptr::null_mut(), |start| start(argument));
    // SAFETY: a thread may always end itself.
    unsafe { pthread_exit(result) }
}

/// `pthread_create(thread, attr, start, argument)`: runs `start(argument)`
/// on a new thread. 0, or EAGAIN (no more threads, or no memory for
/// its stack).
///
/// # Safety
/// `out` must be writable; `attr` null or from `pthread_attr_init`; `start` must be safe to call with `argument` on another thread.
#[no_mangle]
pub unsafe extern "C" fn pthread_create(
    out: *mut usize,
    attr: *const Attributes,
    start: Option<Start>,
    argument: *mut c_void,
) -> c_int {
    free_ended();
    // SAFETY: the caller's promise: null or valid.
    let attr = unsafe { attr.as_ref() };
    // The policy it must start with, if not its process's (threads-
    // sched-1): worked out before anything is made, so EINVAL costs
    // nothing; whether it may be given, only the kernel says, below.
    let level = match attr {
        Some(a) => match crate::sched::start_level(a.inherit, a.policy, a.priority) {
            Ok(level) => level,
            Err(error) => return error,
        },
        None => crate::sched::start_level(crate::sched::INHERIT_SCHED, 0, 0).unwrap_or(None),
    };
    let given = attr.map_or(0, |attr| attr.stack_address);
    let (stack, base, size) = if given != 0 {
        // The program's own stack: used as it is, never unmapped here.
        (ptr::null_mut(), given, attr.map_or(0, Attributes::stack_size))
    } else {
        let size = attr.map_or(STACK_DEFAULT, Attributes::stack_size).next_multiple_of(crate::system::page_size());
        let Ok(stack) = taaj::memory_reserve(size as u64, true) else { return EAGAIN };
        (stack, stack as usize, size)
    };

    // A gated thread (below) waits with every signal blocked, its
    // creator's mask kept for its start (threads-sched-2): read here, at
    // pthread_create, as POSIX has it. Null for any other thread: its
    // slot gets the creator's mask at once, as before.
    let mut start_mask = 0u64;
    let hold = if level.is_some() { &mut start_mask as *mut u64 } else { ptr::null_mut() };
    // SAFETY: a C function of libc's; `hold` null or a live u64.
    let slot = unsafe { __taaj_signal_thread_new(hold) };
    if slot < 0 {
        if !stack.is_null() {
            let _ = taaj::memory_unmap(stack);
        }
        return EAGAIN;
    }
    let mut record = Box::new(Thread::new(0));
    record.signal_slot = slot;
    // SAFETY: a C function of libc's; `slot` is the one just given.
    record.signal_target = unsafe { __taaj_signal_target(slot) };
    record.start = start;
    record.argument = argument;
    record.stack = stack;
    record.stack_area = (base, size);
    record.guard = attr.map_or(GUARD_DEFAULT, |attr| attr.guard_size);
    if level.is_some() {
        record.gate = AtomicU32::new(GATE_WAIT);
        record.start_mask = start_mask;
    }
    // Cleared once this function has touched the record for the last
    // time after starting its thread (`creator`'s comment).
    record.creator = AtomicU32::new(1);
    let thread = Box::into_raw(record);
    let Some((area, layout, tp)) = tls_area(thread) else {
        // SAFETY: just made, never shared; this unmaps its stack too.
        unsafe {
            free_thread(thread);
            __taaj_signal_thread_free(slot);
        }
        return EAGAIN;
    };
    // SAFETY: just made, not yet shared.
    unsafe {
        (*thread).tls = area;
        (*thread).tls_layout = layout;
    }
    {
        // The late libraries' thread-locals (shlib-9), with THREADS held:
        // a part dlopen adds after this, it copies here itself.
        let mut threads = THREADS.lock();
        let late = LATE_PARTS.lock();
        // SAFETY: the area just made, with the reserve; the thread has
        // not started.
        unsafe { copy_parts(tp, &late.parts[..late.count]) };
        drop(late);
        threads.0.push(thread);
    }
    LIVE.fetch_add(1, Ordering::Relaxed);
    let detached = attr.is_some_and(Attributes::detached);
    if detached {
        DETACHED.lock().0.push(thread);
    }
    // SAFETY: the caller's promise.
    unsafe { *out = thread as usize };
    // The stack pointer starts 16-byte aligned, as both ABIs want.
    let top = (base + size) as u64 & !15;
    match taaj::thread_create(begin as *const () as u64, top, thread as u64, tp as u64) {
        Ok(id) => {
            // SAFETY: the record lives until the thread is joined.
            unsafe { (*thread).kernel.store(id, Ordering::Release) };
            // The last touch of the record: from here it may be freed.
            // SAFETY: still held by `creator` until this store.
            let done = || unsafe { (*thread).creator.store(0, Ordering::Release) };
            let Some(level) = level else {
                done();
                return 0;
            };
            // Its policy given while it waits at the gate (begin): POSIX's
            // pthread_create fails with EPERM if the policy may not be
            // given, and the thread must not have run the program's code.
            let given = crate::sched::give(id, level);
            // SAFETY: the record lives until the thread ends - and, once
            // dropped, until free_ended frees it.
            let gate = unsafe { &(*thread).gate };
            if given == 0 {
                gate.store(GATE_GO, Ordering::Release);
                let _ = taaj::futex_wake(gate, 1);
                done();
                return 0;
            }
            // Not given: the thread ends at its gate; freed as a detached
            // one is, once it has (`free_ended`). Nobody may join it - its
            // pthread_t is not the program's (POSIX: *out undefined).
            if !detached {
                DETACHED.lock().0.push(thread);
            }
            gate.store(GATE_DROP, Ordering::Release);
            let _ = taaj::futex_wake(gate, 1);
            done();
            given
        }
        Err(_) => {
            if detached {
                DETACHED.lock().0.retain(|&t| t != thread);
            }
            LIVE.fetch_sub(1, Ordering::Relaxed);
            // SAFETY: no thread was started with it.
            unsafe {
                free_thread(thread);
                __taaj_signal_thread_free(slot);
            }
            EAGAIN
        }
    }
}

/// `pthread_exit(result)`: ends the running thread, after the
/// destructors of its pthread_setspecific values. The program ends
/// when its last thread does - and at once, with all of them, if any
/// thread calls `exit` or returns from `main`.
///
/// # Safety
/// Ends the calling thread: nothing may use what lives on its stack after this, as with C's `pthread_exit`.
#[no_mangle]
pub unsafe extern "C" fn pthread_exit(result: *mut c_void) -> ! {
    let thread = current();
    // Cleanup handlers first, the last pushed first (POSIX), then the
    // thread-specific data's destructors.
    // SAFETY: the running thread's own list, of records on its stack
    // that are live until popped - and a thread that exits pops none.
    unsafe {
        while let Some(top) = (*thread).cleanup.as_mut() {
            (*thread).cleanup = top.next;
            (top.routine)(top.argument);
        }
    }
    run_destructors(thread);
    // Robust mutexes still held (J59): each one's next locker gets it
    // with EOWNERDEAD; whoever waits is woken to be that one. The list
    // is left empty, so the kernel's walk at the thread's end (K211)
    // finds nothing more.
    // SAFETY: the running thread's own list, of mutexes it holds (POSIX:
    // a mutex is not destroyed while locked).
    unsafe { robust_let_all_go(thread) };
    // No more signals for this thread; its slot free (signal.c).
    // SAFETY: a C function of libc's, for the running thread.
    unsafe { __taaj_signal_thread_end() };
    if LIVE.fetch_sub(1, Ordering::AcqRel) == 1 {
        crate::exit(0);
    }
    // SAFETY: the running thread's own record.
    unsafe {
        (*thread).result = result;
        for copy in (*thread).copies.drain(..) {
            crate::memory::free(copy.cast());
        }
        // The last malloc or free this thread does: its cache back.
        crate::memory::thread_ends(&mut (*thread).cache);
        taaj::thread_exit(&(*thread).running)
    }
}

/// `pthread_join(thread, result)`: waits for `thread` to end; what it
/// returned, in `*result` unless null. Its stack and record are freed:
/// a thread is joined once.
///
/// # Safety
/// `thread` must be a `pthread_t` this program got from `pthread_create` (or `pthread_self`), not yet joined or detached; `result` null or writable.
#[no_mangle]
pub unsafe extern "C" fn pthread_join(thread: usize, result: *mut *mut c_void) -> c_int {
    pthread_testcancel();
    let record = thread as *mut Thread;
    if record == current() {
        return EDEADLK;
    }
    // (The main thread may be joined too: its `running` is cleared when
    // it calls pthread_exit.)
    if record.is_null() {
        return ESRCH;
    }
    if DETACHED.lock().0.contains(&record) {
        return EINVAL;
    }
    // SAFETY: a joinable thread's record lives until it is joined.
    let running = unsafe { &(*record).running };
    while running.load(Ordering::Acquire) != 0 {
        let _ = taaj::futex_wait_ns_once(running, 1, 0);
        pthread_testcancel(); // cancelled while waiting (J59)
    }
    // Its creator may not have finished with the record yet (`creator`'s
    // comment): a few instructions, unless it was preempted - so yield
    // rather than wait on a word the creator would have to wake.
    // SAFETY: a joinable thread's record lives until it is joined.
    while unsafe { (*record).creator.load(Ordering::Acquire) } != 0 {
        taaj::yield_now();
    }
    if !result.is_null() {
        // SAFETY: the caller's promise; the record is still there.
        unsafe { *result = (*record).result };
    }
    if record != MAIN.0.get() {
        // SAFETY: it has ended, and this is its one join.
        unsafe { free_thread(record) };
    }
    0
}

/// `pthread_detach(thread)`: nobody will join it; its stack and record
/// are freed once it has ended.
///
/// # Safety
/// `thread` must be a `pthread_t` this program got from `pthread_create` (or `pthread_self`), not yet joined or detached.
#[no_mangle]
pub unsafe extern "C" fn pthread_detach(thread: usize) -> c_int {
    let record = thread as *mut Thread;
    if record.is_null() {
        return ESRCH;
    }
    if record != MAIN.0.get() {
        let mut detached = DETACHED.lock();
        if detached.0.contains(&record) {
            return EINVAL;
        }
        detached.0.push(record);
    }
    free_ended();
    0
}

#[no_mangle]
pub extern "C" fn pthread_self() -> usize {
    current() as usize
}

// ---- cancelling, and signals to a thread (J59) ------------------------

/// What a cancelled thread ends with: PTHREAD_CANCELED, (void *)-1.
pub const PTHREAD_CANCELED: *mut c_void = usize::MAX as *mut c_void;
const CANCEL_DISABLE: c_int = 1;

/// pthread_cancel: asks `thread` to end. Deferred, the only kind here:
/// it ends at its next cancellation point - pthread_testcancel, and
/// pthread_cond_wait, pthread_join and sem_wait, at their start or
/// inside a wait already begun: the kernel stops that one thread's wait
/// (THREAD_INTERRUPT, J59), and it looks again. A thread that has
/// cancelling disabled is not interrupted: it would only look, find
/// itself not to end, and wait again.
#[no_mangle]
pub extern "C" fn pthread_cancel(thread: usize) -> c_int {
    let record = thread as *mut Thread;
    // SAFETY: a thread from pthread_create or pthread_self, which the
    // caller has not joined: its record is live.
    let enabled = unsafe {
        (*record).cancel_asked.store(1, Ordering::SeqCst);
        (*record).cancel_state.load(Ordering::SeqCst) == 0
    };
    // Asked first, then interrupted: its wait, woken, finds it asked.
    if enabled && record != current() {
        if let Some(id) = kernel_id(thread) {
            let _ = taaj::thread_interrupt(id);
        }
    }
    0
}

/// A cleanup handler's record (J59): `struct __taaj_cleanup` in
/// pthread.h, which pthread_cleanup_push makes on the caller's stack.
#[repr(C)]
pub struct Cleanup {
    routine: extern "C" fn(*mut c_void),
    argument: *mut c_void,
    next: *mut Cleanup,
}

/// pthread_cleanup_push's work: `record`, on the caller's stack, on top
/// of the running thread's handlers.
///
/// # Safety
/// `record` must stay where it is until `__taaj_cleanup_pop` takes it -
/// the macros' block keeps it so.
#[no_mangle]
pub unsafe extern "C" fn __taaj_cleanup_push(record: *mut Cleanup, routine: extern "C" fn(*mut c_void), argument: *mut c_void) {
    let thread = current();
    // SAFETY: the caller's promise; the running thread's own record.
    unsafe {
        (*record).routine = routine;
        (*record).argument = argument;
        (*record).next = (*thread).cleanup;
        (*thread).cleanup = record;
    }
}

/// pthread_cleanup_pop's work: takes `record` off; runs it if `execute`.
///
/// # Safety
/// `record` must be the one the matching push gave: the top.
#[no_mangle]
pub unsafe extern "C" fn __taaj_cleanup_pop(record: *mut Cleanup, execute: c_int) {
    let thread = current();
    // SAFETY: as above.
    unsafe {
        (*thread).cleanup = (*record).next;
        if execute != 0 {
            ((*record).routine)((*record).argument);
        }
    }
}

/// A cancellation point: ends the thread if it was cancelled and may be.
#[no_mangle]
pub extern "C" fn pthread_testcancel() {
    let thread = current();
    // SAFETY: the running thread's own record.
    let (asked, state) = unsafe { ((*thread).cancel_asked.load(Ordering::Acquire), (*thread).cancel_state.load(Ordering::Relaxed)) };
    if asked != 0 && state == 0 {
        // SAFETY: ends this thread, as POSIX has a cancelled one end.
        unsafe { pthread_exit(PTHREAD_CANCELED) }
    }
}

/// # Safety
/// `old` must be null or point to a writable int.
#[no_mangle]
pub unsafe extern "C" fn pthread_setcancelstate(state: c_int, old: *mut c_int) -> c_int {
    if state != 0 && state != CANCEL_DISABLE {
        return EINVAL;
    }
    // SAFETY: the running thread's own record.
    let before = unsafe { (*current()).cancel_state.swap(state as u32, Ordering::Relaxed) };
    if !old.is_null() {
        // SAFETY: the caller's promise.
        unsafe { *old = before as c_int };
    }
    0
}

/// Deferred (0) is the only type; asynchronous (1) is refused, rather
/// than said yes to and not done.
///
/// # Safety
/// `old` must be null or point to a writable int.
#[no_mangle]
pub unsafe extern "C" fn pthread_setcanceltype(kind: c_int, old: *mut c_int) -> c_int {
    if !old.is_null() {
        // SAFETY: the caller's promise.
        unsafe { *old = 0 };
    }
    if kind == 0 { 0 } else { EINVAL }
}

/// pthread_kill: signal 0 asks whether `thread` still runs (ESRCH if
/// not). Any other signal is that thread's (signal.c): its handler runs
/// there, or it waits, pending for it, while that thread blocks it.
#[no_mangle]
pub extern "C" fn pthread_kill(thread: usize, signal: c_int) -> c_int {
    let thread = thread as *mut Thread;
    // SAFETY: as for pthread_cancel.
    if unsafe { (*thread).running.load(Ordering::Acquire) } == 0 {
        return ESRCH;
    }
    if signal == 0 {
        return 0;
    }
    // SAFETY: as above; a C function of libc's.
    unsafe { __taaj_signal_thread((*thread).signal_target, signal) }
}

#[no_mangle]
pub extern "C" fn pthread_equal(a: usize, b: usize) -> c_int {
    c_int::from(a == b)
}

// ---- mutexes ------------------------------------------------------------

/// pthread_mutex_t: [kind | depth << 8][state].
#[repr(C)]
pub struct PthreadMutex {
    kind: c_int,
    state: AtomicU32,
}

const NORMAL: c_int = 0;
const RECURSIVE: c_int = 1;
const ERRORCHECK: c_int = 2;
/// In a mutex's kind, with the type: robust (J59,
/// pthread_mutexattr_setrobust).
const ROBUST: c_int = 0x80;
/// In a mutex's kind: PTHREAD_PROCESS_SHARED (K211,
/// pthread_mutexattr_setpshared) - its waits and wakes are the shared
/// futex calls, so a mutex in a memory object two programs map works
/// between them. Owners are thread numbers, which are a program's own:
/// the kernel's thread numbers (K211), so a recursive, error-checking or
/// robust one works between programs too - a robust one's owner killed
/// in another program is found by the kernel's walk of its list.
const SHARED: c_int = 0x40;
/// In a mutex's state, with the owner's id: someone may be waiting.
const WAITING: u32 = 1 << 31;
/// Robust mutexes' states (J59). OWNER_DEAD: its owner ended holding it,
/// nobody holds it; the next to lock it gets EOWNERDEAD.
const OWNER_DEAD: u32 = 1 << 30;
/// Held, after an EOWNERDEAD, and not yet said consistent: unlocked so,
/// it can never be locked again.
const INCONSISTENT: u32 = 1 << 29;
/// Unlocked while inconsistent: every lock fails with ENOTRECOVERABLE.
const NOT_RECOVERABLE: u32 = 1 << 28;
/// The owner's id, below the flags.
const OWNER: u32 = NOT_RECOVERABLE - 1;

/// A thread's robust list's head (abi::robust's layout): its first
/// entry, or itself when empty; and the pending slot.
#[repr(C)]
pub struct RobustHead {
    first: AtomicU64,
    pending: AtomicU64,
}

/// An entry: the next one, and its mutex's word (abi::robust). Not in
/// the mutex, which keeps its size; made as the mutex is taken.
#[repr(C)]
struct RobustEntry {
    next: AtomicU64,
    word: u64,
}

const _: () = assert!(core::mem::size_of::<RobustHead>() as u64 == abi::robust::HEAD_BYTES);

/// The running thread's robust list's head, set up - and the kernel
/// told where it is - the first time.
///
/// # Safety
/// `thread` must be the running thread's record.
unsafe fn robust_head<'a>(thread: *mut Thread) -> &'a RobustHead {
    // SAFETY: the caller's promise; the record outlives the thread.
    unsafe {
        if !(*thread).robust_on {
            let head = &(*thread).robust;
            head.first.store(head as *const RobustHead as u64, Ordering::Release);
            head.pending.store(0, Ordering::Release);
            // Refused only by a kernel without the call: robust within
            // the program still, by pthread_exit.
            let _ = taaj::robust_list_set(head as *const RobustHead as u64);
            (*thread).robust_on = true;
        }
        &(*thread).robust
    }
}

/// `mutex`, just taken, onto the front of the thread's list: the entry
/// made whole before the one store that links it, so that the kernel,
/// reading the list at any moment, finds it well formed.
///
/// # Safety
/// `thread` must be the running thread's record.
unsafe fn robust_link(thread: *mut Thread, mutex: &PthreadMutex) {
    // SAFETY: the caller's promise.
    let head = unsafe { robust_head(thread) };
    let entry = Box::into_raw(Box::new(RobustEntry {
        next: AtomicU64::new(head.first.load(Ordering::Relaxed)),
        word: &mutex.state as *const AtomicU32 as u64,
    }));
    head.first.store(entry as u64, Ordering::Release);
}

/// `mutex` off the thread's list, by one store, and its entry freed.
///
/// # Safety
/// `thread` must be the running thread's record.
unsafe fn robust_unlink(thread: *mut Thread, mutex: &PthreadMutex) {
    // SAFETY: the caller's promise.
    let head = unsafe { robust_head(thread) };
    let end = head as *const RobustHead as u64;
    let word = &mutex.state as *const AtomicU32 as u64;
    let mut link = &head.first;
    loop {
        let at = link.load(Ordering::Relaxed);
        if at == end {
            return; // not on it
        }
        let entry = at as *mut RobustEntry;
        // SAFETY: an entry robust_link made, until freed here.
        unsafe {
            if (*entry).word == word {
                link.store((*entry).next.load(Ordering::Relaxed), Ordering::Release);
                drop(Box::from_raw(entry));
                return;
            }
            link = &(*entry).next;
        }
    }
}

/// pthread_exit: every robust mutex still held marked "owner died", the
/// list emptied and its entries freed.
///
/// # Safety
/// `thread` must be the running thread's record.
unsafe fn robust_let_all_go(thread: *mut Thread) {
    // SAFETY: the caller's promise.
    if unsafe { !(*thread).robust_on } {
        return;
    }
    // SAFETY: as above.
    let head = unsafe { &(*thread).robust };
    let end = head as *const RobustHead as u64;
    let mut at = head.first.swap(end, Ordering::AcqRel);
    while at != end {
        let entry = at as *mut RobustEntry;
        // SAFETY: an entry robust_link made; its mutex is held by this
        // thread, so alive (POSIX: not destroyed while locked).
        unsafe {
            at = (*entry).next.load(Ordering::Relaxed);
            let mutex = ((*entry).word - core::mem::offset_of!(PthreadMutex, state) as u64) as *const PthreadMutex;
            (*mutex).owner_died();
            drop(Box::from_raw(entry));
        }
    }
}

fn me() -> u32 {
    // SAFETY: the running thread's own record.
    unsafe { (*current()).id }
}

impl PthreadMutex {
    /// A normal mutex, unlocked: PTHREAD_MUTEX_INITIALIZER, for libc's
    /// own statics (dynamic.rs's dlopen lock).
    pub const fn new() -> PthreadMutex {
        PthreadMutex { kind: NORMAL, state: AtomicU32::new(0) }
    }

    fn kind(&self) -> c_int {
        self.kind & 0x3F
    }

    fn shared(&self) -> bool {
        self.kind & SHARED != 0
    }

    /// Sleeps while its state is `expected`: by the shared futex calls
    /// for a process-shared mutex (K211).
    fn sleep(&self, expected: u32) {
        let _ = if self.shared() {
            taaj::futex_wait_shared(&self.state, expected, 0)
        } else {
            taaj::futex_wait(&self.state, expected, 0)
        };
    }

    /// `sleep` until `deadline`, the monotonic clock's nanoseconds:
    /// Err(TimedOut) then (pthread_mutex_timedlock, mesa-1). A
    /// wake that chose this thread is never reported as a timeout (the
    /// kernel's futex.rs), so a waiter that gives up never takes a wake
    /// meant for the waiters behind it.
    fn sleep_until(&self, expected: u32, deadline: u64) -> Result<(), taaj::Error> {
        if self.shared() {
            taaj::futex_wait_shared(&self.state, expected, deadline)
        } else {
            taaj::futex_wait_ns(&self.state, expected, deadline)
        }
    }

    fn wake(&self, count: u32) {
        if self.shared() {
            taaj::futex_wake_shared(&self.state, count);
        } else {
            taaj::futex_wake(&self.state, count);
        }
    }

    fn robust(&self) -> bool {
        self.kind & ROBUST != 0
    }

    fn depth(&self) -> c_int {
        self.kind >> 8
    }

    fn set_depth(&mut self, depth: c_int) {
        self.kind = (self.kind & 0xFF) | (depth << 8);
    }

    fn owner(&self) -> u32 {
        self.state.load(Ordering::Relaxed) & OWNER
    }

    /// Takes it, waiting as long as it takes (see sync.rs's Lock: the
    /// same three states, with the owner's id for "held"). 0, or - a
    /// robust one only - EOWNERDEAD (held now, its last owner died) or
    /// ENOTRECOVERABLE (not held).
    fn acquire(&self, me: u32) -> c_int {
        self.robustly(|| {
            if self.state.compare_exchange(0, me, Ordering::Acquire, Ordering::Relaxed).is_ok() {
                self.held();
                return 0;
            }
            self.acquire_waited_now(me)
        })
    }

    /// A robust mutex just taken goes on the running thread's list.
    fn held(&self) {
        if self.robust() {
            // SAFETY: the running thread's own record.
            unsafe { robust_link(current(), self) };
        }
    }

    /// And off it, let go.
    fn let_go(&self) {
        if self.robust() {
            // SAFETY: as above.
            unsafe { robust_unlink(current(), self) };
        }
    }

    /// `work`, a lock or an unlock of a robust mutex, with its word in
    /// the thread's "pending" slot meanwhile (K211, Linux's
    /// list_op_pending): a thread ending in the middle - taken and not
    /// yet on the list, or off it and not yet let go, or let go with its
    /// waiter not yet woken - is put right by the kernel all the same.
    fn robustly<R>(&self, work: impl FnOnce() -> R) -> R {
        if !self.robust() {
            return work();
        }
        // SAFETY: the running thread's own record.
        let head = unsafe { robust_head(current()) };
        head.pending.store(&self.state as *const AtomicU32 as u64, Ordering::Release);
        let result = work();
        head.pending.store(0, Ordering::Release);
        result
    }

    /// Its owner ended holding it (J59): nobody holds it now, and every
    /// waiter is woken - the first to take it gets EOWNERDEAD.
    fn owner_died(&self) {
        self.state.store(OWNER_DEAD, Ordering::Release);
        self.wake(u32::MAX);
    }

    /// For a robust mutex (J59), what a lock does with a state that
    /// holds a flag: Some(the answer) if it took it or must fail.
    fn take_flagged(&self, state: u32, me: u32) -> Option<c_int> {
        if state & NOT_RECOVERABLE != 0 {
            return Some(ENOTRECOVERABLE);
        }
        if state & OWNER_DEAD != 0 {
            // Others may be waiting: kept marked, so the unlock wakes one.
            let taken = me | INCONSISTENT | WAITING;
            return self.state.compare_exchange(state, taken, Ordering::Acquire, Ordering::Relaxed).is_ok().then(|| {
                self.held();
                EOWNERDEAD
            });
        }
        None
    }

    /// Takes it as one that others wait for: its release wakes one.
    /// After a condition variable's wait, which may have been moved to
    /// this mutex with others behind it (K70's requeue): taken without
    /// the mark, the release would wake none of them, and they would
    /// sleep for ever.
    fn acquire_waited(&self, me: u32) -> c_int {
        self.robustly(|| self.acquire_waited_now(me))
    }

    /// `acquire_waited`, its pending slot set already if robust.
    fn acquire_waited_now(&self, me: u32) -> c_int {
        self.acquire_until(me, 0)
    }

    /// `acquire_waited_now`, giving up at `deadline` (the monotonic
    /// clock's nanoseconds; 0: never) with ETIMEDOUT. A deadline passed
    /// while the mutex was free is no failure: it is taken (POSIX: the
    /// deadline is only for waiting).
    fn acquire_until(&self, me: u32, deadline: u64) -> c_int {
        loop {
            let state = self.state.load(Ordering::Relaxed);
            if state == 0 {
                // Free: taken as "waited for" - this thread waited, so
                // others may be waiting too, and the unlock must look.
                if self.state.compare_exchange(0, me | WAITING, Ordering::Acquire, Ordering::Relaxed).is_ok() {
                    self.held();
                    return 0;
                }
                continue;
            }
            if state & (OWNER_DEAD | NOT_RECOVERABLE) != 0 {
                if let Some(answer) = self.take_flagged(state, me) {
                    return answer;
                }
                continue;
            }
            if state & WAITING == 0
                && self.state.compare_exchange(state, state | WAITING, Ordering::Relaxed, Ordering::Relaxed).is_err()
            {
                continue;
            }
            // Timed out: the mark stays, which costs the next unlock at
            // most a wake for nobody.
            if deadline == 0 {
                self.sleep(state | WAITING);
            } else if let Err(taaj::Error::TimedOut) = self.sleep_until(state | WAITING, deadline) {
                return ETIMEDOUT;
            }
        }
    }

    fn release(&self) {
        self.robustly(|| self.release_now());
    }

    fn release_now(&self) {
        self.let_go();
        // Let go still inconsistent (J59): broken for good - every
        // waiter is told so.
        if self.state.load(Ordering::Relaxed) & INCONSISTENT != 0 {
            self.state.store(NOT_RECOVERABLE, Ordering::Release);
            self.wake(u32::MAX);
            return;
        }
        if self.state.swap(0, Ordering::Release) & WAITING != 0 {
            self.wake(1);
        }
    }

    /// Let go for a condition's wait: as `release`, but an inconsistent
    /// one stays so - the thread takes it back as it was, and has still
    /// to say it consistent (J59).
    fn release_for_wait(&self) -> bool {
        let inconsistent = self.state.fetch_and(!INCONSISTENT, Ordering::Relaxed) & INCONSISTENT != 0;
        self.release();
        inconsistent
    }
}

#[repr(C)]
pub struct MutexAttributes {
    kind: c_int,
}

/// # Safety
/// `attr` must point to writable room for a `pthread_mutexattr_t`.
#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_init(attr: *mut MutexAttributes) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { (*attr).kind = NORMAL };
    0
}

#[no_mangle]
pub extern "C" fn pthread_mutexattr_destroy(_attr: *mut MutexAttributes) -> c_int {
    0
}

/// # Safety
/// `attr` must point to a `pthread_mutexattr_t` from `pthread_mutexattr_init`.
#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_settype(attr: *mut MutexAttributes, kind: c_int) -> c_int {
    if !(NORMAL..=ERRORCHECK).contains(&kind) {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    unsafe { (*attr).kind = ((*attr).kind & (ROBUST | SHARED)) | kind };
    0
}

/// pthread_mutexattr_setpshared (K211): PTHREAD_PROCESS_PRIVATE (0) or
/// PTHREAD_PROCESS_SHARED (1).
///
/// # Safety
/// `attr` must point to a `pthread_mutexattr_t` from `pthread_mutexattr_init`.
#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_setpshared(attr: *mut MutexAttributes, shared: c_int) -> c_int {
    // SAFETY: the caller's promise.
    let attr = unsafe { &mut *attr };
    match shared {
        0 => attr.kind &= !SHARED,
        1 => attr.kind |= SHARED,
        _ => return EINVAL,
    }
    0
}

/// # Safety
/// `attr` must point to a `pthread_mutexattr_t` from `pthread_mutexattr_init`; `shared` must be writable.
#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_getpshared(attr: *const MutexAttributes, shared: *mut c_int) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { *shared = c_int::from((*attr).kind & SHARED != 0) };
    0
}

/// pthread_mutexattr_setrobust (J59): PTHREAD_MUTEX_STALLED (0) or
/// PTHREAD_MUTEX_ROBUST (1). Robust within this program, and between
/// programs with PTHREAD_PROCESS_SHARED: the kernel walks a thread's
/// list as it ends, however it ends (K211).
///
/// # Safety
/// `attr` must point to a `pthread_mutexattr_t` from `pthread_mutexattr_init`.
#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_setrobust(attr: *mut MutexAttributes, robust: c_int) -> c_int {
    // SAFETY: the caller's promise.
    let attr = unsafe { &mut *attr };
    match robust {
        0 => attr.kind &= !ROBUST,
        1 => attr.kind |= ROBUST,
        _ => return EINVAL,
    }
    0
}

/// # Safety
/// `attr` must point to a `pthread_mutexattr_t` from `pthread_mutexattr_init`; `robust` must be writable.
#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_getrobust(attr: *const MutexAttributes, robust: *mut c_int) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { *robust = c_int::from((*attr).kind & ROBUST != 0) };
    0
}

/// pthread_mutex_consistent (J59): the thread that got a robust mutex
/// with EOWNERDEAD says it has put right what it guards; it is then an
/// ordinary mutex again. EINVAL for any other.
///
/// # Safety
/// `mutex` must point to a mutex from `pthread_mutex_init`.
#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_consistent(mutex: *mut PthreadMutex) -> c_int {
    // SAFETY: the caller's promise.
    let mutex = unsafe { &*mutex };
    let state = mutex.state.load(Ordering::Relaxed);
    if !mutex.robust() || state & INCONSISTENT == 0 || state & OWNER != me() {
        return EINVAL;
    }
    mutex.state.fetch_and(!INCONSISTENT, Ordering::Relaxed);
    0
}

/// # Safety
/// `attr` must point to a `pthread_mutexattr_t` from `pthread_mutexattr_init`; `kind` must be writable.
#[no_mangle]
pub unsafe extern "C" fn pthread_mutexattr_gettype(attr: *const MutexAttributes, kind: *mut c_int) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { *kind = (*attr).kind & !ROBUST };
    0
}

/// # Safety
/// `mutex` must point to writable room for a `pthread_mutex_t` that no thread is using; `attr` null or from `pthread_mutexattr_init`.
#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_init(mutex: *mut PthreadMutex, attr: *const MutexAttributes) -> c_int {
    // SAFETY: the caller's promise.
    let kind = unsafe { attr.as_ref() }.map_or(NORMAL, |attr| attr.kind);
    // SAFETY: the caller's promise.
    unsafe { mutex.write(PthreadMutex { kind, state: AtomicU32::new(0) }) };
    0
}

/// # Safety
/// `mutex` must point to a mutex from `PTHREAD_MUTEX_INITIALIZER` or `pthread_mutex_init`, not destroyed, and locked by nobody.
#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_destroy(mutex: *mut PthreadMutex) -> c_int {
    // SAFETY: the caller's promise.
    if unsafe { (*mutex).owner() } != 0 { EBUSY } else { 0 }
}

/// `pthread_mutex_lock(mutex)`: waits for it. A normal mutex locked
/// again by its owner is the deadlock POSIX describes: EDEADLK, rather
/// than waiting for ever. A recursive one counts.
///
/// # Safety
/// `mutex` must point to a mutex from `PTHREAD_MUTEX_INITIALIZER` or `pthread_mutex_init`, not destroyed.
#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_lock(mutex: *mut PthreadMutex) -> c_int {
    // SAFETY: the caller's promise.
    let mutex = unsafe { &mut *mutex };
    let me = me();
    if mutex.owner() == me {
        return match mutex.kind() {
            RECURSIVE if mutex.depth() < 0xFF_FFFF => {
                mutex.set_depth(mutex.depth() + 1);
                0
            }
            RECURSIVE => EAGAIN,
            _ => EDEADLK,
        };
    }
    mutex.acquire(me)
}

/// `pthread_mutex_timedlock(mutex, deadline)` (mesa-1: Mesa's C11
/// threads, and mtx_timedlock): `pthread_mutex_lock`, but waiting only
/// until `deadline`, a time of day (CLOCK_REALTIME, as POSIX says),
/// then ETIMEDOUT. A mutex free now is taken whatever the deadline,
/// and the deadline is only checked when there is waiting to do
/// (EINVAL for nanoseconds outside 0..1e9), as POSIX says.
///
/// # Safety
/// `mutex` must point to a mutex from `PTHREAD_MUTEX_INITIALIZER` or `pthread_mutex_init`, not destroyed; `deadline` must point to a `timespec`.
#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_timedlock(mutex: *mut PthreadMutex, deadline: *const Timespec) -> c_int {
    // SAFETY: the caller's promise.
    let answer = unsafe { pthread_mutex_trylock(mutex) };
    if answer != EBUSY {
        return answer; // taken (or counted, if recursive), or failed for good
    }
    // SAFETY: the caller's promise.
    let mutex = unsafe { &mut *mutex };
    let me = me();
    if mutex.owner() == me {
        return EDEADLK; // a normal or error-checking one this thread holds
    }
    // SAFETY: the caller's promise.
    let Some(at) = ns_at_realtime(unsafe { &*deadline }) else { return EINVAL };
    mutex.robustly(|| mutex.acquire_until(me, at))
}

/// # Safety
/// `mutex` must point to a mutex from `PTHREAD_MUTEX_INITIALIZER` or `pthread_mutex_init`, not destroyed.
#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_trylock(mutex: *mut PthreadMutex) -> c_int {
    // SAFETY: the caller's promise.
    let mutex = unsafe { &mut *mutex };
    let me = me();
    if mutex.owner() == me && mutex.kind() == RECURSIVE {
        // SAFETY: the caller's promise, passed on.
        return unsafe { pthread_mutex_lock(mutex as *mut PthreadMutex) };
    }
    mutex.robustly(|| match mutex.state.compare_exchange(0, me, Ordering::Acquire, Ordering::Relaxed) {
        Ok(_) => {
            mutex.held();
            0
        }
        Err(state) if mutex.robust() && state & (OWNER_DEAD | NOT_RECOVERABLE) != 0 => mutex.take_flagged(state, me).unwrap_or(EBUSY),
        Err(_) => EBUSY,
    })
}

/// `pthread_mutex_unlock(mutex)`: EPERM unless the running thread holds
/// it.
///
/// # Safety
/// `mutex` must point to a mutex from `PTHREAD_MUTEX_INITIALIZER` or `pthread_mutex_init`, not destroyed.
#[no_mangle]
pub unsafe extern "C" fn pthread_mutex_unlock(mutex: *mut PthreadMutex) -> c_int {
    // SAFETY: the caller's promise.
    let mutex = unsafe { &mut *mutex };
    if mutex.owner() != me() {
        return EPERM;
    }
    if mutex.depth() > 0 {
        mutex.set_depth(mutex.depth() - 1);
        return 0;
    }
    mutex.release();
    0
}

// ---- condition variables ------------------------------------------------

/// pthread_cond_t: a sequence number, moved on by every signal and
/// broadcast. A waiter reads it, lets the mutex go, and sleeps while it
/// is unchanged: a signal that comes in between changes it, and the
/// sleep doesn't begin.
#[repr(C)]
pub struct Condition {
    sequence: AtomicU32,
    /// The clock timedwait's deadlines are on: CLOCK_REALTIME (0, what
    /// PTHREAD_COND_INITIALIZER's zeros say) or CLOCK_MONOTONIC (from a
    /// condattr given pthread_condattr_setclock: Rust's std, J15). In
    /// what was padding: pthread_cond_t is as long as before.
    clock: AtomicU32,
    /// The mutex its waiters last gave back (K70): where a broadcast
    /// moves them. Null until one waits.
    mutex: AtomicPtr<PthreadMutex>,
}

/// pthread_condattr_t: the clock, and PTHREAD_PROCESS_SHARED as
/// COND_SHARED (K211) - kept with the clock in a condition too.
const CLOCK_REALTIME: c_int = 0;
const CLOCK_MONOTONIC: c_int = 1;
const COND_SHARED: c_int = 0x100;
const CLOCK_BITS: c_int = 0xFF;

impl Condition {
    fn shared(&self) -> bool {
        self.clock.load(Ordering::Relaxed) & COND_SHARED as u32 != 0
    }

    fn wake(&self, count: u32) {
        if self.shared() {
            taaj::futex_wake_shared(&self.sequence, count);
        } else {
            taaj::futex_wake(&self.sequence, count);
        }
    }
}

/// pthread_condattr_setpshared (K211): a condition two programs share
/// waits and wakes by the shared futex calls, and a broadcast wakes
/// every waiter - its mutex's address is the waiter's program's own,
/// so they are not moved to it (K70's requeue) as within one program.
///
/// # Safety
/// `attr` must point to a condattr from `pthread_condattr_init`.
#[no_mangle]
pub unsafe extern "C" fn pthread_condattr_setpshared(attr: *mut c_int, shared: c_int) -> c_int {
    if attr.is_null() || !(0..=1).contains(&shared) {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    unsafe { attr.write((attr.read() & CLOCK_BITS) | if shared == 1 { COND_SHARED } else { 0 }) };
    0
}

/// # Safety
/// `attr` must point to a condattr from `pthread_condattr_init`; `shared` must be writable.
#[no_mangle]
pub unsafe extern "C" fn pthread_condattr_getpshared(attr: *const c_int, shared: *mut c_int) -> c_int {
    if attr.is_null() || shared.is_null() {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    unsafe { shared.write(c_int::from(attr.read() & COND_SHARED != 0)) };
    0
}

/// # Safety
/// `attr` must point to writable room for a `pthread_condattr_t`.
#[no_mangle]
pub unsafe extern "C" fn pthread_condattr_init(attr: *mut c_int) -> c_int {
    if attr.is_null() {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    unsafe { attr.write(CLOCK_REALTIME) };
    0
}

/// `pthread_condattr_setclock(attr, clock)`: CLOCK_REALTIME or
/// CLOCK_MONOTONIC; EINVAL for any other.
///
/// # Safety
/// `attr` must point to a condattr from `pthread_condattr_init`.
#[no_mangle]
pub unsafe extern "C" fn pthread_condattr_setclock(attr: *mut c_int, clock: c_int) -> c_int {
    if attr.is_null() || (clock != CLOCK_REALTIME && clock != CLOCK_MONOTONIC) {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    unsafe { attr.write((attr.read() & COND_SHARED) | clock) };
    0
}

/// # Safety
/// `attr` must point to a condattr from `pthread_condattr_init`, `clock`
/// to writable room for a clockid_t.
#[no_mangle]
pub unsafe extern "C" fn pthread_condattr_getclock(attr: *const c_int, clock: *mut c_int) -> c_int {
    if attr.is_null() || clock.is_null() {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    unsafe { clock.write(attr.read() & CLOCK_BITS) };
    0
}

#[no_mangle]
pub extern "C" fn pthread_condattr_destroy(_attr: *mut c_int) -> c_int {
    0
}

/// # Safety
/// `cond` must point to writable room for a `pthread_cond_t` that no thread waits on.
#[no_mangle]
pub unsafe extern "C" fn pthread_cond_init(cond: *mut Condition, attr: *const c_int) -> c_int {
    // SAFETY: the caller's promise: null, or a condattr.
    let given = if attr.is_null() { CLOCK_REALTIME } else { unsafe { attr.read() } };
    let (clock, shared) = (given & CLOCK_BITS, given & COND_SHARED);
    if clock != CLOCK_REALTIME && clock != CLOCK_MONOTONIC {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    unsafe {
        cond.write(Condition { sequence: AtomicU32::new(0), clock: AtomicU32::new((clock | shared) as u32), mutex: AtomicPtr::new(ptr::null_mut()) })
    };
    0
}

#[no_mangle]
pub extern "C" fn pthread_cond_destroy(_cond: *mut Condition) -> c_int {
    0
}

/// # Safety
/// `cond` must point to a condition from `PTHREAD_COND_INITIALIZER` or `pthread_cond_init`.
#[no_mangle]
pub unsafe extern "C" fn pthread_cond_signal(cond: *mut Condition) -> c_int {
    // SAFETY: the caller's promise.
    let cond = unsafe { &*cond };
    cond.sequence.fetch_add(1, Ordering::Release);
    cond.wake(1);
    0
}

/// # Safety
/// `cond` must point to a condition from `PTHREAD_COND_INITIALIZER` or `pthread_cond_init`.
#[no_mangle]
pub unsafe extern "C" fn pthread_cond_broadcast(cond: *mut Condition) -> c_int {
    // SAFETY: the caller's promise.
    let cond = unsafe { &*cond };
    let sequence = cond.sequence.fetch_add(1, Ordering::Release).wrapping_add(1);
    // One woken; the rest moved to the mutex, each woken by the unlock
    // before it (K70) - not all woken at once to fight for the mutex,
    // all but one to sleep again on it. If the sequence moved on
    // meanwhile, or no one has waited yet, everyone is woken.
    let mutex = cond.mutex.load(Ordering::Acquire);
    // SAFETY: a mutex a waiter of this condition held; POSIX has it
    // live while anyone waits with it.
    // A shared one wakes them all (K211): the mutex's address is only
    // the last waiter's program's.
    let moved = !mutex.is_null()
        && !cond.shared()
        && taaj::futex_requeue(&cond.sequence, 1, u32::MAX, unsafe { &(*mutex).state }, sequence).is_ok();
    if !moved {
        cond.wake(u32::MAX);
    }
    0
}

/// The wait itself: `deadline` in the monotonic clock's nanoseconds
/// (K191; ticks until then), 0 for none. The mutex is let
/// go however deep a recursive one is held, and taken back as deep.
fn wait(cond: &Condition, mutex: &mut PthreadMutex, deadline: u64) -> c_int {
    pthread_testcancel();
    let me = me();
    if mutex.owner() != me {
        return EPERM;
    }
    let sequence = cond.sequence.load(Ordering::Acquire);
    cond.mutex.store(mutex as *mut PthreadMutex, Ordering::Release);
    let depth = mutex.depth();
    mutex.set_depth(0);
    let inconsistent = mutex.release_for_wait();
    // Once, not restarted: a cancel cuts it short (J59). For a signal
    // the caller looks again and waits again, as POSIX lets it.
    let waited = if cond.shared() {
        taaj::futex_wait_shared_once(&cond.sequence, sequence, deadline)
    } else {
        taaj::futex_wait_ns_once(&cond.sequence, sequence, deadline)
    };
    let taken = mutex.acquire_waited(me);
    if inconsistent && taken == 0 {
        mutex.state.fetch_or(INCONSISTENT, Ordering::Relaxed);
    }
    mutex.set_depth(depth);
    // Cancelled while waiting (J59): POSIX ends the thread with the
    // mutex taken back, as here, so its cleanup handlers may use it.
    pthread_testcancel();
    match waited {
        _ if taken != 0 => taken, // a robust mutex: EOWNERDEAD, ENOTRECOVERABLE
        Err(taaj::Error::TimedOut) => ETIMEDOUT,
        _ => 0, // woken, changed already, or woken for nothing: the caller looks again
    }
}

/// # Safety
/// `cond` must point to a condition from `PTHREAD_COND_INITIALIZER` or `pthread_cond_init`; `mutex` must point to a mutex from `PTHREAD_MUTEX_INITIALIZER` or `pthread_mutex_init`, not destroyed, and locked by this thread.
#[no_mangle]
pub unsafe extern "C" fn pthread_cond_wait(cond: *mut Condition, mutex: *mut PthreadMutex) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { wait(&*cond, &mut *mutex, 0) }
}

#[repr(C)]
pub struct Timespec {
    tv_sec: crate::system::TimeT,
    tv_nsec: c_long,
}

/// A CLOCK_REALTIME time as the monotonic clock's nanoseconds, which
/// count from boot: `boot` is the time of day boot was at, in
/// nanoseconds since 1970. To the nanosecond (K191): until then it was
/// a tick, the deadline rounded up to the next 10 ms. At least 1: 0 is
/// "no deadline" to the kernel.
fn ns_at(time: &Timespec, boot: u64) -> Option<u64> {
    if !(0..1_000_000_000).contains(&time.tv_nsec) {
        return None;
    }
    let at = u64::try_from(time.tv_sec).unwrap_or(0).saturating_mul(1_000_000_000).saturating_add(time.tv_nsec as u64);
    Some(at.saturating_sub(boot).max(1))
}

/// A CLOCK_REALTIME deadline as the monotonic clock's nanoseconds (for
/// futex_wait_ns), from now's time of boot.
pub(crate) fn ns_at_realtime(time: &Timespec) -> Option<u64> {
    ns_at(time, boot_time())
}

/// The time of day at boot, in nanoseconds since 1970. Read as the time
/// of day first, then the time since boot: the second read is a little
/// later, so this comes out a little early - and a deadline worked out
/// from it a little late, never early.
fn boot_time() -> u64 {
    let now = taaj::realtime_ns();
    now.saturating_sub(taaj::monotonic_ns())
}

/// # Safety
/// `cond` must point to a condition from `PTHREAD_COND_INITIALIZER` or `pthread_cond_init`; `mutex` must point to a mutex from `PTHREAD_MUTEX_INITIALIZER` or `pthread_mutex_init`, not destroyed, and locked by this thread; `deadline` must point to a `timespec`.
#[no_mangle]
pub unsafe extern "C" fn pthread_cond_timedwait(
    cond: *mut Condition,
    mutex: *mut PthreadMutex,
    deadline: *const Timespec,
) -> c_int {
    // The deadline on the condition's clock, as the monotonic clock's
    // nanoseconds - what the kernel sleeps by.
    // SAFETY: the caller's promise.
    let boot = if unsafe { (*cond).clock.load(Ordering::Relaxed) } & CLOCK_BITS as u32 == CLOCK_MONOTONIC as u32 { 0 } else { boot_time() };
    // SAFETY: the caller's promise.
    let Some(at) = ns_at(unsafe { &*deadline }, boot) else { return EINVAL };
    if at <= taaj::monotonic_ns() {
        // SAFETY: the caller's promise.
        return if unsafe { (*mutex).owner() } == me() { ETIMEDOUT } else { EPERM };
    }
    // SAFETY: the caller's promise.
    unsafe { wait(&*cond, &mut *mutex, at) }
}

// ---- read-write locks ---------------------------------------------------

/// pthread_rwlock_t: [readers, or WRITER][sequence]. Whoever can't have
/// it sleeps on the sequence, which every unlock that leaves it free
/// moves on. Readers are let in while other readers hold it, even with
/// a writer waiting: a writer can wait long under many readers.
#[repr(C)]
pub struct ReadWriteLock {
    state: AtomicU32,
    sequence: AtomicU32,
}

const WRITER: u32 = u32::MAX;

impl ReadWriteLock {
    fn try_read(&self) -> bool {
        let state = self.state.load(Ordering::Relaxed);
        state < WRITER - 1
            && self.state.compare_exchange(state, state + 1, Ordering::Acquire, Ordering::Relaxed).is_ok()
    }

    fn try_write(&self) -> bool {
        self.state.compare_exchange(0, WRITER, Ordering::Acquire, Ordering::Relaxed).is_ok()
    }

    fn wait_while(&self, busy: impl Fn(u32) -> bool) {
        let sequence = self.sequence.load(Ordering::Acquire);
        if busy(self.state.load(Ordering::Acquire)) {
            let _ = taaj::futex_wait(&self.sequence, sequence, 0);
        }
    }

    /// `take` (try_read or try_write) until it works, sleeping while
    /// `busy` - but only until `deadline` (a CLOCK_REALTIME time):
    /// ETIMEDOUT then (libc-conf-1, the timed locks). Taken at once if
    /// it is free, whatever the deadline, as POSIX says; EINVAL for a
    /// deadline's nanoseconds outside 0..999999999 when there is
    /// waiting to do.
    fn take_until(&self, take: impl Fn(&Self) -> bool, busy: impl Fn(u32) -> bool, deadline: &Timespec) -> c_int {
        if take(self) {
            return 0;
        }
        let Some(at) = ns_at_realtime(deadline) else { return EINVAL };
        loop {
            let sequence = self.sequence.load(Ordering::Acquire);
            if take(self) {
                return 0;
            }
            if busy(self.state.load(Ordering::Acquire))
                && matches!(taaj::futex_wait_ns(&self.sequence, sequence, at), Err(taaj::Error::TimedOut))
            {
                // One last look: an unlock may have come with the deadline.
                return if take(self) { 0 } else { ETIMEDOUT };
            }
        }
    }
}

/// # Safety
/// `lock` must point to writable room for a `pthread_rwlock_t` that no thread is using.
#[no_mangle]
pub unsafe extern "C" fn pthread_rwlock_init(lock: *mut ReadWriteLock, _attr: *const c_int) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { lock.write(ReadWriteLock { state: AtomicU32::new(0), sequence: AtomicU32::new(0) }) };
    0
}

/// # Safety
/// `lock` must point to a lock from `PTHREAD_RWLOCK_INITIALIZER` or `pthread_rwlock_init`, held by nobody.
#[no_mangle]
pub unsafe extern "C" fn pthread_rwlock_destroy(lock: *mut ReadWriteLock) -> c_int {
    // SAFETY: the caller's promise.
    if unsafe { (*lock).state.load(Ordering::Relaxed) } != 0 { EBUSY } else { 0 }
}

/// # Safety
/// `lock` must point to a lock from `PTHREAD_RWLOCK_INITIALIZER` or `pthread_rwlock_init`.
#[no_mangle]
pub unsafe extern "C" fn pthread_rwlock_rdlock(lock: *mut ReadWriteLock) -> c_int {
    // SAFETY: the caller's promise.
    let lock = unsafe { &*lock };
    while !lock.try_read() {
        lock.wait_while(|state| state == WRITER);
    }
    0
}

/// # Safety
/// `lock` must point to a lock from `PTHREAD_RWLOCK_INITIALIZER` or `pthread_rwlock_init`.
#[no_mangle]
pub unsafe extern "C" fn pthread_rwlock_tryrdlock(lock: *mut ReadWriteLock) -> c_int {
    // SAFETY: the caller's promise.
    if unsafe { (*lock).try_read() } { 0 } else { EBUSY }
}

/// # Safety
/// `lock` must point to a lock from `PTHREAD_RWLOCK_INITIALIZER` or `pthread_rwlock_init`.
#[no_mangle]
pub unsafe extern "C" fn pthread_rwlock_wrlock(lock: *mut ReadWriteLock) -> c_int {
    // SAFETY: the caller's promise.
    let lock = unsafe { &*lock };
    while !lock.try_write() {
        lock.wait_while(|state| state != 0);
    }
    0
}

/// `pthread_rwlock_timedrdlock(lock, deadline)`: pthread_rwlock_rdlock,
/// waiting only until `deadline` (CLOCK_REALTIME's): ETIMEDOUT then.
///
/// # Safety
/// `lock` must point to a lock from `PTHREAD_RWLOCK_INITIALIZER` or `pthread_rwlock_init`; `deadline` to a `timespec`.
#[no_mangle]
pub unsafe extern "C" fn pthread_rwlock_timedrdlock(lock: *mut ReadWriteLock, deadline: *const Timespec) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { (*lock).take_until(ReadWriteLock::try_read, |state| state == WRITER, &*deadline) }
}

/// `pthread_rwlock_timedwrlock(lock, deadline)`: pthread_rwlock_wrlock,
/// waiting only until `deadline` (CLOCK_REALTIME's): ETIMEDOUT then.
///
/// # Safety
/// As pthread_rwlock_timedrdlock.
#[no_mangle]
pub unsafe extern "C" fn pthread_rwlock_timedwrlock(lock: *mut ReadWriteLock, deadline: *const Timespec) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { (*lock).take_until(ReadWriteLock::try_write, |state| state != 0, &*deadline) }
}

/// # Safety
/// `lock` must point to a lock from `PTHREAD_RWLOCK_INITIALIZER` or `pthread_rwlock_init`.
#[no_mangle]
pub unsafe extern "C" fn pthread_rwlock_trywrlock(lock: *mut ReadWriteLock) -> c_int {
    // SAFETY: the caller's promise.
    if unsafe { (*lock).try_write() } { 0 } else { EBUSY }
}

/// # Safety
/// `lock` must point to a lock from `PTHREAD_RWLOCK_INITIALIZER` or `pthread_rwlock_init`, held by this thread.
#[no_mangle]
pub unsafe extern "C" fn pthread_rwlock_unlock(lock: *mut ReadWriteLock) -> c_int {
    // SAFETY: the caller's promise.
    let lock = unsafe { &*lock };
    let free = match lock.state.load(Ordering::Relaxed) {
        0 => return EPERM,
        WRITER => {
            lock.state.store(0, Ordering::Release);
            true
        }
        _ => lock.state.fetch_sub(1, Ordering::Release) == 1,
    };
    if free {
        lock.sequence.fetch_add(1, Ordering::Release);
        taaj::futex_wake(&lock.sequence, u32::MAX);
    }
    0
}

// ---- once ---------------------------------------------------------------

/// `pthread_once(once, function)`: runs `function` the first time any
/// thread gets here; the others wait until it has returned.
///
/// # Safety
/// `once` must point to a `pthread_once_t` from `PTHREAD_ONCE_INIT`, used for this `function` only.
#[no_mangle]
pub unsafe extern "C" fn pthread_once(once: *mut c_int, function: extern "C" fn()) -> c_int {
    // SAFETY: the caller's promise: an int, used for nothing else.
    let state = unsafe { AtomicU32::from_ptr(once.cast::<u32>()) };
    match state.compare_exchange(0, 1, Ordering::Acquire, Ordering::Acquire) {
        Ok(_) => {
            function();
            state.store(2, Ordering::Release);
            taaj::futex_wake(state, u32::MAX);
        }
        Err(_) => {
            while state.load(Ordering::Acquire) == 1 {
                let _ = taaj::futex_wait(state, 1, 0);
            }
        }
    }
    0
}

// ---- keys ---------------------------------------------------------------

/// The keys in use, and each one's destructor.
static KEYS: Mutex<[Option<Option<Destructor>>; KEYS_MAX]> = Mutex::new([None; KEYS_MAX]);

/// # Safety
/// `key` must be writable; `destructor`, if given, must be safe to call with any value set for the key.
#[no_mangle]
pub unsafe extern "C" fn pthread_key_create(key: *mut u32, destructor: Option<Destructor>) -> c_int {
    let mut keys = KEYS.lock();
    let Some(free) = keys.iter().position(Option::is_none) else { return EAGAIN };
    keys[free] = Some(destructor);
    // A key's value starts as null in every thread - including any a
    // deleted key of the same number left behind.
    // SAFETY: the records are live while listed, and main's always is.
    unsafe {
        (*MAIN.0.get()).values[free] = ptr::null_mut();
        for &thread in &THREADS.lock().0 {
            (*thread).values[free] = ptr::null_mut();
        }
        *key = free as u32;
    }
    0
}

#[no_mangle]
pub extern "C" fn pthread_key_delete(key: u32) -> c_int {
    match KEYS.lock().get_mut(key as usize) {
        Some(slot @ Some(_)) => {
            *slot = None;
            0
        }
        _ => EINVAL,
    }
}

/// uselocale's half (locale.c): the calling thread's locale made
/// `locale`, unless it is 0 (only asking); the one before returned.
#[no_mangle]
pub extern "C" fn __taaj_uselocale(locale: *mut c_void) -> *mut c_void {
    // SAFETY: the running thread's own record.
    unsafe {
        let thread = current();
        let before = (*thread).locale;
        if !locale.is_null() {
            (*thread).locale = locale;
        }
        before
    }
}

#[no_mangle]
pub extern "C" fn pthread_getspecific(key: u32) -> *mut c_void {
    // SAFETY: the running thread's own record.
    unsafe { (*current()).values.get(key as usize).copied().unwrap_or(ptr::null_mut()) }
}

#[no_mangle]
pub extern "C" fn pthread_setspecific(key: u32, value: *const c_void) -> c_int {
    // SAFETY: the running thread's own record.
    match unsafe { (*current()).values.get_mut(key as usize) } {
        Some(slot) => {
            *slot = value.cast_mut();
            0
        }
        None => EINVAL,
    }
}

/// At a thread's end: each value that is not null, with a destructor,
/// is set to null and given to it - again while destructors leave new
/// values, up to DESTRUCTOR_ROUNDS times.
fn run_destructors(thread: *mut Thread) {
    for _ in 0..DESTRUCTOR_ROUNDS {
        let mut ran = false;
        for key in 0..KEYS_MAX {
            let destructor = KEYS.lock()[key].flatten();
            // SAFETY: the running thread's own record.
            let value = unsafe { core::mem::replace(&mut (*thread).values[key], ptr::null_mut()) };
            if let (Some(destructor), false) = (destructor, value.is_null()) {
                // SAFETY: the program gave the destructor for exactly this.
                unsafe { destructor(value) };
                ran = true;
            }
        }
        if !ran {
            break;
        }
    }
}

// ---- C++'s thread_local -------------------------------------------------

/// The record the compiler makes for each thread_local variable when
/// TheTaaJ's C++ is compiled with -femulated-tls.
#[repr(C)]
pub struct EmutlsControl {
    size: usize,
    align: usize,
    /// The variable's index, plus one, once it has one (0 before).
    index: AtomicUsize,
    /// The bytes it starts with, or null for zeros.
    value: *const u8,
}

static NEXT_INDEX: AtomicUsize = AtomicUsize::new(1);

/// The running thread's copy of the variable `control` describes: made
/// the first time this thread asks, from the bytes it starts with.
///
/// # Safety
/// `control` must be the compiler's control block for one thread-local variable (`__emutls_v.NAME`), as Clang emits it.
#[no_mangle]
pub unsafe extern "C" fn __emutls_get_address(control: *mut EmutlsControl) -> *mut c_void {
    // SAFETY: the compiler's record.
    let control = unsafe { &*control };
    let mut index = control.index.load(Ordering::Acquire);
    if index == 0 {
        let fresh = NEXT_INDEX.fetch_add(1, Ordering::Relaxed);
        index = match control.index.compare_exchange(0, fresh, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => fresh,
            Err(theirs) => theirs, // another thread gave it one first
        };
    }
    // SAFETY: the running thread's own record.
    let copies = unsafe { &mut (*current()).copies };
    if copies.len() < index {
        copies.resize(index, ptr::null_mut());
    }
    if copies[index - 1].is_null() {
        let align = control.align.max(core::mem::size_of::<usize>());
        let size = control.size.next_multiple_of(align);
        let copy = crate::memory::aligned_alloc(align, size);
        if copy.is_null() {
            return ptr::null_mut(); // as the one-thread version did: the program faults on it
        }
        // SAFETY: just allocated, `size` >= control.size bytes.
        unsafe {
            if control.value.is_null() {
                ptr::write_bytes(copy.cast::<u8>(), 0, control.size);
            } else {
                ptr::copy_nonoverlapping(control.value, copy.cast::<u8>(), control.size);
            }
        }
        copies[index - 1] = copy;
    }
    copies[index - 1]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadlines_are_kept_to_the_nanosecond() {
        let at = |s, ns| ns_at(&Timespec { tv_sec: s, tv_nsec: ns }, 0);
        assert_eq!(at(2, 0), Some(2_000_000_000));
        assert_eq!(at(2, 1), Some(2_000_000_001), "not rounded to a tick (K191)");
        assert_eq!(at(0, 0), Some(1), "0 means no deadline to the kernel");
        assert_eq!(at(1, 1_000_000_000), None);
        assert_eq!(at(1, -1), None);
    }

    #[test]
    fn deadlines_count_from_boot() {
        // Booted at 2026-11-25 13:45:30.25 UTC.
        let boot = 1_795_614_330 * 1_000_000_000 + 250_000_000;
        let at = |s, ns| ns_at(&Timespec { tv_sec: s, tv_nsec: ns }, boot);
        assert_eq!(at(1_795_614_331, 250_000_000), Some(1_000_000_000), "a second after boot");
        assert_eq!(at(1_795_614_331, 250_000_001), Some(1_000_000_001));
        assert_eq!(at(1_795_614_330, 0), Some(1), "before boot: due at once");
        assert_eq!(at(0, 0), Some(1));
    }
}

#[allow(dead_code)]
fn _sizes() {
    // The sizes pthread.h gives these types.
    const _: () = assert!(core::mem::size_of::<PthreadMutex>() == 8);
    const _: () = assert!(core::mem::size_of::<ReadWriteLock>() == 8);
    // pthread_cond_t: two ints and the mutex's pointer (K70) - 16 bytes
    // on the 64-bit CPUs, 12 on i686 (ILP32). pthread_attr_t: four ints,
    // two unsigned longs, a pointer and two longs - glibc's 56 bytes on
    // the 64-bit CPUs, 36 on i686 (glibc's i386 has 36 too).
    #[cfg(target_pointer_width = "64")]
    const _: () = {
        assert!(core::mem::size_of::<Condition>() == 16 && core::mem::offset_of!(Condition, mutex) == 8);
        assert!(core::mem::size_of::<Attributes>() == 56);
        assert!(core::mem::offset_of!(Attributes, stack_size) == 8 && core::mem::offset_of!(Attributes, guard_size) == 24);
        assert!(core::mem::offset_of!(Attributes, policy) == 32 && core::mem::offset_of!(Attributes, _spare) == 40);
    };
    #[cfg(target_pointer_width = "32")]
    const _: () = {
        assert!(core::mem::size_of::<Condition>() == 12 && core::mem::offset_of!(Condition, mutex) == 8);
        assert!(core::mem::size_of::<Attributes>() == 36);
        assert!(core::mem::offset_of!(Attributes, stack_size) == 8 && core::mem::offset_of!(Attributes, guard_size) == 16);
        assert!(core::mem::offset_of!(Attributes, policy) == 20 && core::mem::offset_of!(Attributes, _spare) == 28);
    };
}
