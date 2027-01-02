//! `taaj` - the runtime every TheTaaJ user program links: system call
//! wrappers, `print!`, the heap, the panic handler and the program entry.
//!
//! A user program has no C library and no Rust `std` underneath it
//! (yet): only `core`, and the system calls in `abi`. This is the
//! thinnest layer that makes writing one pleasant.

#![no_std]
// MIPS's and SPARC's inline assembly is not yet stable in Rust (K173,
// k173-1 and k173-2).
#![cfg_attr(any(target_arch = "mips64", target_arch = "sparc64"), feature(asm_experimental_arch))]

extern crate alloc;

mod allocator;
pub mod block_service;
// btd's bonds kept across boots (bt-keyring-1).
pub mod bonds_kept;
pub mod wifi_kept;
pub mod caught;
pub mod device;
pub mod disk;
pub mod audio;
pub mod files;
pub mod hold;
pub mod images;
pub mod fonts;
pub mod keys;
pub mod mdns;
pub mod net;
pub mod nic;
pub mod nic_service;
pub mod services;
pub mod session;
pub mod settings;
// Translations read and installed (K307, i18n-1).
pub mod intl;
pub mod settings_retry;
// One write out at a time, only the latest value (settings-sound-2).
pub mod latest_write;
// A voice: text said through the sound card, on a thread (K127).
pub mod speaker;
pub mod speaker_queue;
pub mod start;
pub mod swap;
pub mod keyring;
pub mod machine;
// A message's room on the heap, from kept spares (K295, files-heap-1).
pub mod message_buffer;
// Encrypted TaajFS volumes (K184): their cryptography and key slots.
pub mod sealed;
pub mod signed;
pub mod stop;
pub mod sync;
pub mod pool;
// The SSH session's terminal (K185, pty-2): input::pty on channels.
pub mod pty;
pub mod thread;
pub mod window;
// A program's own 3D context on the GPU (K229, k229-virgl-1).
pub mod gpu3d;
pub mod wav;
/// What every application with a window does (K121).
pub mod app;
/// `App::next_or`'s handles and what a wait found (app-wait-1).
pub mod app_wait;
/// The file chooser's one file, waited for and read (K279).
pub mod chosen;

use core::arch::asm;
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, Ordering};

pub use abi::{call, rights, Error};
pub use allocator::{heap_free_blocks, heap_from_swap, heap_region, heap_regions, heap_swap_service, heap_usage, HeapRegion};

/// A handle: a number naming an entry in this process's handle table.
pub type Handle = u64;

/// The raw system call, with up to three arguments.
///
/// This is the one place where a program speaks to the kernel, and it
/// is different on each CPU - the instruction, and which registers
/// carry what:
///
/// ```text
///              instruction   number   arguments                  result
///   x86_64     syscall       RAX      RDI RSI RDX R10 R8 R9      RAX
///   AArch64    svc #0        x8       x0  x1  x2  x3  x4 x5      x0
///   RISC-V 64  ecall         a7       a0  a1  a2  a3  a4 a5      a0
///   i686       int 0x80      eax      a block in memory, at ebx  edx:eax
/// ```
///
/// A 32-bit CPU (K175) has too few registers for six u64s: the six go
/// as a block (`abi::Arguments`), the u64 answer in a register pair -
/// the same values as on the others, so everything above this function
/// is the same on every CPU.
#[inline(always)]
pub fn syscall(number: u64, a: u64, b: u64, c: u64) -> u64 {
    if waits(number, c, 0) {
        files::before_wait();
    }
    syscall6(number, a, b, c, 0, 0, 0)
}

/// The raw system call with five arguments.
#[inline(always)]
pub fn syscall5(number: u64, a: u64, b: u64, c: u64, d: u64, e: u64) -> u64 {
    if waits(number, c, d) {
        files::before_wait();
    }
    syscall6(number, a, b, c, d, e, 0)
}

/// Whether system call `number` (its third argument `c`, its fourth `d`)
/// may wait (fs-cache-1): for a message, an answer, a process, a lock, a
/// time - every wait but a look that does not (a deadline of 0, `poll`) -
/// or ends its thread, which may leave the rest of the program at rest.
/// Before each, the closed files the file client keeps open are closed
/// (`files::before_wait`): a program at rest holds none. `number` is a
/// constant where these are called, so the test costs nothing for any
/// other call.
#[inline(always)]
fn waits(number: u64, c: u64, d: u64) -> bool {
    match number {
        call::OBJECT_WAIT_UNTIL | call::OBJECT_WAIT_FOR => c != 0,
        call::PORT_WAIT => d != 0,
        call::SLEEP
        | call::SLEEP_UNTIL
        | call::CHANNEL_RECEIVE
        | call::INTERRUPT_WAIT
        | call::PROCESS_WAIT
        | call::PROCESS_WAIT_EVENTS
        | call::OBJECT_WAIT
        // Its deadline of 0 is no deadline at all (abi::call).
        | call::OBJECT_WAIT_FOR_NS
        | call::OBJECT_WAIT_UNLESS
        | call::FUTEX_WAIT
        | call::FUTEX_WAIT_NS
        | call::FUTEX_WAIT_SHARED
        | call::CHANNEL_CALL
        | call::CHANNEL_CALL_REPLY
        | call::CHANNEL_REPLY_RECEIVE
        | call::PORT_REPLY_RECEIVE
        | call::CHANNEL_CALL_REGS
        | call::CHANNEL_REPLY_RECEIVE_REGS
        | call::THREAD_EXIT => true,
        _ => false,
    }
}

/// The raw system call with six arguments. On x86 the `syscall`
/// instruction itself overwrites RCX and R11, so they are clobbers.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn syscall6(number: u64, a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> u64 {
    let result: u64;
    // SAFETY: the kernel validates every argument; the worst a bad one
    // does is return an error.
    unsafe {
        asm!("syscall",
             inlateout("rax") number => result,
             in("rdi") a, in("rsi") b, in("rdx") c, in("r10") d, in("r8") e, in("r9") f,
             out("rcx") _, out("r11") _,
             options(nostack));
    }
    result
}

/// The raw system call with six arguments. `svc` ("supervisor call")
/// changes no register by itself, and the kernel returns every one
/// but x0 as it found it.
#[cfg(target_arch = "aarch64")]
#[inline(always)]
pub fn syscall6(number: u64, a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> u64 {
    let result: u64;
    // SAFETY: the kernel validates every argument; the worst a bad one
    // does is return an error.
    unsafe {
        asm!("svc #0",
             in("x8") number,
             inlateout("x0") a => result,
             in("x1") b, in("x2") c, in("x3") d, in("x4") e, in("x5") f,
             options(nostack));
    }
    result
}

/// The raw system call with six arguments, on RISC-V 64 (K169):
/// `ecall`, the number in a7 and the arguments in a0 to a5, the answer
/// in a0 - the RISC-V convention. `ecall` changes no register by
/// itself, and the kernel returns every one but a0 as it found it
/// (arch/riscv64/traps.rs).
#[cfg(target_arch = "riscv64")]
#[inline(always)]
pub fn syscall6(number: u64, a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> u64 {
    let result: u64;
    // SAFETY: the kernel validates every argument; the worst a bad one
    // does is return an error.
    unsafe {
        asm!("ecall",
             in("a7") number,
             inlateout("a0") a => result,
             in("a1") b, in("a2") c, in("a3") d, in("a4") e, in("a5") f,
             options(nostack));
    }
    result
}

/// The raw system call with six arguments, on LoongArch64 (K170,
/// k170-loong-1): `syscall 0`, the number in a7 and the arguments in a0
/// to a5, the answer in a0 - Linux's registers on LoongArch, as the
/// kernel reads them (arch/loongarch64/traps.rs, `from_program`).
/// `syscall` changes no register by itself, and the kernel returns
/// every one but a0 as it found it: the trap entry saves all 32 and
/// puts them back.
#[cfg(target_arch = "loongarch64")]
#[inline(always)]
pub fn syscall6(number: u64, a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> u64 {
    let result: u64;
    // SAFETY: the kernel validates every argument; the worst a bad one
    // does is return an error.
    unsafe {
        asm!("syscall 0",
             in("$a7") number,
             inlateout("$a0") a => result,
             in("$a1") b, in("$a2") c, in("$a3") d, in("$a4") e, in("$a5") f,
             options(nostack));
    }
    result
}

/// The raw system call with six arguments, on i686 (K175): `int 0x80`,
/// the number in eax, the six arguments as a block in memory whose
/// address is in ebx, and the answer in edx:eax (abi::Arguments says
/// the convention for every 32-bit CPU). The kernel reads the block and
/// returns every register but eax and edx as it found them. Not
/// `nomem`: the call may write the memory its arguments point at.
#[cfg(target_arch = "x86")]
#[inline(always)]
pub fn syscall6(number: u64, a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> u64 {
    let block: abi::Arguments = [a, b, c, d, e, f];
    let (low, high): (u32, u32);
    // SAFETY: the kernel validates every argument; the worst a bad one
    // does is return an error. `block` lives until the call is back.
    unsafe {
        asm!("int 0x80",
             inlateout("eax") number as u32 => low,
             in("ebx") block.as_ptr(),
             lateout("edx") high,
             options(nostack));
    }
    u64::from(high) << 32 | u64::from(low)
}

/// The raw system call with six arguments, on ARMv7-A (K175, k175-1's
/// convention, k175-armv7-1's kernel): `svc #0`, the number in r7, r0
/// the address of the six u64 arguments in a block (abi::Arguments, as
/// i686's), the answer in r1:r0. The kernel returns every register but
/// r0 and r1 as it found it (arch/arm/vectors.rs).
#[cfg(target_arch = "arm")]
#[inline(always)]
pub fn syscall6(number: u64, a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> u64 {
    let block: abi::Arguments = [a, b, c, d, e, f];
    let (low, high): (u32, u32);
    // SAFETY: the kernel validates every argument; the worst a bad one
    // does is return an error. `block` lives until the call is back.
    unsafe {
        asm!("svc #0",
             in("r7") number as u32,
             inlateout("r0") block.as_ptr() => low,
             lateout("r1") high,
             options(nostack));
    }
    u64::from(high) << 32 | u64::from(low)
}

/// The raw system call with six arguments, on RISC-V 32 (K175, k175-1's
/// convention, k175-rv32-1's kernel): `ecall`, the number in a7, a0 the
/// address of the six u64 arguments in a block (abi::Arguments, as
/// i686's and ARMv7's), the answer in a1:a0. The kernel returns every
/// register but a0 and a1 as it found it (arch/riscv64/traps.rs).
#[cfg(target_arch = "riscv32")]
#[inline(always)]
pub fn syscall6(number: u64, a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> u64 {
    let block: abi::Arguments = [a, b, c, d, e, f];
    let (low, high): (u32, u32);
    // SAFETY: the kernel validates every argument; the worst a bad one
    // does is return an error. `block` lives until the call is back.
    unsafe {
        asm!("ecall",
             in("a7") number as u32,
             inlateout("a0") block.as_ptr() => low,
             lateout("a1") high,
             options(nostack));
    }
    u64::from(high) << 32 | u64::from(low)
}

/// RV32's 64-bit atomics (K175: "RV32 with locks"): the programs'
/// target says `max-atomic-width` 64, so every `AtomicU64` operation is
/// a call to LLVM's `__atomic_*_8`, defined here over a table of
/// spinlocks (abi::atomic64) - one per program, as its memory is; a
/// program's threads share it. No interrupts to mask in user mode: a
/// thread switched out holding a lock only makes the others spin until
/// it runs again.
#[cfg(target_arch = "riscv32")]
mod atomic64 {
    static LOCKS: abi::atomic64::Table = abi::atomic64::Table::new();
    abi::atomic64_libcalls!(LOCKS, ());
}

/// The raw system call with six arguments, on PowerPC64 (K171,
/// k171-1; no kernel for it yet, so this is the convention it will
/// keep): `sc`, the number in r0 and the arguments in r3 to r8, the
/// answer in r3 - Linux's registers on PowerPC64. As on the other CPUs,
/// the kernel is to return every register but r3 as it found it, and
/// no error flag in CR0: errors are in the answer, as everywhere here.
#[cfg(target_arch = "powerpc64")]
#[inline(always)]
pub fn syscall6(number: u64, a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> u64 {
    let result: u64;
    // SAFETY: the kernel validates every argument; the worst a bad one
    // does is return an error.
    unsafe {
        asm!("sc",
             in("r0") number,
             inlateout("r3") a => result,
             in("r4") b, in("r5") c, in("r6") d, in("r7") e, in("r8") f,
             options(nostack));
    }
    result
}

/// The raw system call with six arguments, on s390x (K172, k172-1; no
/// kernel for it yet, so this is the convention it will keep): `svc 0`,
/// the number in r1 and the arguments in r2 to r7, the answer in r2 -
/// Linux's registers on s390x (with `svc 0`, not the number in the
/// instruction's byte, which holds only 0-255). As on the other CPUs,
/// the kernel is to return every register but r2 as it found it (the
/// condition code included), and errors are in the answer. r6 and r7
/// are callee-saved in the s390x ABI: the compiler saves them around
/// this asm itself, as they are named as inputs.
#[cfg(target_arch = "s390x")]
#[inline(always)]
pub fn syscall6(number: u64, a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> u64 {
    let result: u64;
    // SAFETY: the kernel validates every argument; the worst a bad one
    // does is return an error.
    unsafe {
        asm!("svc 0",
             in("r1") number,
             inlateout("r2") a => result,
             in("r3") b, in("r4") c, in("r5") d, in("r6") e, in("r7") f,
             options(nostack));
    }
    result
}

/// The raw system call with six arguments, on MIPS64 (K173, k173-1,
/// the n64 ABI; no kernel for it yet, so this is the convention it will
/// keep): `syscall`, the number in v0 ($2) and the arguments in a0 to a5
/// ($4-$9), the answer in v0 - Linux's registers for n64. Unlike Linux,
/// a3 ($7) is not an error flag on the way back: errors are in the
/// answer, as on every CPU here, and the kernel returns every register
/// but v0 as it found it (a3 and the t registers included).
#[cfg(target_arch = "mips64")]
#[inline(always)]
pub fn syscall6(number: u64, a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> u64 {
    let result: u64;
    // SAFETY: the kernel validates every argument; the worst a bad one
    // does is return an error.
    unsafe {
        asm!("syscall",
             inlateout("$2") number => result,
             in("$4") a, in("$5") b, in("$6") c, in("$7") d, in("$8") e, in("$9") f,
             options(nostack));
    }
    result
}

/// The raw system call with six arguments, on SPARC64 (K173, k173-2; no
/// kernel for it yet, so this is the convention it will keep): `ta
/// 0x6d` (software trap 109, Linux's for 64-bit programs), the number in
/// %g1 and the arguments in %o0 to %o5, the answer in %o0 - Linux's
/// registers. Unlike Linux, the carry flag is not an error flag on the
/// way back: errors are in the answer, as on every CPU here, and the
/// kernel returns every register but %o0 as it found it (the condition
/// codes included). The trap rotates no register window: %o0-%o5 are
/// the caller's own, which the kernel sees as its first window's %i0-%i5
/// only after its trap entry does a `save`.
#[cfg(target_arch = "sparc64")]
#[inline(always)]
pub fn syscall6(number: u64, a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> u64 {
    let result: u64;
    // SAFETY: the kernel validates every argument; the worst a bad one
    // does is return an error.
    unsafe {
        // %g1 is reserved by LLVM (a scratch register of its own) and
        // cannot be an operand, so the asm puts the number there itself
        // and gives LLVM its value back after the trap.
        asm!("mov %g1, {saved}",
             "mov {number}, %g1",
             "ta 0x6d",
             "mov {saved}, %g1",
             number = in(reg) number,
             saved = out(reg) _,
             inlateout("o0") a => result,
             in("o1") b, in("o2") c, in("o3") d, in("o4") e, in("o5") f,
             options(nostack));
    }
    result
}

/// The raw system call for register messages (K251, abi::regs): six
/// arguments in, and the result with arguments 2 to 6 out - the kernel
/// writes its answer back into the registers they came in.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn syscall6_regs(number: u64, args: [u64; 6]) -> (u64, [u64; 5]) {
    let result: u64;
    let mut out = [args[1], args[2], args[3], args[4], args[5]];
    // SAFETY: as `syscall6`; the five registers are outputs too.
    unsafe {
        asm!("syscall",
             inlateout("rax") number => result,
             in("rdi") args[0],
             inlateout("rsi") out[0], inlateout("rdx") out[1], inlateout("r10") out[2], inlateout("r8") out[3], inlateout("r9") out[4],
             out("rcx") _, out("r11") _,
             options(nostack));
    }
    (result, out)
}

/// `syscall6_regs` on AArch64: x1 to x5 come back.
#[cfg(target_arch = "aarch64")]
#[inline(always)]
pub fn syscall6_regs(number: u64, args: [u64; 6]) -> (u64, [u64; 5]) {
    let result: u64;
    let mut out = [args[1], args[2], args[3], args[4], args[5]];
    // SAFETY: as `syscall6`; the five registers are outputs too.
    unsafe {
        asm!("svc #0",
             in("x8") number,
             inlateout("x0") args[0] => result,
             inlateout("x1") out[0], inlateout("x2") out[1], inlateout("x3") out[2], inlateout("x4") out[3], inlateout("x5") out[4],
             options(nostack));
    }
    (result, out)
}

/// `syscall6_regs` on RISC-V 64: a1 to a5 come back.
#[cfg(target_arch = "riscv64")]
#[inline(always)]
pub fn syscall6_regs(number: u64, args: [u64; 6]) -> (u64, [u64; 5]) {
    let result: u64;
    let mut out = [args[1], args[2], args[3], args[4], args[5]];
    // SAFETY: as `syscall6`; the five registers are outputs too.
    unsafe {
        asm!("ecall",
             in("a7") number,
             inlateout("a0") args[0] => result,
             inlateout("a1") out[0], inlateout("a2") out[1], inlateout("a3") out[2], inlateout("a4") out[3], inlateout("a5") out[4],
             options(nostack));
    }
    (result, out)
}

/// `syscall6_regs` on LoongArch64 (k170-loong-1): a1 to a5 come back,
/// as the kernel writes them for a register message (K251).
#[cfg(target_arch = "loongarch64")]
#[inline(always)]
pub fn syscall6_regs(number: u64, args: [u64; 6]) -> (u64, [u64; 5]) {
    let result: u64;
    let mut out = [args[1], args[2], args[3], args[4], args[5]];
    // SAFETY: as `syscall6`; the five registers are outputs too.
    unsafe {
        asm!("syscall 0",
             in("$a7") number,
             inlateout("$a0") args[0] => result,
             inlateout("$a1") out[0], inlateout("$a2") out[1], inlateout("$a3") out[2], inlateout("$a4") out[3], inlateout("$a5") out[4],
             options(nostack));
    }
    (result, out)
}

/// `syscall6_regs` on i686 (ports-32-jit-1): the six arguments go as
/// `syscall6`'s block, and the kernel writes its answer back into the
/// block's words 1 to 5 (abi::regs::BLOCK_OUT) - the 32-bit CPUs'
/// "registers", a whole message wide.
#[cfg(target_arch = "x86")]
#[inline(always)]
pub fn syscall6_regs(number: u64, args: [u64; 6]) -> (u64, [u64; 5]) {
    let mut block: abi::Arguments = args;
    let (low, high): (u32, u32);
    // SAFETY: as `syscall6`; the kernel may write the block's words 1 to
    // 5, which it is given as mutable memory that lives until the call
    // is back.
    unsafe {
        asm!("int 0x80",
             inlateout("eax") number as u32 => low,
             in("ebx") block.as_mut_ptr(),
             lateout("edx") high,
             options(nostack));
    }
    (u64::from(high) << 32 | u64::from(low), [block[1], block[2], block[3], block[4], block[5]])
}

/// `syscall6_regs` on ARMv7 (ports-32-jit-1): the answer in the block's
/// words 1 to 5, as i686's.
#[cfg(target_arch = "arm")]
#[inline(always)]
pub fn syscall6_regs(number: u64, args: [u64; 6]) -> (u64, [u64; 5]) {
    let mut block: abi::Arguments = args;
    let (low, high): (u32, u32);
    // SAFETY: as i686's.
    unsafe {
        asm!("svc #0",
             in("r7") number as u32,
             inlateout("r0") block.as_mut_ptr() => low,
             lateout("r1") high,
             options(nostack));
    }
    (u64::from(high) << 32 | u64::from(low), [block[1], block[2], block[3], block[4], block[5]])
}

/// `syscall6_regs` on RV32 (ports-32-jit-1): the answer in the block's
/// words 1 to 5, as i686's.
#[cfg(target_arch = "riscv32")]
#[inline(always)]
pub fn syscall6_regs(number: u64, args: [u64; 6]) -> (u64, [u64; 5]) {
    let mut block: abi::Arguments = args;
    let (low, high): (u32, u32);
    // SAFETY: as i686's.
    unsafe {
        asm!("ecall",
             in("a7") number as u32,
             inlateout("a0") block.as_mut_ptr() => low,
             lateout("a1") high,
             options(nostack));
    }
    (u64::from(high) << 32 | u64::from(low), [block[1], block[2], block[3], block[4], block[5]])
}

/// `syscall6_regs` on PowerPC64 (ports-64-jit-1): r4 to r8 come back.
#[cfg(target_arch = "powerpc64")]
#[inline(always)]
pub fn syscall6_regs(number: u64, args: [u64; 6]) -> (u64, [u64; 5]) {
    let result: u64;
    let mut out = [args[1], args[2], args[3], args[4], args[5]];
    // SAFETY: as `syscall6`; the five registers are outputs too.
    unsafe {
        asm!("sc",
             in("r0") number,
             inlateout("r3") args[0] => result,
             inlateout("r4") out[0], inlateout("r5") out[1], inlateout("r6") out[2], inlateout("r7") out[3], inlateout("r8") out[4],
             options(nostack));
    }
    (result, out)
}

/// `syscall6_regs` on s390x (ports-64-jit-1): r3 to r7 come back (r6
/// and r7, callee-saved, saved by the compiler around the asm as
/// `syscall6`'s are).
#[cfg(target_arch = "s390x")]
#[inline(always)]
pub fn syscall6_regs(number: u64, args: [u64; 6]) -> (u64, [u64; 5]) {
    let result: u64;
    let mut out = [args[1], args[2], args[3], args[4], args[5]];
    // SAFETY: as `syscall6`; the five registers are outputs too.
    unsafe {
        asm!("svc 0",
             in("r1") number,
             inlateout("r2") args[0] => result,
             inlateout("r3") out[0], inlateout("r4") out[1], inlateout("r5") out[2], inlateout("r6") out[3], inlateout("r7") out[4],
             options(nostack));
    }
    (result, out)
}

/// `syscall6_regs` on MIPS64 (ports-64-jit-1): a1 to a5 ($5-$9) come
/// back.
#[cfg(target_arch = "mips64")]
#[inline(always)]
pub fn syscall6_regs(number: u64, args: [u64; 6]) -> (u64, [u64; 5]) {
    let result: u64;
    let mut out = [args[1], args[2], args[3], args[4], args[5]];
    // SAFETY: as `syscall6`; the five registers are outputs too.
    unsafe {
        asm!("syscall",
             inlateout("$2") number => result,
             in("$4") args[0],
             inlateout("$5") out[0], inlateout("$6") out[1], inlateout("$7") out[2], inlateout("$8") out[3], inlateout("$9") out[4],
             options(nostack));
    }
    (result, out)
}

/// `syscall6_regs` on SPARC64 (ports-64-jit-1): %o1 to %o5 come back;
/// the number in %g1 as `syscall6` puts it there.
#[cfg(target_arch = "sparc64")]
#[inline(always)]
pub fn syscall6_regs(number: u64, args: [u64; 6]) -> (u64, [u64; 5]) {
    let result: u64;
    let mut out = [args[1], args[2], args[3], args[4], args[5]];
    // SAFETY: as `syscall6`; the five registers are outputs too.
    unsafe {
        asm!("mov %g1, {saved}",
             "mov {number}, %g1",
             "ta 0x6d",
             "mov {saved}, %g1",
             number = in(reg) number,
             saved = out(reg) _,
             inlateout("o0") args[0] => result,
             inlateout("o1") out[0], inlateout("o2") out[1], inlateout("o3") out[2], inlateout("o4") out[3], inlateout("o5") out[4],
             options(nostack));
    }
    (result, out)
}

pub fn exit(code: i64) -> ! {
    syscall(call::EXIT, code as u64, 0, 0);
    unreachable!("exit returned")
}

/// Whether what is shown on the screen reaches the kernel's debug log
/// by itself - because the two are one thing: a serial port, on a
/// machine with no other terminal (QEMU's AArch64 machine; `serial` is
/// its driver). There a copy to the log would show every line twice.
/// On the PC they are two things, a framebuffer and COM1, and the copy
/// is what makes the log read as the screen does.
///
/// Decided by the CPU for now, as init's `SERIAL_TERMINAL` is.
pub const LOG_IS_SCREEN: bool = cfg!(not(target_arch = "x86_64"));

/// Writes raw bytes to standard output: wherever whoever started this
/// program pointed it. A program does not know where that is, and does
/// not need to - which is the point: the same `cat` shows a file on the
/// screen, or copies it into another file.
///
///   - the screen: shown there, and copied to the kernel's debug log
///     (the serial line), so that the log reads as the screen does;
///   - anything else - a file being written, another program: sent
///     there, all of it, and nowhere else;
///   - no standard output at all (a service, a test program): the
///     debug log.
///
/// If the output is a stream and its reader has gone - the other end
/// is closed - the program ends here, with the exit code NO_READER. A
/// program writes for someone; with nobody left to read, going on is
/// only work, and a program that writes for ever (`yes`) would never
/// stop. (Unix does this with a signal, SIGPIPE.) Few programs check
/// what a print returned, so it cannot be left to them.
///
/// Before a write to the screen, the terminal is asked whether a job in
/// the background may (K45's SIGTTOU, `terminal_wait`): it may be
/// stopped there until it is in front, and a job whose shell has ended
/// is refused (Err(AccessDenied); C's EIO).
pub fn write(bytes: &[u8]) -> Result<u64, Error> {
    write_judged(bytes, TerminalWait::goes_on).map_err(Unwritten::error)
}

/// `write`, with the terminal's answer judged by `goes_on` before a
/// byte goes (k45-2): libc's write says what a refusal is to C - EIO
/// for an orphaned job, and (TheJat-WSL's eintr-1) EINTR for a caught
/// signal. Asked only when the bytes go to the screen. A closure, so
/// that a judge may hold what it saw before the wait (eintr-1's
/// `Unless::restartable()`, whose `ran()` tells a handler without
/// SA_RESTART from one with it).
pub fn write_judged(bytes: &[u8], goes_on: impl FnOnce(TerminalWait) -> bool) -> Result<u64, Unwritten> {
    match stdout() {
        Some(screen) if output_is_screen() => {
            ask_terminal(goes_on)?;
            write_to_display(screen, bytes);
            if LOG_IS_SCREEN {
                return Ok(bytes.len() as u64);
            }
            debug_write(bytes).map_err(Unwritten::Failed)
        }
        Some(output) => match write_to_stream(output, bytes) {
            Ok(()) => Ok(bytes.len() as u64),
            Err(Error::PeerClosed) => exit(abi::NO_READER),
            Err(error) => Err(Unwritten::Failed(error)),
        },
        None => debug_write(bytes).map_err(Unwritten::Failed),
    }
}

/// Why a write did not happen (k45-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unwritten {
    /// The terminal's answer, refused by the caller's `goes_on` before a
    /// byte went (`terminal_wait`).
    Terminal(TerminalWait),
    /// The write failed.
    Failed(Error),
}

impl Unwritten {
    /// As an Error, for `write`'s callers: a refusal by the terminal is
    /// AccessDenied - not allowed to write there now.
    pub fn error(self) -> Error {
        match self {
            Unwritten::Terminal(_) => Error::AccessDenied,
            Unwritten::Failed(error) => error,
        }
    }
}

/// The terminal asked before a write to the screen (`terminal_wait`),
/// its answer judged by `goes_on`.
fn ask_terminal(goes_on: impl FnOnce(TerminalWait) -> bool) -> Result<(), Unwritten> {
    let wait = terminal_wait(abi::job_terminal::OUTPUT);
    if goes_on(wait) { Ok(()) } else { Err(Unwritten::Terminal(wait)) }
}

/// Writes raw bytes to standard error: where a program says what went
/// wrong, apart from what it was asked to produce. `eprintln!` ends up
/// here. Usually that is the screen (and the debug log, as for anything
/// shown there) - so it is written as text for the display is written,
/// and given up on if the display has stopped. Sent to a file or another
/// program (`2> FILE`, `startup::ERROR_ELSEWHERE`, j82-shell-1) it is
/// written as any such output is: waited for, never dropped, and not
/// copied to the log - a reader that has gone is said as an error, not
/// an end of the program (its errors are not its result). A program
/// started without one - a service, a test - has only the debug log.
pub fn write_error(bytes: &[u8]) -> Result<u64, Error> {
    write_error_judged(bytes, TerminalWait::goes_on).map_err(Unwritten::error)
}

/// `write_error`, with the terminal's answer judged by `goes_on`, as
/// `write_judged`.
pub fn write_error_judged(bytes: &[u8], goes_on: impl FnOnce(TerminalWait) -> bool) -> Result<u64, Unwritten> {
    if let Some(channel) = flagged_handle(abi::startup::STDERR) {
        // Where the bytes go is decided before the terminal is asked: a
        // write that does not go to the screen never stops (K45, k45-2).
        // A file or another program (`2> FILE`, j82-shell-1) is written
        // as any such output is, and the terminal never asked.
        if !error_is_screen() {
            return write_to_stream(channel, bytes).map(|()| bytes.len() as u64).map_err(Unwritten::Failed);
        }
        ask_terminal(goes_on)?;
        write_to_display(channel, bytes);
        if LOG_IS_SCREEN {
            return Ok(bytes.len() as u64);
        }
    }
    debug_write(bytes).map_err(Unwritten::Failed)
}

/// Whether standard error is the screen, as it is unless its starter
/// said otherwise (`startup::ERROR_ELSEWHERE`): libc asks, for the
/// terminal (`isatty(2)`).
pub fn error_is_screen() -> bool {
    stderr().is_some() && STARTUP_ARGUMENT.load(Ordering::Relaxed) & abi::startup::ERROR_ELSEWHERE == 0
}

/// Whether standard output is the screen - someone is looking at it -
/// and not a file or another program. Almost nothing should ask: a
/// program that prints differently depending on who reads cannot be
/// trusted in a pipeline. The fair use is decoration that is noise
/// anywhere else - as `cat` ends an unfinished last line on the screen,
/// and must not add a byte to a copy. (Unix calls the question isatty.)
pub fn output_is_screen() -> bool {
    stdout().is_some() && STARTUP_ARGUMENT.load(Ordering::Relaxed) & abi::startup::SCREEN != 0
}

/// Writes raw bytes to the kernel's debug log, whatever standard
/// output is: in pieces of DEBUG_WRITE_MAX, the most the kernel takes at
/// once. (A file's 16 KiB read, K63, is more than that; a write of it to
/// the screen was refused whole from the log, until this cut it.)
/// Whether this program may write the kernel's log (K111): if it was
/// given the right, a write of nothing succeeds.
pub fn may_log() -> bool {
    abi::decode(syscall(call::DEBUG_WRITE, 0, 0, 0)).is_ok()
}

pub fn debug_write(bytes: &[u8]) -> Result<u64, Error> {
    for piece in bytes.chunks(abi::DEBUG_WRITE_MAX as usize) {
        abi::decode(syscall(call::DEBUG_WRITE, piece.as_ptr() as u64, piece.len() as u64, 0))?;
    }
    Ok(bytes.len() as u64)
}

/// Sends `bytes` on `channel` as a stream (abi::stream): every byte, in
/// order. A channel holds only so many messages; when it is full the
/// reader has work to do, and this steps aside until there is room -
/// however long that takes. Nothing is dropped: what is on the other
/// end may be a file. It ends early only if the other end is closed -
/// nobody is reading any more - and says so.
///
/// (Stepping aside is a wait until there is room: the kernel wakes the
/// writer when the reader takes a message, K64.)
pub fn write_to_stream(channel: Handle, bytes: &[u8]) -> Result<(), Error> {
    write_to_stream_counted(channel, bytes).map_err(|(_, error)| error)
}

/// `write_to_stream`, saying how many bytes went if it ended early: the
/// messages the channel took before the error, whole (a message is
/// taken all or not at all). C's write of a pipe whose reader goes part
/// way through one large write returns that count, as Linux's does
/// (k264-3); it said EPIPE, as if nothing had gone.
/// The stack buffer `write_to_stream_counted` falls back on when no
/// heap buffer can be had: small enough for any thread's stack.
const SMALL_MESSAGE: usize = 256;

pub fn write_to_stream_counted(channel: Handle, bytes: &[u8]) -> Result<(), (usize, Error)> {
    // On the heap (K295, files-heap-1): println! comes here, from threads
    // with small stacks too. Uncleared: each send is of bytes just
    // written (message_buffer.rs).
    //
    // Never by an allocation that can fail, though: the panic handler
    // writes here too, and a program out of memory before it ever gave
    // a buffer back would have panicked again making one, and its
    // "panic:" line been lost. Then a small buffer on the stack, and
    // smaller messages - a stream has no message bounds to keep.
    let mut heap = message_buffer::MessageBuffer::try_uncleared();
    let mut small = [0u8; SMALL_MESSAGE];
    let message: &mut [u8] = match heap.as_mut() {
        Some(buffer) => &mut buffer[..],
        None => &mut small,
    };
    message[0] = abi::stream::DATA;
    let mut went = 0;
    for chunk in bytes.chunks(abi::stream::DATA_MAX.min(message.len() - 1)) {
        message[1..=chunk.len()].copy_from_slice(chunk);
        loop {
            match send(channel, &message[..=chunk.len()], &[]) {
                Ok(()) => break,
                Err(Error::QueueFull) => {
                    wait_writable(channel, None).map_err(|error| (went, error))?;
                }
                Err(error) => return Err((went, error)),
            }
        }
        went += chunk.len();
    }
    Ok(())
}

/// Standard input: what this program was given to read, if anything.
///
/// A stream has no lines and no fixed pieces - bytes arrive in
/// messages of whatever size the sender chose - so this keeps what a
/// message brought until the program has asked for all of it.
pub struct Input {
    channel: Option<Handle>,
    /// The message being handed out, and how much of it already was.
    held: alloc::vec::Vec<u8>,
    taken: usize,
    /// Whether the input is the keyboard: then nothing comes until it
    /// is asked for (abi::stream::WANT).
    keyboard: bool,
    /// Whether it has been asked for, and has not come yet - and
    /// whether an asking is being taken back (input's `asking`, the
    /// protocol's rules, k45-tty-1's second review). One asking, one
    /// line: a second would have the shell hold the next line typed for
    /// a program that is not waiting for it.
    asking: input::asking::Asking,
}

/// `message` sent on `channel`, waiting while its queue is full - as a
/// write waits (k45-tty-1's second review: a WANT or UNWANT that found
/// the queue full ended the input for good).
pub fn send_patiently(channel: Handle, message: &[u8]) -> Result<(), Error> {
    loop {
        match send(channel, message, &[]) {
            Err(Error::QueueFull) => {
                wait_writable(channel, None)?;
            }
            other => return other,
        }
    }
}

/// This program's standard input. Make one, and keep it: a second one
/// would not have what the first had read but not yet handed out.
pub fn input() -> Input {
    Input {
        channel: flagged_handle(abi::startup::STDIN),
        held: alloc::vec::Vec::new(),
        taken: 0,
        keyboard: input_is_keyboard(),
        asking: input::asking::Asking::default(),
    }
}

/// Whether standard input is the keyboard: someone typing, a line at a
/// time, and not a file or another program. (Unix: isatty(0).)
pub fn input_is_keyboard() -> bool {
    let flags = STARTUP_ARGUMENT.load(Ordering::Relaxed);
    flags & abi::startup::STDIN != 0 && flags & abi::startup::KEYBOARD != 0
}

impl Input {
    /// Whether there is an input at all. Without one, `read` says "the
    /// end" at once.
    pub fn is_given(&self) -> bool {
        self.channel.is_some()
    }

    /// Up to `out.len()` bytes, waiting until there are some. 0 means
    /// the end: the sender closed its end and everything was read.
    pub fn read(&mut self, out: &mut [u8]) -> usize {
        loop {
            if self.taken < self.held.len() {
                let n = out.len().min(self.held.len() - self.taken);
                out[..n].copy_from_slice(&self.held[self.taken..self.taken + n]);
                self.taken += n;
                return n;
            }
            // A keyboard is asked before it is waited for. If the
            // asking cannot be sent, nobody is there to answer.
            if !self.ask() {
                return 0;
            }
            let Some(channel) = self.channel else { return 0 };
            // Off the stack, uncleared: read no further than what came
            // (K295, message_buffer.rs).
            let mut message = message_buffer::MessageBuffer::uncleared();
            match receive(channel, &mut message[..], &mut []) {
                // A message with no bytes in it is not the end: only a
                // closed channel is. Go round again.
                Ok((length, _)) => self.take_in(&message[..length]),
                Err(_) => {
                    self.channel = None;
                    return 0;
                }
            }
        }
    }

    /// A WANT sent if the keyboard is to be asked now (`Asking`'s
    /// rules); false if it could not be - the input is over.
    fn ask(&mut self) -> bool {
        let Some(channel) = self.channel else { return false };
        if self.keyboard && self.asking.should_ask() {
            if send_patiently(channel, &[abi::stream::WANT]).is_err() {
                self.channel = None;
                return false;
            }
            self.asking.asked_now();
        }
        true
    }

    /// A message that came on the input taken in: DATA's bytes kept
    /// after whatever is held and not yet handed out, UNWANTED's answer
    /// noted (k45-tty-1's second review); anything else is not part of
    /// the stream.
    fn take_in(&mut self, message: &[u8]) {
        match message {
            [abi::stream::DATA, bytes @ ..] => {
                self.asking.on_data();
                self.held.drain(..self.taken);
                self.taken = 0;
                self.held.extend_from_slice(bytes);
            }
            [abi::stream::UNWANTED, which] if self.keyboard => {
                self.asking.on_unwanted(*which == abi::stream::UNWANTED_ANSWER);
            }
            _ => {}
        }
    }

    /// POSIX's read in a terminal's non-canonical mode (K45, k45-tty-1):
    /// up to `out.len()` bytes, timed by termios's VMIN (`min`) and VTIME
    /// (`time`, in ticks - VTIME's tenths of a second times 10):
    ///
    ///   - min 0, time 0: what is there now, perhaps nothing - no wait;
    ///   - min 0, time T: what comes before T from the start of the read,
    ///     returned at its first byte; 0 if nothing came;
    ///   - min M, time 0: at least M bytes (or `out`'s size), however
    ///     long that takes;
    ///   - min M, time T: waits for the first byte, then returns at M, or
    ///     when T passes with no byte after the last one.
    ///
    /// 0 is also the end, as `read`'s. The terminal sends each key as it
    /// comes in a raw mode, and the keyboard is asked once (WANT) as
    /// `read` asks: an asking left over from a read that timed out
    /// brings the next key in for the next read.
    pub fn read_for(&mut self, out: &mut [u8], min: usize, time: u64) -> usize {
        let got = self.read_for_once(out, min, time);
        // One asking kept ahead (k45-tty-1's review): the keys typed
        // until the next read are on their way by then, so that a read
        // with VMIN 0 and VTIME 0 finds them at its first look, and one
        // with a VTIME does not spend it on the asking.
        self.want_ahead();
        got
    }

    /// The keyboard asked for its next keys now, if it is not asked
    /// already (k45-tty-1's review: libc's raw mode timed by VMIN and
    /// VTIME keeps one asking ahead of the reads).
    pub fn want_ahead(&mut self) {
        self.ask();
    }

    /// An asking sent ahead taken back (abi::stream::UNWANT, k45-tty-1's
    /// review): on a change to a mode whose reads are not timed, and
    /// before an exec - keys typed from now on are kept by the shell for
    /// whoever asks next. Whatever was sent before it is read as usual;
    /// the asking counts until the shell's UNWANTED says it is taken
    /// back (k45-tty-1's second review).
    pub fn unwant(&mut self) {
        let Some(channel) = self.channel else { return };
        if self.keyboard && self.asking.should_unwant() {
            if send_patiently(channel, &[abi::stream::UNWANT]).is_err() {
                self.channel = None;
                return;
            }
            self.asking.unwanted_now();
        }
    }

    /// Before an exec (k45-tty-1's second review): the UNWANT's answer
    /// waited for, until `deadline` (ticks), every DATA sent before it
    /// held; then what is held and not handed out given back to the
    /// shell (abi::stream::GIVE_BACK), for the next program to read
    /// first - kept here it would be lost at the swap. Only the
    /// keyboard's: any other input is handed on as a channel. No answer
    /// by `deadline` (k45-tty-1's third review): the taking back given
    /// up (`Asking::reset`), so that a read after a failed exec asks
    /// again. In order, in pieces of input::discipline::PIECE_MAX, then
    /// GIVE_BACK alone to end them; more than GIVE_BACK_MAX bytes the
    /// shell would refuse, so none go.
    pub fn give_back(&mut self, deadline: u64) {
        let Some(channel) = self.channel else { return };
        if !self.keyboard {
            return;
        }
        while self.asking.settling() {
            let mut message = message_buffer::MessageBuffer::uncleared();
            match object_wait_until(&[channel], deadline) {
                Ok(Some(_)) => match receive(channel, &mut message[..], &mut []) {
                    Ok((length, _)) => self.take_in(&message[..length]),
                    Err(_) => return,
                },
                _ => {
                    // No answer in time: given up, its answer passed
                    // over when it comes.
                    self.asking.reset();
                    break;
                }
            }
        }
        // Its end goes always, nothing held or too much too (the fifth
        // review): it clears the shell's record of what was sent here.
        let rest = if self.held.len() - self.taken > abi::stream::GIVE_BACK_MAX { alloc::vec::Vec::new() } else { self.take_held() };
        for message in input::asking::give_back_messages(&rest) {
            if send_patiently(channel, &message).is_err() {
                return;
            }
        }
    }

    /// An exec failed after `give_back` (k45-tty-1's third review): the
    /// caller goes on as it was, and its next read asks again - what it
    /// gave back is the shell's for this input's next WANT, so it comes
    /// back to it.
    pub fn exec_failed(&mut self) {
        self.asking.reset();
    }

    fn read_for_once(&mut self, out: &mut [u8], min: usize, time: u64) -> usize {
        let started = ticks();
        let mut last = started;
        let mut got = 0;
        loop {
            if self.taken < self.held.len() && got < out.len() {
                let n = (out.len() - got).min(self.held.len() - self.taken);
                out[got..got + n].copy_from_slice(&self.held[self.taken..self.taken + n]);
                self.taken += n;
                got += n;
                last = ticks();
            }
            if input::discipline::timed_read_done(min, got, out.len()) {
                return got;
            }
            // None: wait for ever. Some(0): only what is there now.
            let deadline = input::discipline::timed_read_deadline(min, time, got, started, last);
            if !self.ask() {
                return got;
            }
            let Some(channel) = self.channel else { return got };
            let mut message = message_buffer::MessageBuffer::uncleared();
            let received = match deadline {
                None => receive(channel, &mut message[..], &mut []),
                Some(deadline) => match object_wait_until(&[channel], deadline) {
                    Ok(Some(_)) => receive(channel, &mut message[..], &mut []),
                    Ok(None) => return got, // the time is up
                    Err(error) => Err(error),
                },
            };
            match received {
                Ok((length, _)) => self.take_in(&message[..length]),
                Err(_) => {
                    self.channel = None;
                    return got;
                }
            }
        }
    }

    /// Whether a read would not wait, finding out without waiting:
    /// `(bytes, ended)` - bytes held or come in, or the end reached.
    /// Messages already there are taken in. A keyboard is asked for its
    /// next line, as `read` would: whoever asks whether there is input
    /// means to read it.
    pub fn ready(&mut self) -> (bool, bool) {
        loop {
            if self.taken < self.held.len() {
                return (true, false);
            }
            if !self.ask() {
                return (false, true);
            }
            let Some(channel) = self.channel else { return (false, true) };
            if !matches!(poll(&[channel]), Ok(Some(_))) {
                return (false, false);
            }
            // Off the stack, uncleared: read no further than what came
            // (K295, message_buffer.rs).
            let mut message = message_buffer::MessageBuffer::uncleared();
            match receive(channel, &mut message[..], &mut []) {
                Ok((length, _)) => self.take_in(&message[..length]),
                Err(_) => self.channel = None,
            }
        }
    }

    /// The channel input comes on, while there may be more: what to
    /// wait on for it.
    pub fn handle(&self) -> Option<Handle> {
        self.channel
    }

    /// The bytes taken from the channel and not yet handed out, taken
    /// out: for libc, handing this input on to a new program, which must
    /// get them before the channel's (git-ssh-1: `git receive-pack`
    /// reads a pack's 12-byte header and starts `unpack-objects` on the
    /// same input for the rest).
    pub fn take_held(&mut self) -> alloc::vec::Vec<u8> {
        let rest = self.held[self.taken..].to_vec();
        self.taken = self.held.len();
        rest
    }

    /// All of it, a piece at a time, until the end.
    pub fn each(&mut self, mut piece: impl FnMut(&[u8])) {
        let mut buffer = [0u8; 1024];
        loop {
            match self.read(&mut buffer) {
                0 => return,
                n => piece(&buffer[..n]),
            }
        }
    }
}

/// Sends `bytes` as display TEXT messages on `channel`.
///
/// A program can print faster than the display draws. When the
/// display's queue is full the program steps aside and tries again:
/// the text waits, it is not lost. But not forever - a display that has
/// stopped for good must not stop every program that prints. After
/// about a second without room the text is dropped, and from then on
/// nothing waits for that display until a message gets through again.
pub fn write_to_display(channel: Handle, bytes: &[u8]) {
    use core::sync::atomic::AtomicBool;
    /// Ticks to wait for room before giving up on a message.
    const PATIENCE: u64 = 100;
    static STALLED: AtomicBool = AtomicBool::new(false);

    let mut message = [0u8; 256];
    for chunk in bytes.chunks(message.len() - 1) {
        message[0] = abi::display::TEXT;
        message[1..=chunk.len()].copy_from_slice(chunk);
        let started = ticks();
        loop {
            match send(channel, &message[..=chunk.len()], &[]) {
                Err(Error::QueueFull) if ticks() - started < PATIENCE && !STALLED.load(Ordering::Relaxed) => {
                    // Woken when the display takes a message (K64); a
                    // wait that ends with no room is the patience gone.
                    if !wait_writable(channel, Some(started + PATIENCE)).unwrap_or(false) {
                        STALLED.store(true, Ordering::Relaxed);
                        break; // dropped
                    }
                }
                Err(Error::QueueFull) => {
                    STALLED.store(true, Ordering::Relaxed);
                    break; // dropped
                }
                Ok(()) => {
                    STALLED.store(false, Ordering::Relaxed);
                    break;
                }
                Err(_) => break, // no display at all
            }
        }
    }
}

/// The same call with an arbitrary pointer - for testing that the kernel
/// refuses bad ones.
pub fn write_raw(pointer: u64, length: u64) -> Result<u64, Error> {
    abi::decode(syscall(call::DEBUG_WRITE, pointer, length, 0))
}

pub fn yield_now() {
    syscall(call::YIELD, 0, 0, 0);
}

/// Sleeps for `ticks` timer ticks - less, if a signal the program
/// catches cuts it short. The kernel refuses more than 10 minutes at
/// once (InvalidArgument, at once - no sleep at all).
pub fn sleep(ticks: u64) {
    syscall(call::SLEEP, ticks, 0, 0);
}

/// Sleeps for ever: a program with nothing left to do, which is not
/// to end (a service init would start again). A minute at a time,
/// inside the kernel's bound: `sleep(1000 s)` was refused at once, and
/// its loop took a whole CPU (platform-dev-1: i2chid, gpio, pl061, edu).
pub fn sleep_forever() -> ! {
    loop {
        sleep(60 * abi::TICKS_PER_SECOND);
    }
}

/// `sleep`, saying whether it slept the whole time: false if a signal
/// cut it short (its handler has run by now). The one wait here that is
/// not restarted (see `restarting`): nanosleep is to say EINTR.
pub fn sleep_unless_signalled(ticks: u64) -> bool {
    abi::decode(syscall(call::SLEEP, ticks, 0, 0)).is_ok()
}

/// Sleeps until the monotonic clock (`monotonic_ns`) reads at least
/// `nanoseconds`, to the nanosecond the timer gives (journal entry 128).
/// False if a signal cut it short (its handler has run by now).
pub fn sleep_until_ns(nanoseconds: u64) -> bool {
    abi::decode(syscall(call::SLEEP_UNTIL, nanoseconds, 0, 0)).is_ok()
}

/// A call that waits, made again for as long as a signal cuts it short.
///
/// A signal a program catches ends whatever wait one of its threads is
/// in, with Interrupted, so that the thread goes back to user mode and
/// the handler runs there (kernel64's signals.rs). By the time the call
/// returns here, it has. The wait is then simply made again: what POSIX
/// calls SA_RESTART, and what every caller of these functions expects -
/// none of them was written for a wait that ends with nothing. (A
/// program being killed never sees Interrupted: it ends first.)
fn restarting(mut call: impl FnMut() -> u64) -> Result<u64, Error> {
    loop {
        match abi::decode(call()) {
            Err(Error::Interrupted) => continue,
            other => return other,
        }
    }
}

/// This process's number. Asked of the kernel once and then kept, as
/// glibc kept getpid's answer (spawn-fast-1: bench-1's getpid row was the
/// system call, 3.2 times Linux's): a process's number never changes -
/// TheTaaJ has no fork, whose child would share the copy, and an exec,
/// which keeps the number, starts the next program with memory of its
/// own, this copy not in it. 0 is no process's number (the kernel's own
/// threads'), so it means "not asked yet".
pub fn process_id() -> u64 {
    static KNOWN: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
    let known = KNOWN.load(core::sync::atomic::Ordering::Relaxed);
    if known != 0 {
        return known;
    }
    let id = syscall(call::PROCESS_ID, 0, 0, 0);
    KNOWN.store(id, core::sync::atomic::Ordering::Relaxed);
    id
}

pub fn ticks() -> u64 {
    syscall(call::TICKS, 0, 0, 0)
}

/// Nanoseconds since the system started, from the CPU's counter: finer
/// than `ticks`, and never going back. Read from the time page where it
/// can be (`page_time`), else asked of the kernel.
pub fn monotonic_ns() -> u64 {
    #[cfg(target_arch = "x86_64")]
    if let Some((line, count)) = page_time() {
        return line.monotonic(count);
    }
    abi::decode(syscall(call::CLOCK, abi::clock::MONOTONIC, 0, 0)).unwrap_or(0)
}

/// The time of day: nanoseconds since 1 January 1970, UTC - from the
/// machine's real-time clock at boot, plus the time since. Read from the
/// time page where it can be, as `monotonic_ns`.
pub fn realtime_ns() -> u64 {
    #[cfg(target_arch = "x86_64")]
    if let Some((line, count)) = page_time() {
        return line.realtime(line.monotonic(count));
    }
    abi::decode(syscall(call::CLOCK, abi::clock::REALTIME, 0, 0)).unwrap_or(0)
}

/// The kernel's clock line and the counter read within it, from the time
/// page (spawn-fast-1, abi::timepage: Linux's vDSO data page): the same
/// sums CLOCK does, with no system call - 130 ns a reading on bench-1's
/// machine without it. None if there is no page, or it says to ask
/// CLOCK (abi::timepage::read): the caller then does.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn page_time() -> Option<(abi::timepage::Line, u64)> {
    abi::timepage::read(time_page()?, abi::timepage::counter::X86_TSC, || {
        let (low, high): (u32, u32);
        // LFENCE first, as Linux's vDSO (rdtsc_ordered): the counter is
        // read after the loads before it - the page's sequence number,
        // and whatever this thread saw of another's reading - never
        // early, so a reading made after another's is not behind it.
        // SAFETY: LFENCE orders; RDTSC only reads the counter, which the
        // kernel leaves readable in user mode (the page says so:
        // counter::X86_TSC).
        unsafe { core::arch::asm!("lfence", "rdtsc", out("eax") low, out("edx") high, options(nostack, preserves_flags)) };
        (u64::from(high) << 32) | u64::from(low)
    })
}

/// The time page, mapped read-only the first time it is wanted and kept
/// for the program's life: its address; 0 not asked yet (or asked and
/// not had for a passing reason - the handle table or memory full: asked
/// again next time); 1 asked, none (an older kernel, or none made - CLOCK
/// then, every time).
#[cfg(target_arch = "x86_64")]
fn time_page() -> Option<&'static abi::timepage::Page> {
    use core::sync::atomic::{AtomicUsize, Ordering};
    static AT: AtomicUsize = AtomicUsize::new(0);
    const NONE: usize = 1;
    let mut at = AT.load(Ordering::Acquire);
    if at == 0 {
        let mapped = abi::decode(syscall(call::TIME_PAGE, 0, 0, 0)).and_then(|handle| {
            // The mapping holds the page; the handle is not needed after.
            let mapped = memory_map(handle, false);
            let _ = close(handle);
            mapped
        });
        let mapped = match mapped {
            Ok(address) => Some(address),
            // None to be had: never asked again.
            Err(Error::NotFound | Error::UnknownCall) => None,
            // Out of handles or memory now: CLOCK this time, the page
            // asked for again next time.
            Err(_) => return None,
        };
        let mine = mapped.map_or(NONE, |address| address as usize);
        // Two threads at once: the first's is kept, the other's let go.
        at = match AT.compare_exchange(0, mine, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => mine,
            Err(theirs) => {
                if let Some(address) = mapped {
                    let _ = memory_unmap(address);
                }
                theirs
            }
        };
    }
    // SAFETY: a read-only mapping of the kernel's time page, never
    // unmapped (a `Page`'s words, which the kernel changes as atomics).
    (at != NONE).then(|| unsafe { &*(at as *const abi::timepage::Page) })
}

/// Sets the time of day to `nanoseconds` since 1970 (K156): needs the
/// system with WRITE - init's, or what init handed on (the network
/// service's, for network time). AccessDenied with a copy to look.
pub fn clock_set(system: Handle, nanoseconds: u64) -> Result<(), Error> {
    abi::decode(syscall(call::CLOCK_SET, system, nanoseconds, abi::clock::SET)).map(|_| ())
}

/// Moves the time of day by `offset_ns` (ntp-slew-1): slewed - taken in
/// slowly, never going back - when it is at most 128 ms, else stepped.
/// True if slewed. Needs what `clock_set` needs.
pub fn clock_adjust(system: Handle, offset_ns: i64) -> Result<bool, Error> {
    abi::decode(syscall(call::CLOCK_SET, system, offset_ns as u64, abi::clock::ADJUST)).map(|how| how == abi::clock::SLEWED)
}

/// SCHED_SET: a thread's or a process's priority (as a level, see
/// abi::sched), CPUs, or a process's ceiling (journal entry 124).
pub fn sched_set(target: u64, id: u64, what: u64, value: u64) -> Result<(), Error> {
    abi::decode(syscall5(call::SCHED_SET, target, id, what, value, 0)).map(|_| ())
}

/// SCHED_AFFINITY's set (K258): a thread's or a process's CPUs from
/// `bits` (bit n of byte i is CPU 8i + n), past the first 64 too. CPUs
/// not there are ignored; InvalidArgument if none is there.
pub fn sched_affinity_set(target: u64, id: u64, bits: &[u8]) -> Result<(), Error> {
    let op = abi::sched::AFFINITY_SET;
    abi::decode(syscall5(call::SCHED_AFFINITY, target, id, op, bits.as_ptr() as u64, bits.len() as u64)).map(|_| ())
}

/// SCHED_AFFINITY's get (K258): its CPUs into `bits` (the bytes written,
/// abi::sched::AFFINITY_BYTES at most); InvalidArgument if one of them
/// does not fit - never a set cut short.
pub fn sched_affinity_get(target: u64, id: u64, bits: &mut [u8]) -> Result<usize, Error> {
    let op = abi::sched::AFFINITY_GET;
    abi::decode(syscall5(call::SCHED_AFFINITY, target, id, op, bits.as_mut_ptr() as u64, bits.len() as u64)).map(|n| n as usize)
}

/// ROBUST_LIST_SET (K211): where the calling thread's list of the robust
/// mutexes it holds is (abi::robust's layout; 0: none), for the kernel
/// to walk when the thread ends.
pub fn robust_list_set(head: u64) -> Result<(), Error> {
    abi::decode(syscall(call::ROBUST_LIST_SET, head, abi::robust::HEAD_BYTES, 0)).map(|_| ())
}

/// SCHED_GET: what SCHED_SET sets, and the calling thread's number.
pub fn sched_get(target: u64, id: u64, what: u64) -> Result<u64, Error> {
    abi::decode(syscall(call::SCHED_GET, target, id, what))
}

/// The CPU time this process has used, all its threads together, in
/// nanoseconds: the time they were on a CPU (clock::PROCESS_CPU).
pub fn process_cpu_ns() -> u64 {
    abi::decode(syscall(call::CLOCK, abi::clock::PROCESS_CPU, 0, 0)).unwrap_or(0)
}

/// The CPU time of the process `process` names (a handle to it, any
/// rights), in nanoseconds (clock::PROCESS_CPU_OF, J122): all it used,
/// once it has ended. A kernel from before refuses (InvalidArgument).
pub fn process_cpu_ns_of(process: Handle) -> Result<u64, Error> {
    abi::decode(syscall(call::CLOCK, abi::clock::PROCESS_CPU_OF, process, 0))
}

/// A new channel: the handles of its two ends.
pub fn channel_create() -> Result<(Handle, Handle), Error> {
    let mut ends = [0u64; 2];
    abi::decode(syscall(call::CHANNEL_CREATE, ends.as_mut_ptr() as u64, 0, 0))?;
    Ok((ends[0], ends[1]))
}

/// A new stream channel (pipe-capacity-1, abi::channel_flags::STREAM):
/// a pipe's - its room 64 KiB of data, small writes joined.
pub fn channel_create_stream() -> Result<(Handle, Handle), Error> {
    let mut ends = [0u64; 2];
    abi::decode(syscall(call::CHANNEL_CREATE, ends.as_mut_ptr() as u64, abi::channel_flags::STREAM, 0))?;
    Ok((ends[0], ends[1]))
}

/// Sends `data` and `handles` (which leave this process) on `channel`.
pub fn send(channel: Handle, data: &[u8], handles: &[Handle]) -> Result<(), Error> {
    abi::decode(syscall5(
        call::CHANNEL_SEND,
        channel,
        data.as_ptr() as u64,
        data.len() as u64,
        handles.as_ptr() as u64,
        handles.len() as u64,
    ))
    .map(|_| ())
}

/// Waits for a message on `channel`; returns (bytes, handles) received.
pub fn receive(channel: Handle, buffer: &mut [u8], handles: &mut [Handle]) -> Result<(usize, usize), Error> {
    let packed = restarting(|| {
        syscall5(
            call::CHANNEL_RECEIVE,
            channel,
            buffer.as_mut_ptr() as u64,
            buffer.len() as u64,
            handles.as_mut_ptr() as u64,
            handles.len() as u64,
        )
    })?;
    Ok(((packed & 0xFFFF_FFFF) as usize, (packed >> 32) as usize))
}

/// As `receive`, but waits only until the tick count reaches
/// `deadline`: `TimedOut` if no message (and no closed peer) by then.
/// For a wait on someone who may never answer.
pub fn receive_until(channel: Handle, buffer: &mut [u8], handles: &mut [Handle], deadline: u64) -> Result<(usize, usize), Error> {
    match object_wait_until(&[channel], deadline)? {
        Some(_) => receive(channel, buffer, handles),
        None => Err(Error::TimedOut),
    }
}

/// Answers every ping waiting on `pings` (abi::PING): init's way of
/// asking a service whether it is still running. Called from the
/// service's own loop - the point is that the loop is turning. False
/// once the channel is closed: nobody is asking any more.
pub fn answer_pings(pings: Handle) -> bool {
    let mut message = [0u8; 8];
    while let Ok(Some(_)) = poll(&[pings]) {
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        match receive(pings, &mut message, &mut handles) {
            Ok((_, count)) => {
                if count == 1 {
                    let _ = send(handles[0], &[abi::PING], &[]);
                }
                for &handle in &handles[..count] {
                    let _ = close(handle);
                }
            }
            Err(Error::BufferTooSmall) => return false, // not a ping: stop listening
            Err(_) => return false,
        }
    }
    true
}

/// How long a client waits for a service's answer before it gives up,
/// in ticks: 10 seconds. A service that is merely busy answers far
/// sooner; one that has stopped answering must not take its clients
/// with it. Longer than init takes to notice a silent service and
/// start another (see its watchdog): a request that was waiting when
/// the service was replaced is answered by the new one, and the client
/// sees a pause, not a failure.
pub const ANSWER_WAIT: u64 = 1000;

/// `hibernate image --keyring`'s exit code when the machine was resumed
/// from the image it made (k245-user-1): init started that run and waits
/// for it, so init restarts the drivers itself on this code - asked by
/// the run, it could not answer (it was waiting), and the code 0 would
/// have read as "written: switch off".
pub const HIBERNATE_RESUMED_EXIT: i64 = 10;

pub fn close(handle: Handle) -> Result<(), Error> {
    abi::decode(syscall(call::HANDLE_CLOSE, handle, 0, 0)).map(|_| ())
}

/// Another handle to the same object, with fewer (or the same) rights.
pub fn duplicate(handle: Handle, rights: u32) -> Result<Handle, Error> {
    abi::decode(syscall(call::HANDLE_DUPLICATE, handle, u64::from(rights), 0))
}

/// Waits for the interrupt `line`; returns how often it fired.
pub fn interrupt_wait(line: Handle) -> Result<u64, Error> {
    restarting(|| syscall(call::INTERRUPT_WAIT, line, 0, 0))
}

/// Lets this process use the I/O ports `ports` names, with the `port`
/// functions.
pub fn ioports_enable(ports: Handle) -> Result<(), Error> {
    let at = abi::decode(syscall(call::IOPORTS_ENABLE, ports, 0, 0))?;
    // Where ports are memory (AArch64, K207), the kernel answers where
    // port 0 would be mapped: the same for every call of a process. On
    // the PC, 64- and 32-bit (K175), the TSS's bitmap is all.
    #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
    port::PORTS.store(at, core::sync::atomic::Ordering::Release);
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    let _ = at;
    Ok(())
}

/// Direct I/O port access - the same instructions the kernel uses, in
/// ring 3. Allowed only for ports enabled with `ioports_enable`; any
/// other port is a general protection fault, and the kernel kills the
/// process. The same instructions on i686 (K175).
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
pub mod port {
    use core::arch::asm;

    /// # Safety
    /// The port must be enabled, and reading it must be harmless to the
    /// device (some registers change state when read).
    pub unsafe fn in8(port: u16) -> u8 {
        let value: u8;
        asm!("in al, dx", out("al") value, in("dx") port, options(nomem, nostack, preserves_flags));
        value
    }

    /// # Safety
    /// The port must be enabled, and the value right for the device.
    pub unsafe fn out8(port: u16, value: u8) {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
    }

    /// # Safety
    /// As for `in8`.
    pub unsafe fn in16(port: u16) -> u16 {
        let value: u16;
        asm!("in ax, dx", out("ax") value, in("dx") port, options(nomem, nostack, preserves_flags));
        value
    }

    /// # Safety
    /// As for `out8`.
    pub unsafe fn out16(port: u16, value: u16) {
        asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack, preserves_flags));
    }

    /// # Safety
    /// As for `in8`.
    pub unsafe fn in32(port: u16) -> u32 {
        let value: u32;
        asm!("in eax, dx", out("eax") value, in("dx") port, options(nomem, nostack, preserves_flags));
        value
    }

    /// # Safety
    /// As for `out8`.
    pub unsafe fn out32(port: u16, value: u32) {
        asm!("out dx, eax", in("dx") port, in("eax") value, options(nomem, nostack, preserves_flags));
    }
}

/// Port access where ports are memory (AArch64, K207): the host
/// bridge's I/O window, its pages for the ports this process was
/// allowed mapped by `ioports_enable` - port `p` at `PORTS + p`. A port
/// on a page not mapped faults, and the kernel ends the process, as an
/// `in` of a port not allowed does on a PC. The same functions as the
/// PC's, so a driver is written once.
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
pub mod port {
    use core::sync::atomic::{AtomicU64, Ordering};

    /// Where port 0 would be (`ioports_enable`'s answer); 0 before.
    pub(crate) static PORTS: AtomicU64 = AtomicU64::new(0);

    fn at<T>(port: u16) -> *mut T {
        PORTS.load(Ordering::Acquire).wrapping_add(u64::from(port)) as *mut T
    }

    /// # Safety
    /// The port must be enabled, and reading it must be harmless to the
    /// device (some registers change state when read).
    pub unsafe fn in8(port: u16) -> u8 {
        // SAFETY: the caller's promise: the port's page is mapped, as
        // the device's memory (uncached); volatile, as any register.
        unsafe { at::<u8>(port).read_volatile() }
    }

    /// # Safety
    /// The port must be enabled, and the value right for the device.
    pub unsafe fn out8(port: u16, value: u8) {
        // SAFETY: as for `in8`.
        unsafe { at::<u8>(port).write_volatile(value) }
    }

    /// # Safety
    /// As for `in8`; `port` a multiple of 2.
    pub unsafe fn in16(port: u16) -> u16 {
        // SAFETY: as for `in8`.
        unsafe { at::<u16>(port).read_volatile() }
    }

    /// # Safety
    /// As for `out8`; `port` a multiple of 2.
    pub unsafe fn out16(port: u16, value: u16) {
        // SAFETY: as for `in8`.
        unsafe { at::<u16>(port).write_volatile(value) }
    }

    /// # Safety
    /// As for `in8`; `port` a multiple of 4.
    pub unsafe fn in32(port: u16) -> u32 {
        // SAFETY: as for `in8`.
        unsafe { at::<u32>(port).read_volatile() }
    }

    /// # Safety
    /// As for `out8`; `port` a multiple of 4.
    pub unsafe fn out32(port: u16, value: u32) {
        // SAFETY: as for `in8`.
        unsafe { at::<u32>(port).write_volatile(value) }
    }
}

/// Starts the program `name` with `handles` - (handle, rights) pairs -
/// as its startup handles. They leave this process. Returns a handle to
/// the new process.
pub fn spawn(launcher: Handle, name: &str, handles: &[(Handle, u32)], argument: u64) -> Result<Handle, Error> {
    spawn_from(launcher, None, name, handles, argument, false)
}

/// Starts a program from an ELF file in the memory object `image` -
/// one read from the disk, say. `name` is what the process is called.
/// The image stays with the caller; `handles` leave, as for `spawn`.
pub fn spawn_image(
    launcher: Handle,
    image: Handle,
    name: &str,
    handles: &[(Handle, u32)],
    argument: u64,
) -> Result<Handle, Error> {
    spawn_from(launcher, Some(image), name, handles, argument, false)
}

/// `spawn` (no image) or `spawn_image`; `stopped`: the program is
/// started stopped before its first instruction, for whoever holds the
/// handle returned to debug (abi::SPAWN_STOPPED, debug::reason::ENTRY).
pub fn spawn_from(
    launcher: Handle,
    image: Option<Handle>,
    name: &str,
    handles: &[(Handle, u32)],
    argument: u64,
    stopped: bool,
) -> Result<Handle, Error> {
    spawn_with(launcher, image, name, handles, argument, if stopped { abi::SPAWN_STOPPED } else { 0 })
}

/// `spawn`, of a system process (abi::SPAWN_SYSTEM, K45): never stopped
/// by job control. Only a system process may (AccessDenied otherwise):
/// keeper for init, init for its services.
pub fn spawn_system(launcher: Handle, name: &str, handles: &[(Handle, u32)], argument: u64) -> Result<Handle, Error> {
    spawn_with(launcher, None, name, handles, argument, abi::SPAWN_SYSTEM)
}

/// `spawn_from` with the count's flags (abi::SPAWN_STOPPED, SPAWN_SYSTEM).
pub fn spawn_with(launcher: Handle, image: Option<Handle>, name: &str, handles: &[(Handle, u32)], argument: u64, flags: u64) -> Result<Handle, Error> {
    let mut pairs = [0u64; 2 * abi::SPAWN_HANDLES_MAX as usize];
    if handles.len() > abi::SPAWN_HANDLES_MAX as usize {
        return Err(Error::InvalidArgument);
    }
    for (n, &(handle, rights)) in handles.iter().enumerate() {
        pairs[2 * n] = handle;
        pairs[2 * n + 1] = u64::from(rights);
    }
    let count = handles.len() as u64 | (flags & (abi::SPAWN_STOPPED | abi::SPAWN_SYSTEM));
    match image {
        None => abi::decode(syscall6(call::PROCESS_SPAWN, launcher, name.as_ptr() as u64, name.len() as u64, pairs.as_ptr() as u64, count, argument)),
        Some(image) => {
            let request: [u64; abi::SPAWN_REQUEST_WORDS] = [name.as_ptr() as u64, name.len() as u64, pairs.as_ptr() as u64, count, argument];
            abi::decode(syscall(call::PROCESS_SPAWN_IMAGE, launcher, image, request.as_ptr() as u64))
        }
    }
}

/// This process's ticket for an exec (J57, PROCESS_PREPARE with no
/// arguments): a handle that names it to init, sent with its request.
pub fn exec_ticket() -> Result<Handle, Error> {
    abi::decode(syscall(call::PROCESS_PREPARE, 0, 0, 0))
}

/// init's half of an exec (J57): prepares the next self of the process
/// `ticket` names, from `image` (0: the built-in program `name`), as
/// `spawn_image` starts a program - `handles` leave, the image and the
/// ticket stay. A handle to the prepared process, for the asker.
pub fn prepare_exec(launcher: Handle, image: Handle, name: &str, handles: &[(Handle, u32)], argument: u64, ticket: Handle) -> Result<Handle, Error> {
    let mut pairs = [0u64; 2 * abi::SPAWN_HANDLES_MAX as usize];
    if handles.len() > abi::SPAWN_HANDLES_MAX as usize {
        return Err(Error::InvalidArgument);
    }
    for (n, &(handle, rights)) in handles.iter().enumerate() {
        pairs[2 * n] = handle;
        pairs[2 * n + 1] = u64::from(rights);
    }
    let request: [u64; abi::EXEC_REQUEST_WORDS] =
        [name.as_ptr() as u64, name.len() as u64, pairs.as_ptr() as u64, handles.len() as u64, argument, ticket];
    abi::decode(syscall(call::PROCESS_PREPARE, launcher, image, request.as_ptr() as u64))
}

/// Becomes the prepared process (J57, PROCESS_EXEC): returns only if
/// refused, the prepared process given up - `prepared` is gone either
/// way. `blocked` is the signal mask the new program starts with, `kept`
/// the signals the caller's library kept pending itself.
pub fn process_exec(prepared: Handle, blocked: u64, kept: u64) -> Error {
    match abi::decode(syscall(call::PROCESS_EXEC, prepared, blocked, kept)) {
        Ok(_) => Error::InvalidArgument, // never: success does not return
        Err(error) => error,
    }
}

/// Waits until any of `handles` is ready (a channel to receive from, a
/// process that ended, a pending interrupt); returns its index.
pub fn object_wait(handles: &[Handle]) -> Result<usize, Error> {
    restarting(|| syscall(call::OBJECT_WAIT, handles.as_ptr() as u64, handles.len() as u64, 0)).map(|i| i as usize)
}

/// One wait, not restarted when interrupted: Interrupted comes back
/// (a caught signal, THREAD_INTERRUPT). Until one of `handles` is ready
/// (Some), or the tick count reaches `deadline` (None). For `stop`, whose
/// SIGTERM must end a driver's wait for its next request.
pub fn object_wait_once(handles: &[Handle], deadline: Option<u64>) -> Result<Option<usize>, Error> {
    let answer = match deadline {
        None => syscall(call::OBJECT_WAIT, handles.as_ptr() as u64, handles.len() as u64, 0),
        Some(deadline) => syscall(call::OBJECT_WAIT_UNTIL, handles.as_ptr() as u64, handles.len() as u64, deadline),
    };
    match abi::decode(answer) {
        Ok(index) => Ok(Some(index as usize)),
        Err(Error::TimedOut) => Ok(None),
        Err(error) => Err(error),
    }
}

/// As `object_wait`, but only until the tick count reaches `deadline`:
/// None if nothing was ready by then.
pub fn object_wait_until(handles: &[Handle], deadline: u64) -> Result<Option<usize>, Error> {
    match restarting(|| syscall(call::OBJECT_WAIT_UNTIL, handles.as_ptr() as u64, handles.len() as u64, deadline)) {
        Ok(index) => Ok(Some(index as usize)),
        Err(Error::TimedOut) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Waits until any entry is ready, for what it says (K64): each is a
/// handle and one of `abi::wait`'s - READY, as `object_wait`, or WRITABLE,
/// a channel a send would not find full. Until the tick count reaches
/// `deadline`, if there is one: None if nothing was ready by then.
pub fn object_wait_for(entries: &[[Handle; 2]], deadline: Option<u64>) -> Result<Option<usize>, Error> {
    let deadline = deadline.unwrap_or(abi::wait::FOREVER);
    match restarting(|| syscall(call::OBJECT_WAIT_FOR, entries.as_ptr() as u64, entries.len() as u64, deadline)) {
        Ok(index) => Ok(Some(index as usize)),
        Err(Error::TimedOut) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Waits until a send on `channel` would not find its queue full (room,
/// or a closed peer), until `deadline` if there is one: false if it
/// did not come by then (K64).
pub fn wait_writable(channel: Handle, deadline: Option<u64>) -> Result<bool, Error> {
    object_wait_for(&[[channel, abi::wait::WRITABLE]], deadline).map(|ready| ready.is_some())
}

/// A port (K?-port): one wait for any number of channels, which costs
/// as many as are ready, not as many as are bound.
pub fn port_create() -> Result<Handle, Error> {
    abi::decode(syscall(call::PORT_CREATE, 0, 0, 0))
}

/// The port hands out `key` when `channel` is ready for `what`
/// (`abi::wait::READY` or `WRITABLE`). Once handed out, a key sleeps
/// until bound again: call this again to hear of it again.
pub fn port_bind(port: Handle, channel: Handle, key: u64, what: u64) -> Result<(), Error> {
    abi::decode(syscall5(call::PORT_BIND, port, channel, key, what, 0)).map(|_| ())
}

/// The port forgets `key`.
pub fn port_unbind(port: Handle, key: u64) -> Result<(), Error> {
    abi::decode(syscall5(call::PORT_BIND, port, 0, key, abi::port::UNBIND, 0)).map(|_| ())
}

/// Waits until a bound key is ready; writes the ready keys into `keys`
/// and returns how many, each now asleep until bound again. None if
/// `deadline` passed first.
pub fn port_wait(port: Handle, keys: &mut [u64], deadline: Option<u64>) -> Result<Option<usize>, Error> {
    loop {
        match port_wait_once(port, keys, deadline) {
            Err(Error::Interrupted) => continue,
            other => return other,
        }
    }
}

/// `port_wait`, once: Err(Interrupted) if a signal or THREAD_INTERRUPT
/// ended the wait (`stop::port_wait` looks then whether it was SIGTERM).
pub fn port_wait_once(port: Handle, keys: &mut [u64], deadline: Option<u64>) -> Result<Option<usize>, Error> {
    let deadline = deadline.unwrap_or(abi::wait::FOREVER);
    match abi::decode(syscall5(call::PORT_WAIT, port, keys.as_mut_ptr() as u64, keys.len() as u64, deadline, 0)) {
        Ok(count) => Ok(Some(count as usize)),
        Err(Error::TimedOut) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Sends a request on `channel` and waits for the next message at the
/// same end, its reply, in one call (K61): as `send`, then `receive`.
/// Until `deadline`, if there is one (TimedOut, the request sent).
///
/// A call whose request, answer buffer and their handles would all fit in
/// registers - no handles either way, at most `abi::regs::MAX` bytes each,
/// no deadline - goes in registers (`call_regs`, K251): the same answers,
/// no memory copied. A kernel without them: as before.
pub fn call(
    channel: Handle,
    request: &[u8],
    handles: &[Handle],
    reply: &mut [u8],
    reply_handles: &mut [Handle],
    deadline: Option<u64>,
) -> Result<(usize, usize), Error> {
    let fits = abi::regs::MAX as usize;
    if handles.is_empty() && reply_handles.is_empty() && request.len() <= fits && reply.len() <= fits && deadline.is_none() && regs_known() {
        match call_regs(channel, request, reply) {
            Ok(length) => return Ok((length, 0)),
            Err(CallReplyError { error: Error::UnknownCall, sent: false }) => no_regs(),
            // An answer with handles, or longer than `reply`: refused as
            // channel_call refuses it, left for a receive.
            Err(CallReplyError { error, .. }) => return Err(error),
        }
    }
    call_in_memory(channel, request, handles, reply, reply_handles, deadline)
}

/// Register messages (K251) answered by this kernel: false once one
/// said UnknownCall (a kernel before them, or a CPU whose code does not
/// yet return them), and never asked again.
static REGS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

fn regs_known() -> bool {
    REGS.load(Ordering::Relaxed)
}

fn no_regs() {
    REGS.store(false, Ordering::Relaxed);
}

/// `call` always through memory (channel_call's request words), as before
/// K251's register messages: for a measurement of both ways.
pub fn call_in_memory(
    channel: Handle,
    request: &[u8],
    handles: &[Handle],
    reply: &mut [u8],
    reply_handles: &mut [Handle],
    deadline: Option<u64>,
) -> Result<(usize, usize), Error> {
    let words: [u64; abi::CALL_REQUEST_WORDS] = [
        request.as_ptr() as u64,
        request.len() as u64,
        handles.as_ptr() as u64,
        handles.len() as u64,
        reply.as_mut_ptr() as u64,
        reply.len() as u64,
        reply_handles.as_mut_ptr() as u64,
        reply_handles.len() as u64,
        deadline.unwrap_or(abi::wait::FOREVER),
    ];
    let packed = abi::decode(syscall(call::CHANNEL_CALL, channel, words.as_ptr() as u64, 0))?;
    Ok(((packed & 0xffff_ffff) as usize, (packed >> 32) as usize))
}

/// What a `call_reply` that failed had done: whether its request was
/// sent (its handles then moved with it, and the answer still to come
/// at the reply end) - so that a caller neither sends it again nor
/// closes handles it no longer holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallReplyError {
    pub error: Error,
    pub sent: bool,
}

/// Sends a request on `channel` and waits for the next message at
/// `reply_end`, in one call (CHANNEL_CALL_REPLY, call-reply-1): as
/// `send`, then `receive` at another end - for a server many share a
/// channel to, the request carrying the far end of `reply_end`'s
/// channel. The server is woken onto this CPU, and the answer back
/// (K192, K199). Until `deadline`, if there is one. Not restarted after
/// a signal: an error with `sent` says to wait with `receive` instead.
pub fn call_reply(
    channel: Handle,
    request: &[u8],
    handles: &[Handle],
    reply_end: Handle,
    reply: &mut [u8],
    reply_handles: &mut [Handle],
    deadline: Option<u64>,
) -> Result<(usize, usize), CallReplyError> {
    let mut words: [u64; abi::CALL_REPLY_REQUEST_WORDS] = [
        request.as_ptr() as u64,
        request.len() as u64,
        handles.as_ptr() as u64,
        handles.len() as u64,
        reply.as_mut_ptr() as u64,
        reply.len() as u64,
        reply_handles.as_mut_ptr() as u64,
        reply_handles.len() as u64,
        deadline.unwrap_or(abi::wait::FOREVER),
        0,
    ];
    let made = syscall(call::CHANNEL_CALL_REPLY, channel, words.as_mut_ptr() as u64, reply_end);
    // The kernel wrote the last word; read it as memory it changed.
    // SAFETY: a live local array, in bounds.
    let sent = unsafe { core::ptr::read_volatile(&words[abi::CALL_REQUEST_WORDS]) } == 1;
    match abi::decode(made) {
        Ok(packed) => Ok(((packed & 0xffff_ffff) as usize, (packed >> 32) as usize)),
        Err(error) => Err(CallReplyError { error, sent }),
    }
}

/// A server's answer and its wait for the next request in one call
/// (CHANNEL_REPLY_RECEIVE, K251, seL4's ReplyRecv): sends `answer` and
/// `answer_handles` on `reply_end`, then waits for the next message at
/// `channel` - as `send`, then `receive`, one entry into the kernel
/// fewer. A `reply_end` of 0 answers nothing (a server's first wait).
/// Until `deadline`, if there is one. An error with `sent` false is the
/// answer's own (its handles still this program's, nothing received);
/// with `sent` true it is the receive's. A signal during the wait with
/// no deadline waits again, as `receive` does.
pub fn reply_receive(
    channel: Handle,
    reply_end: Handle,
    answer: &[u8],
    answer_handles: &[Handle],
    buffer: &mut [u8],
    handles: &mut [Handle],
    deadline: Option<u64>,
) -> Result<(usize, usize), CallReplyError> {
    let mut words: [u64; abi::REPLY_RECEIVE_REQUEST_WORDS] = [
        answer.as_ptr() as u64,
        answer.len() as u64,
        answer_handles.as_ptr() as u64,
        answer_handles.len() as u64,
        buffer.as_mut_ptr() as u64,
        buffer.len() as u64,
        handles.as_mut_ptr() as u64,
        handles.len() as u64,
        deadline.unwrap_or(abi::wait::FOREVER),
        // Sent, unless the kernel says otherwise.
        1,
    ];
    let made = syscall(call::CHANNEL_REPLY_RECEIVE, channel, words.as_mut_ptr() as u64, reply_end);
    // The kernel may have written the last word; read it as memory it
    // changed. SAFETY: a live local array, in bounds.
    let sent = unsafe { core::ptr::read_volatile(&words[abi::CALL_REQUEST_WORDS]) } == 1;
    match abi::decode(made) {
        Ok(packed) => Ok(((packed & 0xffff_ffff) as usize, (packed >> 32) as usize)),
        // The answer went; only the wait was cut short: wait again.
        Err(Error::Interrupted) if sent && deadline.is_none() => receive(channel, buffer, handles).map_err(|error| CallReplyError { error, sent }),
        Err(error) => Err(CallReplyError { error, sent }),
    }
}

/// A request of at most `abi::regs::MAX` bytes sent on `channel` and the
/// answer waited for at the same end, both in registers
/// (CHANNEL_CALL_REGS, K251): no memory of this program's read or
/// written by the kernel. The answer's length; its bytes in `reply` (as
/// many as fit). Errors as `call_reply`'s, `sent` saying whether the
/// request went: BufferTooSmall with it, an answer longer than
/// `abi::regs::MAX` or with handles, left for a `receive`; UnknownCall
/// without it, a kernel with no register messages (nothing done);
/// Interrupted with it, a signal during the wait (the answer still
/// comes). A request too long: InvalidArgument, not sent.
pub fn call_regs(channel: Handle, request: &[u8], reply: &mut [u8]) -> Result<usize, CallReplyError> {
    if request.len() as u64 > abi::regs::MAX {
        return Err(CallReplyError { error: Error::InvalidArgument, sent: false });
    }
    let words = abi::regs::pack(request);
    files::before_wait();
    let (made, out) = syscall6_regs(call::CHANNEL_CALL_REGS, [channel, request.len() as u64, words[0], words[1], words[2], words[3]]);
    // An old kernel left the registers as they were: `out[0]` is then
    // the request's length, never SENT's 1 unless it was 1 byte long -
    // so UnknownCall is read as not sent whatever it says.
    let sent = out[0] == abi::regs::SENT;
    match abi::decode(made) {
        Ok(length) => {
            abi::regs::unpack(&[out[1], out[2], out[3], out[4]], length, reply);
            Ok(length as usize)
        }
        Err(Error::UnknownCall) => Err(CallReplyError { error: Error::UnknownCall, sent: false }),
        Err(error) => Err(CallReplyError { error, sent }),
    }
}

/// What `reply_receive_regs` received: a request in registers, or one
/// it could not take there (too long, or with handles) - waiting at the
/// end for a `receive` with room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegsReceived {
    /// The request's length; its bytes in the buffer given.
    Request(usize),
    /// BufferTooSmall: a bigger request, still at the end.
    TooBig,
}

/// A server's answer of at most `abi::regs::MAX` bytes sent on `channel`
/// (None: no answer, a server's first wait), then its wait for the next
/// request at the same end, both in registers
/// (CHANNEL_REPLY_RECEIVE_REGS, K251): `reply_receive` for a server
/// answering channel_call on the end it receives at, with no memory
/// copied. The request's bytes go into `buffer`. Errors as
/// `reply_receive`'s (`sent` false: the answer's own, or UnknownCall - a
/// kernel without register messages, nothing done). A signal during the
/// wait waits again, with no answer to send.
pub fn reply_receive_regs(channel: Handle, answer: Option<&[u8]>, buffer: &mut [u8]) -> Result<RegsReceived, CallReplyError> {
    let mut answer = answer;
    loop {
        let (length, words) = match answer {
            Some(bytes) if bytes.len() as u64 > abi::regs::MAX => return Err(CallReplyError { error: Error::InvalidArgument, sent: false }),
            Some(bytes) => (bytes.len() as u64, abi::regs::pack(bytes)),
            None => (abi::regs::NO_ANSWER, [0; abi::regs::WORDS]),
        };
        files::before_wait();
        let (made, out) = syscall6_regs(call::CHANNEL_REPLY_RECEIVE_REGS, [channel, length, words[0], words[1], words[2], words[3]]);
        let sent = out[0] == abi::regs::SENT;
        match abi::decode(made) {
            Ok(got) => {
                abi::regs::unpack(&[out[1], out[2], out[3], out[4]], got, buffer);
                return Ok(RegsReceived::Request(got as usize));
            }
            Err(Error::BufferTooSmall) if sent => return Ok(RegsReceived::TooBig),
            Err(Error::UnknownCall) => return Err(CallReplyError { error: Error::UnknownCall, sent: false }),
            // The answer went; only the wait was cut short: wait again.
            Err(Error::Interrupted) if sent => answer = None,
            Err(error) => return Err(CallReplyError { error, sent }),
        }
    }
}

/// What `port_reply_receive` was handed: a port key, and the message it
/// took from the key's channel - its length and handle count, as
/// `receive` returns them - or None: the key alone, as `port_wait` hands
/// it out (the program receives on its channel itself).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortReceived {
    pub key: u64,
    pub message: Option<(usize, usize)>,
}

/// `reply_receive` for a server that waits on a port (PORT_REPLY_RECEIVE,
/// K251, k251-port-1): sends `answer` and `answer_handles` on `reply_end`
/// (0: no answer), arms `rearm`'s key again if there is one (as
/// `port_bind` of it once more), waits on `port` for one ready key until
/// `deadline`, and takes that key's message into `buffer` and `handles`
/// when the key was bound READY with a handle this program still holds
/// for that channel. As `send`, `port_bind`, `port_wait` and `receive`,
/// in one entry into the kernel. Errors as `reply_receive`'s: `sent`
/// false, the answer's own (or UnknownCall: a kernel without the call,
/// nothing done); true, after it went - an arming refused (NotFound: the
/// key gone, or bound by a handle this program no longer holds for that
/// channel) or the wait's own. A signal during a wait with no deadline
/// waits again, as `port_wait` does, without the answer and the arming
/// already made.
#[allow(clippy::too_many_arguments)]
pub fn port_reply_receive(
    port: Handle,
    reply_end: Handle,
    answer: &[u8],
    answer_handles: &[Handle],
    rearm: Option<u64>,
    buffer: &mut [u8],
    handles: &mut [Handle],
    deadline: Option<u64>,
) -> Result<PortReceived, CallReplyError> {
    use abi::port_request as word;
    let (mut reply_end, mut rearm) = (reply_end, rearm);
    loop {
        let mut words = [0u64; abi::PORT_REPLY_RECEIVE_REQUEST_WORDS];
        words[word::ANSWER..word::ANSWER + 4].copy_from_slice(&[answer.as_ptr() as u64, answer.len() as u64, answer_handles.as_ptr() as u64, answer_handles.len() as u64]);
        words[word::RECEIVE..word::RECEIVE + 4].copy_from_slice(&[buffer.as_mut_ptr() as u64, buffer.len() as u64, handles.as_mut_ptr() as u64, handles.len() as u64]);
        words[word::DEADLINE] = deadline.unwrap_or(abi::wait::FOREVER);
        // Sent, unless the kernel says otherwise.
        words[word::SENT] = 1;
        words[word::KEY] = rearm.unwrap_or(0);
        words[word::FLAGS] = if rearm.is_some() { word::REARM } else { 0 };
        let made = syscall(call::PORT_REPLY_RECEIVE, port, words.as_mut_ptr() as u64, reply_end);
        // The kernel may have written these words; read them as memory
        // it changed. SAFETY: a live local array, in bounds.
        let [sent, key, flags] = [word::SENT, word::KEY, word::FLAGS].map(|n| unsafe { core::ptr::read_volatile(&words[n]) });
        let sent = reply_end == 0 || sent == 1;
        match abi::decode(made) {
            Ok(packed) if flags == word::TAKEN => {
                return Ok(PortReceived { key, message: Some(((packed & 0xffff_ffff) as usize, (packed >> 32) as usize)) });
            }
            Ok(_) => return Ok(PortReceived { key, message: None }),
            // A kernel without the call ran none of it: the answer is
            // still the program's to send.
            Err(Error::UnknownCall) => return Err(CallReplyError { error: Error::UnknownCall, sent: reply_end == 0 }),
            // The answer went and the key was armed; only the wait was
            // cut short: wait again, with neither.
            Err(Error::Interrupted) if sent && deadline.is_none() => {
                reply_end = 0;
                rearm = None;
            }
            Err(error) => return Err(CallReplyError { error, sent }),
        }
    }
}

/// As `object_wait_until` (or `object_wait`, with no deadline), but a
/// signal that runs a handler ends the wait: `Err(Interrupted)`, after
/// the handler ran. For the calls POSIX says fail with EINTR whatever
/// SA_RESTART says - poll and select among them.
pub fn object_wait_or_signal(handles: &[Handle], deadline: Option<u64>) -> Result<Option<usize>, Error> {
    let made = match deadline {
        Some(deadline) => syscall(call::OBJECT_WAIT_UNTIL, handles.as_ptr() as u64, handles.len() as u64, deadline),
        None => syscall(call::OBJECT_WAIT, handles.as_ptr() as u64, handles.len() as u64, 0),
    };
    match abi::decode(made) {
        Ok(index) => Ok(Some(index as usize)),
        Err(Error::TimedOut) => Ok(None),
        Err(error) => Err(error),
    }
}

/// As `object_wait_for` (K64: each entry a handle and what to wait for),
/// but a signal's handler ends the wait (Interrupted) instead of being
/// waited through: for poll and select (libc, K49).
pub fn object_wait_for_or_signal(entries: &[[Handle; 2]], deadline: Option<u64>) -> Result<Option<usize>, Error> {
    let deadline = deadline.unwrap_or(abi::wait::FOREVER);
    match abi::decode(syscall(call::OBJECT_WAIT_FOR, entries.as_ptr() as u64, entries.len() as u64, deadline)) {
        Ok(index) => Ok(Some(index as usize)),
        Err(Error::TimedOut) => Ok(None),
        Err(error) => Err(error),
    }
}

/// `object_wait_for_or_signal`, the deadline in nanoseconds of the
/// monotonic clock (`monotonic_ns`) rather than a tick: exact to the
/// one-shot timer (K191). None waits for ever.
pub fn object_wait_for_or_signal_ns(entries: &[[Handle; 2]], deadline: Option<u64>) -> Result<Option<usize>, Error> {
    // 0 is "no deadline" to the kernel; a deadline of 0 has passed.
    let deadline = deadline.map_or(0, |at| at.max(1));
    match abi::decode(syscall(call::OBJECT_WAIT_FOR_NS, entries.as_ptr() as u64, entries.len() as u64, deadline)) {
        Ok(index) => Ok(Some(index as usize)),
        Err(Error::TimedOut) => Ok(None),
        Err(error) => Err(error),
    }
}

/// `object_wait_for_or_signal_ns`, unless the u32 at `word` no longer
/// holds `expected` as the call begins: then `Err(Changed)` at once
/// (OBJECT_WAIT_UNLESS, wait-unless-1). For ppoll and pselect, `word`
/// being the thread's own count of signal handlers run: one run between
/// the caller's look and this call is not waited through. `word` must be
/// 4-aligned and readable.
pub fn object_wait_unless_ns(entries: &[[Handle; 2]], deadline: Option<u64>, word: *const u32, expected: u32) -> Result<Option<usize>, Error> {
    let deadline = deadline.map_or(0, |at| at.max(1));
    let mut request = [0u64; abi::wait_unless::WORDS];
    request[abi::wait_unless::DEADLINE] = deadline;
    request[abi::wait_unless::WORD] = word as u64;
    request[abi::wait_unless::EXPECTED] = u64::from(expected);
    match abi::decode(syscall(call::OBJECT_WAIT_UNLESS, entries.as_ptr() as u64, entries.len() as u64, request.as_ptr() as u64)) {
        Ok(index) => Ok(Some(index as usize)),
        Err(Error::TimedOut) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Which of `handles` is ready right now, if any - without waiting.
pub fn poll(handles: &[Handle]) -> Result<Option<usize>, Error> {
    object_wait_until(handles, 0)
}

pub fn system_info(system: Handle) -> Result<abi::SystemInfo, Error> {
    let mut words = [0u64; abi::SystemInfo::WORDS];
    abi::decode(syscall(call::SYSTEM_INFO, system, words.as_mut_ptr() as u64, 0))?;
    Ok(abi::SystemInfo::from_words(words))
}

/// SYSTEM_INFO's longer reply (K282 step 2): the SystemInfo, and the
/// time each CPU spent in interrupt handlers since the boot, in
/// nanoseconds - up to `cpus` of them, with how many CPUs there are.
/// None for the second part from a kernel without it.
pub fn system_info_with_irq(system: Handle, cpus: usize) -> Result<(abi::SystemInfo, Option<(u64, alloc::vec::Vec<u64>)>), Error> {
    let mut words = alloc::vec![0u64; abi::SystemInfo::words_with_irq(cpus)];
    words[0] = abi::SystemInfo::IRQ_ASK | (cpus as u64 & 0xFFFF_FFFF);
    let said = abi::decode(syscall(call::SYSTEM_INFO, system, words.as_mut_ptr() as u64, 0))?;
    let mut first = [0u64; abi::SystemInfo::WORDS];
    first.copy_from_slice(&words[..abi::SystemInfo::WORDS]);
    let irq = abi::SystemInfo::irq_from_words(&words, said).map(|(there, per_cpu)| (there, per_cpu.to_vec()));
    Ok((abi::SystemInfo::from_words(first), irq))
}

/// What `system_info_with_irq` gives, and the time by kind too, from the
/// one sample (irq-time-3): each kind's nanoseconds since the boot,
/// summed over the CPUs, in `abi::irq_source::NAMES`' order. None for
/// that part from a kernel without it.
pub type IrqSample = (abi::SystemInfo, Option<(u64, alloc::vec::Vec<u64>)>, Option<alloc::vec::Vec<u64>>);

/// SYSTEM_INFO's reply with `IRQ_SOURCES_ASK` (irq-time-3, K282 step 3):
/// `system_info_with_irq`'s, and the time by kind after it.
pub fn system_info_with_irq_sources(system: Handle, cpus: usize) -> Result<IrqSample, Error> {
    let mut words = alloc::vec![0u64; abi::SystemInfo::words_with_irq_sources(cpus)];
    words[0] = abi::SystemInfo::IRQ_SOURCES_ASK | (cpus as u64 & 0xFFFF_FFFF);
    let said = abi::decode(syscall(call::SYSTEM_INFO, system, words.as_mut_ptr() as u64, 0))?;
    let mut first = [0u64; abi::SystemInfo::WORDS];
    first.copy_from_slice(&words[..abi::SystemInfo::WORDS]);
    let irq = abi::SystemInfo::irq_from_words(&words, said).map(|(there, per_cpu)| (there, per_cpu.to_vec()));
    let kinds = abi::SystemInfo::irq_sources_from_words(&words, said).map(<[u64]>::to_vec);
    Ok((abi::SystemInfo::from_words(first), irq, kinds))
}

/// The CPU's temperature (K243): the header (abi::thermal), and each
/// CPU's reading in °C (0: none) - up to 64 of them.
pub fn thermal_info(system: Handle) -> Result<([u64; abi::thermal::HEADER_WORDS], alloc::vec::Vec<u64>), Error> {
    const CPUS: usize = 64;
    let mut words = [0u64; abi::thermal::HEADER_WORDS + CPUS];
    let count = abi::decode(syscall(call::THERMAL_INFO, system, words.as_mut_ptr() as u64, CPUS as u64))? as usize;
    let mut header = [0u64; abi::thermal::HEADER_WORDS];
    header.copy_from_slice(&words[..abi::thermal::HEADER_WORDS]);
    Ok((header, words[abi::thermal::HEADER_WORDS..abi::thermal::HEADER_WORDS + count.min(CPUS)].to_vec()))
}

/// What the CPU's energy counters came to, and the power profile
/// (K247, K246): abi::energy's words. `profile`: one to set first
/// (abi::energy::PROFILE_*), or abi::energy::KEEP.
pub fn energy_info(system: Handle, profile: u64) -> Result<[u64; abi::energy::WORDS], Error> {
    let mut words = [0u64; abi::energy::WORDS];
    abi::decode(syscall(call::ENERGY_INFO, system, words.as_mut_ptr() as u64, profile))?;
    Ok(words)
}

/// ENERGY_INFO's longer reply (idle-stats-1): the WORDS words, then the
/// idle states' counters for up to `cpus` CPUs (abi::energy::IDLE_*);
/// only the WORDS words from a kernel without them.
pub fn energy_info_with_idle(system: Handle, cpus: usize) -> Result<alloc::vec::Vec<u64>, Error> {
    let mut words = alloc::vec![0u64; abi::energy::words_with_idle(cpus)];
    words[0] = abi::energy::IDLE_ASK | (cpus as u64 & 0xFFFF_FFFF);
    let n = abi::decode(syscall(call::ENERGY_INFO, system, words.as_mut_ptr() as u64, abi::energy::KEEP))?;
    words.truncate((n as usize).min(words.len()));
    Ok(words)
}

/// ENERGY_INFO's longest reply (K247, small-power-1): as
/// `energy_info_with_idle`, then the time at each CPU speed and each
/// device's time in its D-states (abi::energy::SPEEDS_*, DEVICES_*);
/// a kernel without them stops after the idle part.
pub fn energy_info_with_more(system: Handle, cpus: usize) -> Result<alloc::vec::Vec<u64>, Error> {
    let cpus = cpus.min(abi::energy::ROOM_MASK as usize);
    let mut words = alloc::vec![0u64; abi::energy::words_with_more(cpus)];
    words[0] = abi::energy::IDLE_ASK | abi::energy::MORE | cpus as u64;
    let n = abi::decode(syscall(call::ENERGY_INFO, system, words.as_mut_ptr() as u64, abi::energy::KEEP))?;
    words.truncate((n as usize).min(words.len()));
    Ok(words)
}

/// The idle states every CPU may enter (K157, idle-states-1): `table`,
/// abi::idle's entries, on the system handle with rights::POWER (the
/// power service's "system.power"). The entries taken; InvalidArgument
/// if the kernel refused the table (its log says why).
pub fn idle_states(system: Handle, table: &[u8]) -> Result<u64, Error> {
    let count = (table.len() / abi::idle::ENTRY_BYTES) as u64;
    abi::decode(syscall5(call::IDLE_STATES, system, abi::idle::ALL_CPUS, table.as_ptr() as u64, count, 0))
}

/// CPU_POWER's GET (K157, k157-cpu-power-1): abi::cpu_power's words
/// about `cpu`, on the cpu-power handle (WrongType on any other).
pub fn cpu_power_get(handle: Handle, cpu: u64) -> Result<[u64; abi::cpu_power::WORDS], Error> {
    let mut words = [0u64; abi::cpu_power::WORDS];
    abi::decode(syscall5(call::CPU_POWER, handle, abi::cpu_power::GET, cpu, 0, words.as_mut_ptr() as u64))?;
    Ok(words)
}

/// CPU_POWER's IDLE_LIMIT: the longest exit latency an idle CPU may
/// take, in microseconds, for every CPU.
pub fn cpu_power_idle_limit(handle: Handle, us: u64) -> Result<(), Error> {
    abi::decode(syscall5(call::CPU_POWER, handle, abi::cpu_power::IDLE_LIMIT, abi::cpu_power::ALL_CPUS, us, 0)).map(|_| ())
}

/// CPU_POWER's SPEED: `value` (abi::cpu_power::speed) for `cpu`, or
/// abi::cpu_power::ALL_CPUS.
pub fn cpu_power_speed(handle: Handle, cpu: u64, value: u64) -> Result<(), Error> {
    abi::decode(syscall5(call::CPU_POWER, handle, abi::cpu_power::SPEED, cpu, value, 0)).map(|_| ())
}

/// PERF_STATES (K157, pss-2): the CPUs' speeds handed to the kernel -
/// `table` abi::perf's entries, `limit` the fastest allowed. The
/// entries taken, or abi::perf::HWP | the ratio where the CPU chooses
/// its own speed.
pub fn perf_states(system: Handle, table: &[u8], limit: u64) -> Result<u64, Error> {
    perf_states_for(system, abi::perf::ALL_CPUS, table, limit)
}

/// PERF_STATES for `domain`: abi::perf::ALL_CPUS (each CPU its own
/// speed) or abi::perf::SHARED (m7-power-1: one speed, the fastest any
/// CPU wants - a software-coordinated `_PSD`).
pub fn perf_states_for(system: Handle, domain: u64, table: &[u8], limit: u64) -> Result<u64, Error> {
    let count = (table.len() / abi::perf::ENTRY_BYTES) as u64;
    abi::decode(syscall5(call::PERF_STATES, system, domain, table.as_ptr() as u64, count, limit))
}

/// THROTTLE_STATES (K157, tstates-apply-1): the CPUs' throttling states
/// handed to the kernel - `table` abi::throttle's entries, `limit` the
/// state every CPU runs at. The entries taken.
pub fn throttle_states(system: Handle, table: &[u8], limit: u64) -> Result<u64, Error> {
    let count = (table.len() / abi::throttle::ENTRY_BYTES) as u64;
    abi::decode(syscall5(call::THROTTLE_STATES, system, table.as_ptr() as u64, count, limit, 0))
}

/// A consistent copy of memory (K245): a new memory object, in
/// kernel64::hibernate's layout - for `hibernate`.
pub fn hibernate_snapshot(system: Handle) -> Result<Handle, Error> {
    abi::decode(syscall(call::HIBERNATE_SNAPSHOT, system, 0, 0))
}

/// HIBERNATE_RESTORE (power-4): memory replaced by the image in
/// `memory`; returns only if the kernel refused it.
pub fn hibernate_restore(system: Handle, memory: Handle) -> Result<u64, Error> {
    abi::decode(syscall(call::HIBERNATE_RESTORE, system, memory, 0))
}

/// Every CPU's and thread's state, printed by the kernel to the serial
/// line and the log (K222) - for a device's driver, which proves it is
/// one with its interrupt line's handle.
pub fn kernel_dump(interrupt: Handle) -> Result<(), Error> {
    abi::decode(syscall(call::KERNEL_DUMP, interrupt, 0, 0)).map(|_| ())
}

/// The most processes one PROCESS_LIST gives (the kernel's limit).
/// stack-night-2: this was 32, and a PC's boot came to 34 processes
/// with platform-dev-1's gpio and i2chid - top, profile and trace no
/// longer saw the programs started last (the ones a user asks about).
pub const PROCESS_LIST_MAX: usize = 256;

/// Fills `out` with processes (up to PROCESS_LIST_MAX); returns how
/// many exist (maybe more).
pub fn process_list(system: Handle, out: &mut [abi::ProcessEntry]) -> Result<usize, Error> {
    const W: usize = abi::ProcessEntry::WORDS;
    let capacity = out.len().min(PROCESS_LIST_MAX);
    let mut words = alloc::vec![0u64; capacity * W];
    let total = abi::decode(syscall(call::PROCESS_LIST, system, words.as_mut_ptr() as u64, capacity as u64))?;
    for (n, entry) in out.iter_mut().take(capacity).enumerate() {
        *entry = abi::ProcessEntry::from_words(words[n * W..(n + 1) * W].try_into().unwrap());
    }
    Ok(total as usize)
}

/// CPU_STATE (K256): a CPU's state (`op` abi::cpu_state::GET, any
/// system handle; InvalidArgument past the last CPU), or a CPU taken
/// offline (OFF) or brought back (ON), which needs the system handle
/// with rights::POWER.
pub fn cpu_state(system: Handle, op: u64, cpu: u64) -> Result<u64, Error> {
    abi::decode(syscall(call::CPU_STATE, system, op, cpu))
}

/// Waits until one of `processes` ends: returns its index and exit code.
pub fn wait_any(processes: &[Handle]) -> Result<(usize, i64), Error> {
    let mut code = 0i64;
    let index = restarting(|| syscall(call::PROCESS_WAIT, processes.as_ptr() as u64, processes.len() as u64, &raw mut code as u64))?;
    Ok((index as usize, code))
}

/// `wait_any`, also told when one of `processes` is stopped by a
/// signal or continued (K45, job control), as `options` asks:
/// abi::wait_events::STOPPED, CONTINUED, or both. Each stop and continue
/// is told once. The shell's `fg` and `bg`: wait with STOPPED, and a
/// job that stops goes to the background; SIGCONT (signal_send) to
/// continue it.
pub fn wait_events(processes: &[Handle], options: u64) -> Result<(usize, abi::wait_events::Event), Error> {
    let mut out = [0u64; abi::wait_events::OUT_WORDS];
    let index = restarting(|| {
        syscall5(call::PROCESS_WAIT_EVENTS, processes.as_ptr() as u64, processes.len() as u64, out.as_mut_ptr() as u64, options, 0)
    })?;
    let event = abi::wait_events::Event::from_words(out).ok_or(Error::InvalidArgument)?;
    Ok((index as usize, event))
}

/// `wait_events` that never waits (abi::wait_events::NOHANG, POSIX's
/// WNOHANG - a shell's SIGCHLD handler, or a shell that saw a job ready
/// in `object_wait_for` with abi::wait::JOB): None if none of
/// `processes` has ended or has news that `options` asks for.
pub fn wait_events_now(processes: &[Handle], options: u64) -> Result<Option<(usize, abi::wait_events::Event)>, Error> {
    match wait_events(processes, options | abi::wait_events::NOHANG) {
        Ok(told) => Ok(Some(told)),
        Err(Error::TimedOut) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The debugger's call (K142, abi::debug): `op` on `process`, a handle
/// with DEBUG - which only whoever started it holds.
pub fn process_debug(process: Handle, op: u64, a: u64, b: u64, c: u64) -> Result<u64, Error> {
    abi::decode(syscall5(call::PROCESS_DEBUG, process, op, a, b, c))
}

/// Asks the kernel to end `process` (the handle needs the KILL right).
/// It ends soon, not at once: wait for it, as for any other. Its exit
/// code will be abi::STOPPED. A process stopped by job control (K45)
/// ends too: a kill always lets it go.
pub fn kill(process: Handle) -> Result<(), Error> {
    abi::decode(syscall(call::PROCESS_KILL, process, 0, 0)).map(|_| ())
}

/// A lifeline of `process` (PROCESS_LIFELINE, K300), which needs KILL:
/// the process is ended when the lifeline is closed - by this program,
/// or with the rest of its handles when it ends, crashed or killed.
/// Hold it for a helper that must not outlive this program (a renderer
/// of untrusted files). `start::start_tied` asks init for one with the
/// start, so that there is no moment in which the helper runs untied.
pub fn lifeline(process: Handle) -> Result<Handle, Error> {
    abi::decode(syscall(call::PROCESS_LIFELINE, process, 0, 0))
}

/// How this process takes signals (abi::call::SIGNAL_SETUP): libc's
/// business. A Rust program that never calls it is ended by any signal
/// not ignored by default - Ctrl+C among them.
pub fn signal_setup(entry: u64, caught: u64, ignored: u64, on_stack: u64) -> Result<(), Error> {
    abi::decode(syscall5(call::SIGNAL_SETUP, entry, caught, ignored, on_stack, 0)).map(|_| ())
}

/// SIGNAL_NOCLDSTOP (K45): with `on`, this process is sent SIGCHLD for a
/// watched child's end only, not its stops and continues - POSIX's
/// SA_NOCLDSTOP, which libc's sigaction passes on. For the whole process;
/// an exec puts the default (off) back.
pub fn signal_nocldstop(on: bool) -> Result<(), Error> {
    abi::decode(syscall(call::SIGNAL_NOCLDSTOP, on as u64, 0, 0)).map(|_| ())
}

/// Fills `buffer` with random bytes from the kernel's generator (at
/// most abi::RANDOM_MAX at a time). Never blocks.
pub fn random(buffer: &mut [u8]) -> Result<(), Error> {
    for chunk in buffer.chunks_mut(abi::RANDOM_MAX as usize) {
        abi::decode(syscall(call::RANDOM, chunk.as_mut_ptr() as u64, chunk.len() as u64, 0))?;
    }
    Ok(())
}

/// This program's ELF program headers, copied into `buffer` as far as
/// they fit; how many bytes they all take.
pub fn program_headers(buffer: &mut [u8]) -> Result<usize, Error> {
    abi::decode(syscall(call::PROGRAM_HEADERS, buffer.as_mut_ptr() as u64, buffer.len() as u64, 0)).map(|n| n as usize)
}

/// This thread's signal stack: `size` bytes from `base` (0: none).
pub fn signal_stack(base: u64, size: u64) -> Result<(), Error> {
    abi::decode(syscall(call::SIGNAL_STACK, base, size, 0)).map(|_| ())
}

/// SIGNALS_REFUSE: whether this thread refuses its process's signals
/// (a library's helper thread; abi says why).
pub fn signals_refuse(refuse: bool) -> Result<(), Error> {
    abi::decode(syscall(call::SIGNALS_REFUSE, refuse as u64, 0, 0)).map(|_| ())
}

/// THREAD_INTERRUPT (J59): thread `thread` of this process (its kernel
/// number) stops its wait - now, or its next if it waits for nothing -
/// which ends with Interrupted.
pub fn thread_interrupt(thread: u64) -> Result<(), Error> {
    abi::decode(syscall(call::THREAD_INTERRUPT, thread, 0, 0)).map(|_| ())
}

/// A scheduling context (K97): `priority` (-20 to 19, no more important
/// than this process's ceiling), and `capacity_ns` of running in each
/// `period_ns`. A handle, which may be sent to another program.
pub fn sched_context_create(priority: i64, capacity_ns: u64, period_ns: u64) -> Result<Handle, Error> {
    abi::decode(syscall(call::SCHED_CONTEXT_CREATE, abi::sched::level(priority), capacity_ns, period_ns))
}

/// A group of processes sharing one fair share (K100, sched-18): inside
/// `parent`, a group handle, or - None - beside this process, in its own
/// group. A program is put in it by starting it with the handle and
/// `abi::startup::GROUP`; the handle may be sent, as any.
pub fn sched_group_create(parent: Option<Handle>) -> Result<Handle, Error> {
    abi::decode(syscall(call::SCHED_GROUP_CREATE, parent.unwrap_or(0), 0, 0))
}

/// Sets the weight of the group `group` names (K100, k100-weight-1):
/// abi::sched::WEIGHT_MIN to WEIGHT_MAX, the default 100 - groups in one
/// parent share it in proportion to their weights. Needs WRITE on the
/// handle, which only the maker of a group inside a group it holds has.
/// Returns the weight it had.
pub fn sched_group_set_weight(group: Handle, weight: u64) -> Result<u64, Error> {
    if weight == 0 {
        return Err(Error::InvalidArgument);
    }
    abi::decode(syscall(call::SCHED_GROUP_WEIGHT, group, weight, 0))
}

/// The weight of the group `group` names (K100, k100-weight-1).
pub fn sched_group_weight(group: Handle) -> Result<u64, Error> {
    abi::decode(syscall(call::SCHED_GROUP_WEIGHT, group, 0, 0))
}

/// The calling thread runs on `context` from now on (K97): at its
/// priority, and within its budget.
pub fn sched_context_bind(context: Handle) -> Result<(), Error> {
    abi::decode(syscall(call::SCHED_CONTEXT_BIND, context, 0, 0)).map(|_| ())
}

/// The calling thread leaves its scheduling context, and gets back its
/// own priority.
pub fn sched_context_leave() -> Result<(), Error> {
    abi::decode(syscall(call::SCHED_CONTEXT_BIND, 0, 1, 0)).map(|_| ())
}

/// `signal` to this process when `process` ends.
pub fn process_notify(process: Handle, signal: u64) -> Result<(), Error> {
    process_notify_as(process, signal, 0)
}

/// `process_notify`, its news (the signal's `abi::signal::Info`) saying
/// it is of `id` - the caller's own number for the process (libc's for
/// a child, sigqueue-1) - not of the process's pid.
pub fn process_notify_as(process: Handle, signal: u64, id: u64) -> Result<(), Error> {
    abi::decode(syscall(call::PROCESS_NOTIFY, process, signal, id)).map(|_| ())
}

/// SIGALRM to this process `nanoseconds` from now, in place of any alarm
/// set before (0: none); the nanoseconds the one before had left.
pub fn alarm(nanoseconds: u64) -> Result<u64, Error> {
    abi::decode(syscall(call::ALARM, nanoseconds, 0, 0))
}

/// `alarm`, and then again every `interval` nanoseconds if that is not 0
/// (journal entry 128); the nanoseconds the one before had left.
pub fn alarm_every(nanoseconds: u64, interval: u64) -> Result<u64, Error> {
    abi::decode(syscall(call::ALARM, nanoseconds, interval, 0))
}

/// The nanoseconds this process's alarm has left, or 0: nothing changes.
pub fn alarm_left() -> u64 {
    abi::decode(syscall(call::ALARM, 0, 0, 1)).unwrap_or(0)
}

/// Sets a job's word at its terminal (K45's SIGTTOU, k45-k253-1, k45-2):
/// abi::job_terminal's BACKGROUND and TOSTOP, on the job's group of
/// processes (`group`, sched_group_create's handle, with KILL) - every
/// program in it, and every program they start, now and later. The
/// shell's, for each of its jobs; this program becomes the one whose
/// end orphans the job.
pub fn job_terminal_set(group: Handle, word: u64) -> Result<(), Error> {
    abi::decode(syscall(call::JOB_TERMINAL, group, abi::job_terminal::SET, word)).map(|_| ())
}

/// The word: this program's (`abi::signal::SELF`: its job's, and an
/// outer job's around it, together), a program's it holds with KILL, or
/// a group's own.
pub fn job_terminal_get(handle: Handle) -> Result<u64, Error> {
    abi::decode(syscall(call::JOB_TERMINAL, handle, abi::job_terminal::GET, 0))
}

/// Sends `signal` to every program of the job's group `group` (held
/// with KILL) - its programs and the programs they started, as POSIX's
/// killpg (k45-2): the shell's `fg` and `bg` continue a grandchild
/// stopped by SIGTTOU so.
pub fn job_terminal_signal(group: Handle, signal: u64) -> Result<(), Error> {
    abi::decode(syscall(call::JOB_TERMINAL, group, abi::job_terminal::SIGNAL, signal)).map(|_| ())
}

/// Makes the group `group` (this program's handle from
/// sched_group_create, with KILL) a process group of its own
/// (abi::job_terminal::APART, round2-fixes-1): a signal to its job - the
/// terminal's Ctrl+C, Ctrl+\ and Ctrl+Z - no longer reaches the programs
/// started in it, as POSIX's setpgid to a new group. SIGCONT and SIGKILL
/// to the job still do (`fg`, `bg`, `kill`). An error from a kernel
/// before it.
pub fn job_terminal_apart(group: Handle) -> Result<(), Error> {
    abi::decode(syscall(call::JOB_TERMINAL, group, abi::job_terminal::APART, 0)).map(|_| ())
}

/// How many processes of the group `group` (a handle with KILL) have not
/// ended (k45-tty-1's review: JOB_TERMINAL's SIGNAL with signal 0). An
/// error from a kernel before it, which refused signal 0: the caller
/// cannot tell, and keeps the group.
pub fn job_terminal_count(group: Handle) -> Result<u64, Error> {
    abi::decode(syscall(call::JOB_TERMINAL, group, abi::job_terminal::SIGNAL, 0))
}

/// What `terminal_wait` found (K45's SIGTTOU, k45-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalWait {
    /// Go ahead: in front, or a write with `tostop` off, or SIGTTOU
    /// ignored or blocked - or a kernel that does not know the call.
    Go,
    /// A signal was caught by a handler before the program could go on:
    /// SIGTTOU itself, or one that came while it was stopped (SIGCONT's
    /// handler too) - Linux's write would fail with EINTR, unless the
    /// handler has SA_RESTART. TheJat-WSL's eintr-1 maps it so in libc.
    Caught,
    /// The job is behind and its shell has ended: nobody can bring it in
    /// front, so the write or the change is refused (POSIX's EIO for an
    /// orphaned process group). Nothing was sent.
    Orphaned,
}

impl TerminalWait {
    /// Whether a program of this library's own goes on: all but an
    /// orphaned job's. (A Caught it has no handler to be told of: it
    /// goes on, as before k45-2.)
    pub fn goes_on(self) -> bool {
        self != TerminalWait::Orphaned
    }
}

/// libc's two answers for `terminal_wait` (k45-2): whether this
/// program writes to its terminal or changes its settings without
/// asking - true while it ignores SIGTTOU or the calling thread blocks
/// it, POSIX's two exceptions (only libc knows its mask: a blocked
/// signal is one signal.c catches to keep, and the kernel, asked, would
/// send it) - and how many of its handlers have run (signal.c's count),
/// to tell a signal caught while stopped. Null: a program of this
/// library's own - it asks always (the kernel knows what it ignores and
/// holds), and has no handlers.
static TERMINAL_UNASKED: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());
static HANDLERS_RUN: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());

/// Sets `terminal_wait`'s two questions for libc (TERMINAL_UNASKED,
/// HANDLERS_RUN).
pub fn set_terminal_hooks(unasked: fn() -> bool, handlers_run: fn() -> u64) {
    HANDLERS_RUN.store(handlers_run as *mut (), Ordering::Release);
    TERMINAL_UNASKED.store(unasked as *mut (), Ordering::Release);
}

/// Before this program writes to its terminal (`what` OUTPUT) or
/// changes its settings (SETTINGS): the kernel asked whether a job in
/// the background may (JOB_TERMINAL's CHECK, K45's SIGTTOU). Stopped by
/// SIGTTOU, it asks again once continued - with `fg` it is in front and
/// goes on, with `bg` it is stopped again, as POSIX's write is retried -
/// unless a handler ran meanwhile (a signal caught while it was
/// stopped, or SIGCONT's): then Caught, as Linux's write ends with
/// EINTR. SIGTTOU caught by a handler: Caught, the handler run. A job
/// whose shell has ended: Orphaned. Its caller decides what each means
/// (`TerminalWait::goes_on`, libc's `terminal::goes_on`). One call per
/// write to the screen - nothing next to the terminal's work to draw it.
pub fn terminal_wait(what: u64) -> TerminalWait {
    let unasked = TERMINAL_UNASKED.load(Ordering::Acquire);
    if !unasked.is_null() {
        // SAFETY: set only by `set_terminal_hooks`, from a `fn() -> bool`.
        let unasked: fn() -> bool = unsafe { core::mem::transmute(unasked) };
        if unasked() {
            return TerminalWait::Go;
        }
    }
    let handlers_run = || {
        let count = HANDLERS_RUN.load(Ordering::Acquire);
        // SAFETY: set only by `set_terminal_hooks`, from a `fn() -> u64`.
        (!count.is_null()).then(|| unsafe { core::mem::transmute::<*mut (), fn() -> u64>(count) }())
    };
    let before = handlers_run();
    loop {
        match abi::decode(syscall(call::JOB_TERMINAL, abi::signal::SELF, abi::job_terminal::CHECK, what)) {
            Ok(abi::job_terminal::STOPPED) if handlers_run() != before => return TerminalWait::Caught,
            Ok(abi::job_terminal::STOPPED) => {}
            Ok(abi::job_terminal::CAUGHT) => return TerminalWait::Caught,
            Ok(abi::job_terminal::ORPHANED) => return TerminalWait::Orphaned,
            // GO, or a kernel that does not know the call: on, as before.
            _ => return TerminalWait::Go,
        }
    }
}

/// Sends `signal` to `process` (a handle with the KILL right, or
/// abi::signal::SELF).
pub fn signal_send(process: Handle, signal: u64) -> Result<(), Error> {
    abi::decode(syscall(call::SIGNAL_SEND, process, signal, 0)).map(|_| ())
}

/// Sends `info`'s signal to `process` with `info` (SIGNAL_QUEUE,
/// sigqueue-1): to another process, its pid and uid are the kernel's to
/// fill, and only a code `abi::signal::may_send` allows goes.
/// QueueFull: a real-time signal with abi::signal::QUEUE_MAX waiting.
pub fn signal_queue(process: Handle, info: &abi::signal::Info) -> Result<(), Error> {
    abi::decode(syscall(call::SIGNAL_QUEUE, process, info as *const abi::signal::Info as u64, 0)).map(|_| ())
}

/// The real-time signals the kernel keeps pending for this process,
/// undelivered (SIGNAL_HOLD, sigqueue-1): those every thread blocks.
pub fn signal_hold(mask: u64) -> Result<(), Error> {
    abi::decode(syscall(call::SIGNAL_HOLD, mask, 0, 0)).map(|_| ())
}

/// SIGNAL_TAKE (sigqueue-1): the lowest signal of `set` held pending,
/// taken, its info in `info`; Ok(0) if none. With `wait`, and none
/// pending, a futex wait on it (while it holds `expected`, until the
/// monotonic `deadline`, 0 for none) that a held signal of `set` also
/// ends: Ok(0) or the wait's error, and the caller takes again.
pub fn signal_take(set: u64, info: &mut abi::signal::Info, wait: Option<(&AtomicU32, u32, u64)>) -> Result<u64, Error> {
    let (word, expected, deadline) = wait.map_or((0, 0, 0), |(word, expected, deadline)| (word as *const AtomicU32 as u64, u64::from(expected), deadline));
    abi::decode(syscall5(call::SIGNAL_TAKE, set, info as *mut abi::signal::Info as u64, word, expected, deadline))
}

/// The memory manager's handle (K86, MEMORY_MANAGER): ready, for
/// `object_wait`, while a program waits for memory there is none of.
/// `system` needs KILL.
pub fn memory_manager(system: Handle) -> Result<Handle, Error> {
    abi::decode(syscall(call::MEMORY_MANAGER, system, 0, 0))
}

/// The running processes, with what memory each has (MEMORY_HOLDERS):
/// as many as `words` has room for, `Holder::WORDS` each; how many. It
/// takes no memory of its own: there may be none.
pub fn memory_holders(manager: Handle, words: &mut [u64]) -> Result<usize, Error> {
    let room = words.len() / abi::memory_manager::Holder::WORDS;
    let count = abi::decode(syscall(call::MEMORY_HOLDERS, manager, words.as_mut_ptr() as u64, room as u64))?;
    Ok((count as usize).min(room))
}

/// Ends process `pid` for its memory (MEMORY_STOP): NotFound if nobody
/// waits for any.
pub fn memory_stop(manager: Handle, pid: u64) -> Result<(), Error> {
    abi::decode(syscall(call::MEMORY_STOP, manager, pid, 0)).map(|_| ())
}

/// A handle that is ready, for `object_wait`, while memory is running
/// low (K86): a program keeping a cache gives some back. It stays ready
/// until there is room again.
pub fn memory_pressure() -> Result<Handle, Error> {
    abi::decode(syscall(call::MEMORY_PRESSURE, 0, 0, 0))
}

/// Makes a memory object read-only for good (J58): nobody maps it
/// writable again. AccessDenied while a writable mapping of it exists.
pub fn memory_seal(memory: Handle) -> Result<(), Error> {
    abi::decode(syscall(call::MEMORY_SEAL, memory, 0, 0)).map(|_| ())
}

/// A new sealed memory object made of pages of sealed others (spawn-5):
/// each piece is (object, first page, pages), in order - their frames,
/// shared, not copied. Every right but WRITE.
pub fn memory_compose(pieces: &[(Handle, u64, u64)]) -> Result<Handle, Error> {
    let words: alloc::vec::Vec<[u64; 3]> = pieces.iter().map(|&(object, first, pages)| [object, first, pages]).collect();
    abi::decode(syscall(call::MEMORY_COMPOSE, words.as_ptr() as u64, words.len() as u64, 0))
}

/// A read-only handle to this process's own image `index` (shlib-8): 0
/// the one it started from, then the libraries mapped later, in order.
/// NotFound past the last, or for an image with no sealed file.
pub fn process_image(index: u64) -> Result<Handle, Error> {
    abi::decode(syscall(call::PROCESS_IMAGE, index, 0, 0))
}

/// Maps a late image - a library imaged linked for this process - and
/// returns its load bias (shlib-8). AccessDenied for an image imaged
/// did not mark; NotExecutable for one the kernel's checks refuse;
/// nothing mapped on any failure.
pub fn process_map_image(image: Handle) -> Result<u64, Error> {
    abi::decode(syscall(call::PROCESS_MAP_IMAGE, image, 0, 0))
}

/// Marks the sealed memory object `image` as linked by imaged (shlib-8),
/// with the kernel's linker handle, which only imaged holds.
pub fn memory_mark_linked(linker: Handle, image: Handle) -> Result<(), Error> {
    abi::decode(syscall(call::MEMORY_MARK_LINKED, linker, image, 0)).map(|_| ())
}

/// A new memory object of at least `size` bytes, zeroed.
pub fn memory_create(size: u64) -> Result<Handle, Error> {
    abi::decode(syscall(call::MEMORY_CREATE, size, 0, 0))
}

/// The CPU's features as Linux's AT_HWCAP (`abi::cpu_features::HWCAP`)
/// or AT_HWCAP2 (`HWCAP2`) gives them, in Linux's bit layout for this
/// architecture (hwcap-1): what every CPU has and programs may use.
pub fn cpu_features(which: u64) -> Result<u64, Error> {
    abi::decode(syscall(call::CPU_FEATURES, which, 0, 0))
}

/// The size of a page on this machine, in bytes (K161): what memory
/// objects, reservations and protections are counted in. Asked of the
/// kernel once, then remembered. The one source every program and libc
/// (sysconf, getpagesize, AT_PAGESZ) reads; always a power of two from
/// abi::PAGE_SIZE_MIN to abi::PAGE_SIZE_MAX (`abi::page_size_from`).
pub fn page_size() -> u64 {
    static KNOWN: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
    let known = KNOWN.load(core::sync::atomic::Ordering::Relaxed);
    if known != 0 {
        return known;
    }
    let size = abi::page_size_from(syscall(call::PAGE_SIZE, 0, 0, 0));
    KNOWN.store(size, core::sync::atomic::Ordering::Relaxed);
    size
}

/// A paged memory object of `size` bytes (K88): each page is asked of
/// this program - the pager - with an `abi::pager::FILL` message on the
/// channel whose other end is `channel`, the first time it is touched,
/// and answered with `memory_supply`. `key` comes back in every message.
/// `swap`: its pages are written by whoever maps it, and each is sent
/// to the pager (`abi::pager::STORE`) before memory short takes it (E5).
pub fn memory_paged(size: u64, channel: Handle, key: u64, swap: bool) -> Result<Handle, Error> {
    let flags = if swap { abi::pager::SWAP } else { 0 };
    abi::decode(syscall5(call::MEMORY_PAGED, size, channel, key, flags, 0))
}

/// `memory_paged` with MEMORY_PAGED's flags as they are
/// (`abi::pager::SWAP`, ...): InvalidArgument for a flag this kernel
/// does not know.
pub fn memory_paged_flags(size: u64, channel: Handle, key: u64, flags: u64) -> Result<Handle, Error> {
    abi::decode(syscall5(call::MEMORY_PAGED, size, channel, key, flags, 0))
}

/// A clean paged object (`abi::pager::CLEAN`, clean-pager-1): `right` is
/// the kernel's clean-pages handle, which init grants to the file
/// services alone. AccessDenied without it.
pub fn memory_paged_clean(size: u64, channel: Handle, key: u64, right: Handle) -> Result<Handle, Error> {
    abi::decode(syscall5(call::MEMORY_PAGED, size, channel, key, abi::pager::CLEAN, right))
}

/// The pager's answer (K88): the page at `offset` of a paged object
/// becomes a copy of `page`, a page's bytes.
pub fn memory_supply(memory: Handle, offset: u64, page: &[u8]) -> Result<(), Error> {
    if page.len() as u64 != page_size() {
        return Err(Error::InvalidArgument);
    }
    abi::decode(syscall(call::MEMORY_SUPPLY, memory, offset, page.as_ptr() as u64)).map(|_| ())
}

/// A swap object's pager gives page `offset` back unasked (K288: it
/// cannot keep it - the disk full): `page` its bytes, from the
/// `stores`-th STORE of it the pager read. True if the kernel took them;
/// false if a later STORE of the page is on its way, or the page is
/// there - then nothing changed, and the later STORE brings the latest
/// bytes. OutOfMemory: not taken now (the program at its limit, no
/// frame). A kernel older than K288 takes it as an answer to a FILL.
pub fn memory_give_back(memory: Handle, offset: u64, page: &[u8], stores: u16) -> Result<bool, Error> {
    if page.len() as u64 != page_size() {
        return Err(Error::InvalidArgument);
    }
    abi::decode(syscall5(call::MEMORY_SUPPLY, memory, offset, page.as_ptr() as u64, abi::pager::give_back_word(stores), 0)).map(|taken| taken == 0)
}

/// What the kernel did with a page read ahead (`memory_give_back_ahead`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ahead {
    /// Taken: the page is its object's again.
    Taken,
    /// A later STORE of it is on its way, or the page is there: nothing
    /// changed.
    Stale,
    /// Memory short: not taken, nothing changed - a guess is never given
    /// room.
    NotNow,
}

/// `memory_give_back` for a page read ahead (swap-readahead-1,
/// abi::pager::GIVE_BACK_AHEAD): a neighbour of a page asked for, read
/// with it. Taken only if `stores` is the kernel's count and the page is
/// not there, as a give-back - and only into a spare frame: NotNow while
/// memory is short. OutOfMemory: the program at its limit, or no frame.
/// InvalidArgument from a kernel before it.
pub fn memory_give_back_ahead(memory: Handle, offset: u64, page: &[u8], stores: u16) -> Result<Ahead, Error> {
    if page.len() as u64 != page_size() {
        return Err(Error::InvalidArgument);
    }
    let word = abi::pager::give_back_word(stores) | abi::pager::GIVE_BACK_AHEAD;
    abi::decode(syscall5(call::MEMORY_SUPPLY, memory, offset, page.as_ptr() as u64, word, 0)).map(|answer| match answer {
        0 => Ahead::Taken,
        abi::pager::NOT_NOW => Ahead::NotNow,
        _ => Ahead::Stale,
    })
}

/// The pager's answer that page `offset` of a paged object cannot be had
/// (K294: MEMORY_SUPPLY of no page): whoever waits for it is ended and
/// told so, rather than left waiting. InvalidArgument from a kernel older
/// than K294, which knows no such answer.
pub fn memory_lose(memory: Handle, offset: u64) -> Result<(), Error> {
    abi::decode(syscall(call::MEMORY_SUPPLY, memory, offset, 0)).map(|_| ())
}

/// A new pager for a paged object whose pager is gone (K88,
/// k88-restart-1: MEMORY_ATTACH): its pages not there asked through the
/// channel whose other end is `channel`, with `key`, from now on - and
/// every toucher waiting asks again. `memory`: a pager's handle to it
/// (WRITE), kept by the old pager in its hold (K146). With `channel`
/// None: no pager will come - a touch of a page not there fails at once
/// (SIGBUS; EFAULT in a system call). AccessDenied while its pager is
/// there; PeerClosed if the object is gone; UnknownCall from a kernel
/// older than k88-restart-1.
pub fn memory_attach(memory: Handle, channel: Option<Handle>, key: u64) -> Result<(), Error> {
    abi::decode(syscall(call::MEMORY_ATTACH, memory, channel.unwrap_or(0), key)).map(|_| ())
}

/// `memory_supply`, and whether the page was placed (j79-shared-1): false
/// if it was there already or on its way in or out
/// (`abi::pager::NOT_PLACED`). A kernel before that says placed.
pub fn memory_supply_placed(memory: Handle, offset: u64, page: &[u8]) -> Result<bool, Error> {
    if page.len() as u64 != page_size() {
        return Err(Error::InvalidArgument);
    }
    abi::decode(syscall(call::MEMORY_SUPPLY, memory, offset, page.as_ptr() as u64)).map(|answer| answer != abi::pager::NOT_PLACED)
}

/// The pager's answer for a run of pages (MEMORY_SUPPLY's SUPPLY_RUN,
/// mem-fast-3): the pages from `offset` on become copies of `pages`,
/// whole pages, at most `abi::pager::RUN_PAGES_MAX` of them, in one call.
/// (handled, placed): the pages handled from the first, placed or there
/// already, before one was refused for want of memory - the rest when
/// asked - and how many were placed. Err if the first was refused;
/// InvalidArgument from a kernel before mem-fast-3 (give them one at a
/// time then).
pub fn memory_supply_run(memory: Handle, offset: u64, pages: &[u8]) -> Result<(u64, u64), Error> {
    let word = abi::pager::supply_word(abi::pager::SUPPLY_RUN);
    abi::decode(syscall5(call::MEMORY_SUPPLY, memory, offset, pages.as_ptr() as u64, word, pages.len() as u64)).map(abi::pager::run_decode)
}

/// Whether the page at `offset` of a paged object has a frame - there,
/// or on its way in or out (MEMORY_SUPPLY's SUPPLY_THERE, mem-fast-3).
/// The pager's handle. InvalidArgument from a kernel before mem-fast-3.
pub fn memory_there(memory: Handle, offset: u64) -> Result<bool, Error> {
    let word = abi::pager::supply_word(abi::pager::SUPPLY_THERE);
    abi::decode(syscall5(call::MEMORY_SUPPLY, memory, offset, 0, word, 0)).map(|answer| answer != 0)
}

/// The pager of a file's shared object drops its clean page at `offset`
/// itself (MEMORY_SUPPLY's SUPPLY_EVICT, j79-shared-1): true if dropped,
/// false if it was dirty, not there or moving. Needs WRITE and PAGER.
pub fn memory_evict(memory: Handle, offset: u64) -> Result<bool, Error> {
    let word = abi::pager::supply_word(abi::pager::SUPPLY_EVICT);
    abi::decode(syscall5(call::MEMORY_SUPPLY, memory, offset, 0, word, 0)).map(|answer| answer == abi::pager::EVICTED)
}

/// The pager of a file's shared object makes it `size` bytes long
/// (MEMORY_SUPPLY's SUPPLY_GROW, j79-shared-1): one object per file, as
/// long as its longest mapping. Never shorter. Needs WRITE and PAGER.
pub fn memory_grow(memory: Handle, size: u64) -> Result<(), Error> {
    let word = abi::pager::supply_word(abi::pager::SUPPLY_GROW);
    abi::decode(syscall5(call::MEMORY_SUPPLY, memory, size, 0, word, 0)).map(|_| ())
}

/// The pager of a file's shared object (`abi::pager::FILE`,
/// j79-shared-1) writes `bytes` at `offset`, in one page, in place if the
/// page is there, its dirty mark left alone (MEMORY_SUPPLY's
/// SUPPLY_WRITE): (abi::pager::IN_PLACE_*, the page's count of STOREs and
/// DROPs sent so far). Needs WRITE and PAGER on `memory`.
pub fn memory_supply_write(memory: Handle, offset: u64, bytes: &[u8]) -> Result<(u64, u16), Error> {
    let word = abi::pager::supply_word(abi::pager::SUPPLY_WRITE);
    let found = abi::decode(syscall5(call::MEMORY_SUPPLY, memory, offset, bytes.as_ptr() as u64, word, bytes.len() as u64))?;
    Ok((found & 0xFF, (found >> abi::pager::IN_PLACE_STORES_SHIFT) as u16))
}

/// The pager of a file's shared object takes its first dirty page at or
/// after `from` (a page's start; MEMORY_SUPPLY's SUPPLY_TAKE_DIRTY): its
/// bytes into `out` (a page), the page clean and write-protected again.
/// (abi::pager::TAKEN, NONE or MOVING, the page's number, the object's
/// count of STOREs and DROPs sent so far). `out` holds the page only for
/// TAKEN.
pub fn memory_take_dirty(memory: Handle, from: u64, out: &mut [u8]) -> Result<(u64, u64, u32), Error> {
    if out.len() as u64 != page_size() {
        return Err(Error::InvalidArgument);
    }
    let word = abi::pager::supply_word(abi::pager::SUPPLY_TAKE_DIRTY);
    let answer = abi::decode(syscall5(call::MEMORY_SUPPLY, memory, from, out.as_mut_ptr() as u64, word, 0))?;
    Ok(abi::pager::take_decode(answer))
}

/// Maps a memory object; returns where.
pub fn memory_map(memory: Handle, writable: bool) -> Result<*mut u8, Error> {
    abi::decode(syscall(call::MEMORY_MAP, memory, u64::from(writable), 0)).map(|a| a as *mut u8)
}

/// Maps a memory object read-only, only if no page of it comes from a
/// pager (MEMORY_MAP's RESIDENT, k261-rest-1): WrongType for a paged
/// object, an alias of one or a mixed one - so a touch never waits on
/// another program. Returns where.
pub fn memory_map_resident(memory: Handle) -> Result<*const u8, Error> {
    abi::decode(syscall(call::MEMORY_MAP, memory, abi::memory_map::RESIDENT, 0)).map(|a| a as *const u8)
}

/// Maps a memory object read-only, only if every page of it is in
/// memory or comes from a clean object's pager - a file service's
/// (MEMORY_MAP's TRUSTED_PAGER, clean-pager-1): WrongType for any other
/// paged object and for a mixed one, so a touch never waits on the
/// program that handed the object over. Returns where.
pub fn memory_map_trusted(memory: Handle) -> Result<*const u8, Error> {
    abi::decode(syscall(call::MEMORY_MAP, memory, abi::memory_map::TRUSTED_PAGER, 0)).map(|a| a as *const u8)
}

/// Maps a memory object copy-on-write (K201): its pages read until
/// written, and a page written becomes this program's own copy - the
/// object, and everyone else's mapping of it, never change. Sealed
/// objects too; plain memory only. Returns where.
pub fn memory_map_private(memory: Handle) -> Result<*mut u8, Error> {
    abi::decode(syscall(call::MEMORY_MAP, memory, abi::memory_map::PRIVATE, 0)).map(|a| a as *mut u8)
}

/// Asks the firmware, through a power handle (only `power` is given
/// one, on AArch64), to switch the machine off (abi::power::OFF) or
/// reset it (abi::power::RESET). Returns only if the firmware refused.
/// Starts another thread in this program at `entry`, with its stack
/// pointer at `stack` (16-byte aligned: the top of room made for it),
/// `argument` as its first argument, and thread pointer `pointer`. Its
/// id. (`thread::spawn` does all this for a closure.)
pub fn thread_create(entry: u64, stack: u64, argument: u64, pointer: u64) -> Result<u64, Error> {
    abi::decode(syscall5(call::THREAD_CREATE, entry, stack, argument, pointer, 0))
}

/// Ends this thread, after setting `clear` to 0 and waking whoever
/// waits on it - or ends the program, if this is its last thread.
pub fn thread_exit(clear: &AtomicU32) -> ! {
    syscall(call::THREAD_EXIT, clear as *const AtomicU32 as u64, 0, 0);
    unreachable!("thread_exit returned")
}

/// Sets this thread's thread pointer (FS base / TPIDR_EL0).
pub fn set_thread_pointer(value: u64) -> Result<(), Error> {
    abi::decode(syscall(call::THREAD_POINTER, value, 0, 0)).map(|_| ())
}

/// Sleeps while `word` holds `expected`, until a futex_wake on it or
/// the tick count reaches `deadline` (0: no deadline). Err(Changed) at
/// once if it does not hold `expected`; Err(TimedOut) at the deadline.
pub fn futex_wait(word: &AtomicU32, expected: u32, deadline: u64) -> Result<(), Error> {
    restarting(|| syscall(call::FUTEX_WAIT, word as *const AtomicU32 as u64, u64::from(expected), deadline)).map(|_| ())
}

/// futex_wait with the deadline in nanoseconds of the monotonic clock
/// (`monotonic_ns`; 0: none), exact to the one-shot timer (K191).
pub fn futex_wait_ns(word: &AtomicU32, expected: u32, deadline: u64) -> Result<(), Error> {
    restarting(|| syscall(call::FUTEX_WAIT_NS, word as *const AtomicU32 as u64, u64::from(expected), deadline)).map(|_| ())
}

/// `futex_wait_ns` made once (J59): Err(Interrupted) is returned, not
/// waited through - for a wait that is a cancellation point, which
/// looks whether its thread was cancelled (THREAD_INTERRUPT) and, if
/// not, waits again itself.
pub fn futex_wait_ns_once(word: &AtomicU32, expected: u32, deadline: u64) -> Result<(), Error> {
    abi::decode(syscall(call::FUTEX_WAIT_NS, word as *const AtomicU32 as u64, u64::from(expected), deadline)).map(|_| ())
}

/// `futex_wait_ns_once` for a word several programs map (K211): met by
/// its memory object and offset where it is in one mapped shared, so
/// `futex_wake_shared` from another program wakes it. Err(Interrupted)
/// is returned, not waited through.
pub fn futex_wait_shared_once(word: &AtomicU32, expected: u32, deadline: u64) -> Result<(), Error> {
    abi::decode(syscall(call::FUTEX_WAIT_SHARED, word as *const AtomicU32 as u64, u64::from(expected), deadline)).map(|_| ())
}

/// The same, waited through a signal.
pub fn futex_wait_shared(word: &AtomicU32, expected: u32, deadline: u64) -> Result<(), Error> {
    restarting(|| syscall(call::FUTEX_WAIT_SHARED, word as *const AtomicU32 as u64, u64::from(expected), deadline)).map(|_| ())
}

/// Wakes up to `count` threads waiting on `word` with
/// `futex_wait_shared` (K211); how many it woke.
pub fn futex_wake_shared(word: &AtomicU32, count: u32) -> u64 {
    abi::decode(syscall(call::FUTEX_WAKE_SHARED, word as *const AtomicU32 as u64, u64::from(count), 0)).unwrap_or(0)
}

/// Wakes up to `count` threads waiting on `word`; how many it woke.
pub fn futex_wake(word: &AtomicU32, count: u32) -> u64 {
    abi::decode(syscall(call::FUTEX_WAKE, word as *const AtomicU32 as u64, u64::from(count), 0)).unwrap_or(0)
}

/// If `word` still holds `expected`: wakes up to `wake` threads waiting
/// on it and moves up to `more` of the rest to wait on `to` (K70); how
/// many it woke and moved. Err(Changed) if `word` changed.
pub fn futex_requeue(word: &AtomicU32, wake: u32, more: u32, to: &AtomicU32, expected: u32) -> Result<u64, Error> {
    abi::decode(syscall5(
        call::FUTEX_REQUEUE,
        word as *const AtomicU32 as u64,
        u64::from(wake),
        u64::from(more),
        to as *const AtomicU32 as u64,
        u64::from(expected),
    ))
}

pub fn power(handle: Handle, action: u8) -> Result<(), Error> {
    abi::decode(syscall(call::POWER, handle, u64::from(action), 0)).map(|_| ())
}

/// SUSPEND (K18, suspend-1): the machine to ACPI S3 with the sleep
/// types `types` (PM1a's, PM1b's), on the power handle init passes in
/// its "sleep" message. Returns the seconds slept once it is back.
pub fn suspend(handle: Handle, types: (u8, u8)) -> Result<u64, Error> {
    let mut slept = 0u64;
    let packed = u64::from(types.0) | u64::from(types.1) << 8;
    abi::decode(syscall(call::SUSPEND, handle, packed, (&raw mut slept) as u64))?;
    Ok(slept)
}

/// The power events (K159): a channel the power service tells
/// `protocols::power::Event`s on - first the state as it is (each lid,
/// the source, the batteries' charge), then each change: the button,
/// a lid, the source, the charge by steps of 5 and at the low levels,
/// suspend and wake, a thermal trip. Asked on "power.watch", which the
/// program's manifest must use; None without it. Closing the handle
/// ends the watch. A program's: on its SERVICES handle - a service,
/// which init starts with its names among its file's grants, asks on
/// those (`power_watch_in`).
pub fn power_watch() -> Option<Handle> {
    power_watch_in(&services()?)
}

/// `power_watch` on the registry channel `names` (power-watch-1): the
/// display's, which display.service grants as its startup handle 10.
pub fn power_watch_in(names: &services::Services) -> Option<Handle> {
    let watch = names.lookup("power.watch").ok()?;
    // The service's handle is only for this one request: closed on
    // every path (battery-panel-1: the display asks again each minute
    // while it has no watch, and each ask kept one more handle).
    let Ok((ours, theirs)) = channel_create() else {
        let _ = close(watch);
        return None;
    };
    let sent = send(watch, &[abi::power::WATCH], &[theirs]);
    let _ = close(watch);
    if sent.is_err() {
        let _ = close(ours);
        let _ = close(theirs);
        return None;
    }
    Some(ours)
}

/// On a `power_watch` channel (suspend-3, K158): wait for my
/// `power_ready` before each suspend. `name` is what power's log calls
/// this program if it does not answer in time (2 s in all: then the
/// machine suspends anyway).
pub fn power_hold(watch: Handle, name: &str) -> Result<(), Error> {
    let mut out = [0u8; 64];
    let mut end = name.len().min(60);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    let name = &name[..end];
    let n = protocols::power::Hold { name }.encode(&mut out).ok_or(Error::InvalidArgument)?;
    send(watch, &out[..n], &[])
}

/// After an EVENT_SUSPENDING, on a watch that holds: done, sleep now.
pub fn power_ready(watch: Handle) -> Result<(), Error> {
    send(watch, &[abi::power::READY], &[])
}

/// Asks power, on "power.watch" (desktop-basics-1), whether this machine
/// can suspend: the channel the answer comes on, for
/// `power_can_suspend_answer` - never waited for here. `names` is where
/// "power.watch" is looked up: the program's own services, or - for a
/// service such as the display, whose names init gives among its file's
/// grants - those. None if there is no power.watch or it did not take
/// the ask.
pub fn power_can_suspend_ask(names: &services::Services) -> Option<Handle> {
    let watch = names.lookup("power.watch").ok()?;
    let Ok((ours, theirs)) = channel_create() else {
        let _ = close(watch);
        return None;
    };
    let sent = send(watch, &[abi::power::CAN_SUSPEND], &[theirs]);
    let _ = close(watch);
    if sent.is_err() {
        let _ = close(ours);
        let _ = close(theirs);
        return None;
    }
    Some(ours)
}

/// power's answer to `power_can_suspend_ask`, without waiting: None not
/// yet; Some(Some(can)) its answer; Some(None) the channel closed with no
/// answer (power not running yet, and init passed nothing on), to be
/// asked again later. The channel is closed once this is Some.
pub fn power_can_suspend_answer(answer: Handle) -> Option<Option<bool>> {
    if !matches!(poll(&[answer]), Ok(Some(_))) {
        return None;
    }
    let mut reply = [0u8; 8];
    let can = match receive(answer, &mut reply, &mut []) {
        Ok((n, _)) => Some(protocols::power::SuspendAbility::decode(&reply[..n]).is_some_and(|answer| answer.can == 1)),
        Err(_) => None,
    };
    let _ = close(answer);
    Some(can)
}

/// The size of a memory object, in bytes.
pub fn memory_size(memory: Handle) -> Result<u64, Error> {
    abi::decode(syscall(call::MEMORY_SIZE, memory, 0, 0))
}

/// What a memory object is and its size (MEMORY_INFO, webkit-1):
/// `(abi::memory_info kind, bytes)`. Only `abi::memory_info::PLAIN` is
/// safe to map from a program not trusted: a paged object's touches wait
/// on its pager. PLAIN is not sealed: the sender may still write it, so
/// copy before checking. UnknownCall from a kernel older than webkit-1.
pub fn memory_info(memory: Handle) -> Result<(u64, u64), Error> {
    abi::decode(syscall(call::MEMORY_INFO, memory, 0, 0)).map(|word| (abi::memory_info::kind(word), abi::memory_info::size(word)))
}

/// Whether the pages of both memory objects are counted against one
/// account - one process's (K290, MEMORY_SAME_ACCOUNT): swapd's budget
/// per process. Both handles need WRITE (AccessDenied without, mail
/// 492). UnknownCall from a kernel older than swap-limits-1.
pub fn memory_same_account(a: Handle, b: Handle) -> Result<bool, Error> {
    abi::decode(syscall(call::MEMORY_SAME_ACCOUNT, a, b, 0)).map(|same| same == 1)
}

/// `buffer.len()` bytes of the memory object from `offset`, copied into
/// `buffer` with no mapping made (memrw-1, MEMORY_READ): needs READ, at
/// most `abi::MEMORY_COPY_MAX` bytes. WrongType for an object that is
/// not plain memory (a paged one, a device's): map it instead.
pub fn memory_read(memory: Handle, offset: u64, buffer: &mut [u8]) -> Result<(), Error> {
    abi::decode(syscall5(call::MEMORY_READ, memory, offset, buffer.as_mut_ptr() as u64, buffer.len() as u64, 0)).map(|_| ())
}

/// `memory_read` with a deadline (loader-safe-1): `deadline`, in
/// nanoseconds of `monotonic_ns`, ends every wait for a page a pager
/// gives. A file service's clean paged object (or an alias of one) is
/// read too, and a file's shared object (`abi::pager::FILE`, fs-pages-2). TimedOut if a page has not come by then, BadAddress if its
/// pager cannot give it (a bad block) - never a fault, as a touch of a
/// mapping of it would be. WrongType for any other paged object.
pub fn memory_read_until(memory: Handle, offset: u64, buffer: &mut [u8], deadline: u64) -> Result<(), Error> {
    abi::decode(syscall5(call::MEMORY_READ, memory, offset, buffer.as_mut_ptr() as u64, buffer.len() as u64, deadline.max(1))).map(|_| ())
}

/// `bytes` copied into the memory object at `offset` (memrw-1,
/// MEMORY_WRITE): needs WRITE, and the object not sealed; as
/// `memory_read` otherwise.
pub fn memory_write(memory: Handle, offset: u64, bytes: &[u8]) -> Result<(), Error> {
    abi::decode(syscall5(call::MEMORY_WRITE, memory, offset, bytes.as_ptr() as u64, bytes.len() as u64, 0)).map(|_| ())
}

/// `buffer.len()` bytes of `memory` from `offset`, by MEMORY_READ - no
/// mapping made, so no page flushed when it would be taken away again
/// (memrw-2, K281) - or, for an object the call does not take (a paged
/// one, a device's: WrongType), mapped read-only, copied and unmapped.
/// For a service that takes a client's memory for one request and needs
/// a copy of it (a paste's text, a drag's): what `block_service` does
/// for a disk write. At most `abi::MEMORY_COPY_MAX` bytes, as the call.
/// InvalidArgument past the object's end; the call's or the map's error
/// otherwise.
pub fn memory_read_or_map(memory: Handle, offset: u64, buffer: &mut [u8]) -> Result<(), Error> {
    match memory_read(memory, offset, buffer) {
        Err(Error::WrongType) => {}
        done => return done,
    }
    let end = offset.checked_add(buffer.len() as u64).ok_or(Error::InvalidArgument)?;
    if memory_size(memory)? < end {
        return Err(Error::InvalidArgument);
    }
    let base = memory_map(memory, false)?;
    // SAFETY: a read-only mapping of the whole object, at least `end`
    // bytes (checked above), until the unmap below; `buffer` is ours.
    unsafe { base.add(offset as usize).copy_to_nonoverlapping(buffer.as_mut_ptr(), buffer.len()) };
    let _ = memory_unmap(base);
    Ok(())
}

/// `bytes` into `memory` at `offset`: MEMORY_WRITE, or mapped writable,
/// copied and unmapped for an object the call does not take - as
/// `memory_read_or_map`, the other way. Needs WRITE and the object not
/// sealed, whichever way it goes.
pub fn memory_write_or_map(memory: Handle, offset: u64, bytes: &[u8]) -> Result<(), Error> {
    match memory_write(memory, offset, bytes) {
        Err(Error::WrongType) => {}
        done => return done,
    }
    let end = offset.checked_add(bytes.len() as u64).ok_or(Error::InvalidArgument)?;
    if memory_size(memory)? < end {
        return Err(Error::InvalidArgument);
    }
    let base = memory_map(memory, true)?;
    // SAFETY: a writable mapping of the whole object, at least `end`
    // bytes (checked above), until the unmap below.
    unsafe { base.add(offset as usize).copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
    let _ = memory_unmap(base);
    Ok(())
}

/// Removes a mapping, or reserved memory, given where it starts. Its
/// pages go back to the kernel (an object's once nothing else holds it).
pub fn memory_unmap(address: *mut u8) -> Result<(), Error> {
    abi::decode(syscall(call::MEMORY_UNMAP, address as u64, 0, 0)).map(|_| ())
}

/// Reserves `size` bytes of address space; returns where. Each page
/// gets zeroed memory when first touched, counted against this
/// program's limit then; touching one past the limit ends the program.
/// Given back by `memory_unmap`.
pub fn memory_reserve(size: u64, writable: bool) -> Result<*mut u8, Error> {
    abi::decode(syscall(call::MEMORY_RESERVE, size, u64::from(writable), 0)).map(|a| a as *mut u8)
}

/// As `memory_reserve`, its start a multiple of `align` bytes (webkit-1:
/// a power of two from 4 KiB to 64 GiB; `abi::reserve`) - or of more,
/// if the kernel would align it more anyway. InvalidArgument for any
/// other alignment, or one this machine's address space cannot hold.
pub fn memory_reserve_aligned(size: u64, writable: bool, align: u64) -> Result<*mut u8, Error> {
    let flags = abi::reserve::encode(writable, align).ok_or(Error::InvalidArgument)?;
    abi::decode(syscall(call::MEMORY_RESERVE, size, flags, 0)).map(|a| a as *mut u8)
}

/// Freezes the pages of `start..start+length` (webkit-1,
/// `abi::access::FROZEN`): read-only (`readable`) or out of reach, for
/// good. In reserved memory, or whole pages of this program's own
/// .data and .bss. Only frozen again, with the same access or less,
/// afterwards: anything else asked for them is AccessDenied.
pub fn memory_freeze(start: *mut u8, length: u64, readable: bool) -> Result<(), Error> {
    let access = if readable { abi::access::READ } else { abi::access::NONE } | abi::access::FROZEN;
    abi::decode(syscall(call::MEMORY_PROTECT, start as u64, length, access)).map(|_| ())
}

/// What this program may do with the pages of `start..start+length`
/// in its reserved memory: `access` is one of abi::access's - nothing,
/// read, or read and write. Pages keep their bytes whatever the access.
/// Whole pages, in one reservation (MEMORY_PROTECT).
pub fn memory_protect(start: *mut u8, length: u64, access: u64) -> Result<(), Error> {
    abi::decode(syscall(call::MEMORY_PROTECT, start as u64, length, access)).map(|_| ())
}

/// Makes the pages of `start..start+length` in this program's reserved
/// memory code (jit-1, MEMORY_PROTECT's READ_EXECUTE): read and run,
/// never written again. `jit` is the jit handle ("jit", given only to a
/// program whose manifest says `uses jit`): AccessDenied without it, for
/// a page with no access, and for any later change of these pages.
pub fn memory_protect_code(start: *mut u8, length: u64, jit: Handle) -> Result<(), Error> {
    abi::decode(syscall5(call::MEMORY_PROTECT, start as u64, length, abi::access::READ_EXECUTE, jit, 0)).map(|_| ())
}

/// Gives back the memory of the pages of `start..start+length` in this
/// program's reserved memory; the address space stays, and each page is
/// zeroed again when next touched (MEMORY_DISCARD).
pub fn memory_discard(start: *mut u8, length: u64) -> Result<(), Error> {
    abi::decode(syscall(call::MEMORY_DISCARD, start as u64, length, 0)).map(|_| ())
}

/// Lowers this program's memory limit to `bytes` if that is lower (0
/// only asks); the limit now, in bytes. Programs it starts later start
/// with it.
pub fn memory_limit(bytes: u64) -> u64 {
    abi::decode(syscall(call::MEMORY_LIMIT, bytes, 0, 0)).unwrap_or(0)
}

/// The bytes counted against this program now: its loaded file, the
/// pages of its stack and reserved memory it has touched, and memory
/// objects it made.
pub fn memory_used() -> u64 {
    abi::decode(syscall(call::MEMORY_USED, 0, 0, 0)).unwrap_or(0)
}

static STARTUP_HANDLES: AtomicU64 = AtomicU64::new(0);
static STARTUP_ARGUMENT: AtomicU64 = AtomicU64::new(0);
static STARTUP_GROUP: AtomicU64 = AtomicU64::new(0);

/// The startup handle a flag stands for, if the parent set that flag:
/// flagged handles come first, in the order of the flags' bits
/// (abi::startup::index - KEYBOARD and SCREEN bring none).
fn flagged_handle(flag: u64) -> Option<Handle> {
    abi::startup::index(STARTUP_ARGUMENT.load(Ordering::Relaxed), flag).and_then(startup_handle)
}

/// The channel the arguments came on (abi::startup::ARGUMENTS), if any:
/// once `command_line` has read them, whatever its sender says after
/// (init's `pkg boot`, J102, is told on it when the start came up).
pub fn arguments_channel() -> Option<Handle> {
    flagged_handle(abi::startup::ARGUMENTS)
}

/// The channel of descriptors beyond 0, 1 and 2 a C program's parent
/// handed down (abi::startup::DESCRIPTORS), if it did: libc reads it.
pub fn descriptors() -> Option<Handle> {
    flagged_handle(abi::startup::DESCRIPTORS)
}

/// Standard output's channel, if the parent gave one (and it was not
/// taken, `take_standard_streams`).
pub fn stdout() -> Option<Handle> {
    flagged_handle(abi::startup::STDOUT).filter(|_| !STREAMS_TAKEN.load(Ordering::Relaxed))
}

/// Standard input's channel, if the parent gave one (and it was not
/// taken). (To read it, use `input`; this is the handle, to hand on.)
pub fn stdin() -> Option<Handle> {
    flagged_handle(abi::startup::STDIN).filter(|_| !STREAMS_TAKEN.load(Ordering::Relaxed))
}

static STREAMS_TAKEN: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Standard input's and output's channels, taken by a program that uses
/// them as something else: an extra terminal and its shell
/// (K?-more-terminals), joined by them - the terminal's input is the text
/// it shows, its output the keys it sends, and the shell's the other way
/// round. From here on this program has none: `write` and `println!` go
/// to the kernel's log, as for a service, and not into the other
/// program's channel as a stream (the first try's `term` sent its
/// greeting to the shell as keys, bug 1).
pub fn take_standard_streams() -> (Option<Handle>, Option<Handle>) {
    let streams = (stdin(), stdout());
    STREAMS_TAKEN.store(true, Ordering::Relaxed);
    streams
}

/// Standard error's channel, if the parent gave one.
pub fn stderr() -> Option<Handle> {
    flagged_handle(abi::startup::STDERR)
}

/// The program's arguments: what was typed after its name, as whoever
/// started it divided it - `write "my file" hello` gives "my file" and
/// "hello". None at all is an empty list. They arrive as one message,
/// so this reads them once - call it once.
pub fn arguments() -> alloc::vec::Vec<alloc::string::String> {
    command_line().arguments
}

/// The whole command line: the arguments, and the program itself - the
/// name it was started by and its file (abi::startup::ARGUMENTS).
pub struct CommandLine {
    /// What it was started as: "ls", "tools/given". None if whoever
    /// started it did not say.
    pub name: Option<alloc::string::String>,
    /// Its file, as a path from the root - "/ls" - or None: built into
    /// the kernel image, or not said.
    pub file: Option<alloc::string::String>,
    pub arguments: alloc::vec::Vec<alloc::string::String>,
    /// The environment whoever started it gave - `NAME=value` words -
    /// or none (abi::init::ENVIRONMENT). Only C programs look at it.
    pub environment: alloc::vec::Vec<alloc::string::String>,
}

/// The command line, read from its channel. Like `arguments`, which is
/// this without the program's name: call one of the two, once.
pub fn command_line() -> CommandLine {
    let words = |message: &[u8]| -> alloc::vec::Vec<alloc::string::String> {
        abi::arguments::decode(message).map(|word| alloc::string::String::from_utf8_lossy(word).into_owned()).collect()
    };
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut next = || -> Option<alloc::vec::Vec<alloc::string::String>> {
        let channel = flagged_handle(abi::startup::ARGUMENTS)?;
        let (length, _) = receive(channel, &mut message, &mut []).ok()?;
        Some(words(&message[..length]))
    };
    let arguments = next().unwrap_or_default();
    // The program, if init said: what it was started as, and its file.
    // A channel with only the arguments on it is closed by now, so this
    // does not wait.
    let program = next().unwrap_or_default();
    let environment = next().unwrap_or_default();
    let mut program = program.into_iter().filter(|word| !word.is_empty());
    CommandLine { name: program.next(), file: program.next(), arguments, environment }
}

/// Where this program asks for services by name: its channel to the
/// registry, if whoever started it gave it one.
pub fn services() -> Option<services::Services> {
    flagged_handle(abi::startup::SERVICES).map(services::Services::new)
}

/// Its channel to imaged's build-code (abi::startup::CODE, k261-cargo-2),
/// if init handed it one: the signed /bin/rustc only. SEND alone - it
/// can be used here, never handed on.
pub fn build_code() -> Option<Handle> {
    flagged_handle(abi::startup::CODE)
}

/// The channel to the registry the heap asks for "swap" on (K208): the
/// program's own (SERVICES), or - a service's, given among its file's
/// grants - the one its starter said where (abi::startup NAMES_AT,
/// k286-2). Only the heap reads the second: what `services` gives a
/// service's own code is unchanged.
///
/// The second is read only while NAMES_AT_HEAPS is on, and it is off
/// for now (init-watchdog-1).
pub(crate) fn heap_names() -> Option<services::Services> {
    services().or_else(|| names_at().filter(|_| NAMES_AT_HEAPS).and_then(startup_handle).map(services::Services::new))
}

/// Whether a service given its names by NAMES_AT (k286-2: the services
/// with no `uses`) swaps its heap. Off until reclaim tells a page just
/// used from one long idle (init-watchdog-1). It takes a hand per paged
/// object round its pages and no accessed bit, so with these 31 heaps
/// in swap every service, and the shell's chain, had its pages taken
/// again soon after each use, each coming back through swapd's queue
/// behind the swapping program's STOREs. Measured in swap64-test under
/// KVM, on stack-night-2 with init-watchdog-1's watchdog fix:
/// swapcheck 160 in 29209 ticks, services 10-90 s to answer a ping, and
/// the shell reading no keys for over 6 minutes (failed); with this off,
/// 5460 ticks, no service slow, passed in 174 s. init still gives them
/// their names and says where (NAMES_AT), so turning this on again is
/// this line.
///
/// Still off after reclaim-recency-1, though reclaim now keeps a page
/// used since its clock's hand last came by: with this on, swap64-test's
/// first swapcheck 160 took 7217 ticks under KVM (24506 before, 6732
/// with this off), but the test still failed at its second swapcheck -
/// the services' heap pages that stayed idle through the first (no
/// request reached them for minutes) were in swap, and their page-ins
/// waited behind the second one's stores to swapd for minutes: term
/// among them, so the shell read no keys. That is no question of which
/// page reclaim takes; that journal says what is left.
///
/// Still off after its second round, which has swapd answer page-ins
/// before it writes the stores it read (`swapkeep::order`) and the
/// kernel keep places in a pager's channel for them: with this on,
/// swapcheck 160 took 15369-22946 ticks and the services were slow to
/// answer some 350 times, though no page-in waited for a frame or a
/// place in the channel. Each page-in is one read through the file
/// service while swapd writes; a service touching its swapped heap
/// waits that once for each page.
const NAMES_AT_HEAPS: bool = false;

/// The startup handle NAMES_AT names (k286-2), if any: a service's
/// channel to the registry, perhaps after the handles its file grants.
pub(crate) fn names_at() -> Option<u64> {
    abi::startup::names_handle(STARTUP_ARGUMENT.load(Ordering::Relaxed))
}

/// The directory this program was started in (abi::startup::DIRECTORY),
/// for a program that keeps its own (the shell, shell-16) rather than
/// asking `file_service`: None if none was given, or it is not text.
/// The directory arrives as one message: a program calls this or
/// `file_service` (whose `Files::directory` has it), not both.
pub fn start_directory() -> Option<alloc::string::String> {
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let length = match flagged_handle(abi::startup::DIRECTORY).map(|from| receive(from, &mut message, &mut [])) {
        Some(Ok((length, _))) => length,
        _ => return None,
    };
    core::str::from_utf8(&message[..length]).ok().map(alloc::string::String::from)
}

/// The file service, if this program was given it - asked for by its
/// name, "files", which is all a program knows of it: whether that
/// means the channel that can change files or the one that can only
/// read them was decided by whoever started the program. It comes with
/// the directory this program was started in, so that the names it is
/// given mean what they meant to whoever typed them. The directory
/// arrives as one message, like the arguments: call this once.
pub fn file_service() -> Option<files::Files> {
    let services = services()?;
    let channel = services.lookup("files").ok()?;
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let length = match flagged_handle(abi::startup::DIRECTORY).map(|from| receive(from, &mut message, &mut [])) {
        Some(Ok((length, _))) => length,
        _ => 0, // none given: the root
    };
    // Not text? Then the root: a wrong directory would send every name
    // somewhere the user did not mean.
    let directory = core::str::from_utf8(&message[..length]).unwrap_or("");
    let files = files::Files::in_directory(channel, directory);
    Some(with_mounts(files, |name| services.lookup(name).ok(), false))
}

/// Where each service given is mounted in a program's namespace (J62),
/// and its name - the one that can change files, then the read-only
/// one, which a service without one shares:
///
/// - /tmp (J64): another file service, its files in memory. Without
///   it, /tmp is whatever the disk has there.
/// - /mnt (J67): the FAT volume on the disk, by the mnt service.
/// - /mnt/smb (smb-1, K302): the SMB shares an administrator mounted,
///   by smbfs - under /mnt's mount, which the deeper one wins.
/// - /efi (j67-taajfs-1): the system disk's EFI system partition, by the
///   efi service - given to `kernels` and the machine's shell to change,
///   to ls and cat to read; no other program names it.
/// - /dev (J65): the devices' service.
/// - /system (J99): the packages in use, by the packages service.
/// - /proc (J66): the kernel's numbers.
pub const MOUNTS: [(&str, &str, &str); 7] = [
    ("/tmp", "tmp", "tmp.look"),
    ("/mnt", "mnt", "mnt.look"),
    ("/mnt/smb", "smb", "smb.look"),
    ("/efi", "efi", "efi.look"),
    ("/dev", "dev", "dev"),
    ("/system", "packages", "packages"),
    ("/proc", "proc", "proc"),
];

/// `files` with every service of MOUNTS that `lookup` finds mounted
/// where it goes - the read-only ones for `look`. Every program's file
/// service is made so (`file_service`), and the shell's own (a mount
/// left out there, its wildcards and `cd` would not reach into it,
/// though the programs it starts would).
pub fn with_mounts(files: files::Files, lookup: impl Fn(&str) -> Option<Handle>, look: bool) -> files::Files {
    MOUNTS.iter().fold(files, |files, &(at, name, look_name)| {
        match lookup(if look { look_name } else { name }).and_then(|service| files::File::from_handle(service).ok()) {
            Some(service) => files.mounted(at, service).unwrap_or(files),
            None => files,
        }
    })
}

/// Startup handle `n` (counting from 0), if the parent gave that many.
/// They are numbered 1..=count by the ABI.
/// The rights `handle` carries, found out (K147): a copy with one right
/// can be made only if the handle has it, and DUPLICATE. Each test copy
/// is closed at once. 0 for a handle that cannot be copied at all.
pub fn rights_of(handle: Handle) -> u32 {
    let mut held = 0;
    // Of every right there is, not of ALL, which leaves POWER out: asked
    // for ALL's alone, keeper gave init a system handle without POWER,
    // and the power service, granted it, was never started (night-b19).
    for bit in 0..u32::BITS {
        let right = 1u32 << bit;
        if right & abi::rights::KNOWN != 0 {
            if let Ok(copy) = duplicate(handle, right) {
                let _ = close(copy);
                held |= right;
            }
        }
    }
    held
}

/// The record of requests this service died serving (K148,
/// servicefile::crashes): the one page of memory among its startup
/// handles (`grant crashes read write` in its file), mapped for good.
/// With it, whether the last process died serving a request: its hash,
/// and how many times it has died so now.
pub fn crash_record() -> Option<(servicefile::crashes::Crashes<'static>, Option<(u64, u64)>)> {
    let record = (0..abi::SPAWN_HANDLES_MAX).filter_map(startup_handle).find(|&handle| memory_size(handle) == Ok(page_size()))?;
    let base = memory_map(record, true).ok()?;
    const _: () = assert!(servicefile::crashes::WORDS * 8 <= abi::PAGE_SIZE_MIN as usize);
    // SAFETY: a page, mapped writable for as long as the process runs
    // (never unmapped), page-aligned, and the only reference to it made
    // in this process: room for the record's words.
    let words = unsafe { &mut *base.cast::<[u64; servicefile::crashes::WORDS]>() };
    Some(servicefile::crashes::Crashes::open(words))
}

/// The `n`th handle this program was started with - never its group
/// (`startup_group`): a group handed over with abi::startup::GROUP is
/// the last handle, after every one a program looks for by number.
/// Counted in, it was taken for one of them: usbstorage, started by init
/// with a group and without a disk's channels, took the group for the
/// disk's channel (startup handle 2), waited on it, was refused
/// (WrongType) and ended with code 3, five times (night-b1's usb64-test).
pub fn startup_handle(n: u64) -> Option<Handle> {
    (n < STARTUP_HANDLES.load(Ordering::Relaxed)).then_some(n + 1)
}

/// The group of processes this program was started in, if its starter
/// handed one over (abi::startup::GROUP, K100): the last startup handle,
/// kept apart from `startup_handle`'s.
pub fn startup_group() -> Option<Handle> {
    match STARTUP_GROUP.load(Ordering::Relaxed) {
        0 => None,
        group => Some(group),
    }
}

/// The bootstrap channel: by convention, the first startup handle. 0 if
/// there is none.
pub fn bootstrap() -> Handle {
    startup_handle(0).unwrap_or(0)
}

#[doc(hidden)]
pub fn set_startup(count: u64, argument: u64) {
    // A group handed over is the last handle (abi::startup::GROUP): not
    // one of those `startup_handle` numbers.
    let (count, group) = match argument & abi::startup::GROUP != 0 && count > 0 {
        true => (count - 1, count),
        false => (count, 0),
    };
    STARTUP_HANDLES.store(count, Ordering::Relaxed);
    STARTUP_GROUP.store(group, Ordering::Relaxed);
    STARTUP_ARGUMENT.store(argument, Ordering::Relaxed);
    // The version of the system calls this program was built against
    // (K153), stated first. A kernel too old for it refuses: then nothing
    // the program does would mean what it meant.
    if abi::decode(syscall(call::ABI_VERSION, abi::SYSCALLS_VERSION, 0, 0)).is_err() {
        let _ = debug_write(b"this program was built for newer system calls than this kernel has\n");
        exit(-60);
    }
}

pub struct Console;

impl Write for Console {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for chunk in text.as_bytes().chunks(abi::DEBUG_WRITE_MAX as usize) {
            write(chunk).map_err(|_| fmt::Error)?;
        }
        Ok(())
    }
}

/// The same for standard error.
pub struct ErrorConsole;

impl Write for ErrorConsole {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for chunk in text.as_bytes().chunks(abi::DEBUG_WRITE_MAX as usize) {
            write_error(chunk).map_err(|_| fmt::Error)?;
        }
        Ok(())
    }
}

/// Text formatted into a fixed buffer, with no allocation - so printing
/// works even when the heap does not. Writes past the end are cut off
/// (and reported as an error by `write_str`).
pub struct Buffer<const N: usize> {
    bytes: [u8; N],
    length: usize,
}

impl<const N: usize> Buffer<N> {
    pub const fn new() -> Self {
        Buffer { bytes: [0; N], length: 0 }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }
}

impl<const N: usize> Default for Buffer<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> Write for Buffer<N> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let room = N - self.length;
        let n = text.len().min(room);
        self.bytes[self.length..self.length + n].copy_from_slice(&text.as_bytes()[..n]);
        self.length += n;
        if n < text.len() { Err(fmt::Error) } else { Ok(()) }
    }
}

/// Formats everything first, then writes it with one system call. The
/// kernel prints each call whole, so a line cannot be split by another
/// process printing at the same moment - which `format_args`, writing
/// piece by piece, would otherwise allow. Longer text falls back to
/// writing in pieces.
#[doc(hidden)]
pub fn print_args(args: fmt::Arguments) {
    let mut buffer = Buffer::<512>::new();
    if buffer.write_fmt(args).is_ok() {
        let _ = write(buffer.as_bytes());
    } else {
        let _ = Console.write_fmt(args);
    }
}

/// The same, to standard error.
#[doc(hidden)]
pub fn eprint_args(args: fmt::Arguments) {
    let mut buffer = Buffer::<512>::new();
    if buffer.write_fmt(args).is_ok() {
        let _ = write_error(buffer.as_bytes());
    } else {
        let _ = ErrorConsole.write_fmt(args);
    }
}

/// `eprint!` and `eprintln!`: as `print!` and `println!`, to standard
/// error. For complaints and usage lines - whatever is about the
/// program rather than from it - so that `ls nosuch > list` shows the
/// complaint and leaves `list` holding only a listing.
#[macro_export]
macro_rules! eprint {
    ($($arg:tt)*) => { $crate::eprint_args(format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! eprintln {
    () => { $crate::eprint!("\n") };
    ($($arg:tt)*) => { $crate::eprint!("{}\n", format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => { $crate::print_args(format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! println {
    () => { $crate::print!("\n") };
    ($($arg:tt)*) => { $crate::print!("{}\n", format_args!($($arg)*)) };
}

/// Declares the program's `main`: `taaj::program!(main);` with
/// `fn main() -> i64`, whose return value becomes the exit code.
///
/// It defines `_start`, where the kernel starts the program. The kernel
/// enters it with the stack pointer set as if `_start` had just been
/// called, and the number of startup handles and the parent's argument
/// where the calling convention puts a function's first two arguments
/// (RDI and RSI on x86_64, x0 and x1 on AArch64) - so it is an
/// ordinary function.
#[macro_export]
macro_rules! program {
    ($main:path) => {
        #[no_mangle]
        pub extern "C" fn _start(startup_handles: u64, argument: u64) -> ! {
            $crate::set_startup(startup_handles, argument);
            $crate::exit($main())
        }
    };
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    eprintln!("panic: {info}");
    exit(-2)
}

// user.ld, every program's linker script, is given to the linker by
// rustflags (.cargo/config.toml: -C link-arg=-Tuser/user.ld), which cargo
// does not watch. Read here, it is in this crate's dep-info, so a change
// to it builds this crate and links every program again - as the build
// script's rerun-if-changed did until buildrs-1. (A const nothing uses:
// none of its bytes are in any program.) No build script: cargo hashes
// the builder's name into its crate, and so into every program (the
// buildrs-1 journal entry).
const _: &[u8] = include_bytes!("../user.ld");
