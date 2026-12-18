//! Named semaphores' deciding (J59, semopen-1): the name's rules, what
//! `sem_open`'s flags ask for, the per-process table that makes a second
//! `sem_open` of a name return the same `sem_t *`, and the handshake by
//! which a semaphore's creator tells its openers it is ready.
//!
//! Only the deciding is here, with no system calls, so that it is tested
//! on the host (`make libc-test` compiles this file alone); semaphores.rs
//! does the asking. The memory a name stands for will come from
//! TheJat-WSL's `/shm` (fs's SHM_OPEN, libc's shm_open and
//! mmap(MAP_SHARED) - agreed in their mail 292); until then
//! semaphores.rs's one seam, `shm_object`, says ENOSYS, and nothing a
//! program sees changes but the checks made before it.

use core::sync::atomic::{AtomicU32, Ordering};

/// The most a semaphore counts to: SEM_VALUE_MAX (semaphore.h).
pub const VALUE_MAX: u32 = i32::MAX as u32;

/// The longest name after its '/': NAME_MAX (255) less Linux's "sem."
/// prefix, so that a name that works here works there.
pub const NAME_LONGEST: usize = 251;

/// sem_open's flags (fcntl.h's values).
pub const O_CREAT: i32 = 0o100;
pub const O_EXCL: i32 = 0o200;

/// What is wrong with a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameError {
    /// Not "/something" with no other '/': EINVAL.
    Invalid,
    /// Longer than `NAME_LONGEST` after the '/': ENAMETOOLONG.
    TooLong,
}

/// `name` (without its NUL) if it is a semaphore's name: one leading
/// '/', at least one byte after it, no other '/', not too long. What
/// comes back is the part after the '/', the name `/shm` keeps.
pub fn check_name(name: &[u8]) -> Result<&[u8], NameError> {
    let rest = match name.split_first() {
        Some((b'/', rest)) => rest,
        _ => return Err(NameError::Invalid),
    };
    if rest.len() > NAME_LONGEST {
        return Err(NameError::TooLong);
    }
    if rest.is_empty() || rest.contains(&b'/') || rest.contains(&0) {
        return Err(NameError::Invalid);
    }
    Ok(rest)
}

/// What `sem_open`'s flags and value ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asked {
    /// O_CREAT: made if it isn't there, with `value`.
    pub create: bool,
    /// O_EXCL with O_CREAT: made here, or EEXIST.
    pub exclusive: bool,
    pub value: u32,
}

/// A value past SEM_VALUE_MAX with O_CREAT: EINVAL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueTooBig;

/// The flags read: other bits are ignored (O_RDWR and the like mean
/// nothing for a semaphore), O_EXCL only counts with O_CREAT (POSIX:
/// "undefined" without it - ignored, as Linux does), and a value is read
/// only when creating.
pub fn asked(flags: i32, value: u32) -> Result<Asked, ValueTooBig> {
    let create = flags & O_CREAT != 0;
    let exclusive = create && flags & O_EXCL != 0;
    if create && value > VALUE_MAX {
        return Err(ValueTooBig);
    }
    Ok(Asked { create, exclusive, value: if create { value } else { 0 } })
}

/// A named semaphore's memory: `sem_t` (its first two words, as
/// semaphores.rs's `Semaphore`), then `ready` - 0 while its creator is
/// still setting the count, 1 after. An opener that maps it a moment
/// after it was made must not use a count not yet written.
#[repr(C)]
pub struct Object {
    pub value: AtomicU32,
    pub sleepers: AtomicU32,
    pub ready: AtomicU32,
}

/// How big the memory a name stands for is.
pub const OBJECT_SIZE: usize = core::mem::size_of::<Object>();

/// The futex calls and the clock, as the handshake uses them: the shared
/// calls in libc (K211, sched-7), a stand-in in the tests.
pub trait Waits {
    /// Sleeps while `word` is `expected`, until woken or `deadline`
    /// (monotonic ns); may return early (a wake, a signal).
    fn wait(&self, word: &AtomicU32, expected: u32, deadline: u64);
    /// Wakes everyone sleeping on `word`.
    fn wake_all(&self, word: &AtomicU32);
    fn now(&self) -> u64;
}

/// The creator, once its `/shm` object is new: the count set, then
/// `ready` - Release, so an opener that sees it sees the count - and
/// every opener already waiting woken.
pub fn publish(object: &Object, value: u32, waits: &impl Waits) {
    object.value.store(value, Ordering::Relaxed);
    object.sleepers.store(0, Ordering::Relaxed);
    object.ready.store(1, Ordering::Release);
    waits.wake_all(&object.ready);
}

/// How long an opener waits for a creator that has made the object but
/// not yet set it: a creator between its two steps is a few instructions
/// away unless it was stopped or killed there - 1 s, then EAGAIN.
pub const READY_PATIENCE_NS: u64 = 1_000_000_000;

/// A creator that made the object and never said it was ready: EAGAIN.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NeverReady;

/// An opener of an object it did not make: waits until `ready`, at most
/// `patience` ns.
pub fn await_ready(object: &Object, waits: &impl Waits, patience: u64) -> Result<(), NeverReady> {
    let deadline = waits.now().saturating_add(patience);
    loop {
        if object.ready.load(Ordering::Acquire) != 0 {
            return Ok(());
        }
        if waits.now() >= deadline {
            return Err(NeverReady);
        }
        waits.wait(&object.ready, 0, deadline);
    }
}

/// One semaphore this process has open. `length` 0: its name was
/// unlinked (`forget`) or it was opened across an unlink
/// (`insert_unnamed`); it is still open and closed by its address, but
/// no sem_open finds it again. No real name is empty (`check_name`), so
/// 0 never matches one.
#[derive(Clone, Copy)]
struct Entry {
    name: [u8; NAME_LONGEST],
    length: u8,
    address: usize,
    opens: u32,
}

const EMPTY: Entry = Entry { name: [0; NAME_LONGEST], length: 0, address: 0, opens: 0 };

/// Why a table refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableError {
    /// Every slot taken: EMFILE.
    Full,
    /// Opened u32::MAX times: EMFILE too (a count that would wrap).
    TooManyOpens,
    /// Not an address sem_open returned (or closed already): EINVAL.
    NotOurs,
}

/// The names this process has open, `N` at most: a repeated sem_open of
/// a name returns the same address (POSIX: "the same semaphore
/// address"), and sem_close unmaps only at the last close. A fixed table,
/// no heap: libc's statics are zeroed memory every program has anyway.
pub struct Table<const N: usize> {
    entries: [Entry; N],
}

impl<const N: usize> Table<N> {
    pub const fn new() -> Self {
        Table { entries: [EMPTY; N] }
    }

    /// A name already open here: one more open of it, its address.
    pub fn open_again(&mut self, name: &[u8]) -> Result<Option<usize>, TableError> {
        let Some(entry) = self.entries.iter_mut().find(|e| Self::named(e, name)) else {
            return Ok(None);
        };
        entry.opens = entry.opens.checked_add(1).ok_or(TableError::TooManyOpens)?;
        Ok(Some(entry.address))
    }

    /// Whether `name` is open here (O_CREAT|O_EXCL then fails: EEXIST).
    pub fn has(&self, name: &[u8]) -> bool {
        self.entries.iter().any(|e| Self::named(e, name))
    }

    /// An open entry under `name` (never an unnamed one, nor an empty
    /// `name`).
    fn named(entry: &Entry, name: &[u8]) -> bool {
        entry.opens > 0 && entry.length > 0 && &entry.name[..entry.length as usize] == name
    }

    /// Whether a slot is free - asked before mapping, so a full table
    /// never maps what it could not keep.
    pub fn has_room(&self) -> bool {
        self.entries.iter().any(|e| e.opens == 0)
    }

    /// A name newly mapped at `address`, opened once.
    pub fn insert(&mut self, name: &[u8], address: usize) -> Result<(), TableError> {
        if name.is_empty() || name.len() > NAME_LONGEST {
            return Err(TableError::NotOurs);
        }
        let entry = self.entries.iter_mut().find(|e| e.opens == 0).ok_or(TableError::Full)?;
        entry.name[..name.len()].copy_from_slice(name);
        entry.length = name.len() as u8;
        entry.address = address;
        entry.opens = 1;
        Ok(())
    }

    /// A semaphore newly mapped at `address`, opened once, under no name:
    /// sem_open's when its name may have been unlinked while it mapped
    /// (semopen-2) - the object it has may be the old one, so a later
    /// sem_open of the name must not find it. Closed by its address.
    pub fn insert_unnamed(&mut self, address: usize) -> Result<(), TableError> {
        let entry = self.entries.iter_mut().find(|e| e.opens == 0).ok_or(TableError::Full)?;
        *entry = Entry { address, opens: 1, ..EMPTY };
        Ok(())
    }

    /// sem_unlink's (semopen-2): the name taken off its entry, if open
    /// here. The entry stays open under its address - POSIX: a semaphore
    /// stays usable by those that have it open until sem_close - but a
    /// later sem_open of the name maps again, and so finds an object made
    /// under the name since. Whether there was one.
    pub fn forget(&mut self, name: &[u8]) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|e| Self::named(e, name)) else {
            return false;
        };
        entry.length = 0;
        true
    }

    /// One close of the semaphore at `address`: Some(address) when it was
    /// the last, to be unmapped.
    pub fn close(&mut self, address: usize) -> Result<Option<usize>, TableError> {
        let entry = self.entries.iter_mut().find(|e| e.opens > 0 && e.address == address).ok_or(TableError::NotOurs)?;
        entry.opens -= 1;
        if entry.opens > 0 {
            return Ok(None);
        }
        *entry = EMPTY;
        Ok(Some(address))
    }
}

impl<const N: usize> Default for Table<N> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn names_follow_posix_and_linux() {
        assert_eq!(check_name(b"/sem"), Ok(&b"sem"[..]));
        assert_eq!(check_name(b"/a.b-c_d"), Ok(&b"a.b-c_d"[..]));
        assert_eq!(check_name(b"sem"), Err(NameError::Invalid), "no leading '/'");
        assert_eq!(check_name(b""), Err(NameError::Invalid));
        assert_eq!(check_name(b"/"), Err(NameError::Invalid), "'/' alone");
        assert_eq!(check_name(b"/a/b"), Err(NameError::Invalid), "a second '/'");
        assert_eq!(check_name(b"//a"), Err(NameError::Invalid));
        let longest = [b"/".as_slice(), &[b'x'; NAME_LONGEST]].concat();
        assert_eq!(check_name(&longest).map(<[u8]>::len), Ok(NAME_LONGEST));
        let too_long = [b"/".as_slice(), &[b'x'; NAME_LONGEST + 1]].concat();
        assert_eq!(check_name(&too_long), Err(NameError::TooLong));
    }

    #[test]
    fn the_flags_and_the_value_read_as_posix_says() {
        assert_eq!(asked(0, 99), Ok(Asked { create: false, exclusive: false, value: 0 }), "no O_CREAT: the value is not read");
        assert_eq!(asked(O_EXCL, 0), Ok(Asked { create: false, exclusive: false, value: 0 }), "O_EXCL alone ignored");
        assert_eq!(asked(O_CREAT, 3), Ok(Asked { create: true, exclusive: false, value: 3 }));
        assert_eq!(asked(O_CREAT | O_EXCL | 2, VALUE_MAX), Ok(Asked { create: true, exclusive: true, value: VALUE_MAX }));
        assert_eq!(asked(O_CREAT, VALUE_MAX + 1), Err(ValueTooBig));
        assert_eq!(asked(0, u32::MAX), Ok(Asked { create: false, exclusive: false, value: 0 }), "a bad value without O_CREAT is never looked at");
    }

    #[test]
    fn a_second_open_of_a_name_returns_the_same_address() {
        let mut t: Table<2> = Table::new();
        assert_eq!(t.open_again(b"a"), Ok(None));
        assert!(t.has_room());
        t.insert(b"a", 0x1000).unwrap();
        assert!(t.has(b"a") && !t.has(b"b") && !t.has(b"aa"));
        assert_eq!(t.open_again(b"a"), Ok(Some(0x1000)));
        assert_eq!(t.close(0x1000), Ok(None), "opened twice: the first close keeps it");
        assert_eq!(t.close(0x1000), Ok(Some(0x1000)), "the last close unmaps");
        assert_eq!(t.close(0x1000), Err(TableError::NotOurs), "closed twice");
        assert_eq!(t.close(0x2000), Err(TableError::NotOurs), "never opened");
        assert!(!t.has(b"a"));
    }

    #[test]
    fn a_full_table_refuses_and_a_closed_slot_is_used_again() {
        let mut t: Table<2> = Table::new();
        t.insert(b"a", 1).unwrap();
        t.insert(b"b", 2).unwrap();
        assert!(!t.has_room());
        assert_eq!(t.insert(b"c", 3), Err(TableError::Full));
        assert_eq!(t.close(1), Ok(Some(1)));
        t.insert(b"c", 3).unwrap();
        assert_eq!(t.open_again(b"c"), Ok(Some(3)));
        let long = [b'y'; NAME_LONGEST];
        assert_eq!(t.close(2), Ok(Some(2)));
        t.insert(&long, 4).unwrap();
        assert_eq!(t.open_again(&long), Ok(Some(4)), "the longest name kept whole");
        assert_eq!(t.open_again(&long[..NAME_LONGEST - 1]), Ok(None), "a prefix is another name");
    }

    #[test]
    fn opens_never_wrap() {
        let mut t: Table<1> = Table::new();
        t.insert(b"a", 1).unwrap();
        t.entries[0].opens = u32::MAX;
        assert_eq!(t.open_again(b"a"), Err(TableError::TooManyOpens));
        assert_eq!(t.entries[0].opens, u32::MAX);
    }

    #[test]
    fn an_unlinked_name_is_forgotten_but_its_semaphore_stays_open() {
        let mut t: Table<3> = Table::new();
        t.insert(b"a", 0x1000).unwrap();
        assert_eq!(t.open_again(b"a"), Ok(Some(0x1000)));
        assert!(t.forget(b"a"));
        assert!(!t.forget(b"a"), "forgotten once");
        assert!(!t.has(b"a"), "O_CREAT|O_EXCL then asks /shm");
        assert_eq!(t.open_again(b"a"), Ok(None), "a later sem_open maps again");
        t.insert(b"a", 0x2000).unwrap();
        assert_eq!(t.open_again(b"a"), Ok(Some(0x2000)), "the new object, not the old");
        assert_eq!(t.close(0x1000), Ok(None), "the old one: opened twice, closed by its address");
        assert_eq!(t.close(0x1000), Ok(Some(0x1000)), "its last close unmaps it");
        assert_eq!(t.open_again(b"a"), Ok(Some(0x2000)), "the new one untouched");
        assert_eq!(t.open_again(b""), Ok(None), "no name is empty");
    }

    #[test]
    fn an_unnamed_open_is_found_by_its_address_only() {
        let mut t: Table<1> = Table::new();
        t.insert_unnamed(0x3000).unwrap();
        assert!(!t.has_room());
        assert_eq!(t.insert_unnamed(0x4000), Err(TableError::Full));
        assert_eq!(t.open_again(b""), Ok(None));
        assert!(!t.has(b""));
        assert_eq!(t.insert(b"", 0x4000), Err(TableError::NotOurs), "an empty name is never kept");
        assert_eq!(t.close(0x3000), Ok(Some(0x3000)));
        assert!(t.has_room());
    }

    /// A clock that moves on at every wait, and wake counts.
    struct Fake {
        now: Cell<u64>,
        step: u64,
        woken: Cell<u32>,
        waited: Cell<u32>,
        /// Sets `ready` at this wait (a creator finishing meanwhile).
        finish_at: Option<u32>,
    }

    impl Waits for Fake {
        fn wait(&self, word: &AtomicU32, expected: u32, deadline: u64) {
            assert_eq!(expected, 0);
            self.waited.set(self.waited.get() + 1);
            if self.finish_at == Some(self.waited.get()) {
                word.store(1, Ordering::Release);
            }
            self.now.set((self.now.get() + self.step).min(deadline));
        }
        fn wake_all(&self, _word: &AtomicU32) {
            self.woken.set(self.woken.get() + 1);
        }
        fn now(&self) -> u64 {
            self.now.get()
        }
    }

    fn fake(finish_at: Option<u32>) -> Fake {
        Fake { now: Cell::new(5), step: 100_000_000, woken: Cell::new(0), waited: Cell::new(0), finish_at }
    }

    fn object() -> Object {
        Object { value: AtomicU32::new(7), sleepers: AtomicU32::new(9), ready: AtomicU32::new(0) }
    }

    #[test]
    fn the_creator_sets_the_count_then_says_ready_and_wakes() {
        let o = object();
        let w = fake(None);
        publish(&o, 3, &w);
        assert_eq!((o.value.load(Ordering::Relaxed), o.sleepers.load(Ordering::Relaxed), o.ready.load(Ordering::Relaxed)), (3, 0, 1));
        assert_eq!(w.woken.get(), 1);
        assert_eq!(await_ready(&o, &w, READY_PATIENCE_NS), Ok(()));
        assert_eq!(w.waited.get(), 0, "ready already: no wait");
    }

    #[test]
    fn an_opener_waits_for_a_creator_and_gives_up_after_its_patience() {
        let o = object();
        let w = fake(Some(3));
        assert_eq!(await_ready(&o, &w, READY_PATIENCE_NS), Ok(()), "finished at the third wait");
        assert_eq!(w.waited.get(), 3);
        let o = object();
        let w = fake(None);
        assert_eq!(await_ready(&o, &w, READY_PATIENCE_NS), Err(NeverReady), "a creator that never finished");
        assert_eq!(w.waited.get(), 10, "1 s in 100 ms waits, then no more");
        assert!(w.now() >= 5 + READY_PATIENCE_NS);
    }

    #[test]
    fn the_object_starts_as_a_sem_t() {
        assert_eq!(core::mem::offset_of!(Object, value), 0);
        assert_eq!(core::mem::offset_of!(Object, sleepers), 4);
        assert_eq!(OBJECT_SIZE, 12);
    }
}
