//! A lock for `core` alone (J78): what the block cache and the volume's
//! name cache take inside a read that has only `&self`, so that several
//! readers can run at once.
//!
//! The crate has no operating system under it - the same code runs on
//! the host and in TheTaaJ's file service - so the lock is a word and a
//! spin: taken with one atomic swap when nobody holds it, which is every
//! time while the file service has one thread. A thread that finds it
//! held spins a while, then yields through `set_yield`'s hook (the
//! host's tests: `std::thread::yield_now`; TheTaaJ's file service gives
//! its own once it has readers), so a holder that waits for the disk is
//! not spun against for a whole time slice.
//!
//! Held only for short work - a map's look, a block's copy - and never
//! across a wait where it can be helped. The block cache's order is in
//! cache.rs; the volume's name cache is a leaf (nothing is taken while
//! it is held).

use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

/// Spins before each yield.
const SPINS: u32 = 64;

/// What a thread that finds a lock held calls after spinning: null for
/// none (it spins on).
static YIELD: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());

/// The hook a thread that waits for a lock calls between its spins: the
/// system's "let another thread run".
pub fn set_yield(hook: fn()) {
    YIELD.store(hook as *mut (), Ordering::Release);
}

fn yield_now() {
    let hook = YIELD.load(Ordering::Acquire);
    if !hook.is_null() {
        // SAFETY: only `set_yield` stores here, and only a `fn()`.
        let hook: fn() = unsafe { core::mem::transmute::<*mut (), fn()>(hook) };
        hook();
    } else {
        #[cfg(test)]
        std::thread::yield_now();
    }
}

pub struct Lock<T> {
    taken: AtomicBool,
    value: UnsafeCell<T>,
}

// SAFETY: the value is reached only by the holder of the lock (`lock`)
// or through `&mut Lock` (`get_mut`), one thread at a time: as a mutex.
unsafe impl<T: Send> Sync for Lock<T> {}
// SAFETY: the lock owns its value; sent, it goes with it, as a `T: Send` may.
unsafe impl<T: Send> Send for Lock<T> {}

impl<T: Default> Default for Lock<T> {
    fn default() -> Lock<T> {
        Lock::new(T::default())
    }
}

impl<T> Lock<T> {
    pub const fn new(value: T) -> Lock<T> {
        Lock { taken: AtomicBool::new(false), value: UnsafeCell::new(value) }
    }

    /// The value, held until the guard goes.
    pub fn lock(&self) -> Guard<'_, T> {
        let mut spins = 0;
        loop {
            if self.taken.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_ok() {
                return Guard { lock: self };
            }
            while self.taken.load(Ordering::Relaxed) {
                spins += 1;
                if spins % SPINS == 0 {
                    yield_now();
                } else {
                    core::hint::spin_loop();
                }
            }
        }
    }

    /// The value, if nobody holds it now.
    pub fn try_lock(&self) -> Option<Guard<'_, T>> {
        self.taken.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).ok().map(|_| Guard { lock: self })
    }

    /// The value, with no lock taken: `&mut self` says nobody else can
    /// reach it.
    pub fn get_mut(&mut self) -> &mut T {
        self.value.get_mut()
    }

    pub fn into_inner(self) -> T {
        self.value.into_inner()
    }

    /// The value, for a test's look, with no lock taken.
    ///
    /// # Safety
    /// Nobody may hold the lock, or take it, while the reference lives.
    #[cfg(test)]
    pub(crate) unsafe fn peek(&self) -> &T {
        // SAFETY: the caller's promise.
        unsafe { &*self.value.get() }
    }
}

/// `core::cell::Cell`'s `get` and `set` for a `Copy` value, which several
/// threads may share (J78): the free map's memos of where searches
/// stopped (bitmap.rs), kept through `&self` - by the writer alone, but
/// in a volume the readers hold `&` of.
pub struct SyncCell<T: Copy>(Lock<T>);

impl<T: Copy> SyncCell<T> {
    pub const fn new(value: T) -> SyncCell<T> {
        SyncCell(Lock::new(value))
    }

    pub fn get(&self) -> T {
        *self.0.lock()
    }

    pub fn set(&self, value: T) {
        *self.0.lock() = value;
    }
}

impl<T: Copy> Clone for SyncCell<T> {
    fn clone(&self) -> SyncCell<T> {
        SyncCell::new(self.get())
    }
}

impl<T: Copy + core::fmt::Debug> core::fmt::Debug for SyncCell<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("SyncCell").field(&self.get()).finish()
    }
}

pub struct Guard<'a, T> {
    lock: &'a Lock<T>,
}

impl<T> Deref for Guard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        // SAFETY: held (see `Lock`).
        unsafe { &*self.lock.value.get() }
    }
}

impl<T> DerefMut for Guard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: held, and this guard is the only one.
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T> Drop for Guard<'_, T> {
    fn drop(&mut self) {
        self.lock.taken.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_lock_lets_one_thread_in_at_a_time() {
        let lock = Arc::new(Lock::new((0u64, 0u64)));
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let lock = lock.clone();
                std::thread::spawn(move || {
                    for _ in 0..20_000 {
                        let mut both = lock.lock();
                        // Two words changed apart: a second thread inside
                        // would see them differ.
                        both.0 += 1;
                        assert_eq!(both.0, both.1 + 1);
                        both.1 += 1;
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(*lock.lock(), (80_000, 80_000));
    }

    #[test]
    fn a_held_lock_is_not_taken_again_until_let_go() {
        let lock = Lock::new(1);
        let held = lock.lock();
        assert!(lock.try_lock().is_none());
        drop(held);
        assert_eq!(*lock.try_lock().expect("free again"), 1);
    }
}
