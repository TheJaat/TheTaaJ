//! The kernel's half of signals: what signal.c (the C half - handlers,
//! masks, sigaction) needs the kernel for, and the calls that are only
//! a system call: alarm and pause.
//!
//! How a signal reaches a C program (abi::signal has the kernel's
//! side): signal.c tells the kernel, with `__taaj_signal_setup`, where
//! to deliver the signals it catches - `__taaj_signal_entry`, a few
//! instructions of assembly in signal.c - and which those are. The
//! kernel interrupts a thread on its way back to the program, and
//! starts it at the entry instead, on its own stack, with the signal
//! and the registers it had. The entry saves the floating-point
//! registers, calls signal.c's `__taaj_signal_dispatch` - which runs
//! the handler, or makes the signal wait if it is blocked - and then
//! asks the kernel to put everything back (signal_return).

use core::ffi::{c_int, c_uint, c_void};

use crate::errno::{errno, EFAULT, EINTR, EINVAL, ENOMEM, EPERM};
use core::sync::atomic::Ordering;

/// `__taaj_signal_setup(entry, caught, ignored, on_stack)`: tells the
/// kernel how this program takes signals (abi::call::SIGNAL_SETUP) -
/// `on_stack` the signals whose handler asked for SA_ONSTACK. 0, or -1.
#[no_mangle]
pub extern "C" fn __taaj_signal_setup(entry: u64, caught: u64, ignored: u64, on_stack: u64) -> c_int {
    // The descriptor table made now, not by a handler's first write: it
    // asks for the file service, three calls of a message's room (16 KiB,
    // K63) each, deep - more than a signal stack holds (ground's stack
    // overflow caught on SIGSTKSZ's 64 KiB).
    // Only once: this runs again at every signal's delivery (signal.c's
    // `tell_kernel`), and the table's lock taken there could be one the
    // interrupted code holds (wake-lost-1; `descriptors::with` now keeps
    // handlers off while it is held, but a delivery need not wait for
    // another thread's hold either).
    if caught != 0 && !crate::descriptors::made() {
        crate::descriptors::with(|_| ());
    }
    if taaj::signal_setup(entry, caught, ignored, on_stack).is_ok() { 0 } else { -1 }
}

/// `__taaj_signal_nocldstop(on)`: SIGCHLD for a child's stops and
/// continues too (0, the default) or only for its end (1) - sigaction's
/// SA_NOCLDSTOP on SIGCHLD (K45, abi::call::SIGNAL_NOCLDSTOP). 0, or -1
/// with nothing changed.
#[no_mangle]
pub extern "C" fn __taaj_signal_nocldstop(on: c_int) -> c_int {
    if taaj::signal_nocldstop(on != 0).is_ok() { 0 } else { -1 }
}

/// `__taaj_signal_refuse(refuse)`: whether the running thread takes its
/// process's signals (SIGNALS_REFUSE) - signal.c's hand-off of one
/// signal to another thread, for a moment.
#[no_mangle]
pub extern "C" fn __taaj_signal_refuse(refuse: c_int) {
    let _ = taaj::signals_refuse(refuse != 0);
}

/// `__taaj_signal_wait(word, seen, ns)`: waits while `*word` is `seen`,
/// for at most `ns` nanoseconds - once: woken, interrupted or timed out,
/// it returns, and the caller looks again.
///
/// # Safety
/// `word` must point to a live, 4-byte-aligned word.
#[no_mangle]
pub unsafe extern "C" fn __taaj_signal_wait(word: *const u32, seen: u32, ns: u64) {
    // SAFETY: the caller's promise; an AtomicU32 has a u32's layout.
    let word = unsafe { &*(word as *const core::sync::atomic::AtomicU32) };
    let _ = taaj::futex_wait_ns_once(word, seen, taaj::monotonic_ns().saturating_add(ns));
}

/// `__taaj_signal_wake(word)`: wakes every thread waiting on `word`.
///
/// # Safety
/// `word` must point to a live, 4-byte-aligned word.
#[no_mangle]
pub unsafe extern "C" fn __taaj_signal_wake(word: *const u32) {
    // SAFETY: the caller's promise.
    let word = unsafe { &*(word as *const core::sync::atomic::AtomicU32) };
    let _ = taaj::futex_wake(word, u32::MAX);
}

/// signal.h's stack_t, as Linux lays it out.
#[repr(C)]
pub struct StackT {
    ss_sp: *mut c_void,
    ss_flags: c_int,
    ss_size: usize,
}

const SS_ONSTACK: c_int = 1;
const SS_DISABLE: c_int = 2;
/// signal.h's MINSIGSTKSZ: what the kernel asks for at least.
const MINSIGSTKSZ: usize = abi::SIGNAL_STACK_MIN as usize;

/// The stack pointer now, near enough: the address of a local.
fn stack_pointer() -> usize {
    let here = 0u8;
    core::hint::black_box(&here) as *const u8 as usize
}

/// `sigaltstack(new, old)`: this thread's signal stack - where a signal
/// whose handler was installed with SA_ONSTACK runs. The one place a
/// handler can run when the thread's own stack has overflowed: the
/// kernel has no room there for the signal's context.
///
/// `*old` says what it was: SS_DISABLE if none, SS_ONSTACK if this
/// thread is running on it now. A `new` with SS_DISABLE removes it;
/// otherwise it must be at least MINSIGSTKSZ bytes (ENOMEM), and it
/// can't be changed while running on it (EPERM). EINVAL for other flags.
///
/// # Safety
/// `new` and `old` null or valid; `new`'s memory the thread's to use.
#[no_mangle]
pub unsafe extern "C" fn sigaltstack(new: *const StackT, old: *mut StackT) -> c_int {
    let (base, size) = crate::threads::signal_stack();
    let on_it = size != 0 && (base..base + size).contains(&stack_pointer());
    // SAFETY: the caller's promise.
    if let Some(old) = unsafe { old.as_mut() } {
        old.ss_sp = base as *mut c_void;
        old.ss_size = size;
        old.ss_flags = if size == 0 { SS_DISABLE } else if on_it { SS_ONSTACK } else { 0 };
    }
    // SAFETY: the caller's promise.
    let Some(new) = (unsafe { new.as_ref() }) else { return 0 };
    if new.ss_flags & !(SS_DISABLE | SS_ONSTACK) != 0 {
        return crate::descriptors::fail(EINVAL);
    }
    if on_it {
        return crate::descriptors::fail(EPERM);
    }
    let wanted = if new.ss_flags & SS_DISABLE != 0 {
        (0, 0)
    } else if new.ss_size < MINSIGSTKSZ {
        return crate::descriptors::fail(ENOMEM);
    } else {
        (new.ss_sp as usize, new.ss_size)
    };
    match taaj::signal_stack(wanted.0 as u64, wanted.1 as u64) {
        Ok(()) => {
            crate::threads::set_signal_stack(wanted);
            0
        }
        Err(_) => crate::descriptors::fail(EFAULT),
    }
}

/// `__taaj_signal_self(signal)`: sends `signal` to this program, through
/// the kernel - which delivers it, if it is caught, before this
/// returns; ends the program, if that is what it does. 0, or -1 with
/// errno: EINVAL for a number that is no signal. A real-time signal
/// with abi::signal::QUEUE_MAX waiting is not refused - kill's SI_USER
/// merges, as on Linux (the kernel's `Queue::put`; sigqueue-1, the
/// second review, finding 8): kill(getpid(), SIGRTMIN) was EINVAL then.
#[no_mangle]
pub extern "C" fn __taaj_signal_self(signal: c_int) -> c_int {
    match taaj::signal_send(abi::signal::SELF, signal as u64) {
        Ok(()) => 0,
        Err(error) => crate::descriptors::fail(send_errno(error)),
    }
}

/// An error of a send as errno's number: EAGAIN for a real-time signal
/// the target has abi::signal::QUEUE_MAX of waiting (sigqueue), EPERM
/// for a code it may not be sent or a handle without the right to
/// signal it, ESRCH for a handle that names no process (TheJat-WSL's
/// review of sigqueue-1, finding 6: it was EINVAL), EINVAL for the rest
/// (a signal out of range). A child that has ended but not been waited
/// for is still there: the kernel takes the send, and drops it, as
/// Linux does for a zombie.
pub(crate) fn send_errno(error: abi::Error) -> c_int {
    match error {
        abi::Error::QueueFull => crate::errno::EAGAIN,
        abi::Error::AccessDenied => EPERM,
        abi::Error::InvalidHandle | abi::Error::WrongType | abi::Error::NotFound => crate::errno::ESRCH,
        _ => EINVAL,
    }
}

/// `__taaj_signal_queue_self(info)` (sigqueue-1): `info`'s signal to
/// this program with `info` - what the handler is told, as it is: a
/// program's word to itself (abi::call::SIGNAL_QUEUE). 0, or an error
/// number.
///
/// # Safety
/// `info` must point to an abi::signal::Info.
#[no_mangle]
pub unsafe extern "C" fn __taaj_signal_queue_self(info: *const abi::signal::Info) -> c_int {
    // SAFETY: the caller's promise.
    match taaj::signal_queue(abi::signal::SELF, unsafe { &*info }) {
        Ok(()) => 0,
        Err(error) => send_errno(error),
    }
}

/// `__taaj_signal_hold(mask)` (sigqueue-1): the real-time signals every
/// thread blocks, kept pending by the kernel (abi::call::SIGNAL_HOLD).
#[no_mangle]
pub extern "C" fn __taaj_signal_hold(mask: u64) {
    let _ = taaj::signal_hold(mask & abi::signal::REALTIME);
}

/// `__taaj_signal_take(set, info, word, seen, ns)` (sigqueue-1, for
/// sigtimedwait): a signal of `set` the kernel holds (SIGNAL_HOLD),
/// taken, its info at `info`: its number, or 0. With `word` not null
/// and none held, waits first - while `*word` is `seen`, at most `ns`
/// nanoseconds, or until a signal of `set` is held - and returns 0: the
/// caller looks again.
///
/// # Safety
/// `info` must point to an abi::signal::Info; `word`, if not null, to
/// a live, 4-byte-aligned word.
#[no_mangle]
pub unsafe extern "C" fn __taaj_signal_take(set: u64, info: *mut abi::signal::Info, word: *const u32, seen: u32, ns: u64) -> c_int {
    // SAFETY: the caller's promise; an AtomicU32 has a u32's layout.
    let wait = unsafe { (word as *const core::sync::atomic::AtomicU32).as_ref() }
        .map(|word| (word, seen, taaj::monotonic_ns().saturating_add(ns)));
    // SAFETY: the caller's promise.
    match taaj::signal_take(set, unsafe { &mut *info }, wait) {
        Ok(signal) => signal as c_int,
        Err(_) => 0,
    }
}

/// `alarm(seconds)`: SIGALRM in that many seconds, in place of any alarm
/// set before; 0 only cancels. Returns the seconds the one before had
/// left, rounded up - or 0 if there was none.
#[no_mangle]
pub extern "C" fn alarm(seconds: c_uint) -> c_uint {
    let left = taaj::alarm(u64::from(seconds) * 1_000_000_000).unwrap_or(0);
    crate::timers::forget_interval(); // one alarm per process: this one is once
    left.div_ceil(1_000_000_000) as c_uint
}

/// `pause()`: waits for a signal - one that runs a handler on this
/// thread, that is: one that ends the program never comes back here.
/// Always -1 with EINTR.
///
/// The wait is on this thread's count of handlers run (interrupt.rs,
/// Rule::Always): a wake-up for a signal that ran no handler here - one
/// another thread takes, or this one keeps pending, or hands on - waits
/// on (eintr-1). It was any wake-up: in CPython's test_signal,
/// test_itimer_real's pause() returned while SIGALRM was still being
/// handed to it from regrtest's watchdog thread, before the handler ran.
#[no_mangle]
pub extern "C" fn pause() -> c_int {
    let unless = crate::interrupt::Unless::now(crate::interrupt::Rule::Always);
    loop {
        match unless.wait(&[], None) {
            Err(taaj::Error::Interrupted) => break,
            // Refused (no such wait): a sleep a signal cuts short, and
            // the count looked at.
            Err(_) => {
                taaj::sleep_unless_signalled(abi::TICKS_PER_SECOND);
                if unless.ran() {
                    break;
                }
            }
            Ok(_) => {}
        }
    }
    errno.store(EINTR, Ordering::Relaxed);
    -1
}
