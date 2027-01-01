//! Shared rings (K54): records - frames, say - from one program to
//! another through memory both have mapped, instead of messages.
//!
//! A message costs a system call to send and one to receive, and the
//! kernel copies it. A ring costs neither while both sides are busy:
//! the producer writes a record and moves its position on; the consumer
//! reads it and moves its own. A system call is made only to wake a
//! consumer that has said it is going to sleep (`Consumer::sleep`): a
//! doorbell, a message on a channel the two already share.
//!
//! The layout, in the memory both map (HEADER bytes, then the data):
//!   - byte 0: `head`, u32 - the bytes ever written, by the producer;
//!   - byte 64: `tail`, u32 - the bytes ever read, by the consumer;
//!   - byte 128: `asleep`, u32 - 1 while the consumer sleeps, or is
//!     about to; a producer that sees it rings, and sets it to 0;
//!   - byte 136: `waiting`, u32 - 1 while the producer waits for room
//!     (K210), or is about to; a consumer that sees it, having read,
//!     rings the other way, and sets it to 0.
//!
//! (each on a cache line of its own: the two sides do not take one line
//! back and forth for each other's position), then
//!   - the data, `capacity` bytes (a power of two), as records: a u32
//!     length, a u32 tag (what the record is: its users' own meaning),
//!     the bytes, padded to 8. A length of WRAP: the rest of the data is
//!     unused, and the next record is at its start.
//!
//! Neither side trusts the other. Each keeps its own position in its
//! own memory and only *publishes* it; what it reads of the other's is
//! checked - a position more than `capacity` ahead, a record longer
//! than what was written - and a ring found wrong is `Broken`: its users
//! give it up. A wrong peer can make its own records garbage; it cannot
//! make this side read or write outside the ring. A record is copied out
//! before it is looked at, so that a peer changing it meanwhile changes
//! only the copy's bytes, never where they are read from.
//!
//! Positions count bytes modulo 2^32: `head - tail` (wrapping) is what
//! is unread. A record is at most half the data, so that an empty ring
//! has room for one wherever its positions are.

#![no_std]

#[cfg(test)]
extern crate std;

use core::sync::atomic::{fence, AtomicU32, Ordering};

/// The positions and the sleeper's flag, before the data.
pub const HEADER: usize = 192;
const HEAD: usize = 0;
const TAIL: usize = 64;
const ASLEEP: usize = 128;
const WAITING: usize = 136;
/// A record's length and tag, before its bytes.
const RECORD: usize = 8;
/// The length that says "the rest of the data is unused".
const WRAP: u32 = u32::MAX;
/// The least and the most data a ring may have.
pub const CAPACITY_MIN: usize = 64;
pub const CAPACITY_MAX: usize = 1 << 30;

/// The bytes a ring of `capacity` bytes of data takes, header and all.
pub const fn size(capacity: usize) -> usize {
    HEADER + capacity
}

/// The longest record a ring of `capacity` takes.
pub const fn record_max(capacity: usize) -> usize {
    capacity / 2 - RECORD
}

/// What a record of `length` bytes takes of the data.
const fn padded(length: usize) -> usize {
    (RECORD + length + 7) & !7
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// No room now: the consumer has not caught up.
    Full,
    /// Longer than `record_max`; or, read, than the buffer given (that
    /// record is skipped).
    TooLong,
    /// The other side's position, or a record, is impossible.
    Broken,
}

/// One ring's memory, as this side has it mapped.
#[derive(Clone, Copy)]
struct Shared {
    base: *mut u8,
    capacity: u32,
}

impl Shared {
    fn new(base: *mut u8, capacity: usize) -> Option<Shared> {
        let fits = capacity.is_power_of_two() && (CAPACITY_MIN..=CAPACITY_MAX).contains(&capacity);
        (fits && !base.is_null() && base as usize % 64 == 0).then_some(Shared { base, capacity: capacity as u32 })
    }

    fn word(&self, at: usize) -> &AtomicU32 {
        // SAFETY: `at` is HEAD, TAIL, ASLEEP or WAITING: inside the header, and
        // 4-aligned (the base is 64-aligned). The memory is mapped while
        // the ring is used (the contract of `new`), and the header's
        // words are only ever reached through atomics.
        unsafe { &*(self.base.add(at) as *const AtomicU32) }
    }

    fn data(&self) -> *mut u8 {
        // SAFETY: the data follows the header, inside the mapping.
        unsafe { self.base.add(HEADER) }
    }

    fn capacity(&self) -> usize {
        self.capacity as usize
    }

    fn offset(&self, position: u32) -> usize {
        (position & (self.capacity - 1)) as usize
    }

    /// A record's length and tag, at `at`: 8-aligned, and at most
    /// `capacity - 8` (callers keep to both).
    fn record(&self, at: usize) -> (u32, u32) {
        debug_assert!(at % 8 == 0 && at + RECORD <= self.capacity());
        // SAFETY: inside the data and 4-aligned, as above. Volatile: the
        // other side may write it at any time; whatever is read is
        // checked before it is used.
        unsafe {
            let p = self.data().add(at);
            (core::ptr::read_volatile(p as *const u32), core::ptr::read_volatile(p.add(4) as *const u32))
        }
    }

    fn set_record(&self, at: usize, length: u32, tag: u32) {
        debug_assert!(at % 8 == 0 && at + RECORD <= self.capacity());
        // SAFETY: as `record`; this side's own unpublished bytes.
        unsafe {
            let p = self.data().add(at);
            core::ptr::write_volatile(p as *mut u32, length);
            core::ptr::write_volatile(p.add(4) as *mut u32, tag);
        }
    }
}

/// A record where it lies in a ring (`Consumer::next_in_place`): bytes
/// the other side may still write, so only ever copied out - through a
/// raw pointer, never made a reference.
#[derive(Clone, Copy)]
pub struct Record<'a> {
    at: *const u8,
    length: usize,
    _ring: core::marker::PhantomData<&'a Consumer>,
}

impl Record<'_> {
    pub fn len(&self) -> usize {
        self.length
    }

    pub fn is_empty(&self) -> bool {
        self.length == 0
    }

    /// The record from byte `from` on (empty past its end).
    pub fn after(&self, from: usize) -> Self {
        let from = from.min(self.length);
        // SAFETY: at most to its end - inside the record.
        Record { at: unsafe { self.at.add(from) }, length: self.length - from, _ring: core::marker::PhantomData }
    }

    /// Its bytes from `from`, as many as `into` holds or it has: how many.
    pub fn copy_to(&self, from: usize, into: &mut [u8]) -> usize {
        let count = into.len().min(self.length.saturating_sub(from));
        // SAFETY: `count` bytes from `from`, inside the record (above),
        // into memory of this side's own.
        unsafe { self.copy_to_raw(from, into.as_mut_ptr(), count) };
        count
    }

    /// Its bytes from `from`, `count` of them at most (cut at its end),
    /// to `to`.
    ///
    /// # Safety
    /// `to` is valid for `count` bytes of writes and is not the ring.
    pub unsafe fn copy_to_raw(&self, from: usize, to: *mut u8, count: usize) {
        let count = count.min(self.length.saturating_sub(from));
        if count > 0 {
            // SAFETY: inside the record (`count` cut above), which lies
            // in the ring's data, checked by `next_in_place`; `to` is the
            // caller's (this function's contract). Copied as bytes: what a
            // writing producer leaves is garbage, never undefined
            // behaviour of a reference.
            unsafe { core::ptr::copy_nonoverlapping(self.at.add(from), to, count) };
        }
    }
}

/// The side that writes records.
pub struct Producer {
    shared: Shared,
    /// Where the next record goes: this side's, only published.
    head: u32,
    /// The consumer's position when this side last looked: room has
    /// come since if it has moved (`wait_room`).
    seen: u32,
}

// SAFETY: a Producer is the only writer of its positions and its
// unpublished records, whichever thread it is on.
unsafe impl Send for Producer {}

impl Producer {
    /// The producer of the ring at `base`, of `capacity` bytes of data
    /// (a power of two, CAPACITY_MIN to CAPACITY_MAX); None if not.
    ///
    /// # Safety
    /// `base` is 64-aligned, and the start of `size(capacity)` bytes,
    /// zeroed when the ring was made, mapped writable for as long as
    /// this producer is used. Nothing but this producer and one
    /// `Consumer` (here, or in another program) touches them.
    pub unsafe fn new(base: *mut u8, capacity: usize) -> Option<Producer> {
        Some(Producer { shared: Shared::new(base, capacity)?, head: 0, seen: 0 })
    }

    /// Writes a record of `tag` and the bytes of `parts`, one after the
    /// other. Full: try again once the consumer has read some.
    pub fn push(&mut self, tag: u32, parts: &[&[u8]]) -> Result<(), Error> {
        let length: usize = parts.iter().map(|part| part.len()).sum();
        let (at, skip, need) = self.room_for(length)?;
        if skip > 0 {
            self.shared.set_record(at, WRAP, 0);
        }
        let at = if skip > 0 { 0 } else { at };
        let mut to = at + RECORD;
        for part in parts {
            // SAFETY: to + part.len() <= at + need <= capacity: inside
            // the data, in bytes the consumer is not reading (past head).
            unsafe { core::ptr::copy_nonoverlapping(part.as_ptr(), self.shared.data().add(to), part.len()) };
            to += part.len();
        }
        self.shared.set_record(at, length as u32, tag);
        self.head = self.head.wrapping_add((skip + need) as u32);
        // The record before its position: a consumer that sees the
        // position sees the record.
        self.shared.word(HEAD).store(self.head, Ordering::Release);
        Ok(())
    }

    /// Whether a record of `length` bytes would go in now. (Broken: the
    /// consumer's position is impossible - `push` would say so too.)
    pub fn fits(&mut self, length: usize) -> Result<bool, Error> {
        match self.room_for(length) {
            Ok(_) => Ok(true),
            Err(Error::Full) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Where a record of `length` bytes goes - its offset, the end's
    /// room skipped before it, and what it takes - or why it cannot.
    fn room_for(&mut self, length: usize) -> Result<(usize, usize, usize), Error> {
        let capacity = self.shared.capacity();
        if length > record_max(capacity) {
            return Err(Error::TooLong);
        }
        let need = padded(length);
        let tail = self.shared.word(TAIL).load(Ordering::Acquire);
        self.seen = tail;
        let used = self.head.wrapping_sub(tail) as usize;
        if used > capacity || used % 8 != 0 {
            return Err(Error::Broken);
        }
        // A record does not go round the end: the end's room is skipped.
        let at = self.shared.offset(self.head);
        let skip = if need > capacity - at { capacity - at } else { 0 };
        if used + skip + need > capacity {
            return Err(Error::Full);
        }
        Ok((at, skip, need))
    }

    /// Full, before waiting for room (K210): says so, then looks once
    /// more. True: wait - the consumer rings once it has read some.
    /// False: room came meanwhile (the flag is taken back), try again.
    pub fn wait_room(&self) -> bool {
        let waiting = self.shared.word(WAITING);
        waiting.store(1, Ordering::Relaxed);
        // Against Consumer::room_needed's.
        fence(Ordering::SeqCst);
        if self.shared.word(TAIL).load(Ordering::Relaxed) != self.seen {
            waiting.store(0, Ordering::Relaxed);
            return false;
        }
        true
    }

    /// After writing: whether the consumer has said it sleeps, and must
    /// be woken - the caller rings the doorbell. True once a sleep.
    pub fn wake_needed(&self) -> bool {
        // Against Consumer::sleep's: either this sees its flag, or it
        // sees the record just written.
        fence(Ordering::SeqCst);
        let asleep = self.shared.word(ASLEEP);
        asleep.load(Ordering::Relaxed) != 0 && asleep.swap(0, Ordering::AcqRel) != 0
    }

    /// The consumer's sleep flag (K251, k251-rings-1): the word a waker
    /// wakes with a shared futex after `wake_needed` said so, where the
    /// doorbell is a futex rather than a message.
    pub fn asleep_word(&self) -> &AtomicU32 {
        self.shared.word(ASLEEP)
    }
}

/// The side that reads records.
pub struct Consumer {
    shared: Shared,
    /// Where the next record is: this side's, only published.
    tail: u32,
}

// SAFETY: as Producer's.
unsafe impl Send for Consumer {}

impl Consumer {
    /// The consumer of the ring at `base`; None if `capacity` is not one.
    ///
    /// # Safety
    /// As `Producer::new`'s: the same memory, and the one consumer.
    pub unsafe fn new(base: *mut u8, capacity: usize) -> Option<Consumer> {
        Some(Consumer { shared: Shared::new(base, capacity)?, tail: 0 })
    }

    /// Whether a record is waiting (or the producer's position is wrong:
    /// `next` says which).
    pub fn pending(&self) -> bool {
        self.shared.word(HEAD).load(Ordering::Acquire) != self.tail
    }

    /// The next record, copied to the start of `into`: its tag and its
    /// length. None if there is none now.
    pub fn next(&mut self, into: &mut [u8]) -> Result<Option<(u32, usize)>, Error> {
        let most = into.len();
        self.next_in_place(most, |tag, record| {
            record.copy_to(0, &mut into[..record.len()]);
            (tag, record.len())
        })
    }

    /// The next record where it lies in the ring, to `look` with its tag
    /// - for a consumer that copies it on anyway (K228 step 2, a frame
    /// straight into a card's buffers), one copy fewer than `next`. At
    /// most `most` bytes: a longer record is skipped (TooLong). None if
    /// there is none now. Its bytes are the other side's memory, which a
    /// wrong producer can change at any time: so `look` gets a `Record`,
    /// never a `&[u8]` (a reference would promise Rust that nobody writes
    /// them - k228-rest-1's review), and can only copy its bytes out, then
    /// check what it acts on in its copy. (Where the record is, and how
    /// long, are checked here first, as for `next`.) The room is given
    /// back once `look` returns.
    pub fn next_in_place<R>(&mut self, most: usize, look: impl FnOnce(u32, Record<'_>) -> R) -> Result<Option<R>, Error> {
        let capacity = self.shared.capacity();
        loop {
            let head = self.shared.word(HEAD).load(Ordering::Acquire);
            let unread = head.wrapping_sub(self.tail) as usize;
            if unread == 0 {
                return Ok(None);
            }
            if unread > capacity || unread % 8 != 0 {
                return Err(Error::Broken);
            }
            let at = self.shared.offset(self.tail);
            let to_end = capacity - at;
            let (length, tag) = self.shared.record(at);
            if length == WRAP {
                if to_end > unread {
                    return Err(Error::Broken);
                }
                self.advance(to_end);
                continue;
            }
            let length = length as usize;
            if length > record_max(capacity) || padded(length) > unread || padded(length) > to_end {
                return Err(Error::Broken);
            }
            if length > most {
                self.advance(padded(length));
                return Err(Error::TooLong);
            }
            // SAFETY: at + 8 + length <= capacity (checked above): inside
            // the data, and before head - written, and published; this
            // side does not write it, and the producer does not until the
            // room is given back (below, after `look`). A producer that
            // breaks that changes only what `look` copies (its contract).
            let record = Record { at: unsafe { self.shared.data().add(at + RECORD) }, length, _ring: core::marker::PhantomData };
            let looked = look(tag, record);
            self.advance(padded(length));
            return Ok(Some(looked));
        }
    }

    /// Past `bytes` more: the producer may write over them.
    fn advance(&mut self, bytes: usize) {
        self.tail = self.tail.wrapping_add(bytes as u32);
        // The record read before the room is given back.
        self.shared.word(TAIL).store(self.tail, Ordering::Release);
    }

    /// Before waiting for the doorbell: says so, then looks once more.
    /// True: wait - a record written from now on rings. False: one came
    /// meanwhile, so do not wait (the flag is taken back).
    pub fn sleep(&self) -> bool {
        let asleep = self.shared.word(ASLEEP);
        asleep.store(1, Ordering::Relaxed);
        // Against Producer::wake_needed's.
        fence(Ordering::SeqCst);
        if self.shared.word(HEAD).load(Ordering::Relaxed) != self.tail {
            asleep.store(0, Ordering::Relaxed);
            return false;
        }
        true
    }

    /// The word this side sleeps on (K251, k251-rings-1): 1 while
    /// `sleep` said to wait, set to 0 by the producer that rings - a
    /// shared futex's wait on it, for 1, ends at that ring and never
    /// misses it (the producer clears it before it wakes).
    pub fn asleep_word(&self) -> &AtomicU32 {
        self.shared.word(ASLEEP)
    }

    /// Woken, or done waiting: producers need not ring.
    pub fn awake(&self) {
        self.shared.word(ASLEEP).store(0, Ordering::Relaxed);
    }

    /// After reading: whether the producer has said it waits for room,
    /// and must be told there is some - the caller rings the doorbell
    /// the other way. True once a wait.
    pub fn room_needed(&self) -> bool {
        // Against Producer::wait_room's: either this sees its flag, or
        // it sees the position this side moved.
        fence(Ordering::SeqCst);
        let waiting = self.shared.word(WAITING);
        waiting.load(Ordering::Relaxed) != 0 && waiting.swap(0, Ordering::AcqRel) != 0
    }

    /// As `room_needed`, but only once at most half the ring is held
    /// (net-fast-2): Linux's rule for a writer waiting on a socket
    /// (`sock_writeable`: woken once half its buffer is free). Told
    /// after every record read, a producer waiting on a full ring of
    /// records of a quarter of it was woken for each one, wrote one and
    /// waited again: two wakes a record. Not missed: a consumer that
    /// reads on empties the ring, and the read that leaves half or less
    /// tells; one that reads nothing more holds the producer as a full
    /// ring would. (A position past the producer's - a broken ring -
    /// counts as full: nothing told for it.)
    pub fn room_needed_half(&self) -> bool {
        let held = self.shared.word(HEAD).load(Ordering::Acquire).wrapping_sub(self.tail) as usize;
        if held > self.shared.capacity() / 2 {
            return false;
        }
        self.room_needed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::alloc::{alloc_zeroed, dealloc, Layout};
    use std::vec::Vec;

    /// A ring's memory, as a program would map it: zeroed, 64-aligned.
    struct Memory {
        base: *mut u8,
        layout: Layout,
    }

    unsafe impl Send for Memory {}
    unsafe impl Sync for Memory {}

    impl Memory {
        fn new(capacity: usize) -> Memory {
            let layout = Layout::from_size_align(size(capacity), 64).unwrap();
            Memory { base: unsafe { alloc_zeroed(layout) }, layout }
        }
        fn pair(&self, capacity: usize) -> (Producer, Consumer) {
            unsafe { (Producer::new(self.base, capacity).unwrap(), Consumer::new(self.base, capacity).unwrap()) }
        }
        fn word(&self, at: usize) -> &AtomicU32 {
            unsafe { &*(self.base.add(at) as *const AtomicU32) }
        }
    }

    impl Drop for Memory {
        fn drop(&mut self) {
            unsafe { dealloc(self.base, self.layout) }
        }
    }

    /// A record's bytes: from its number, so that any one is known.
    fn bytes_of(n: u32, length: usize) -> Vec<u8> {
        (0..length).map(|i| (n as usize * 31 + i * 7) as u8).collect()
    }

    #[test]
    fn only_rings_that_can_be() {
        let memory = Memory::new(1024);
        unsafe {
            assert!(Producer::new(memory.base, 1000).is_none());
            assert!(Producer::new(memory.base, 32).is_none());
            assert!(Producer::new(memory.base.add(8), 512).is_none());
            assert!(Consumer::new(core::ptr::null_mut(), 512).is_none());
            assert!(Producer::new(memory.base, 1024).is_some());
        }
    }

    #[test]
    fn a_record_in_parts_comes_out_whole() {
        let memory = Memory::new(256);
        let (mut producer, mut consumer) = memory.pair(256);
        let mut into = [0u8; 64];
        assert_eq!(consumer.next(&mut into), Ok(None));
        assert!(!consumer.pending());
        producer.push(7, &[b"head", b"", b"er and body"]).unwrap();
        assert!(consumer.pending());
        assert_eq!(consumer.next(&mut into), Ok(Some((7, 15))));
        assert_eq!(&into[..15], b"header and body");
        producer.push(9, &[]).unwrap();
        assert_eq!(consumer.next(&mut into), Ok(Some((9, 0))));
        assert_eq!(consumer.next(&mut into), Ok(None));
    }

    #[test]
    fn full_until_read_and_never_more_than_half_a_record() {
        let capacity = 256;
        let memory = Memory::new(capacity);
        let (mut producer, mut consumer) = memory.pair(capacity);
        assert_eq!(record_max(capacity), 120);
        assert_eq!(producer.push(1, &[&[0; 121]]), Err(Error::TooLong));
        // 64 bytes a record (8 + 56): four fill it.
        for n in 0..4 {
            producer.push(n, &[&bytes_of(n, 56)]).unwrap();
        }
        assert_eq!(producer.push(4, &[&[0; 1]]), Err(Error::Full));
        let mut into = [0u8; 128];
        assert_eq!(consumer.next(&mut into), Ok(Some((0, 56))));
        producer.push(4, &[&bytes_of(4, 56)]).unwrap();
        for n in 1..5 {
            assert_eq!(consumer.next(&mut into), Ok(Some((n, 56))));
            assert_eq!(&into[..56], &bytes_of(n, 56)[..]);
        }
        assert_eq!(consumer.next(&mut into), Ok(None));
    }

    #[test]
    fn an_empty_ring_takes_the_longest_record_wherever_it_is() {
        let capacity = 256;
        let memory = Memory::new(capacity);
        let (mut producer, mut consumer) = memory.pair(capacity);
        let mut into = [0u8; 256];
        for step in 0..200u32 {
            // Move both positions on by a little, then the longest.
            let small = (step % 5) as usize * 8;
            producer.push(step, &[&bytes_of(step, small)]).unwrap();
            assert_eq!(consumer.next(&mut into), Ok(Some((step, small))));
            producer.push(step, &[&bytes_of(step, record_max(capacity))]).unwrap();
            assert_eq!(consumer.next(&mut into), Ok(Some((step, record_max(capacity)))));
            assert_eq!(&into[..record_max(capacity)], &bytes_of(step, record_max(capacity))[..]);
        }
    }

    #[test]
    fn a_record_looked_at_in_place_is_the_one_written() {
        let capacity = 1024;
        let memory = Memory::new(capacity);
        let (mut producer, mut consumer) = memory.pair(capacity);
        for round in 0..300usize {
            let length = round % (record_max(capacity) + 1);
            let bytes: std::vec::Vec<u8> = (0..length).map(|n| (n * 7 + round) as u8).collect();
            producer.push(round as u32, &[&bytes]).unwrap();
            let seen = consumer
                .next_in_place(record_max(capacity), |tag, record| {
                    let mut bytes = std::vec![0u8; record.len()];
                    assert_eq!(record.copy_to(0, &mut bytes), record.len());
                    // A part, and past the end.
                    let mut part = [0u8; 3];
                    let got = record.after(1).copy_to(0, &mut part);
                    assert_eq!(&part[..got], &bytes[1.min(bytes.len())..(1 + got).min(bytes.len())]);
                    assert_eq!(record.after(record.len() + 5).len(), 0);
                    // Empty only for a record of no bytes, and past its end
                    // (k228-rest-1's `is_empty`, beside `len`).
                    assert_eq!(record.is_empty(), length == 0, "round {round}");
                    assert!(record.after(record.len()).is_empty());
                    (tag, bytes)
                })
                .unwrap();
            assert_eq!(seen, Some((round as u32, bytes)), "round {round}");
            assert!(!consumer.pending());
        }
        // Longer than asked: skipped, the next one read.
        producer.push(1, &[&[9u8; 40]]).unwrap();
        producer.push(2, &[&[8u8; 4]]).unwrap();
        assert_eq!(consumer.next_in_place(39, |_, _| ()), Err(Error::TooLong));
        assert_eq!(consumer.next_in_place(39, |tag, record| (tag, record.len())), Ok(Some((2, 4))));
        assert_eq!(consumer.next_in_place(39, |_, _| ()), Ok(None));
    }

    #[test]
    fn records_of_every_length_round_the_ring_many_times() {
        let capacity = 1024;
        let memory = Memory::new(capacity);
        let (mut producer, mut consumer) = memory.pair(capacity);
        let mut into = [0u8; 1024];
        let (mut written, mut read) = (0u32, 0u32);
        let mut dice = 12345u32;
        while read < 5000 {
            // Write a few, read a few, in an order that wanders.
            dice = dice.wrapping_mul(1_103_515_245).wrapping_add(12345);
            for _ in 0..dice >> 29 {
                let length = (written as usize * 37) % (record_max(capacity) + 1);
                match producer.push(written, &[&bytes_of(written, length)[..length / 3], &bytes_of(written, length)[length / 3..]]) {
                    Ok(()) => written += 1,
                    Err(Error::Full) => break,
                    Err(error) => panic!("{error:?}"),
                }
            }
            for _ in 0..(dice >> 26) & 7 {
                match consumer.next(&mut into).unwrap() {
                    Some((tag, length)) => {
                        assert_eq!(tag, read);
                        assert_eq!(&into[..length], &bytes_of(read, (read as usize * 37) % (record_max(capacity) + 1))[..]);
                        read += 1;
                    }
                    None => break,
                }
            }
        }
    }

    #[test]
    fn a_record_too_long_to_read_into_is_skipped() {
        let memory = Memory::new(256);
        let (mut producer, mut consumer) = memory.pair(256);
        producer.push(1, &[&[1; 40]]).unwrap();
        producer.push(2, &[&[2; 4]]).unwrap();
        let mut into = [0u8; 8];
        assert_eq!(consumer.next(&mut into), Err(Error::TooLong));
        assert_eq!(consumer.next(&mut into), Ok(Some((2, 4))));
    }

    #[test]
    fn a_wrong_position_or_record_is_broken_not_followed() {
        let capacity = 256;
        let mut into = [0u8; 256];
        // The producer's position more than the ring ahead.
        let memory = Memory::new(capacity);
        let (_, mut consumer) = memory.pair(capacity);
        memory.word(HEAD).store(capacity as u32 + 8, Ordering::Release);
        assert_eq!(consumer.next(&mut into), Err(Error::Broken));
        // Not on a record's boundary.
        memory.word(HEAD).store(12, Ordering::Release);
        assert_eq!(consumer.next(&mut into), Err(Error::Broken));
        // A record longer than what was written.
        let memory = Memory::new(capacity);
        let (mut producer, mut consumer) = memory.pair(capacity);
        producer.push(1, &[&[0; 8]]).unwrap();
        unsafe { (memory.base.add(HEADER) as *mut u32).write(100) };
        assert_eq!(consumer.next(&mut into), Err(Error::Broken));
        // A wrap where the end is not.
        let memory = Memory::new(capacity);
        let (mut producer, mut consumer) = memory.pair(capacity);
        producer.push(1, &[&[0; 8]]).unwrap();
        unsafe { (memory.base.add(HEADER) as *mut u32).write(WRAP) };
        assert_eq!(consumer.next(&mut into), Err(Error::Broken));
        // The consumer's position ahead of what was written.
        let memory = Memory::new(capacity);
        let (mut producer, _) = memory.pair(capacity);
        memory.word(TAIL).store(64, Ordering::Release);
        assert_eq!(producer.push(1, &[&[0; 8]]), Err(Error::Broken));
    }

    #[test]
    fn the_doorbell_rings_once_a_sleep_and_not_when_awake() {
        let memory = Memory::new(256);
        let (mut producer, mut consumer) = memory.pair(256);
        producer.push(1, &[]).unwrap();
        assert!(!producer.wake_needed());
        // Something is there: no sleeping.
        assert!(!consumer.sleep());
        assert!(!producer.wake_needed());
        let mut into = [0u8; 8];
        consumer.next(&mut into).unwrap();
        assert!(consumer.sleep());
        producer.push(2, &[]).unwrap();
        assert!(producer.wake_needed());
        producer.push(3, &[]).unwrap();
        assert!(!producer.wake_needed());
        consumer.awake();
        assert!(!producer.wake_needed());
    }

    #[test]
    fn both_sides_name_the_one_sleep_word_a_futex_waits_on() {
        // K251's futex doorbell (round2-fixes-1: coverage): the word is
        // the ring's own ASLEEP, the same on both sides - 1 while the
        // consumer waits, 0 once the producer that rings has cleared it.
        let memory = Memory::new(256);
        let (mut producer, mut consumer) = memory.pair(256);
        assert!(core::ptr::eq(producer.asleep_word(), consumer.asleep_word()));
        assert!(core::ptr::eq(consumer.asleep_word(), memory.word(ASLEEP)));
        assert_eq!(consumer.asleep_word().load(Ordering::Acquire), 0);
        assert!(consumer.sleep());
        assert_eq!(producer.asleep_word().load(Ordering::Acquire), 1, "the waiter's futex value");
        producer.push(1, &[]).unwrap();
        assert!(producer.wake_needed());
        assert_eq!(consumer.asleep_word().load(Ordering::Acquire), 0, "cleared before the wake");
        let mut into = [0u8; 8];
        assert_eq!(consumer.next(&mut into), Ok(Some((1, 0))));
    }

    #[test]
    fn room_is_told_once_a_wait_and_only_when_waited_for() {
        let capacity = 256;
        let memory = Memory::new(capacity);
        let (mut producer, mut consumer) = memory.pair(capacity);
        let mut into = [0u8; 128];
        // Nobody waits: reading rings nothing.
        producer.push(0, &[&[0; 56]]).unwrap();
        consumer.next(&mut into).unwrap();
        assert!(!consumer.room_needed());
        for n in 0..4 {
            assert_eq!(producer.fits(56), Ok(true));
            producer.push(n, &[&bytes_of(n, 56)]).unwrap();
        }
        assert_eq!(producer.fits(1), Ok(false));
        assert_eq!(producer.fits(record_max(capacity) + 1), Err(Error::TooLong));
        assert_eq!(producer.push(9, &[&[0; 1]]), Err(Error::Full));
        // Full, and nothing read since: wait.
        assert!(producer.wait_room());
        // Reading rings, once.
        consumer.next(&mut into).unwrap();
        assert!(consumer.room_needed());
        consumer.next(&mut into).unwrap();
        assert!(!consumer.room_needed());
        // Room came between the full push and the wait: do not wait.
        producer.push(4, &[&[0; 56]]).unwrap();
        producer.push(5, &[&[0; 56]]).unwrap();
        assert_eq!(producer.push(6, &[&[0; 1]]), Err(Error::Full));
        consumer.next(&mut into).unwrap();
        assert!(!producer.wait_room());
        assert!(!consumer.room_needed());
        // The consumer's position impossible: fits says so.
        memory.word(TAIL).store(capacity as u32 * 4, Ordering::Release);
        assert_eq!(producer.fits(8), Err(Error::Broken));
        memory.word(TAIL).store(producer.head.wrapping_sub(12), Ordering::Release);
        assert_eq!(producer.fits(8), Err(Error::Broken));
    }

    #[test]
    fn room_is_told_once_half_the_ring_is_free() {
        let capacity = 256;
        let memory = Memory::new(capacity);
        let (mut producer, mut consumer) = memory.pair(capacity);
        let mut into = [0u8; 128];
        // Four records of 64 bytes fill it.
        for n in 0..4 {
            producer.push(n, &[&bytes_of(n, 56)]).unwrap();
        }
        assert_eq!(producer.push(9, &[&[0; 1]]), Err(Error::Full));
        assert!(producer.wait_room());
        // Three quarters held: not yet; the flag stays.
        assert_eq!(consumer.next(&mut into), Ok(Some((0, 56))));
        assert!(!consumer.room_needed_half());
        // Half held: told, once.
        assert_eq!(consumer.next(&mut into), Ok(Some((1, 56))));
        assert!(consumer.room_needed_half());
        assert_eq!(consumer.next(&mut into), Ok(Some((2, 56))));
        assert!(!consumer.room_needed_half());
        // Full again, waiting: the first read leaves three quarters,
        // the second half - told then, and not again on the way to empty.
        for n in 4..7 {
            producer.push(n, &[&bytes_of(n, 56)]).unwrap();
        }
        assert_eq!(producer.push(9, &[&[0; 1]]), Err(Error::Full));
        assert!(producer.wait_room());
        consumer.next(&mut into).unwrap();
        assert!(!consumer.room_needed_half());
        consumer.next(&mut into).unwrap();
        assert!(consumer.room_needed_half());
        for _ in 0..2 {
            consumer.next(&mut into).unwrap();
            assert!(!consumer.room_needed_half());
        }
        assert!(!consumer.pending());
        // A wait for a record of half the ring, three quarters held:
        // told by the read that leaves half, when it fits.
        for n in 7..10 {
            producer.push(n, &[&bytes_of(n, 56)]).unwrap();
        }
        assert_eq!(producer.push(9, &[&[0; record_max(256)]]), Err(Error::Full));
        assert!(producer.wait_room());
        consumer.next(&mut into).unwrap();
        assert!(consumer.room_needed_half());
        assert_eq!(producer.push(10, &[&[0; record_max(256)]]), Ok(()));
        // Nobody waits: nothing told, however empty.
        assert!(!consumer.room_needed_half());
        // A producer's position wrong (past the ring): held counts as
        // more than half, nothing told, the flag kept.
        memory.word(HEAD).store(consumer.tail.wrapping_add(capacity as u32 * 2), Ordering::Release);
        memory.word(WAITING).store(1, Ordering::Release);
        assert!(!consumer.room_needed_half());
        assert_eq!(memory.word(WAITING).load(Ordering::Relaxed), 1);
    }

    /// Both doorbells at once, as a stream's ring has them (K210): the
    /// producer waits for room whenever the ring is full, the consumer
    /// sleeps whenever it is empty - either doorbell lost would leave
    /// one side waiting for good.
    #[test]
    fn a_producer_waiting_for_room_is_never_left_waiting() {
        use std::sync::{mpsc, Arc};
        use std::time::Duration;
        const RECORDS: u32 = if cfg!(miri) { 1_000 } else { 100_000 };
        let capacity = 1024;
        let memory = Arc::new(Memory::new(capacity));
        let (mut producer, mut consumer) = memory.pair(capacity);
        let (data_bell, data_door) = mpsc::channel::<()>();
        let (room_bell, room_door) = mpsc::channel::<()>();
        let writer = std::thread::spawn({
            let _memory = Arc::clone(&memory);
            move || {
                let mut waits = 0u32;
                for n in 0..RECORDS {
                    let record = bytes_of(n, (n as usize * 29) % 400);
                    loop {
                        match producer.push(n, &[&record]) {
                            Ok(()) => break,
                            Err(Error::Full) => {
                                if producer.wait_room() {
                                    waits += 1;
                                    room_door.recv_timeout(Duration::from_secs(10)).expect("a room doorbell was lost");
                                }
                            }
                            Err(error) => panic!("{error:?}"),
                        }
                    }
                    if producer.wake_needed() {
                        data_bell.send(()).unwrap();
                    }
                }
                waits
            }
        });
        let mut into = [0u8; 512];
        let mut read = 0u32;
        while read < RECORDS {
            match consumer.next(&mut into).unwrap() {
                Some((tag, length)) => {
                    assert_eq!(tag, read);
                    assert_eq!(&into[..length], &bytes_of(read, (read as usize * 29) % 400)[..]);
                    read += 1;
                    // A send that finds the producer gone is not lost: a
                    // wait_room that took its flag back (TAIL had moved)
                    // still lets room_needed see it set, so the last
                    // doorbell can come after the producer's last push
                    // and its end, the door dropped with it. Seen once in
                    // stack-night-5's kernel64-test (SendError here);
                    // a lost doorbell still fails, by the producer's
                    // recv_timeout.
                    if consumer.room_needed() {
                        let _ = room_bell.send(());
                    }
                }
                None => {
                    if consumer.sleep() {
                        data_door.recv_timeout(Duration::from_secs(10)).expect("a data doorbell was lost");
                        consumer.awake();
                    }
                }
            }
        }
        let waits = writer.join().unwrap();
        assert!(waits > 0 || cfg!(miri), "the producer never waited: the test tested no room doorbell");
    }

    /// Two threads, as two programs: every record through, in order,
    /// and the consumer sleeping whenever it catches up - a doorbell
    /// lost would leave it asleep for good (the wait gives up and fails).
    #[test]
    fn two_sides_at_once_lose_nothing_and_no_doorbell() {
        use std::sync::{mpsc, Arc};
        use std::time::Duration;
        const RECORDS: u32 = if cfg!(miri) { 2_000 } else { 200_000 };
        let capacity = 4096;
        let memory = Arc::new(Memory::new(capacity));
        let (mut producer, mut consumer) = memory.pair(capacity);
        let (bell, doorbell) = mpsc::channel::<()>();
        let writer = std::thread::spawn({
            let _memory = Arc::clone(&memory);
            move || {
                for n in 0..RECORDS {
                    let length = (n as usize * 13) % 300;
                    let record = bytes_of(n, length);
                    loop {
                        match producer.push(n, &[&record]) {
                            Ok(()) => break,
                            Err(Error::Full) => std::thread::yield_now(),
                            Err(error) => panic!("{error:?}"),
                        }
                    }
                    if producer.wake_needed() {
                        bell.send(()).unwrap();
                    }
                }
            }
        });
        let mut into = [0u8; 512];
        let (mut read, mut sleeps) = (0u32, 0u32);
        while read < RECORDS {
            match consumer.next(&mut into).unwrap() {
                Some((tag, length)) => {
                    assert_eq!(tag, read);
                    assert_eq!(&into[..length], &bytes_of(read, (read as usize * 13) % 300)[..]);
                    read += 1;
                }
                None => {
                    if consumer.sleep() {
                        sleeps += 1;
                        doorbell.recv_timeout(Duration::from_secs(10)).expect("a doorbell was lost");
                        consumer.awake();
                    }
                }
            }
        }
        writer.join().unwrap();
        assert!(sleeps > 0, "the consumer never caught up: the test tested no doorbell");
    }
}
