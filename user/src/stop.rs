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
    ASKED.load(Ordering::Acquire)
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
    let free = SERVING.iter().any(|slot| slot.compare_exchange(0, id, Ordering::AcqRel, Ordering::Acquire).is_ok());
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
/// it runs between any two instructions of the program.
extern "C" fn on_term() {
    ASKED.store(true, Ordering::Release);
    for slot in &SERVING {
        let id = slot.load(Ordering::Acquire);
        if id != 0 {
            let _ = crate::thread_interrupt(id);
        }
    }
}

// The entry the kernel calls (kernel64's signals.rs): the signal in the
// first argument register, the saved context in the second. The context
// holds every register and SIGNAL_RETURN puts them all back, so the
// callee-saved register kept for it, and the stack pointer aligned for
// the call, need not be restored.
#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".global taaj_stop_entry",
    "taaj_stop_entry:",
    "mov rbx, rsi",
    "and rsp, -16",
    "call {on_term}",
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
    "bl {on_term}",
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
    "call {on_term}",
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
