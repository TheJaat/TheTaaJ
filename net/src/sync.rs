//! Locks for the parts of the stack its threads share (K203 step 3):
//! the neighbours (read on every send, a reader's lock), the loopback
//! and shard queues, the listened ports, the TCP ports in use, and the
//! tables as last published.
//!
//! This crate has no system calls, so these spin: a few tries with the
//! processor's pause, then `relax` - which the service sets to giving
//! up its turn (`set_relax`: `taaj::yield_now`), so that a thread
//! waiting for one whose holder was preempted lets the holder run. On
//! the host (tests), it is the standard library's `yield_now`. No lock
//! here is ever held across a system call or while another of them is
//! taken, but in the order the stack documents (`stack::Common`).

use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

/// What a thread that has spun long enough calls: 0 for none.
static RELAX: AtomicUsize = AtomicUsize::new(0);

/// How many pauses before `relax`.
const SPINS: u32 = 64;

/// What a thread waiting for a lock calls after spinning a while: the
/// service's "give up my turn".
pub fn set_relax(relax: fn()) {
    RELAX.store(relax as usize, Ordering::Relaxed);
}

/// One more round of waiting.
fn wait(spins: &mut u32) {
    *spins += 1;
    if *spins < SPINS {
        core::hint::spin_loop();
        return;
    }
    *spins = 0;
    let relax = RELAX.load(Ordering::Relaxed);
    if relax != 0 {
        // SAFETY: only `set_relax` stores here, and it stores a `fn()`.
        let relax: fn() = unsafe { core::mem::transmute::<usize, fn()>(relax) };
        relax();
    } else {
        #[cfg(test)]
        std::thread::yield_now();
    }
}

/// A thread's doorbell (K203 step 3): the one flag that says a message
/// is on its way to the thread's channel, so that many rings send one
/// message until it is heard. The channel is the caller's: `ring` is
/// given the send, `heard` the receive.
///
/// The order in `heard` is what keeps a ring from being lost: the
/// channel emptied first, the flag cleared after. A ring between the
/// two sends nothing - and the thread, which looks at its work after
/// `heard`, sees what that ring was for. Cleared first, a ring's message
/// could be emptied out with the old ones while the flag stayed set, and
/// no ring after it would send again (k203-threads-1's bug 4).
pub struct Doorbell {
    rung: AtomicBool,
}

impl Doorbell {
    pub const fn new() -> Doorbell {
        Doorbell { rung: AtomicBool::new(false) }
    }

    /// Rung: `send` the message, unless one is on its way already.
    pub fn ring(&self, send: impl FnOnce()) {
        if !self.rung.swap(true, Ordering::AcqRel) {
            send();
        }
    }

    /// Heard, before the thread looks at its work: every message taken
    /// (`take` until it says there is none), then the flag cleared.
    pub fn heard(&self, mut take: impl FnMut() -> bool) {
        while take() {}
        self.rung.store(false, Ordering::Release);
    }
}

impl Default for Doorbell {
    fn default() -> Doorbell {
        Doorbell::new()
    }
}

/// A value one thread at a time may reach.
pub struct Mutex<T> {
    held: AtomicU32,
    value: UnsafeCell<T>,
}

// SAFETY: the value is reached only through a guard, which exists only
// while `held` is 1 and is this thread's; moving the value between
// threads is what the lock is for, so T must be Send.
unsafe impl<T: Send> Sync for Mutex<T> {}
// SAFETY: the mutex owns its value.
unsafe impl<T: Send> Send for Mutex<T> {}

impl<T> Mutex<T> {
    pub const fn new(value: T) -> Mutex<T> {
        Mutex { held: AtomicU32::new(0), value: UnsafeCell::new(value) }
    }

    pub fn lock(&self) -> MutexGuard<'_, T> {
        let mut spins = 0;
        while self.held.compare_exchange_weak(0, 1, Ordering::Acquire, Ordering::Relaxed).is_err() {
            wait(&mut spins);
        }
        MutexGuard { mutex: self }
    }

    /// The value, for the one who owns the mutex outright.
    pub fn get_mut(&mut self) -> &mut T {
        self.value.get_mut()
    }
}

pub struct MutexGuard<'a, T> {
    mutex: &'a Mutex<T>,
}

impl<T> Deref for MutexGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        // SAFETY: the lock is held while the guard lives.
        unsafe { &*self.mutex.value.get() }
    }
}

impl<T> DerefMut for MutexGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: as above, and the guard is borrowed mutably.
        unsafe { &mut *self.mutex.value.get() }
    }
}

impl<T> Drop for MutexGuard<'_, T> {
    fn drop(&mut self) {
        self.mutex.held.store(0, Ordering::Release);
    }
}

/// A writer holds it.
const WRITER: u32 = 1 << 31;
/// A writer waits for it: no new reader takes it meanwhile, so that
/// readers coming one after another cannot keep a writer out for ever.
const WANTED: u32 = 1 << 30;
/// The readers holding it: the bits below.
const READERS: u32 = WANTED - 1;

/// A value many may read at once, or one change.
pub struct RwLock<T> {
    state: AtomicU32,
    value: UnsafeCell<T>,
}

// SAFETY: readers on several threads at once see `&T` (so T: Sync), and
// a writer `&mut T`, moved there (so T: Send).
unsafe impl<T: Send + Sync> Sync for RwLock<T> {}
// SAFETY: it owns its value.
unsafe impl<T: Send> Send for RwLock<T> {}

impl<T> RwLock<T> {
    pub const fn new(value: T) -> RwLock<T> {
        RwLock { state: AtomicU32::new(0), value: UnsafeCell::new(value) }
    }

    pub fn read(&self) -> ReadGuard<'_, T> {
        let mut spins = 0;
        loop {
            let state = self.state.load(Ordering::Relaxed);
            if state & (WRITER | WANTED) == 0 && state & READERS < READERS && self.state.compare_exchange_weak(state, state + 1, Ordering::Acquire, Ordering::Relaxed).is_ok() {
                return ReadGuard { lock: self };
            }
            wait(&mut spins);
        }
    }

    pub fn write(&self) -> WriteGuard<'_, T> {
        let mut spins = 0;
        loop {
            // Wanted (again: the last writer's release cleared it), then
            // taken once the readers have gone.
            self.state.fetch_or(WANTED, Ordering::Relaxed);
            if self.state.compare_exchange_weak(WANTED, WRITER, Ordering::Acquire, Ordering::Relaxed).is_ok() {
                return WriteGuard { lock: self };
            }
            wait(&mut spins);
        }
    }

    pub fn get_mut(&mut self) -> &mut T {
        self.value.get_mut()
    }
}

pub struct ReadGuard<'a, T> {
    lock: &'a RwLock<T>,
}

impl<T> Deref for ReadGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        // SAFETY: a reader's hold: no writer until it is let go.
        unsafe { &*self.lock.value.get() }
    }
}

impl<T> Drop for ReadGuard<'_, T> {
    fn drop(&mut self) {
        self.lock.state.fetch_sub(1, Ordering::Release);
    }
}

pub struct WriteGuard<'a, T> {
    lock: &'a RwLock<T>,
}

impl<T> Deref for WriteGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        // SAFETY: the writer's hold: nobody else.
        unsafe { &*self.lock.value.get() }
    }
}

impl<T> DerefMut for WriteGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: as above.
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T> Drop for WriteGuard<'_, T> {
    fn drop(&mut self) {
        // (A writer waiting sets WANTED again in its next round.)
        self.lock.state.store(0, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_mutex_keeps_every_change_of_many_threads() {
        let counter = Arc::new(Mutex::new(0u64));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let counter = Arc::clone(&counter);
                std::thread::spawn(move || {
                    for _ in 0..20_000 {
                        // Read, then written: lost if two were inside at once.
                        let mut value = counter.lock();
                        let was = *value;
                        core::hint::black_box(&was);
                        *value = was + 1;
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(*counter.lock(), 8 * 20_000);
    }

    #[test]
    fn readers_never_see_a_change_half_made_and_writers_get_in() {
        // Two words that a writer always keeps equal.
        let pair = Arc::new(RwLock::new((0u64, 0u64)));
        let stop = Arc::new(core::sync::atomic::AtomicBool::new(false));
        let readers: Vec<_> = (0..4)
            .map(|_| {
                let (pair, stop) = (Arc::clone(&pair), Arc::clone(&stop));
                std::thread::spawn(move || {
                    let mut reads = 0u64;
                    while !stop.load(Ordering::Relaxed) {
                        // (A while between the two words: a writer that
                        // came in under this reader would be seen.)
                        let seen = pair.read();
                        let first = seen.0;
                        for _ in 0..64 {
                            core::hint::spin_loop();
                        }
                        assert_eq!(first, seen.1, "a change seen half made");
                        assert_eq!(first, seen.0, "a change made under a reader");
                        reads += 1;
                    }
                    reads
                })
            })
            .collect();
        let writers: Vec<_> = (0..2)
            .map(|_| {
                let pair = Arc::clone(&pair);
                std::thread::spawn(move || {
                    for _ in 0..5_000 {
                        let mut value = pair.write();
                        value.0 += 1;
                        core::hint::black_box(&value.0);
                        value.1 += 1;
                    }
                })
            })
            .collect();
        // The writers finish although readers never stop reading.
        for writer in writers {
            writer.join().unwrap();
        }
        stop.store(true, Ordering::Relaxed);
        let reads: u64 = readers.into_iter().map(|reader| reader.join().unwrap()).sum();
        assert_eq!(*pair.read(), (10_000, 10_000));
        assert!(reads > 0);
    }

    #[test]
    fn a_doorbell_rung_while_it_is_heard_is_not_lost() {
        // Four threads put work and ring; one thread waits on the
        // channel, hears, and takes the work. A ring lost would leave
        // work and nothing to wake the taker: it waits two seconds, then
        // says so.
        use std::sync::mpsc;
        const EACH: usize = 200_000;
        let bell = Arc::new(Doorbell::new());
        let work = Arc::new(AtomicUsize::new(0));
        let (send, receive) = mpsc::channel::<()>();
        let givers: Vec<_> = (0..4)
            .map(|_| {
                let (bell, work, send) = (Arc::clone(&bell), Arc::clone(&work), send.clone());
                std::thread::spawn(move || {
                    for n in 0..EACH {
                        work.fetch_add(1, Ordering::AcqRel);
                        bell.ring(|| send.send(()).unwrap());
                        if n % 64 == 0 {
                            std::thread::yield_now();
                        }
                    }
                })
            })
            .collect();
        let mut taken = 0;
        while taken < 4 * EACH {
            if receive.recv_timeout(std::time::Duration::from_secs(2)).is_err() {
                panic!("a ring lost: {} of {} taken, {} waiting", taken, 4 * EACH, work.load(Ordering::Acquire));
            }
            bell.heard(|| receive.try_recv().is_ok());
            taken += work.swap(0, Ordering::AcqRel);
        }
        for giver in givers {
            giver.join().unwrap();
        }
        assert_eq!(taken, 4 * EACH);
    }

    #[test]
    fn many_read_at_once() {
        let lock = RwLock::new(5);
        let a = lock.read();
        let b = lock.read();
        assert_eq!(*a + *b, 10);
        drop((a, b));
        *lock.write() = 6;
        assert_eq!(*lock.read(), 6);
    }
}
