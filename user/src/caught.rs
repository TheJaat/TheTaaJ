//! Signals caught as flags (winch-1): the simplest way a Rust program
//! catches one - its entry sets the signal's bit in `CAUGHT`, and goes
//! straight back to what the thread was doing (SIGNAL_RETURN). The
//! program looks at the bits when it likes (`take`). taaj's waits and
//! sleeps cut short by a signal are made again (`restarting`), so a
//! program waiting for one looks at the bits between short waits.
//!
//! The shell's traps work this way (its `signals` module keeps what
//! `trap` chose on top of these bits); `ptytest winch` waits for
//! SIGWINCH so. Programs written in C have libc's `signal` and
//! `sigaction` instead.
//!
//! One entry for every signal and every thread of the process: the bits
//! say which signals came, not how often or to which thread.

use core::sync::atomic::{AtomicU64, Ordering};

/// Bit n: signal n came, and has not been taken since.
pub static CAUGHT: AtomicU64 = AtomicU64::new(0);

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".global taaj_caught_signal_entry",
    "taaj_caught_signal_entry:",
    // rdi the signal, rsi the context (kernel64 signals.rs).
    "lock bts qword ptr [rip + {caught}], rdi",
    "mov rdi, rsi",
    "mov eax, {back}",
    "syscall",
    "ud2",
    caught = sym CAUGHT,
    back = const abi::call::SIGNAL_RETURN,
);

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".global taaj_caught_signal_entry",
    "taaj_caught_signal_entry:",
    // x0 the signal, x1 the context; x9-x12 are free - the context
    // has every register, and signal_return puts them all back.
    "mov x9, #1",
    "lsl x9, x9, x0",
    "adrp x10, {caught}",
    "add x10, x10, :lo12:{caught}",
    "2: ldxr x11, [x10]",
    "orr x11, x11, x9",
    "stxr w12, x11, [x10]",
    "cbnz w12, 2b",
    "mov x0, x1",
    "mov x8, #{back}",
    "svc #0",
    "brk #0",
    caught = sym CAUGHT,
    back = const abi::call::SIGNAL_RETURN,
);

#[cfg(target_arch = "riscv64")]
core::arch::global_asm!(
    ".global taaj_caught_signal_entry",
    "taaj_caught_signal_entry:",
    // a0 the signal, a1 the context; the t registers are free - the
    // context has every register, and signal_return puts them all
    // back. The call: its number in a7, the context in a0.
    "li t0, 1",
    "sll t0, t0, a0",
    "lla t1, {caught}",
    "amoor.d.aqrl zero, t0, (t1)",
    "mv a0, a1",
    "li a7, {back}",
    "ecall",
    "unimp",
    caught = sym CAUGHT,
    back = const abi::call::SIGNAL_RETURN,
);

// LoongArch64 (K170, k170-loong-1): as RISC-V's. a0 the signal, a1
// the context; t0-t2 are free, as there. `amor_db.d` is the atomic OR
// with full barriers (RISC-V's .aqrl); its old value, unused, goes to
// t2 - not to $zero, whose use as the destination the manual leaves
// to the implementation.
#[cfg(target_arch = "loongarch64")]
core::arch::global_asm!(
    ".global taaj_caught_signal_entry",
    "taaj_caught_signal_entry:",
    "ori $t0, $zero, 1",
    "sll.d $t0, $t0, $a0",
    "la.pcrel $t1, {caught}",
    "amor_db.d $t2, $t0, $t1",
    "move $a0, $a1",
    "ori $a7, $zero, {back}",
    "syscall 0",
    "break 0",
    caught = sym CAUGHT,
    back = const abi::call::SIGNAL_RETURN,
);

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64", target_arch = "loongarch64"))]
extern "C" {
    fn taaj_caught_signal_entry();
}

/// The entry's address, for `signal_setup`; None where there is none
/// for this CPU.
pub fn entry() -> Option<u64> {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64", target_arch = "loongarch64"))]
    {
        Some(taaj_caught_signal_entry as *const () as usize as u64)
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64", target_arch = "loongarch64")))]
    {
        None
    }
}

/// Catches the signals of `signals` (abi::signal::bit's) from now on, the
/// rest as by default - a process has one choice of what it catches, so
/// this replaces any made before. False where there is no entry for this
/// CPU, or the kernel refused.
pub fn catch(signals: u64) -> bool {
    entry().is_some_and(|entry| crate::signal_setup(entry, signals, 0, 0).is_ok())
}

/// Whether `signal` came since it was last taken; taken now.
pub fn take(signal: u64) -> bool {
    signal < 64 && CAUGHT.fetch_and(!(1 << signal), Ordering::AcqRel) & (1 << signal) != 0
}
