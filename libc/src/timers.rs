//! Timers: `clock_nanosleep`, `setitimer`/`getitimer` and the POSIX
//! `timer_*` calls (MaK-WSL/sched's K24, journal entry 128), over the
//! kernel's SLEEP_UNTIL and ALARM - both exact to the nanosecond the
//! one-shot timer gives, not to the 10 ms tick.
//!
//! A process has one alarm in the kernel: `alarm` and
//! `setitimer(ITIMER_REAL)` both set it, and setting one replaces the
//! other. Only ITIMER_REAL exists - the CPU-time timers ITIMER_VIRTUAL
//! and ITIMER_PROF are EINVAL. The POSIX timers (`timer_create`, K191)
//! are apart from it, as on Linux: several, each with its own
//! notification, run by a thread of libc's own (below).

use core::ffi::{c_int, c_long, c_void};
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use crate::threads::QuietMutex;

use crate::descriptors::fail;
use crate::errno::{EAGAIN, EINTR, EINVAL};
use crate::system::{timespec, TimeT, Timespec, Timeval};

const CLOCK_REALTIME: c_int = 0;
const CLOCK_MONOTONIC: c_int = 1;
const TIMER_ABSTIME: c_int = 1;
const ITIMER_REAL: c_int = 0;
const SIGEV_SIGNAL: c_int = 0;
const SIGALRM: c_int = 14;
const NANOS: u64 = 1_000_000_000;

/// The interval of the alarm set last, which the kernel does not say
/// back (it says what is left): for getitimer and timer_gettime.
static INTERVAL: AtomicU64 = AtomicU64::new(0);

/// `alarm` set an alarm that rings once.
pub(crate) fn forget_interval() {
    INTERVAL.store(0, Ordering::Relaxed);
}

/// A timespec as nanoseconds; None if it is negative or its nanoseconds
/// are not below a second.
fn nanoseconds(t: &Timespec) -> Option<u64> {
    if t.tv_sec < 0 || !(0..1_000_000_000).contains(&t.tv_nsec) {
        return None;
    }
    Some((t.tv_sec as u64).saturating_mul(NANOS).saturating_add(t.tv_nsec as u64))
}

/// A time on `clock`, made a time on the monotonic clock - the one the
/// kernel sleeps by. None for a clock that cannot be slept by.
fn monotonic_of(clock: c_int, at: u64) -> Option<u64> {
    match clock {
        CLOCK_MONOTONIC => Some(at),
        // The time of day is the monotonic time plus a fixed offset (the
        // real-time clock at boot), so a time of day converts exactly.
        CLOCK_REALTIME => Some(at.saturating_sub(taaj::realtime_ns().saturating_sub(taaj::monotonic_ns()))),
        _ => None,
    }
}

/// `clock_nanosleep(clock, flags, wanted, left)`: nanosleep on `clock`,
/// until an absolute time with TIMER_ABSTIME. An error number, not
/// errno: EINTR (with the time not slept in `*left`, when relative) if
/// a signal handler ran; EINVAL for a bad time or a clock other than
/// CLOCK_MONOTONIC and CLOCK_REALTIME.
///
/// # Safety
/// `wanted` must be valid for reading, `left` null or valid for writing.
#[no_mangle]
pub unsafe extern "C" fn clock_nanosleep(clock: c_int, flags: c_int, wanted: *const Timespec, left: *mut Timespec) -> c_int {
    // SAFETY: the caller's promise.
    let Some(length) = nanoseconds(unsafe { &*wanted }) else { return EINVAL };
    let absolute = flags & TIMER_ABSTIME != 0;
    let end = if absolute { monotonic_of(clock, length) } else { monotonic_of(clock, 0).map(|_| taaj::monotonic_ns().saturating_add(length)) };
    let Some(end) = end else { return EINVAL };
    if taaj::sleep_until_ns(end) {
        return 0;
    }
    if !absolute && !left.is_null() {
        // SAFETY: the caller's promise, and it is not null.
        unsafe { left.write(timespec(end.saturating_sub(taaj::monotonic_ns()))) };
    }
    EINTR
}

/// `struct itimerval`, as sys/time.h declares it.
#[repr(C)]
pub struct Itimerval {
    it_interval: Timeval,
    it_value: Timeval,
}

fn from_timeval(t: &Timeval) -> Option<u64> {
    if t.tv_sec < 0 || !(0..1_000_000).contains(&t.tv_usec) {
        return None;
    }
    Some((t.tv_sec as u64).saturating_mul(NANOS).saturating_add(t.tv_usec as u64 * 1000))
}

fn timeval(nanoseconds: u64) -> Timeval {
    // Rounded up, as setitimer's old value is: a time left is never 0
    // while the alarm is still to ring.
    let micros = nanoseconds.div_ceil(1000);
    Timeval { tv_sec: (micros / 1_000_000) as TimeT, tv_usec: (micros % 1_000_000) as c_long }
}

/// Sets the alarm to ring in `value` and then every `interval` (0: once;
/// `value` 0: none); what the one before had left, and its interval.
fn set_alarm(value: u64, interval: u64) -> Option<(u64, u64)> {
    let left = taaj::alarm_every(value, if value == 0 { 0 } else { interval }).ok()?;
    let before = INTERVAL.swap(if value == 0 { 0 } else { interval }, Ordering::Relaxed);
    Some((left, if left == 0 { 0 } else { before }))
}

/// `setitimer(ITIMER_REAL, new, old)`: SIGALRM after `it_value`, then
/// every `it_interval`; a zero `it_value` stops it. -1 with EINVAL for
/// another timer or a bad time.
///
/// # Safety
/// `new` must be valid for reading, `old` null or valid for writing.
#[no_mangle]
pub unsafe extern "C" fn setitimer(which: c_int, new: *const Itimerval, old: *mut Itimerval) -> c_int {
    if which != ITIMER_REAL || new.is_null() {
        return fail(EINVAL);
    }
    // SAFETY: the caller's promise.
    let new = unsafe { &*new };
    let (Some(value), Some(interval)) = (from_timeval(&new.it_value), from_timeval(&new.it_interval)) else {
        return fail(EINVAL);
    };
    let Some((left, before)) = set_alarm(value, interval) else { return fail(EINVAL) };
    if !old.is_null() {
        // SAFETY: the caller's promise, and it is not null.
        unsafe { old.write(Itimerval { it_interval: timeval(before), it_value: timeval(left) }) };
    }
    0
}

/// `getitimer(ITIMER_REAL, now)`: what is left, and the interval.
///
/// # Safety
/// `now` must be valid for writing.
#[no_mangle]
pub unsafe extern "C" fn getitimer(which: c_int, now: *mut Itimerval) -> c_int {
    if which != ITIMER_REAL || now.is_null() {
        return fail(EINVAL);
    }
    let left = taaj::alarm_left();
    let interval = if left == 0 { 0 } else { INTERVAL.load(Ordering::Relaxed) };
    // SAFETY: the caller's promise, and it is not null.
    unsafe { now.write(Itimerval { it_interval: timeval(interval), it_value: timeval(left) }) };
    0
}

/// `struct sigevent`, as signal.h declares it (Linux's layout).
#[repr(C)]
pub struct Sigevent {
    sigev_value: usize,
    sigev_signo: c_int,
    sigev_notify: c_int,
    sigev_notify_function: Option<unsafe extern "C" fn(usize)>,
    sigev_notify_attributes: *mut c_void,
}

/// `struct itimerspec`, as time.h declares it.
#[repr(C)]
pub struct Itimerspec {
    it_interval: Timespec,
    it_value: Timespec,
}

// POSIX timers (K191): up to TIMERS_MAX per process, each with its own
// clock, notification and overrun count, independent of `alarm` and
// `setitimer` (as on Linux). They are kept here, in a table, and run by
// one thread of libc's own - the timer thread, started by the first
// `timer_create` - which sleeps until the earliest is due (FUTEX_WAIT_NS:
// exact to the one-shot timer) or until the table changes, and then:
//   SIGEV_SIGNAL  sends the signal to the process (signal_send to SELF);
//   SIGEV_THREAD  calls the function, on the timer thread itself, one
//                 call at a time (POSIX says "as if in a new thread"; one
//                 thread for all is what this gives, and the function
//                 must not wait for another timer's call);
//   SIGEV_NONE    nothing: timer_gettime says what is left.
// An interval timer the thread came to late rings once for all the
// intervals it missed, and timer_getoverrun says how many more there
// were - for the last ring.

const SIGEV_NONE: c_int = 1;
const SIGEV_THREAD: c_int = 2;
/// Signals 1 to 64, as signal_send takes them.
const SIGNALS_MAX: c_int = 64;
const TIMERS_MAX: usize = 32;
/// A timer_getoverrun past this says this (POSIX's DELAYTIMER_MAX).
const OVERRUN_MAX: u64 = c_int::MAX as u64;

#[derive(Clone, Copy)]
struct Timer {
    used: bool,
    clock: c_int,
    notify: c_int,
    signal: c_int,
    function: Option<unsafe extern "C" fn(usize)>,
    value: usize,
    /// When it rings next, in monotonic nanoseconds; 0: stopped.
    next: u64,
    interval: u64,
    /// The intervals missed at its last ring.
    overrun: u64,
}

const UNUSED: Timer = Timer { used: false, clock: 0, notify: 0, signal: 0, function: None, value: 0, next: 0, interval: 0, overrun: 0 };

/// The table. No signal handler runs on the thread that holds its lock
/// (signal-safe-1, threads::QuietMutex): timer_settime, timer_gettime
/// and timer_getoverrun are async-signal-safe, and a SIGALRM handler
/// that sets its timer again - a common thing - while its thread was in
/// timer_settime would wait for its own thread for ever.
static TIMERS: QuietMutex<[Timer; TIMERS_MAX]> = QuietMutex::new([UNUSED; TIMERS_MAX]);
/// Changed with every change to the table: what the timer thread sleeps
/// on, so that a timer set sooner wakes it.
static CHANGED: AtomicU32 = AtomicU32::new(0);
/// Whether the timer thread has been started.
static STARTED: AtomicBool = AtomicBool::new(false);

/// What the timer thread does for one ring, outside the table's lock.
#[derive(Clone, Copy)]
enum Ring {
    Signal(c_int),
    Call(unsafe extern "C" fn(usize), usize),
}

/// Takes what is due at `now`: each due timer's ring, its next time (or
/// stopped) and its overruns; and when the next one is due (0: none).
/// Apart from the thread, so that what is due is decided in one place.
fn due(timers: &mut [Timer], now: u64, rings: &mut [Option<Ring>]) -> u64 {
    let mut earliest = 0;
    for (timer, ring) in timers.iter_mut().zip(rings.iter_mut()) {
        *ring = None;
        if !timer.used || timer.next == 0 {
            continue;
        }
        if timer.next <= now {
            let missed = if timer.interval == 0 { 0 } else { (now - timer.next) / timer.interval };
            timer.overrun = missed.min(OVERRUN_MAX);
            timer.next = if timer.interval == 0 { 0 } else { timer.next + (missed + 1) * timer.interval };
            *ring = match (timer.notify, timer.function) {
                (SIGEV_THREAD, Some(function)) => Some(Ring::Call(function, timer.value)),
                (SIGEV_NONE, _) | (SIGEV_THREAD, None) => None,
                _ => Some(Ring::Signal(timer.signal)),
            };
        }
        if timer.next != 0 && (earliest == 0 || timer.next < earliest) {
            earliest = timer.next;
        }
    }
    earliest
}

extern "C" {
    /// signal.c: the running thread is libc's helper, every signal
    /// blocked.
    fn __taaj_signal_helper();
}

/// The timer thread: forever, what is due, then a sleep until the next
/// or a change.
extern "C" fn timer_thread(_: *mut c_void) -> *mut c_void {
    // The program's signals are not this thread's: a handler run here
    // would run beside the program's own code, and `raise` could return
    // before its handler ran (the night test of 2026-12-02 caught it).
    let _ = taaj::signals_refuse(true);
    // And every signal blocked: signal.c never hands one here.
    // SAFETY: a C function of libc's, for the running thread.
    unsafe { __taaj_signal_helper() };
    let mut rings = [None; TIMERS_MAX];
    loop {
        let seen = CHANGED.load(Ordering::Acquire);
        let earliest = due(&mut *TIMERS.lock(), taaj::monotonic_ns(), &mut rings);
        for ring in rings.iter().flatten() {
            match *ring {
                Ring::Signal(signal) => {
                    let _ = taaj::signal_send(abi::signal::SELF, signal as u64);
                }
                // SAFETY: the function timer_create was given, with its
                // value: the caller's promise that it may be called so.
                Ring::Call(function, value) => unsafe { function(value) },
            }
        }
        if rings.iter().all(Option::is_none) {
            // Nothing rang: sleep until the next is due, or the table
            // changes (0: no deadline - nothing is set).
            let _ = taaj::futex_wait_ns(&CHANGED, seen, earliest);
        }
    }
}

/// After a change to the table: the timer thread looks again.
fn changed() {
    CHANGED.fetch_add(1, Ordering::Release);
    taaj::futex_wake(&CHANGED, 1);
}

/// A timer's id: its place in the table, plus one (null is no timer).
fn place(id: *mut c_void) -> Option<usize> {
    let n = (id as usize).checked_sub(1)?;
    (n < TIMERS_MAX).then_some(n)
}

/// `timer_create(clock, event, id)`: a timer on CLOCK_MONOTONIC or
/// CLOCK_REALTIME. `event` null is SIGEV_SIGNAL with SIGALRM; else
/// SIGEV_SIGNAL (with a signal 1 to 64), SIGEV_NONE or SIGEV_THREAD (with
/// a function). -1 with EAGAIN when TIMERS_MAX exist or the timer thread
/// cannot be started; EINVAL for anything else.
///
/// # Safety
/// `event` null or valid for reading; `id` valid for writing.
#[no_mangle]
pub unsafe extern "C" fn timer_create(clock: c_int, event: *const Sigevent, id: *mut *mut c_void) -> c_int {
    if clock != CLOCK_MONOTONIC && clock != CLOCK_REALTIME || id.is_null() {
        return fail(EINVAL);
    }
    let mut timer = Timer { used: true, clock, notify: SIGEV_SIGNAL, signal: SIGALRM, ..UNUSED };
    // SAFETY: the caller's promise.
    if let Some(event) = unsafe { event.as_ref() } {
        timer.notify = event.sigev_notify;
        timer.signal = event.sigev_signo;
        timer.function = event.sigev_notify_function;
        timer.value = event.sigev_value;
        let fits = match event.sigev_notify {
            SIGEV_SIGNAL => (1..=SIGNALS_MAX).contains(&event.sigev_signo),
            SIGEV_NONE => true,
            SIGEV_THREAD => event.sigev_notify_function.is_some(),
            _ => false,
        };
        if !fits {
            return fail(EINVAL);
        }
    }
    if !STARTED.swap(true, Ordering::AcqRel) {
        let mut thread = 0usize;
        // SAFETY: a fresh thread on the default attributes, running a
        // function that takes no argument.
        if unsafe { crate::threads::pthread_create(&mut thread, ptr::null(), Some(timer_thread), ptr::null_mut()) } != 0 {
            STARTED.store(false, Ordering::Release);
            return fail(EAGAIN);
        }
    }
    let mut timers = TIMERS.lock();
    let Some(n) = timers.iter().position(|t| !t.used) else {
        return fail(EAGAIN);
    };
    timers[n] = timer;
    // SAFETY: the caller's promise.
    unsafe { id.write((n + 1) as *mut c_void) };
    0
}

/// `timer_settime(id, flags, new, old)`: rings first after `it_value`
/// (with TIMER_ABSTIME: at that time on the timer's clock), then every
/// `it_interval`; a zero `it_value` stops it. `old` gets what was left,
/// and the interval.
///
/// # Safety
/// `new` valid for reading; `old` null or valid for writing.
#[no_mangle]
pub unsafe extern "C" fn timer_settime(id: *mut c_void, flags: c_int, new: *const Itimerspec, old: *mut Itimerspec) -> c_int {
    let Some(n) = place(id) else { return fail(EINVAL) };
    // SAFETY: the caller's promise.
    let Some(new) = (unsafe { new.as_ref() }) else { return fail(EINVAL) };
    let (Some(value), Some(interval)) = (nanoseconds(&new.it_value), nanoseconds(&new.it_interval)) else {
        return fail(EINVAL);
    };
    let mut timers = TIMERS.lock();
    let timer = &mut timers[n];
    if !timer.used {
        return fail(EINVAL);
    }
    let now = taaj::monotonic_ns();
    let next = if value == 0 {
        0
    } else if flags & TIMER_ABSTIME != 0 {
        // A time already past rings at once.
        let Some(at) = monotonic_of(timer.clock, value) else { return fail(EINVAL) };
        at.max(1)
    } else {
        now.saturating_add(value)
    };
    let (left, before) = (if timer.next == 0 { 0 } else { timer.next.saturating_sub(now).max(1) }, timer.interval);
    timer.next = next;
    timer.interval = if next == 0 { 0 } else { interval };
    timer.overrun = 0;
    drop(timers);
    changed();
    if !old.is_null() {
        // SAFETY: the caller's promise, and it is not null.
        unsafe { old.write(Itimerspec { it_interval: timespec(if left == 0 { 0 } else { before }), it_value: timespec(left) }) };
    }
    0
}

/// `timer_gettime(id, now)`: what is left (0: stopped), and the interval.
///
/// # Safety
/// `now` must be valid for writing.
#[no_mangle]
pub unsafe extern "C" fn timer_gettime(id: *mut c_void, now: *mut Itimerspec) -> c_int {
    let Some(n) = place(id) else { return fail(EINVAL) };
    if now.is_null() {
        return fail(EINVAL);
    }
    let timer = TIMERS.lock()[n];
    if !timer.used {
        return fail(EINVAL);
    }
    let left = if timer.next == 0 { 0 } else { timer.next.saturating_sub(taaj::monotonic_ns()).max(1) };
    // SAFETY: the caller's promise, and it is not null.
    unsafe { now.write(Itimerspec { it_interval: timespec(timer.interval), it_value: timespec(left) }) };
    0
}

/// `timer_getoverrun(id)`: how many intervals more had passed at its last
/// ring - rung once for all of them.
#[no_mangle]
pub extern "C" fn timer_getoverrun(id: *mut c_void) -> c_int {
    let Some(n) = place(id) else { return fail(EINVAL) };
    let timer = TIMERS.lock()[n];
    if timer.used { timer.overrun as c_int } else { fail(EINVAL) }
}

/// `timer_delete(id)`: stops the timer and frees its place.
#[no_mangle]
pub extern "C" fn timer_delete(id: *mut c_void) -> c_int {
    let Some(n) = place(id) else { return fail(EINVAL) };
    let mut timers = TIMERS.lock();
    if !timers[n].used {
        return fail(EINVAL);
    }
    timers[n] = UNUSED;
    drop(timers);
    changed();
    0
}
