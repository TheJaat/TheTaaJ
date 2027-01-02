//! The C library for TheTaaJ.
//!
//! A C program expects a world: `main` is called with its arguments,
//! `write` puts bytes somewhere, `exit` ends it. None of that is C; it
//! is a library every C program is linked with, written for one
//! operating system. This is that library for this one.
//!
//! It is written in Rust, and that is less odd than it sounds. What a
//! C library *is*, to the linker, is a file of machine code with
//! functions in it under agreed names, following the C calling
//! convention. `#[no_mangle] pub extern "C" fn write(...)` makes exactly
//! such a function. The C compiler never knows what language it was.
//!
//! The reason to do it this way: everything a C program needs done -
//! finding its arguments, writing to standard output whether that is a
//! screen, a file or a pipe, and later asking the registry for the file
//! service and speaking its protocol - the `taaj` runtime already does,
//! for the Rust programs. A libc in C would be all of that a second
//! time. Here it is the same code, with C names on it.
//!
//! What is where. The Rust half, in `src/`:
//!
//! | File | What |
//! |---|---|
//! | `lib.rs` | `_start` - where the kernel starts the program: the arguments, the constructors, `main`, `exit` with what it returned; `exit`, `_exit`, `_Exit`; `__taaj_executable` (the program's own file) |
//! | `descriptors.rs` | the descriptor table: `open`, `read`, `write`, `lseek`, `close`, `dup`, `fcntl`, `unlink`, `rename`, `isatty`; `/dev/stdin` and the rest, and `/proc/self/fd/N`, as the program's own |
//! | `at.rs` | the `*at` calls' names, from a directory descriptor; `/proc/self` turned into `/proc/PID` |
//! | `status.rs` | what a file is: `stat`, `mkdir`, `opendir`, `readdir`, `access`, `utimensat`, `readlink`, `truncate` |
//! | `namespace.rs` | a namespace per process: `taaj_mount`, `taaj_unmount` (taaj.h) |
//! | `pipes.rs`, `poll.rs` | `pipe`; `poll` and `select` |
//! | `sockets.rs` | the Berkeley socket calls, over `taaj::net` |
//! | `spawn.rs` | `posix_spawn`, `waitpid`; `exec` (the new program started, this one waiting for it); `system` |
//! | `threads.rs` | POSIX threads, thread-local storage, futex locks, `errno` per thread (below) |
//! | `sched.rs`, `timers.rs` | priorities (`nice`, `sched_*`); `clock_nanosleep`, `setitimer`, `timer_*` |
//! | `signals.rs` | the kernel's half of signals (`signal.c` has the rest); `alarm`, `pause` |
//! | `system.rs` | `time`, `nanosleep`, `getpid`, `sysconf`, `getrlimit`, `uname`; `fork`, which says it cannot (ENOSYS); the work of `strtod` |
//! | `memory.rs` | `malloc` and the rest, over the Rust programs' own heap; `__taaj_reserve` for `mmap` |
//! | `dynamic.rs` | `dl_iterate_phdr`, `getauxval`, and `dlopen`, which finds nothing: every program is one static file |
//! | `random.rs` | `getrandom`, `getentropy`, `arc4random` |
//! | `errno.rs`, `string.rs` | `errno` and `strerror`; string.h |
//! | `sh.rs`, `sh_system.rs`, `words.rs` | a POSIX shell's language (`sh -c`, `system`, make's recipes), what it asks of the system, and a command's words |
//! | `number.rs` | how long the number at the start of some text is, for `strtod` |
//!
//! `string.rs`, `errno.rs`, `number.rs`, `words.rs` and `sh.rs` are
//! also compiled alone for the host and tested there (`make libc-test`). `memcpy`, `memmove`,
//! `memset`, `memcmp` and `strlen` are not here: they come with Rust's
//! own support library, which is inside libc.a - but on x86-64, whose
//! libc.a has `c/mem.c`'s (mem-fast-1).
//!
//! The C half, in `c/`, for what C does that stable Rust will not
//! define - a function taking any number of arguments - and what is
//! plainest in C:
//!
//! | File | What |
//! |---|---|
//! | `format.c`, `stdio.c` | `printf` and its relations; streams, their buffers, `fopen`, `fgets` |
//! | `scan.c` | `sscanf` |
//! | `fcntl.c` | `open` and `fcntl`, for their three dots |
//! | `stdlib.c`, `float.c` | text into numbers, `qsort`, `bsearch`; `strtod` around `system.rs` |
//! | `math.c`, `libm/` | math.h: the exact part here; `sin`, `exp`, `pow` and their kind as musl writes them |
//! | `fp128.c` | AArch64's 128-bit `long double` arithmetic |
//! | `signal.c`, `abort.c`, `setjmp.c` | handlers, masks, `raise`, `kill`; `abort`; `setjmp`, `longjmp` |
//! | `atexit.c` | the constructors before `main`; the `atexit` handlers and destructors after |
//! | `mmap.c` | memory mappings: reserved memory, and files read into it |
//! | `unix.c` | `getopt`, the environment, `basename`, `fnmatch`, `glob`, `popen` |
//! | `time.c` | `gmtime`, `mktime`, `strftime`; no time zones (UTC) |
//! | `ctype.c`, `locale.c` | character classes; the one locale, "C" |
//! | `inet.c` | arpa/inet.h's arithmetic on addresses |
//! | `users.c` | users and groups, of which there are none: everyone is 0 |
//!
//! `format.c`, `scan.c`, `stdio.c`, `stdlib.c`, `math.c`, `libm`,
//! `inet.c` and `unix.c` are compiled for the host too, and tested there
//! (`*_test.c`, `make libc-test`). The
//! two halves call each other: C's `fopen` calls `open` here, and `exit`
//! here calls C to write out what is still waiting in the streams.
//!
//! **Threads are real** (`threads.rs`). The kernel gives a program
//! threads, a thread pointer for each and futexes; `pthread_create` and
//! the locks are built on them here. **Thread-local storage is native**:
//! each thread has its own copy of `_Thread_local`, C++'s `thread_local`
//! and Rust's `#[thread_local]` variables, at its thread pointer, laid
//! out from the program's PT_TLS template the way each CPU's ELF ABI
//! says (variant II on x86_64, I on AArch64 and RISC-V). `errno` is each thread's
//! own too, a field of its record. C++ is still compiled with
//! `-femulated-tls` (the Makefile's flags for it), so its `thread_local`
//! goes through `__emutls_get_address`, here: a copy per thread, made
//! when the thread first asks. What came before - one thread, locks that only counted, `pthread.c`
//! and `emutls.c` in the C half - is gone.
//!
//! **TheTaaJ's own** beyond POSIX: `taaj.h` (mounts), and since K176
//! the crypto crate's C names, linked in below (`taaj/crypto.h`).
//!
//! The headers a C program includes are in `include/`.
//!
//! Built as a static library (libc.a). The C program's object file and
//! this are joined by the linker with the same linker script the Rust
//! programs use (user/user.ld), into the same kind of ELF file.

#![no_std]
// MIPS64 and SPARC64 (K166): the thread pointer is read by inline
// assembly (threads.rs), not yet stable on those two (as user's syscalls).
#![cfg_attr(any(target_arch = "mips64", target_arch = "sparc64"), feature(asm_experimental_arch))]

extern crate alloc;
// TheTaaJ's own cryptography (K176): its C names (taaj_sha256 and the
// rest, include/taaj/crypto.h) are in libc.a with it.
extern crate crypto as _;
// k235-web-1: the C names of taaj/tls.h, taaj/image.h and taaj/http.h.
extern crate http as _;
extern crate image as _;
// k235-fonts-1: the C names of taaj/font.h.
extern crate ttf as _;

pub mod descriptors;
pub mod dynamic;
pub mod loaded;
pub mod symbols;
pub mod errno;
pub mod interrupt;
pub mod at;
pub mod memory;
pub mod stack;
pub mod namespace;
pub mod netdb;
pub mod number;
pub mod sockets;
pub mod pipes;
mod passing;
pub mod poll;
pub mod random;
pub mod sched;
pub mod semaphores;
pub mod futex;
/// Named semaphores' deciding (semopen-1): host-tested on its own.
pub mod named;
/// The file mode mask and the children's time (J122): host-tested on
/// its own.
pub mod mask;
/// Where a command is found, and what a package's program started from
/// C is given (J99, j99-system-2): host-tested on its own.
pub mod command;
pub mod spawn;
mod take_out;
pub mod status;
pub mod statvfs;
pub mod quota;
pub mod string;
pub mod words;
pub mod sh;
pub mod sh_system;
pub mod shm;
pub mod signals;
pub mod system;
pub mod terminal;
pub mod threads;
pub mod timers;
pub mod fsquery;
pub mod xattr;
/// taaj/window.h: windows for C programs (c-window-1).
pub mod window;
/// taaj/gpu3d.h: a program's own 3D context on the GPU (K229, k229-virgl-1).
pub mod gpu3d;
/// taaj/audio.h: sound for C programs - a stream of the audio
/// service's (k236-video-2).
pub mod audio;
/// A window's file choice, one at a time (k275-chooser-1): host-tested
/// on its own.
pub mod choice;
/// taaj/tls.h's two calls that need the machine: the trust's loading
/// from a directory, and a client with the clock's time and the
/// kernel's random bytes (k235-web-1; the rest are the tls crate's).
pub mod tls_trust;
/// taaj/font.h's call that needs the machine: a directory's fonts
/// offered, read when wanted (k235-fonts-1; the rest are the ttf crate's).
pub mod font_files;
/// taaj/keys.h: the kernel's signing key, kept by keyd, for C programs
/// (kernel-keyring-1).
pub mod keys;

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int};

extern "C" {
    /// The C program's own `main`. Declared here, defined there: the
    /// linker joins the two.
    fn main(argc: c_int, argv: *mut *mut c_char) -> c_int;

    /// The environment (libc/c/unix.c): `NAME=value` strings, then null.
    static mut environ: *mut *mut c_char;

    /// Writes out what every stream still holds (libc/c/stdio.c).
    fn __taaj_flush_streams();

    /// Calls the constructors: C++'s objects outside functions, and C
    /// functions marked `constructor` (libc/c/atexit.c).
    fn __taaj_run_constructors();

    /// Calls what atexit and __cxa_atexit registered, newest first -
    /// C++'s destructors among them - then the `destructor` functions
    /// (libc/c/atexit.c).
    fn __taaj_run_destructors();
}

/// What a C program is told its own name is - `argv[0]` - when whoever
/// started it did not say (init always does: abi::startup::ARGUMENTS).
const NAME: &[u8] = b"program";

/// The program's own file, as a path from the root, ending in a zero
/// byte - or null, if it was not said (a program built into the kernel
/// image). Set once, by `_start`, before `main`.
static EXECUTABLE: core::sync::atomic::AtomicPtr<c_char> = core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());

/// `argv[0]`, as `_start` made it: a zero-ended string that lives as long
/// as the program. Null before `_start`.
static PROGRAM_NAME: core::sync::atomic::AtomicPtr<c_char> = core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());

/// `getprogname()` (BSD's, and macOS's): the program's name, `argv[0]`
/// without its directories - what syslog says a line is from.
#[no_mangle]
pub extern "C" fn getprogname() -> *const c_char {
    let name = PROGRAM_NAME.load(core::sync::atomic::Ordering::Relaxed);
    if name.is_null() {
        return c"program".as_ptr();
    }
    // SAFETY: a zero-ended string `_start` made, never freed or changed.
    let bytes = unsafe { core::ffi::CStr::from_ptr(name) }.to_bytes();
    let start = bytes.iter().rposition(|&byte| byte == b'/').map_or(0, |slash| slash + 1);
    // SAFETY: `start` is within the string, at most at its zero.
    unsafe { name.add(start) }
}

/// `__taaj_log(bytes, count)`: `count` bytes to the system log - the
/// kernel's debug log, which the log service (K136) keeps in
/// /var/log/system.log, a line at a time, each with who wrote it. For
/// syslog (libc/c/syslog.c). Returns 0, or -1 if the kernel refused.
///
/// # Safety
/// `bytes` must be readable for `count` bytes.
#[no_mangle]
pub unsafe extern "C" fn __taaj_log(bytes: *const c_char, count: usize) -> c_int {
    // SAFETY: the caller's promise.
    let bytes = unsafe { core::slice::from_raw_parts(bytes.cast::<u8>(), count) };
    if taaj::debug_write(bytes).is_ok() { 0 } else { -1 }
}

/// The program's own file - "/clang" - or null: what a program on Linux
/// learns from /proc/self/exe. LLVM's sys::fs::getMainExecutable asks
/// (ports/llvm/llvm/lib/Support/Unix/Path.inc), and with it clang finds
/// the headers it brings (/lib/clang/23/include beside /clang). Not part
/// of any standard: declared where it is used.
#[no_mangle]
pub extern "C" fn __taaj_executable() -> *const c_char {
    EXECUTABLE.load(core::sync::atomic::Ordering::Relaxed)
}

/// The same, as text: what /proc/self/exe names (at.rs), or None for
/// a program built into the kernel image.
pub(crate) fn executable() -> Option<&'static str> {
    let file = EXECUTABLE.load(core::sync::atomic::Ordering::Relaxed);
    if file.is_null() {
        return None;
    }
    // SAFETY: `file` is the zero-ended string `_start` leaked, never
    // freed or changed.
    unsafe { core::ffi::CStr::from_ptr(file) }.to_str().ok()
}

extern "C" {
    /// signal.c: the mask and ignored signals an exec handed over (J57).
    fn __taaj_signal_inherit(mask: u64, ignored: u64);
}

// Where the kernel starts the program: `_start`, a few instructions that
// end the call stack for debuggers and then call `__taaj_c_start` (lldb-1).
// The stack is aligned as a call expects, and the end of the stack is
// said the way each CPU's frame chain says it, which a debugger follows
// without unwind tables (user/user.ld throws .eh_frame away for C
// programs, and x86_64-unknown-none emits none for this assembly):
//   - x86-64: rbp zero, as glibc's and musl's crt1 do;
//   - AArch64: x29 pointing at a frame record of zeros {fp 0, lr 0},
//     AAPCS64's last record.
// .cfi_undefined says it too, where .eh_frame is kept (C++, cxx.ld).
// Before all that, the stack pointer the kernel started the program with
// is kept as a third argument: the stack's end is counted from it.
// Without the frame's end, a debugger unwinding past `_start` read whatever the
// kernel left above the first frame as a return address: lldb's `bt`
// showed frames at 0xc and beyond.
#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".globl _start",
    ".type _start, @function",
    "_start:",
    ".cfi_startproc",
    ".cfi_undefined rip",
    "mov rdx, rsp",
    "xor ebp, ebp",
    "and rsp, -16",
    "call __taaj_c_start",
    "ud2",
    ".cfi_endproc",
    ".size _start, . - _start",
);
#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _start",
    ".type _start, %function",
    "_start:",
    ".cfi_startproc",
    ".cfi_undefined x30",
    "mov x2, sp",
    "stp xzr, xzr, [sp, #-16]!",
    "mov x29, sp",
    "mov x30, xzr",
    "bl __taaj_c_start",
    "brk #1",
    ".cfi_endproc",
    ".size _start, . - _start",
);
// RISC-V (night-b7's merge: lldb-1 was written before libc was built
// for RISC-V, so it had no `_start` there and the C programs - ctls,
// which the RISC-V kernel embeds - would not link): the frame pointer
// s0 and the return address zero, the RISC-V psABI's end of the frame
// chain; the stack aligned to 16 as a call expects. a0 and a1 - the
// startup handles and the argument - pass through untouched.
#[cfg(target_arch = "riscv64")]
core::arch::global_asm!(
    ".globl _start",
    ".type _start, @function",
    "_start:",
    ".cfi_startproc",
    ".cfi_undefined ra",
    "mv a2, sp",
    "li s0, 0",
    "li ra, 0",
    "andi sp, sp, -16",
    "call __taaj_c_start",
    "unimp",
    ".cfi_endproc",
    ".size _start, . - _start",
);

// LoongArch64 (K170, k170-loong-1): as RISC-V 64's - the frame pointer
// (r22, fp) and the return address zero, the end of the frame chain for
// an unwinder; the stack aligned to 16 (`bstrins.d` with $zero clears
// its low four bits); a0 and a1 pass through untouched, the stack
// pointer at entry the third argument (a2). `break 0` after the call:
// __taaj_c_start never returns. `.cfi_undefined 1`: ra by its number.
#[cfg(target_arch = "loongarch64")]
core::arch::global_asm!(
    ".globl _start",
    ".type _start, @function",
    "_start:",
    ".cfi_startproc",
    ".cfi_undefined 1",
    "move $a2, $sp",
    "move $fp, $zero",
    "move $ra, $zero",
    "bstrins.d $sp, $zero, 3, 0",
    "bl __taaj_c_start",
    "break 0",
    ".cfi_endproc",
    ".size _start, . - _start",
);

// RV32 (K175, k175-rv32-1): as RV64's, but the two u64 arguments come
// in a0:a1 and a2:a3 (ilp32d: a u64 in a pair of registers, low half
// first), so the stack pointer at entry - the third argument - goes in
// a4. a0-a3 pass through untouched.
#[cfg(target_arch = "riscv32")]
core::arch::global_asm!(
    ".globl _start",
    ".type _start, @function",
    "_start:",
    ".cfi_startproc",
    ".cfi_undefined ra",
    "mv a4, sp",
    "li s0, 0",
    "li ra, 0",
    "andi sp, sp, -16",
    "call __taaj_c_start",
    "unimp",
    ".cfi_endproc",
    ".size _start, . - _start",
);

// i686 (K175, k175-6b): the kernel starts the program as if `_start` had
// been called with two u64 arguments (i386's convention: on the stack) -
// [esp] a return address of 0, [esp+4] the startup handles, [esp+12] the
// argument, esp+4 16-byte aligned (the k175-6b journal entry says the
// kernel's side). `_start` keeps that stack pointer, ends the frame chain
// (ebp zero, as glibc's and musl's i386 crt1), aligns the stack and
// calls `__taaj_c_start` with the two u64s and the pointer pushed again:
// 12 bytes of padding and 20 of arguments keep the call 16-aligned.
#[cfg(target_arch = "x86")]
core::arch::global_asm!(
    ".globl _start",
    ".type _start, @function",
    "_start:",
    ".cfi_startproc",
    ".cfi_undefined eip",
    "mov eax, esp",
    "xor ebp, ebp",
    "and esp, -16",
    "sub esp, 12",
    "push eax",
    "push dword ptr [eax + 16]",
    "push dword ptr [eax + 12]",
    "push dword ptr [eax + 8]",
    "push dword ptr [eax + 4]",
    "call __taaj_c_start",
    "ud2",
    ".cfi_endproc",
    ".size _start, . - _start",
);

// s390x (K172, k172-4): the kernel leaves the ABI's 160-byte register
// save area at the stack pointer (ENTRY_STACK_GAP), which is the area
// `__taaj_c_start` may store into - so `_start` calls it on that very
// stack pointer, r2 and r3 (the startup handles and the argument)
// passed through untouched and r4 the stack pointer. The back chain's
// word is zeroed, the end of the frame chain for a walker that follows
// it; r14 is the return address the call sets. The halfword 0 after the
// call is an illegal instruction: the function never returns.
#[cfg(target_arch = "s390x")]
core::arch::global_asm!(
    ".globl _start",
    ".type _start, @function",
    "_start:",
    ".cfi_startproc",
    ".cfi_undefined %r14",
    "lgr %r4, %r15",
    "xc 0(8,%r15), 0(%r15)",
    "brasl %r14, __taaj_c_start",
    ".short 0",
    ".cfi_endproc",
    ".size _start, . - _start",
);

// MIPS64 (K173, k173-7), n64: the kernel starts the program with t9
// `_start`'s own address (as a call through a register would), a0 and
// a1 the startup handles and the argument, the stack pointer 16 bytes
// below the stack's end. Position-independent code finds its GOT from
// t9: gp is computed first, as a function's prologue does, and
// `__taaj_c_start` is called through its GOT entry (-mxgot's high and
// low halves, as libc's C and the programs are built). fp ($30) and ra
// zero end the frame chain; the stack is aligned to 16 as n64 wants.
// The assembler is in its default `reorder` mode, so it fills the
// delay slot after `jalr` itself. `break` after it is never reached.
#[cfg(target_arch = "mips64")]
core::arch::global_asm!(
    ".globl _start",
    ".type _start, @function",
    "_start:",
    ".cfi_startproc",
    ".cfi_undefined $ra",
    "lui $gp, %hi(%neg(%gp_rel(_start)))",
    "daddu $gp, $gp, $t9",
    "daddiu $gp, $gp, %lo(%neg(%gp_rel(_start)))",
    "move $a2, $sp",
    "move $fp, $zero",
    "move $ra, $zero",
    "daddiu $t0, $zero, -16",
    "and $sp, $sp, $t0",
    "lui $t9, %call_hi(__taaj_c_start)",
    "daddu $t9, $t9, $gp",
    "ld $t9, %call_lo(__taaj_c_start)($t9)",
    "jalr $t9",
    "break",
    ".cfi_endproc",
    ".size _start, . - _start",
);

// SPARC64 (K173, k173-7): the kernel starts the program as if `_start`
// had been called - %o0 and %o1 the startup handles and the argument,
// %sp (biased by 2047, the V9 ABI's stack bias) a minimal frame of 192
// bytes below the stack's end (ENTRY_STACK_GAP): the 128 where this
// window is written if it is spilled, and room for a callee's
// arguments. Every other register is zero, so %fp (%i6) and %i7 end the
// frame chain already. `_start` makes no window of its own: it passes
// the stack pointer, unbiased, as the third argument and calls
// `__taaj_c_start`, whose `save` takes the next window. The programs
// are linked at a fixed address, so `call` reaches it directly.
// `illtrap` after it is never reached.
#[cfg(target_arch = "sparc64")]
core::arch::global_asm!(
    ".globl _start",
    ".type _start, @function",
    "_start:",
    ".cfi_startproc",
    ".cfi_undefined %o7",
    "add %sp, 2047, %o2",
    "call __taaj_c_start",
    "nop",
    "illtrap 0",
    ".cfi_endproc",
    ".size _start, . - _start",
);

// PowerPC64 little-endian (K171, k171-2): ELFv2. The kernel enters with
// r12 the entry's address, as a caller of a function's global entry
// must give it, so `_start` makes the TOC pointer (r2) from it, as every
// ELFv2 function's global entry does; r13 is already the thread pointer
// (THREAD_POINTER) and r3 and r4 the startup handles and the argument,
// passed through untouched, r5 the stack pointer. The kernel leaves the
// 32 bytes of a frame header at the stack pointer (ENTRY_STACK_GAP),
// where `__taaj_c_start` stores its return address, as into a caller's
// frame; its back-chain word is zeroed (the end of the frame chain) and
// LR is 0. `trap` after the call: the function never returns.
#[cfg(target_arch = "powerpc64")]
core::arch::global_asm!(
    ".globl _start",
    ".type _start, @function",
    "_start:",
    ".cfi_startproc",
    ".cfi_undefined lr",
    "addis 2, 12, .TOC.-_start@ha",
    "addi 2, 2, .TOC.-_start@l",
    ".localentry _start, .-_start",
    "mr 5, 1",
    "li 0, 0",
    "std 0, 0(1)",
    "mtlr 0",
    "bl __taaj_c_start",
    "nop",
    "trap",
    ".cfi_endproc",
    ".size _start, . - _start",
);

// ARMv7-A (K175, k175-armv7-1): the kernel starts the program with the
// two u64 arguments in r0:r1 and r2:r3 (AAPCS), so the third - the
// stack pointer at entry - goes on the stack. The frame chain ends with
// fp (r11) and lr zero; the stack is 8-aligned at the call, as AAPCS
// asks (the kernel's ENTRY_STACK_GAP leaves it 16-aligned).
#[cfg(target_arch = "arm")]
core::arch::global_asm!(
    ".globl _start",
    ".type _start, %function",
    "_start:",
    ".cfi_startproc",
    ".cfi_undefined lr",
    "mov r4, sp",
    "mov r11, #0",
    "mov lr, #0",
    "bic sp, sp, #7",
    "sub sp, sp, #8",
    "str r4, [sp]",
    "bl __taaj_c_start",
    "udf #0",
    ".cfi_endproc",
    ".size _start, . - _start",
);

/// What the kernel leaves between the stack pointer it starts a program
/// with and what is above (TheKernel's ENTRY_STACK_GAP): the return
/// address's room on x86_64, 16 bytes for the 16-byte alignment on the
/// others but i686, where it is the return address's 4 and the two
/// arguments' 16 (see i686's `_start`), and s390x, where it is the
/// register save area's 160, SPARC64, where it is a minimal frame's
/// 192 (the window's save area and the arguments'), and PowerPC64,
/// where it is ELFv2's frame header's 32.
#[cfg(target_arch = "x86_64")]
const ENTRY_GAP: usize = 8;
#[cfg(target_arch = "x86")]
const ENTRY_GAP: usize = 20;
#[cfg(target_arch = "s390x")]
const ENTRY_GAP: usize = 160;
#[cfg(target_arch = "sparc64")]
const ENTRY_GAP: usize = 192;
#[cfg(target_arch = "powerpc64")]
const ENTRY_GAP: usize = 32;
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86", target_arch = "s390x", target_arch = "sparc64", target_arch = "powerpc64")))]
const ENTRY_GAP: usize = 16;

/// What C calls crt0, "C runtime, part zero": the code that runs before
/// `main` and makes the world `main` expects, called by `_start` above.
///
/// The kernel enters with the number of startup handles and the
/// parent's flags as the two arguments (see taaj::program!). C's `main`
/// wants something else: a count, and an array of pointers to strings
/// that each end in a zero byte, with a null pointer after the last.
///
/// `entry_stack` is the stack pointer at `_start`'s first instruction.
/// The kernel puts nothing above it but the calling convention's gap
/// (`ENTRY_GAP`) and, after an exec, abi::startup::EXEC's words
/// (`EXEC_WORDS` bytes): the arguments and the environment come by calls
/// (taaj::command_line), never on the stack (TheKernel's process.rs,
/// `start` and `prepare`). So the stack's end is that pointer plus
/// those, exactly, however big this function's frame is. It used to be
/// found from the address of one of its own locals, rounded up to a
/// page - and with what is inlined into it the frame is more than a page
/// (16 KiB): the end K25 records was pages low, and after an exec the
/// mask and the ignored signals were read from the frame's own bytes
/// (sigmask-thread-1; night-b2 met it on AArch64, where a SIGTERM to
/// itself was kept as blocked). A debugger that moves the stack pointer
/// before the first instruction (abi::SPAWN_STOPPED) moves the end found
/// with it.
#[no_mangle]
pub extern "C" fn __taaj_c_start(startup_handles: u64, argument: u64, entry_stack: usize) -> ! {
    // Where the stack ends (K25): no longer abi::stack::TOP, but a
    // random page below it - just above the gap, and after an exec the
    // two words (see `_start`).
    let above = entry_stack + ENTRY_GAP;
    let exec = argument & abi::startup::EXEC != 0;
    let top = if exec { above + abi::startup::EXEC_WORDS as usize } else { above };
    threads::stack_top(top);
    // First: the main thread's record and thread pointer, which errno
    // and the locks need (threads.rs).
    threads::init();
    // The heap's lock a part where no signal handler runs (signal-safe-1),
    // now that `current` works - before any handler can be installed.
    threads::hold_handlers_in_heap();
    taaj::set_startup(startup_handles, argument);
    // A write to the terminal, or a change of its settings, asks first
    // whether a job in the background may (K45's SIGTTOU) - unless this
    // program ignores or blocks SIGTTOU, which only libc knows; and a
    // handler run while it was stopped ends the wait (k45-2).
    taaj::set_terminal_hooks(terminal::sigttou_unasked, terminal::handlers_run);
    // Then the stack protector's guard (stack.rs, K26), before any of
    // C's functions - the program's or libc's own - is running.
    stack::init();
    // Started by an exec (J57): the program before's signal mask and
    // ignored signals, which the kernel left at the top of this stack
    // (abi::startup::EXEC) - taken after the stack protector's guard (signal.c is C) and
    // before any of the program's code runs.
    if exec {
        let words = above as *const u64;
        // SAFETY: the kernel wrote both words there, just above the
        // entry gap; 8-aligned (the stack pointer it starts a program
        // with is 16-aligned less the gap).
        let (mask, ignored) = unsafe { (words.read_volatile(), words.add(1).read_volatile()) };
        // SAFETY: a C function of libc's (signal.c), taking two numbers.
        unsafe { __taaj_signal_inherit(mask, ignored) };
    }
    // The strings: the name it was started by, then the arguments as
    // the shell divided them - each given the zero byte that ends a C
    // string. (None can have one inside: they travelled here divided by
    // zero bytes.)
    let command_line = taaj::command_line();
    let mut strings: Vec<Vec<u8>> = Vec::new();
    strings.push(command_line.name.map_or_else(|| NAME.to_vec(), String::into_bytes));
    strings.extend(command_line.arguments.into_iter().map(|argument| argument.into_bytes()));
    for string in &mut strings {
        string.push(0);
    }
    // And its file, kept for as long as the program runs.
    if let Some(file) = command_line.file {
        let mut file = file.into_bytes();
        file.push(0);
        EXECUTABLE.store(Vec::leak(file).as_mut_ptr().cast(), core::sync::atomic::Ordering::Relaxed);
    }
    // And the array: a pointer to each, then null.
    let mut argv: Vec<*mut c_char> = strings.iter_mut().map(|string| string.as_mut_ptr().cast()).collect();
    // `strings` lives as long as the program (`exit` below never returns),
    // so its first is a name getprogname can hand out.
    PROGRAM_NAME.store(argv[0], core::sync::atomic::Ordering::Relaxed);
    argv.push(core::ptr::null_mut());
    // The environment whoever started it gave (spawn.rs), as `environ`:
    // its own strings and array, kept for as long as the program runs.
    if !command_line.environment.is_empty() {
        let mut entries: Vec<*mut c_char> = command_line
            .environment
            .into_iter()
            .map(|entry| {
                let mut entry = entry.into_bytes();
                memory::note_environment(&entry);
                entry.push(0);
                Vec::leak(entry).as_mut_ptr().cast()
            })
            .collect();
        entries.push(core::ptr::null_mut());
        // SAFETY: before main, nothing else touches environ; the array
        // and strings are leaked, so live as long as the program.
        unsafe { environ = Vec::leak(entries).as_mut_ptr() };
    }
    // SAFETY: a C function taking and returning nothing; what it calls
    // is the program's own code, compiled to be called exactly here.
    unsafe { __taaj_run_constructors() };
    // SAFETY: `main` is the C program's, with the signature C gives it.
    // `argv` holds `strings.len()` pointers to zero-ended strings and a
    // null, all of which live until the process ends: `exit` below
    // never returns, so neither vector is ever dropped.
    let code = unsafe { main(strings.len() as c_int, argv.as_mut_ptr()) };
    exit(code)
}

/// `exit(code)`: ends the program. Returning from `main` does the same.
///
/// First what was registered to run at the end (atexit, and C++'s
/// destructors), which may still print; then it writes out what the
/// streams still hold: text a program printed may be waiting in a
/// buffer (libc/c/stdio.c), and a program that ends by returning from
/// `main` has no other moment to send it.
#[no_mangle]
pub extern "C" fn exit(code: c_int) -> ! {
    // SAFETY: C functions taking and returning nothing. The first calls
    // the program's own handlers; the second touches only the library's
    // streams.
    unsafe {
        __taaj_run_destructors();
        __taaj_flush_streams();
    }
    taaj::exit(i64::from(code))
}

/// `_exit(code)`: ends the program at once - nothing is flushed, so
/// text still in a buffer is lost. For when the program's own state
/// can no longer be trusted.
#[no_mangle]
pub extern "C" fn _exit(code: c_int) -> ! {
    taaj::exit(i64::from(code))
}

/// `_Exit(code)`: C99's name for `_exit`.
#[no_mangle]
pub extern "C" fn _Exit(code: c_int) -> ! {
    taaj::exit(i64::from(code))
}

// K216: whether a start asks imaged for a prepared image, and what its
// answer means; spawn.rs asks. Last in the file, so that no line above
// moves: a panic's line number is in every program's read-only data,
// and a static program not using posix_spawn stays byte for byte as it was.
pub mod imaged;
