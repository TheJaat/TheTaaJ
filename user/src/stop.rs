//! A service told to stop (K16, k16-1): SIGTERM caught, so that a
//! driver finishes what it holds before it ends.
//!
//! Since stop-1, init stops a service with SIGTERM, waits its grace
//! (3 s, at shutdown at most 10 s for all), then SIGKILL - at shutdown,
//! and for `service stop`. A Rust program that never called
//! `signal_setup` is ended at once by the TERM: right for most, wrong
//! for a disk's driver that has writes in flight or in its disk's write
//! cache. The system disk's driver is also asked SHUT_DOWN first (its
//! `finish` line), but a second disk or a USB stick mounted for data is
//! not, and lost what its cache held.
//!
//! `catch` installs a signal entry for SIGTERM alone: it sets `asked`,
//! and interrupts the wait of every thread that called `serve_here`. A
//! wait that has begun ends Interrupted; one about to begin ends so at
//! once (THREAD_INTERRUPT asks first and wakes after: abi), so a TERM
//! that comes between a look at `asked` and the wait is not missed. The
//! waits here (`wait`, `wait_until`) give that back as `Stop`; taaj's
//! other waits restart on Interrupted as before, so a driver's waits in
//! the middle of a disk command are not cut short.
//!
//! The watchdog does not come here: it kills at once (STOPPED), as
//! before - a driver it stops is one that stopped answering.

use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::{Error, Handle};

/// Set by the entry: SIGTERM came.
static ASKED: AtomicBool = AtomicBool::new(false);
/// The threads whose waits SIGTERM ends (kernel thread numbers; 0 free).
const THREADS: usize = 16;
static SERVING: [AtomicU64; THREADS] = [const { AtomicU64::new(0) }; THREADS];

/// What a wait here came to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Waited {
    /// The handle at this index is ready.
    Ready(usize),
    /// The deadline passed.
    TimedOut,
    /// SIGTERM came: finish and end.
    Stop,
}

/// Whether SIGTERM has come.
pub fn asked() -> bool {
    ASKED.load(Ordering::SeqCst)
}

/// Catches SIGTERM from now on (this process's only caught signal; the
/// rest as by default). False where there is no entry for this CPU (a
/// TERM then ends the program at once, as before) or the kernel refused.
pub fn catch() -> bool {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64"))]
    {
        let entry = taaj_stop_entry as *const () as usize as u64;
        crate::signal_setup(entry, abi::signal::bit(abi::signal::SIGTERM), 0, 0).is_ok()
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64")))]
    {
        false
    }
}

/// This thread's waits here end with `Stop` when SIGTERM comes. False if
/// THREADS threads have already said so.
pub fn serve_here() -> bool {
    let Ok(id) = crate::sched_get(abi::sched::THREAD, 0, abi::sched::THREAD_ID) else { return false };
    // SeqCst here and in `on_term` (the review of k16-1): each side
    // stores, then loads what the other stores - the slot, then ASKED;
    // ASKED, then the slots. Release and Acquire do not keep a store
    // from passing a later load (the store buffer), so both could miss
    // the other and the TERM interrupt nobody; SeqCst rules that out.
    let free = SERVING.iter().any(|slot| slot.compare_exchange(0, id, Ordering::SeqCst, Ordering::SeqCst).is_ok());
    // Registered after a TERM that came first: that one interrupted
    // nobody here, so this thread's next wait must see it all the same.
    if free && asked() {
        let _ = crate::thread_interrupt(id);
    }
    free
}

/// As `object_wait`: until one of `handles` is ready - or SIGTERM.
pub fn wait(handles: &[Handle]) -> Result<Waited, Error> {
    waited(|| crate::object_wait_once(handles, None))
}

/// As `object_wait_until`: until one of `handles` is ready, the tick
/// count reaches `deadline`, or SIGTERM.
pub fn wait_until(handles: &[Handle], deadline: u64) -> Result<Waited, Error> {
    waited(|| crate::object_wait_once(handles, Some(deadline)))
}

/// As `crate::port_wait`: until an event comes on `port` (its key in
/// `keys`), the tick count reaches `deadline`, or SIGTERM - which ends
/// it as a deadline passed would, Ok(None): the caller looks at `asked`
/// (write-batch-1: the file service, whose loop commits what it holds
/// and ends). Without `catch` it is `crate::port_wait`.
pub fn port_wait(port: Handle, keys: &mut [u64], deadline: Option<u64>) -> Result<Option<usize>, Error> {
    loop {
        if asked() {
            return Ok(None);
        }
        match crate::port_wait_once(port, keys, deadline) {
            Err(Error::Interrupted) => continue,
            other => return other,
        }
    }
}

fn waited(mut once: impl FnMut() -> Result<Option<usize>, Error>) -> Result<Waited, Error> {
    loop {
        if asked() {
            return Ok(Waited::Stop);
        }
        match once() {
            Ok(Some(n)) => return Ok(Waited::Ready(n)),
            Ok(None) => return Ok(Waited::TimedOut),
            // Another signal's, or THREAD_INTERRUPT's for another reason:
            // the wait goes on, as `restarting` would. Ours is `asked`.
            Err(Error::Interrupted) => continue,
            Err(error) => return Err(error),
        }
    }
}

/// The entry's Rust half: SIGTERM came. Only atomics and system calls -
/// it runs between any two instructions of the program. Reached only
/// from a CPU's entry below; a CPU without one (i686, K175; PowerPC64,
/// k171-1: built, no kernel yet) has `catch` answer false instead.
#[cfg_attr(not(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64")), allow(dead_code))]
extern "C" fn on_term() {
    ASKED.store(true, Ordering::SeqCst);
    for slot in &SERVING {
        let id = slot.load(Ordering::SeqCst);
        if id != 0 {
            let _ = crate::thread_interrupt(id);
        }
    }
}

// The entry the kernel calls (kernel64's signals.rs): the signal in the
// first argument register, the saved context in the second. The context
// holds every general register and SIGNAL_RETURN puts them all back, so
// the callee-saved register kept for it, and the stack pointer aligned
// for the call, need not be restored.
//
// The floating-point and vector registers are not in the kernel's
// context: the entry must keep them (signals.rs says so; libc's
// `__taaj_signal_entry` does). `on_term` is atomics and system calls,
// but compiled code may use them for anything (a copy, a compare), so
// each entry saves them around the call (the review of k16-1):
// - x86_64: fxsave64's 512 bytes - x87, MXCSR, XMM0-15: all a program
//   built for the baseline x86-64 uses, and taaj's targets are; legacy
//   SSE leaves YMM's upper halves as they were. And `cld`: compiled code
//   expects the direction flag clear, whatever the program had.
// - AArch64: q0-q31, FPSR and FPCR (528 bytes, as libc's).
// - RISC-V (rv64gc, lp64d): f0-f31 and FCSR (272 bytes).
#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".global taaj_stop_entry",
    "taaj_stop_entry:",
    "cld",
    "mov rbx, rsi",
    "and rsp, -16",
    "sub rsp, 512",
    "fxsave64 [rsp]",
    "call {on_term}",
    "fxrstor64 [rsp]",
    "mov rdi, rbx",
    "mov eax, {back}",
    "syscall",
    "ud2",
    on_term = sym on_term,
    back = const abi::call::SIGNAL_RETURN,
);

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".global taaj_stop_entry",
    "taaj_stop_entry:",
    "mov x19, x1",
    "mov x9, sp",
    "and x9, x9, #~15",
    "mov sp, x9",
    "sub sp, sp, #528",
    "stp q0, q1, [sp, #16]",
    "stp q2, q3, [sp, #48]",
    "stp q4, q5, [sp, #80]",
    "stp q6, q7, [sp, #112]",
    "stp q8, q9, [sp, #144]",
    "stp q10, q11, [sp, #176]",
    "stp q12, q13, [sp, #208]",
    "stp q14, q15, [sp, #240]",
    "stp q16, q17, [sp, #272]",
    "stp q18, q19, [sp, #304]",
    "stp q20, q21, [sp, #336]",
    "stp q22, q23, [sp, #368]",
    "stp q24, q25, [sp, #400]",
    "stp q26, q27, [sp, #432]",
    "stp q28, q29, [sp, #464]",
    "stp q30, q31, [sp, #496]",
    "mrs x9, fpsr",
    "mrs x10, fpcr",
    "stp x9, x10, [sp]",
    "bl {on_term}",
    "ldp x9, x10, [sp]",
    "msr fpsr, x9",
    "msr fpcr, x10",
    "ldp q0, q1, [sp, #16]",
    "ldp q2, q3, [sp, #48]",
    "ldp q4, q5, [sp, #80]",
    "ldp q6, q7, [sp, #112]",
    "ldp q8, q9, [sp, #144]",
    "ldp q10, q11, [sp, #176]",
    "ldp q12, q13, [sp, #208]",
    "ldp q14, q15, [sp, #240]",
    "ldp q16, q17, [sp, #272]",
    "ldp q18, q19, [sp, #304]",
    "ldp q20, q21, [sp, #336]",
    "ldp q22, q23, [sp, #368]",
    "ldp q24, q25, [sp, #400]",
    "ldp q26, q27, [sp, #432]",
    "ldp q28, q29, [sp, #464]",
    "ldp q30, q31, [sp, #496]",
    "mov x0, x19",
    "mov x8, #{back}",
    "svc #0",
    "brk #0",
    on_term = sym on_term,
    back = const abi::call::SIGNAL_RETURN,
);

#[cfg(target_arch = "riscv64")]
core::arch::global_asm!(
    ".global taaj_stop_entry",
    "taaj_stop_entry:",
    "mv s1, a1",
    "andi sp, sp, -16",
    "addi sp, sp, -272",
    "fsd f0, 0(sp)",
    "fsd f1, 8(sp)",
    "fsd f2, 16(sp)",
    "fsd f3, 24(sp)",
    "fsd f4, 32(sp)",
    "fsd f5, 40(sp)",
    "fsd f6, 48(sp)",
    "fsd f7, 56(sp)",
    "fsd f8, 64(sp)",
    "fsd f9, 72(sp)",
    "fsd f10, 80(sp)",
    "fsd f11, 88(sp)",
    "fsd f12, 96(sp)",
    "fsd f13, 104(sp)",
    "fsd f14, 112(sp)",
    "fsd f15, 120(sp)",
    "fsd f16, 128(sp)",
    "fsd f17, 136(sp)",
    "fsd f18, 144(sp)",
    "fsd f19, 152(sp)",
    "fsd f20, 160(sp)",
    "fsd f21, 168(sp)",
    "fsd f22, 176(sp)",
    "fsd f23, 184(sp)",
    "fsd f24, 192(sp)",
    "fsd f25, 200(sp)",
    "fsd f26, 208(sp)",
    "fsd f27, 216(sp)",
    "fsd f28, 224(sp)",
    "fsd f29, 232(sp)",
    "fsd f30, 240(sp)",
    "fsd f31, 248(sp)",
    "frcsr t0",
    "sd t0, 256(sp)",
    "call {on_term}",
    "ld t0, 256(sp)",
    "fscsr t0",
    "fld f0, 0(sp)",
    "fld f1, 8(sp)",
    "fld f2, 16(sp)",
    "fld f3, 24(sp)",
    "fld f4, 32(sp)",
    "fld f5, 40(sp)",
    "fld f6, 48(sp)",
    "fld f7, 56(sp)",
    "fld f8, 64(sp)",
    "fld f9, 72(sp)",
    "fld f10, 80(sp)",
    "fld f11, 88(sp)",
    "fld f12, 96(sp)",
    "fld f13, 104(sp)",
    "fld f14, 112(sp)",
    "fld f15, 120(sp)",
    "fld f16, 128(sp)",
    "fld f17, 136(sp)",
    "fld f18, 144(sp)",
    "fld f19, 152(sp)",
    "fld f20, 160(sp)",
    "fld f21, 168(sp)",
    "fld f22, 176(sp)",
    "fld f23, 184(sp)",
    "fld f24, 192(sp)",
    "fld f25, 200(sp)",
    "fld f26, 208(sp)",
    "fld f27, 216(sp)",
    "fld f28, 224(sp)",
    "fld f29, 232(sp)",
    "fld f30, 240(sp)",
    "fld f31, 248(sp)",
    "mv a0, s1",
    "li a7, {back}",
    "ecall",
    "unimp",
    on_term = sym on_term,
    back = const abi::call::SIGNAL_RETURN,
);

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64"))]
extern "C" {
    fn taaj_stop_entry();
}
