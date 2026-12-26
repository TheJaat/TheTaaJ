//! `taaj::sync` (`user/src/sync.rs`), the futex lock every threaded
//! program's Mutex is, tested on the host. The user crate is built for
//! TheTaaJ only, so the file is taken here as a module of its own; the
//! kernel's futex calls are stood in for below. None of these tests
//! makes a thread wait, so the futex calls only count.
//!
//! The bug these guard against (TheJat-WSL's mail 506, on main since
//! 2026-11-26): `try_lock` built its guard with `then_some`, eagerly, so
//! a failed try_lock dropped a guard it never had - and the guard's Drop
//! unlocked the lock another thread held.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

#[path = "../../user/src/sync.rs"]
mod sync;

/// The futex calls sync.rs makes, as the user crate has them.
static WAKES: AtomicU64 = AtomicU64::new(0);

pub fn futex_wait(_word: &AtomicU32, _expected: u32, _deadline: u64) -> Result<(), ()> {
    Ok(())
}

pub fn futex_wake(_word: &AtomicU32, _count: u32) -> u64 {
    WAKES.fetch_add(1, Ordering::Relaxed);
    0
}

use sync::{Lock, Mutex};

#[test]
fn a_failed_try_lock_leaves_the_lock_held() {
    let mutex = Mutex::new(7u32);
    let held = mutex.try_lock().expect("a free lock is taken");
    assert!(mutex.try_lock().is_none(), "a held lock is refused");
    // The refusal must not have given it back: still refused, again.
    assert!(mutex.try_lock().is_none(), "a failed try_lock freed the lock its holder still has");
    assert_eq!(*held, 7);
    drop(held);
    // Given back by its holder only: free now, once.
    let again = mutex.try_lock().expect("free after its holder let go");
    assert!(mutex.try_lock().is_none());
    drop(again);
}

#[test]
fn a_failed_try_lock_does_not_free_a_lock_taken_by_lock() {
    let mutex = Mutex::new(String::from("kept"));
    let mut held = mutex.lock();
    for _ in 0..3 {
        assert!(mutex.try_lock().is_none());
    }
    held.push_str(" whole");
    drop(held);
    assert_eq!(*mutex.lock(), "kept whole");
}

#[test]
fn the_bare_lock_says_whether_it_took_it() {
    let lock = Lock::new();
    assert!(lock.try_lock());
    assert!(!lock.try_lock());
    assert!(!lock.try_lock(), "a failed try_lock changed nothing");
    lock.unlock();
    assert!(lock.try_lock());
    lock.unlock();
}
