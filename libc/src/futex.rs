//! `taaj/futex.h` (webkit-1's docs/design/jsc.md §4): the kernel's
//! private futexes for a program's own locks - libpas's lock, which on
//! Linux calls `syscall(SYS_futex)`. A wait sleeps while a 32-bit word
//! holds the value the caller saw; a wake wakes sleepers on that word.
//! Private: a word in memory another program maps is not met by its
//! wakes (libc's semaphores use the shared calls for that).

use core::ffi::{c_int, c_long, c_uint};
use core::sync::atomic::AtomicU32;

use crate::descriptors::fail;
use crate::errno::{EAGAIN, EFAULT, EINTR, EINVAL, ETIMEDOUT};
use crate::system::TimeT;

/// `struct timespec`, as time.h declares it.
#[repr(C)]
pub struct Timespec {
    tv_sec: TimeT,
    tv_nsec: c_long,
}

/// The word, if it can be one: not null, 4-byte aligned.
fn word_of(word: *const c_uint) -> Result<&'static AtomicU32, c_int> {
    if word.is_null() {
        return Err(EFAULT);
    }
    if (word as usize) % 4 != 0 {
        return Err(EINVAL);
    }
    // SAFETY: not null and aligned; that it is the caller's memory is
    // the caller's promise, and the kernel checks it again (BadAddress)
    // before it reads it. AtomicU32 has u32's layout.
    Ok(unsafe { &*(word as *const AtomicU32) })
}

/// A relative timeout in nanoseconds: None for one not well formed (a
/// negative part, or nanoseconds of a second or more); one too long to
/// count is u64::MAX.
fn timeout_ns(timeout: &Timespec) -> Option<u64> {
    if timeout.tv_sec < 0 || !(0..1_000_000_000).contains(&timeout.tv_nsec) {
        return None;
    }
    Some((timeout.tv_sec as u64).saturating_mul(1_000_000_000).saturating_add(timeout.tv_nsec as u64))
}

/// `taaj_futex_wait(word, expected, timeout)`: sleeps while `*word` is
/// `expected`, until a `taaj_futex_wake` on it, the timeout (relative;
/// NULL for none), or a signal. 0 when woken (or woken for no reason:
/// callers look at their word again, as with every futex); -1 with
/// EAGAIN if `*word` was not `expected`, ETIMEDOUT, EINTR (a signal
/// came, whatever SA_RESTART says), EINVAL (a word not 4-byte aligned,
/// a timeout not well formed) or EFAULT (no word there).
///
/// # Safety
/// `word` must be null or point to a u32 of the caller's; `timeout`
/// null or to a timespec.
#[no_mangle]
pub unsafe extern "C" fn taaj_futex_wait(word: *const c_uint, expected: c_uint, timeout: *const Timespec) -> c_int {
    let word = match word_of(word) {
        Ok(word) => word,
        Err(code) => return fail(code),
    };
    let deadline = if timeout.is_null() {
        0
    } else {
        // SAFETY: the caller's promise.
        match timeout_ns(unsafe { &*timeout }) {
            // A deadline in the monotonic clock's nanoseconds, never 0
            // (which means none); past the clock's range, as good as none.
            Some(ns) => taaj::monotonic_ns().saturating_add(ns).max(1),
            None => return fail(EINVAL),
        }
    };
    match taaj::futex_wait_ns_once(word, expected, deadline) {
        Ok(()) => 0,
        Err(taaj::Error::Changed) => fail(EAGAIN),
        Err(taaj::Error::TimedOut) => fail(ETIMEDOUT),
        Err(taaj::Error::Interrupted) => fail(EINTR),
        Err(taaj::Error::BadAddress) => fail(EFAULT),
        Err(_) => fail(EINVAL),
    }
}

/// `taaj_futex_wake(word, count)`: wakes up to `count` threads of this
/// program waiting on `word`; how many it woke, or -1 with EINVAL
/// (`count` below 0, a word not 4-byte aligned) or EFAULT (null).
///
/// # Safety
/// `word` must be null or point to a u32 of the caller's.
#[no_mangle]
pub unsafe extern "C" fn taaj_futex_wake(word: *const c_uint, count: c_int) -> c_int {
    let word = match word_of(word) {
        Ok(word) => word,
        Err(code) => return fail(code),
    };
    let Ok(count) = u32::try_from(count) else { return fail(EINVAL) };
    if count == 0 {
        return 0;
    }
    // At most c_int::MAX woken, so the count fits the answer.
    taaj::futex_wake(word, count) as c_int
}

