//! J59's POSIX synchronisation (journal entry 253): unnamed semaphores
//! (`semaphore.h`), barriers and spin locks - all in user mode on the
//! futex calls, as the mutexes and conditions in threads.rs are.
//!
//! A semaphore always waits with the shared futex calls (K211): one in
//! a memory object two programs map (`sem_init`'s `pshared`) is woken
//! by either, and one in a program's own memory is its own, as before.
//!
//! Named semaphores (`sem_open`) would need a name every process can
//! find: ENOSYS until something keeps such names.

use core::ffi::{c_char, c_int, c_uint};
use core::sync::atomic::{AtomicU32, Ordering};

use crate::descriptors::fail;
use crate::errno::{EAGAIN, EBUSY, EINVAL, ENOSYS, EOVERFLOW, ETIMEDOUT};
use crate::threads::{ns_at_realtime, pthread_testcancel, Timespec};

/// The most a semaphore counts to: SEM_VALUE_MAX.
pub const SEM_VALUE_MAX: u32 = i32::MAX as u32;

/// sem_t: [the count][how many sleep waiting for it to rise].
#[repr(C)]
pub struct Semaphore {
    value: AtomicU32,
    sleepers: AtomicU32,
}

/// # Safety
/// `sem` must point to a writable sem_t.
#[no_mangle]
pub unsafe extern "C" fn sem_init(sem: *mut Semaphore, _shared: c_int, value: c_uint) -> c_int {
    if value > SEM_VALUE_MAX {
        return fail(EINVAL);
    }
    // SAFETY: the caller's promise.
    unsafe { sem.write(Semaphore { value: AtomicU32::new(value), sleepers: AtomicU32::new(0) }) };
    0
}

#[no_mangle]
pub extern "C" fn sem_destroy(_sem: *mut Semaphore) -> c_int {
    0
}

/// Takes one if the count is above 0.
fn try_take(sem: &Semaphore) -> bool {
    let mut value = sem.value.load(Ordering::Relaxed);
    while value > 0 {
        match sem.value.compare_exchange_weak(value, value - 1, Ordering::Acquire, Ordering::Relaxed) {
            Ok(_) => return true,
            Err(now) => value = now,
        }
    }
    false
}

/// Waits for the count to be above 0 and takes one; `deadline` in the
/// monotonic clock's nanoseconds, 0 for none.
fn take(sem: &Semaphore, deadline: u64) -> c_int {
    pthread_testcancel();
    loop {
        if try_take(sem) {
            return 0;
        }
        // Counted before the sleep, so a post that comes in between sees
        // a sleeper and wakes it; the sleep itself does not begin if the
        // count is no longer 0.
        sem.sleepers.fetch_add(1, Ordering::SeqCst);
        let slept = taaj::futex_wait_shared_once(&sem.value, 0, deadline); // a cancel cuts it short (J59)
        sem.sleepers.fetch_sub(1, Ordering::SeqCst);
        pthread_testcancel(); // cancelled while waiting (J59)
        if let Err(taaj::Error::TimedOut) = slept {
            return if try_take(sem) { 0 } else { fail(ETIMEDOUT) };
        }
    }
}

/// # Safety
/// `sem` must point to a semaphore from sem_init.
#[no_mangle]
pub unsafe extern "C" fn sem_wait(sem: *mut Semaphore) -> c_int {
    // SAFETY: the caller's promise.
    take(unsafe { &*sem }, 0)
}

/// # Safety
/// As sem_wait; `deadline` must point to a timespec (CLOCK_REALTIME).
#[no_mangle]
pub unsafe extern "C" fn sem_timedwait(sem: *mut Semaphore, deadline: *const Timespec) -> c_int {
    // SAFETY: the caller's promise.
    let sem = unsafe { &*sem };
    if try_take(sem) {
        return 0; // POSIX: the deadline is not looked at if it can be had
    }
    // SAFETY: the caller's promise.
    let Some(at) = ns_at_realtime(unsafe { &*deadline }) else { return fail(EINVAL) };
    if at <= taaj::monotonic_ns() {
        return fail(ETIMEDOUT);
    }
    take(sem, at)
}

/// # Safety
/// As sem_wait.
#[no_mangle]
pub unsafe extern "C" fn sem_trywait(sem: *mut Semaphore) -> c_int {
    // SAFETY: the caller's promise.
    if try_take(unsafe { &*sem }) { 0 } else { fail(EAGAIN) }
}

/// # Safety
/// As sem_wait.
#[no_mangle]
pub unsafe extern "C" fn sem_post(sem: *mut Semaphore) -> c_int {
    // SAFETY: the caller's promise.
    let sem = unsafe { &*sem };
    let mut value = sem.value.load(Ordering::Relaxed);
    loop {
        if value >= SEM_VALUE_MAX {
            return fail(EOVERFLOW);
        }
        match sem.value.compare_exchange_weak(value, value + 1, Ordering::Release, Ordering::Relaxed) {
            Ok(_) => break,
            Err(now) => value = now,
        }
    }
    if sem.sleepers.load(Ordering::SeqCst) > 0 {
        taaj::futex_wake_shared(&sem.value, 1);
    }
    0
}

/// # Safety
/// As sem_wait; `value` must point to a writable int.
#[no_mangle]
pub unsafe extern "C" fn sem_getvalue(sem: *mut Semaphore, value: *mut c_int) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { *value = (*sem).value.load(Ordering::Relaxed) as c_int };
    0
}

#[no_mangle]
pub extern "C" fn sem_open(_name: *const c_char, _flags: c_int) -> *mut Semaphore {
    crate::errno::errno.store(ENOSYS, Ordering::Relaxed);
    core::ptr::null_mut() // SEM_FAILED
}

#[no_mangle]
pub extern "C" fn sem_close(_sem: *mut Semaphore) -> c_int {
    fail(ENOSYS)
}

#[no_mangle]
pub extern "C" fn sem_unlink(_name: *const c_char) -> c_int {
    fail(ENOSYS)
}

// ---- barriers -------------------------------------------------------

/// pthread_barrier_t: [how many it waits for][how many are here][the
/// round]. The last to arrive empties it and moves the round on; the
/// others sleep while the round is the one they arrived in.
#[repr(C)]
pub struct Barrier {
    count: u32,
    here: AtomicU32,
    round: AtomicU32,
}

/// What pthread_barrier_wait returns to one of each round's threads.
pub const PTHREAD_BARRIER_SERIAL_THREAD: c_int = -1;

/// # Safety
/// `barrier` must point to a writable pthread_barrier_t.
#[no_mangle]
pub unsafe extern "C" fn pthread_barrier_init(barrier: *mut Barrier, _attr: *const c_int, count: c_uint) -> c_int {
    if count == 0 {
        return EINVAL;
    }
    // SAFETY: the caller's promise.
    unsafe { barrier.write(Barrier { count, here: AtomicU32::new(0), round: AtomicU32::new(0) }) };
    0
}

/// # Safety
/// `barrier` must point to a barrier from pthread_barrier_init.
#[no_mangle]
pub unsafe extern "C" fn pthread_barrier_destroy(barrier: *mut Barrier) -> c_int {
    // SAFETY: the caller's promise.
    if unsafe { (*barrier).here.load(Ordering::Relaxed) } != 0 { EBUSY } else { 0 }
}

/// # Safety
/// As pthread_barrier_destroy.
#[no_mangle]
pub unsafe extern "C" fn pthread_barrier_wait(barrier: *mut Barrier) -> c_int {
    // SAFETY: the caller's promise.
    let barrier = unsafe { &*barrier };
    // The round is read before arriving: the round cannot move on
    // without this thread, so it is still this one's.
    let round = barrier.round.load(Ordering::Acquire);
    if barrier.here.fetch_add(1, Ordering::AcqRel) + 1 == barrier.count {
        barrier.here.store(0, Ordering::Relaxed);
        barrier.round.store(round.wrapping_add(1), Ordering::Release);
        taaj::futex_wake(&barrier.round, u32::MAX);
        return PTHREAD_BARRIER_SERIAL_THREAD;
    }
    while barrier.round.load(Ordering::Acquire) == round {
        let _ = taaj::futex_wait(&barrier.round, round, 0);
    }
    0
}

#[no_mangle]
pub extern "C" fn pthread_barrierattr_init(_attr: *mut c_int) -> c_int {
    0
}

#[no_mangle]
pub extern "C" fn pthread_barrierattr_destroy(_attr: *mut c_int) -> c_int {
    0
}

// ---- spin locks ------------------------------------------------------

/// pthread_spinlock_t: an int, 0 free, 1 held. Spins: for locks held a
/// few instructions, where sleeping would cost more than waiting.
#[no_mangle]
pub extern "C" fn pthread_spin_init(lock: *mut AtomicU32, _shared: c_int) -> c_int {
    // SAFETY: the caller gives a pthread_spinlock_t.
    unsafe { lock.write(AtomicU32::new(0)) };
    0
}

#[no_mangle]
pub extern "C" fn pthread_spin_destroy(_lock: *mut AtomicU32) -> c_int {
    0
}

/// # Safety
/// `lock` must point to a lock from pthread_spin_init.
#[no_mangle]
pub unsafe extern "C" fn pthread_spin_lock(lock: *mut AtomicU32) -> c_int {
    // SAFETY: the caller's promise.
    let lock = unsafe { &*lock };
    while lock.compare_exchange_weak(0, 1, Ordering::Acquire, Ordering::Relaxed).is_err() {
        while lock.load(Ordering::Relaxed) != 0 {
            core::hint::spin_loop();
        }
    }
    0
}

/// # Safety
/// As pthread_spin_lock.
#[no_mangle]
pub unsafe extern "C" fn pthread_spin_trylock(lock: *mut AtomicU32) -> c_int {
    // SAFETY: the caller's promise.
    if unsafe { &*lock }.compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed).is_ok() { 0 } else { EBUSY }
}

/// # Safety
/// As pthread_spin_lock.
#[no_mangle]
pub unsafe extern "C" fn pthread_spin_unlock(lock: *mut AtomicU32) -> c_int {
    // SAFETY: the caller's promise.
    unsafe { &*lock }.store(0, Ordering::Release);
    0
}

#[allow(dead_code)]
fn _sizes() {
    // The sizes semaphore.h and pthread.h give these types.
    const _: () = assert!(core::mem::size_of::<Semaphore>() == 8);
    const _: () = assert!(core::mem::size_of::<Barrier>() == 12);
}
