//! What libc keeps of the libraries loaded after the start (K216 step
//! 5's second half, shlib-8; the design in mailbox 130, approved with
//! three conditions): the dlopen lock, dlopen's flags, and the records
//! of late images, reserved before anything is mapped.
//!
//! Only libc's part is here, with no system calls, so that it is tested
//! on the host (`make libc-test` compiles this file alone). The map
//! itself - imaged's LOAD and the kernel's PROCESS_MAP_IMAGE - waits for
//! TheJat-WSL's answer on the design, since it changes the loader and
//! imaged's protocol; until then a library the image does not hold is
//! refused after its record was reserved and given back, exactly as a
//! failed map will be.

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

// ---- The dlopen lock -------------------------------------------------

/// A plain lock that waits: libc's mutex on TheTaaJ, a test's on the
/// host.
pub trait Raw {
    fn lock(&self);
    fn unlock(&self);
}

/// One lock per process for everything dlopen does - asking imaged,
/// mapping, recording, running constructors - and for dlsym's and
/// dladdr's reading of the records. Recursive: a library's constructor
/// may call dlopen (glibc allows it), and gets the lock it already
/// holds. Another thread waits, so it never sees a library half loaded.
pub struct Recursive<R: Raw> {
    raw: R,
    /// The holder's id (0: none). Read without the lock only to ask "is
    /// it me?": only the holder writes its own id there, so the answer
    /// is exact for the one asking.
    owner: AtomicU64,
    /// How deep the holder is in. Only the holder touches it.
    depth: AtomicU32,
}

impl<R: Raw> Recursive<R> {
    pub const fn new(raw: R) -> Self {
        Recursive { raw, owner: AtomicU64::new(0), depth: AtomicU32::new(0) }
    }

    /// Takes it for thread `me` (never 0), however deep it already is.
    pub fn enter(&self, me: u64) {
        if self.owner.load(Ordering::Relaxed) == me {
            self.depth.fetch_add(1, Ordering::Relaxed);
            return;
        }
        self.raw.lock();
        self.owner.store(me, Ordering::Relaxed);
        self.depth.store(1, Ordering::Relaxed);
    }

    /// Gives one level back; the last lets the lock go. False (and
    /// nothing changed) if `me` does not hold it.
    pub fn leave(&self, me: u64) -> bool {
        if self.owner.load(Ordering::Relaxed) != me {
            return false;
        }
        if self.depth.fetch_sub(1, Ordering::Relaxed) == 1 {
            self.owner.store(0, Ordering::Relaxed);
            self.raw.unlock();
        }
        true
    }

    /// Whether `me` holds it now.
    pub fn held_by(&self, me: u64) -> bool {
        self.owner.load(Ordering::Relaxed) == me
    }
}

// ---- dlopen's flags --------------------------------------------------

pub const RTLD_LAZY: i32 = 0x001;
pub const RTLD_NOW: i32 = 0x002;
pub const RTLD_NOLOAD: i32 = 0x004;
pub const RTLD_GLOBAL: i32 = 0x100;
pub const RTLD_NODELETE: i32 = 0x1000;

/// What dlopen's flags ask for. Every reference is bound when imaged
/// links (as `-z now`), so RTLD_LAZY is RTLD_NOW; nothing is ever
/// unloaded, so RTLD_NODELETE is how every library is anyway.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    /// RTLD_GLOBAL: the library's names join the global scope (dlsym's
    /// RTLD_DEFAULT, and the libraries loaded after it). Else local.
    pub global: bool,
    /// RTLD_NOLOAD: a handle only if it is there already.
    pub noload: bool,
}

/// dlopen's `flags`, or why they are refused: POSIX asks for exactly
/// one of RTLD_LAZY and RTLD_NOW (both is taken as NOW, as glibc
/// does); a flag this libc does not know (RTLD_DEEPBIND's 8, ...) is
/// refused rather than quietly ignored.
pub fn mode(flags: i32) -> Result<Mode, &'static core::ffi::CStr> {
    if flags & (RTLD_LAZY | RTLD_NOW) == 0 {
        return Err(c"dlopen: the flags name neither RTLD_LAZY nor RTLD_NOW");
    }
    if flags & !(RTLD_LAZY | RTLD_NOW | RTLD_NOLOAD | RTLD_GLOBAL | RTLD_NODELETE) != 0 {
        return Err(c"dlopen: a flag this libc does not support");
    }
    Ok(Mode { global: flags & RTLD_GLOBAL != 0, noload: flags & RTLD_NOLOAD != 0 })
}

// ---- The records of late images --------------------------------------

/// One late image, as the kernel mapped it: its base, where its table of
/// objects (PT_TAAJ_OBJECTS) is, and whether its objects are in the
/// global scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Late {
    pub base: usize,
    pub table: usize,
    pub global: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Free,
    /// Taken before the map: whatever happens after, recording cannot
    /// fail.
    Reserved,
    Mapped(Late),
}

/// Why a record cannot be reserved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Every slot is used: the kernel keeps as many image bases (the
    /// design's 32, the start image's included).
    Full,
    /// A reservation is open: one load at a time (the lock's holder's;
    /// a constructor's dlopen comes after its library is recorded).
    Busy,
}

/// The late images, in load order (that is the global scope's order
/// after the start image's objects). Slots are never freed once mapped:
/// nothing is unloaded. Used under the dlopen lock only.
pub struct Records<const N: usize> {
    slots: UnsafeCell<[Slot; N]>,
}

// SAFETY: every use is under the dlopen lock (`Recursive`), which is the
// promise the unsafe methods ask for.
unsafe impl<const N: usize> Sync for Records<N> {}

impl<const N: usize> Records<N> {
    pub const fn new() -> Self {
        Records { slots: UnsafeCell::new([Slot::Free; N]) }
    }

    /// # Safety
    /// The dlopen lock is held.
    #[allow(clippy::mut_from_ref)]
    unsafe fn slots(&self) -> &mut [Slot; N] {
        // SAFETY: the caller holds the lock: nobody else is here.
        unsafe { &mut *self.slots.get() }
    }

    /// The next slot, reserved before the map.
    ///
    /// # Safety
    /// The dlopen lock is held.
    pub unsafe fn reserve(&self) -> Result<usize, Refused> {
        // SAFETY: the caller's promise.
        let slots = unsafe { self.slots() };
        if slots.contains(&Slot::Reserved) {
            return Err(Refused::Busy);
        }
        let n = slots.iter().position(|s| *s == Slot::Free).ok_or(Refused::Full)?;
        slots[n] = Slot::Reserved;
        Ok(n)
    }

    /// The map succeeded: slot `n` holds `late`. Cannot fail.
    ///
    /// # Safety
    /// The dlopen lock is held; `n` came from `reserve`.
    pub unsafe fn record(&self, n: usize, late: Late) {
        // SAFETY: the caller's promise.
        let slots = unsafe { self.slots() };
        debug_assert_eq!(slots[n], Slot::Reserved);
        slots[n] = Slot::Mapped(late);
    }

    /// The load failed before or at the map: the slot goes back, and the
    /// records are as they were.
    ///
    /// # Safety
    /// As `record`.
    pub unsafe fn give_back(&self, n: usize) {
        // SAFETY: the caller's promise.
        let slots = unsafe { self.slots() };
        if slots[n] == Slot::Reserved {
            slots[n] = Slot::Free;
        }
    }

    /// RTLD_GLOBAL on a library loaded local: it joins the global scope,
    /// in its load order (glibc's promotion). Bound references do not
    /// change.
    ///
    /// # Safety
    /// The dlopen lock is held.
    pub unsafe fn promote(&self, n: usize) {
        // SAFETY: the caller's promise.
        if let Slot::Mapped(late) = &mut unsafe { self.slots() }[n] {
            late.global = true;
        }
    }

    /// Late image `n`, if it is mapped.
    ///
    /// # Safety
    /// The dlopen lock is held.
    pub unsafe fn get(&self, n: usize) -> Option<Late> {
        // SAFETY: the caller's promise.
        match unsafe { self.slots() }.get(n) {
            Some(Slot::Mapped(late)) => Some(*late),
            _ => None,
        }
    }

    /// The late images in the global scope, in load order (after the
    /// start image's objects, which come first).
    ///
    /// # Safety
    /// The dlopen lock is held while the answer is used.
    pub unsafe fn global(&self) -> impl Iterator<Item = (usize, Late)> + '_ {
        // SAFETY: the caller's promise.
        unsafe { self.slots() }.iter().enumerate().filter_map(|(n, s)| match s {
            Slot::Mapped(late) if late.global => Some((n, *late)),
            _ => None,
        })
    }
}

impl<const N: usize> Default for Records<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// A load, in its order (the design's point 6): the record reserved,
/// then the map, then the record written - or, if the map fails, the
/// record given back and nothing changed. `map` is imaged's LOAD and the
/// kernel's map; it either maps all or nothing. Under the dlopen lock.
///
/// # Safety
/// The dlopen lock is held.
pub unsafe fn load<const N: usize>(records: &Records<N>, global: bool, map: impl FnOnce() -> Result<(usize, usize), &'static core::ffi::CStr>) -> Result<usize, &'static core::ffi::CStr> {
    // SAFETY: the caller's promise, for each step.
    unsafe {
        let n = match records.reserve() {
            Ok(n) => n,
            Err(Refused::Full) => return Err(c"dlopen: too many libraries loaded later"),
            Err(Refused::Busy) => return Err(c"dlopen: another load is under way"),
        };
        match map() {
            Ok((base, table)) => {
                records.record(n, Late { base, table, global });
                Ok(n)
            }
            Err(why) => {
                records.give_back(n);
                Err(why)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    /// A spinning lock, for the host.
    struct Spin(AtomicBool);

    impl Raw for Spin {
        fn lock(&self) {
            while self.0.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
                std::thread::yield_now();
            }
        }
        fn unlock(&self) {
            self.0.store(false, Ordering::Release);
        }
    }

    struct Shared {
        lock: Recursive<Spin>,
        count: UnsafeCell<u64>,
    }
    // SAFETY: `count` only under `lock`.
    unsafe impl Sync for Shared {}

    #[test]
    fn the_lock_excludes_other_threads_and_lets_its_holder_in_again() {
        let shared = Arc::new(Shared { lock: Recursive::new(Spin(AtomicBool::new(false))), count: UnsafeCell::new(0) });
        let threads: Vec<_> = (1..=8u64)
            .map(|me| {
                let shared = Arc::clone(&shared);
                std::thread::spawn(move || {
                    for _ in 0..5_000 {
                        shared.lock.enter(me);
                        // A constructor's dlopen: in again, then out.
                        shared.lock.enter(me);
                        // SAFETY: under the lock.
                        unsafe { *shared.count.get() += 1 };
                        assert!(shared.lock.leave(me));
                        assert!(shared.lock.held_by(me), "still held after the inner leave");
                        // SAFETY: under the lock.
                        unsafe { *shared.count.get() += 1 };
                        assert!(shared.lock.leave(me));
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        // SAFETY: every thread is done.
        assert_eq!(unsafe { *shared.count.get() }, 8 * 5_000 * 2, "no lost update");
        assert!(!shared.lock.held_by(3));
        assert!(!shared.lock.leave(3), "not held: leave changes nothing");
    }

    #[test]
    fn flags_as_posix_and_glibc_take_them() {
        assert_eq!(mode(RTLD_NOW), Ok(Mode { global: false, noload: false }));
        assert_eq!(mode(RTLD_LAZY), Ok(Mode { global: false, noload: false }), "lazy is now");
        assert_eq!(mode(RTLD_LAZY | RTLD_NOW), Ok(Mode { global: false, noload: false }));
        assert_eq!(mode(RTLD_NOW | RTLD_GLOBAL), Ok(Mode { global: true, noload: false }));
        assert_eq!(mode(RTLD_NOW | RTLD_NOLOAD | RTLD_NODELETE), Ok(Mode { global: false, noload: true }));
        assert!(mode(0).is_err(), "neither LAZY nor NOW");
        assert!(mode(RTLD_GLOBAL).is_err());
        assert!(mode(RTLD_NOW | 0x008).is_err(), "RTLD_DEEPBIND: refused, not ignored");
        assert!(mode(-1).is_err());
    }

    #[test]
    fn a_failed_map_leaves_the_records_as_they_were() {
        let records: Records<3> = Records::new();
        // SAFETY: one thread: the lock is as good as held.
        unsafe {
            assert_eq!(load(&records, false, || Ok((0x1000, 0x1100))), Ok(0));
            assert_eq!(load(&records, true, || Err(c"dlopen: refused by imaged")), Err(c"dlopen: refused by imaged"));
            assert_eq!(records.get(1), None, "nothing recorded for the failure");
            assert_eq!(load(&records, true, || Ok((0x2000, 0x2100))), Ok(1), "its slot is free again");
            assert_eq!(records.get(0), Some(Late { base: 0x1000, table: 0x1100, global: false }));
            assert_eq!(records.global().map(|(n, _)| n).collect::<Vec<_>>(), [1]);
            // Promoted to global: in the scope, in load order.
            records.promote(0);
            assert_eq!(records.global().map(|(n, _)| n).collect::<Vec<_>>(), [0, 1]);
            // Full: refused before anything is mapped.
            assert_eq!(load(&records, false, || Ok((0x3000, 0x3100))), Ok(2));
            let mut mapped = false;
            assert!(load(&records, false, || {
                mapped = true;
                Ok((0, 0))
            })
            .is_err());
            assert!(!mapped, "no map without a record for it");
        }
    }

    #[test]
    fn the_record_is_reserved_before_the_map() {
        let records: Records<2> = Records::new();
        // SAFETY: one thread.
        unsafe {
            let result = load(&records, false, || {
                // During the map, the slot is taken: a second load (a
                // constructor's, wrongly before its library is recorded)
                // is refused, not given the same slot.
                assert_eq!(records.reserve(), Err(Refused::Busy));
                Ok((0x5000, 0x5100))
            });
            assert_eq!(result, Ok(0));
            // Once recorded, a constructor's dlopen may load another.
            assert_eq!(load(&records, false, || Ok((0x6000, 0x6100))), Ok(1));
        }
    }
}
