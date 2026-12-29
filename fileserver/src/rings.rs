//! Rings for files (K251 step 3, k251-rings-1): a client's requests and
//! their answers through memory it shares with the file service, so that
//! many requests cost one wake-up each way instead of a system call to
//! send each and one to receive each answer.
//!
//! How a ring is had: the client asks RING, in place (protocol::HERE), on
//! a channel of its own - an open directory or file, its private root
//! (open::TWIN) - bringing one handle, the service's end of a new
//! channel, the doorbell. The service makes the memory (`MEMORY` bytes:
//! two `ring` rings, `REQUESTS` from the client and `ANSWERS` to it) and
//! answers with it. Nothing else is granted: every request in the ring
//! is served as the same request asked in place on that channel would
//! be - its directory, its rights, its user's view - and only the
//! requests `takes` names (no handles travel through a ring). The ring
//! goes when the channel it was asked on closes, or the doorbell does.
//!
//! The records: a request's tag is the client's own number for it, its
//! bytes the request as it would be sent (`Request::encode`, without
//! HERE); an answer's tag is its request's, its bytes the answer as it
//! would come (a status, then what the request says).
//!
//! The wake-ups: a client that has written requests rings only if the
//! service said it sleeps (`ring`'s `asleep`) - a one-byte message on the
//! doorbell, the one thing the service's port can wait for. The service,
//! having written answers, wakes a client that said it sleeps with a
//! shared futex on the answer ring's `asleep` word (FUTEX_WAKE_SHARED,
//! K211): no message made, queued or copied. While both are busy neither
//! makes a system call for the other at all.
//!
//! What a client cannot do to the service (the microkernel's goal: a
//! service never trusts its clients):
//!   - make it read or write outside the memory: `ring` checks every
//!     position and record of the other side's, and a ring found wrong is
//!     given up (`Broken`), its client's requests no longer served;
//!   - keep it waiting: the service never waits on a ring. It takes at
//!     most `TAKE_MAX` requests a turn, and none while `OWED_MAX` answers
//!     are owed (taken, not yet in the answer ring) - so a client that
//!     never reads its answers holds at most `OWED_MAX` answers of the
//!     service's memory, and is simply not served until it reads;
//!   - make it serve more than its channel allows: the requests are the
//!     channel's own, judged as on the channel (`commits`).

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use crate::protocol::{self, Request, Status, MESSAGE_MAX};

/// The request ring's data: requests of a message's length each fit
/// (`ring::record_max` is half of it).
pub const REQUESTS: usize = 64 << 10;
/// The answer ring's data.
pub const ANSWERS: usize = 64 << 10;
/// Where each ring starts in the memory (each 64-aligned: `ring::HEADER`
/// is 192 bytes).
pub const REQUESTS_AT: usize = 0;
pub const ANSWERS_AT: usize = ring::size(REQUESTS);
/// The memory a ring takes, in whole pages.
pub const MEMORY: usize = (ANSWERS_AT + ring::size(ANSWERS) + 4095) & !4095;
/// Most requests taken from one ring in one turn of the service's loop:
/// one busy client does not keep the others waiting.
pub const TAKE_MAX: usize = 16;
/// Most answers one ring may be owed - taken and not yet in its answer
/// ring - before the service takes no more from it.
pub const OWED_MAX: usize = TAKE_MAX;
/// Most rings one service keeps at once, for all its clients together,
/// and one an open node (`admit`): the service pays for their memory
/// (MEMORY each) and holds up to OWED_MAX answers of each (a message's
/// length at most) - 8 x (132 KiB + 16 x 16 KiB), about 3.1 MiB at
/// worst (review of k251-rings-1: 16 rings and 32 owed were 10 MiB).
pub const RINGS_MAX: usize = 8;
/// Most requests a client keeps in a ring at once: two turns' worth, so
/// that the next turn's are there while the service answers a turn.
pub const IN_FLIGHT_MAX: usize = 2 * TAKE_MAX;

/// Whether request `op` may come through a ring: the path requests a
/// private root answers in place (files.rs `private_root_takes`) that
/// carry no handle and are answered without one. Not OPEN, MAP,
/// READ_INTO, READ_INTO_AT or WRITE_FROM (their handles); not locks,
/// watches, streams, the admin requests, STALL or CRASH.
pub fn takes(op: u8) -> bool {
    matches!(
        op,
        protocol::LIST
            | protocol::READ
            | protocol::WRITE
            | protocol::TRUNCATE
            | protocol::REMOVE
            | protocol::STAT
            | protocol::MKDIR
            | protocol::RENAME
            | protocol::TOUCH
            | protocol::CHMOD
            | protocol::CHOWN
            | protocol::UTIMES
            | protocol::SYMLINK
            | protocol::READLINK
            | protocol::LINK
            | protocol::ATTRS
            | protocol::ATTR_READ
            | protocol::ATTR_WRITE
            | protocol::ATTR_REMOVE
            | protocol::WRITE_WHOLE
    )
}

/// What the ring's request `message` asks of what is held - as the same
/// request in place on the ring's channel (an open node's) is judged
/// (`writeback::judge`, write-batch-1): a plain write waits with the
/// others, fsync's STAT and every other change commit first, a read asks
/// nothing.
pub fn judge(message: &[u8]) -> crate::writeback::Commit {
    crate::writeback::judge(message)
}

/// `writeback::judge_logged`, for a ring's request (fs-meta-1).
pub fn judge_logged(message: &[u8], logged: bool) -> crate::writeback::Commit {
    crate::writeback::judge_logged(message, logged)
}

/// What a request taken from a ring is: one to serve, or one answered
/// at once with a refusal (not a request the ring takes).
#[derive(Debug, PartialEq, Eq)]
pub enum Taken {
    /// Serve the request's `length` bytes, at the start of the buffer.
    Serve { tag: u32, length: usize },
    /// Answered BadRequest already (owed, as any).
    Refused { tag: u32 },
}

/// The client gave up its ring, or broke it: the service lets it go.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Broken;

/// The service's side of one ring: it reads requests and writes answers.
pub struct Served {
    requests: ring::Consumer,
    answers: ring::Producer,
    /// Answers that found no room in the answer ring, in order: written
    /// before any newer one.
    backlog: VecDeque<(u32, Vec<u8>)>,
    /// Requests taken whose answers are not yet in the answer ring
    /// (backlog included).
    owed: usize,
}

// SAFETY: the ends of the rings are Send; the memory is the service's
// mapping, kept as long as this is.
unsafe impl Send for Served {}

impl Served {
    /// The service's side of the rings in the `MEMORY` bytes at `base`.
    ///
    /// # Safety
    /// `base` is 64-aligned, the start of MEMORY bytes, zeroed when
    /// made, mapped writable while this is used; the one other user of
    /// them is the client's `Client`.
    pub unsafe fn new(base: *mut u8) -> Option<Served> {
        // SAFETY: the caller's contract; each ring inside MEMORY.
        let (requests, answers) = unsafe { (ring::Consumer::new(base.add(REQUESTS_AT), REQUESTS)?, ring::Producer::new(base.add(ANSWERS_AT), ANSWERS)?) };
        // Asleep from the start: the service looks at a ring only when
        // rung, so the client's first request must ring (a new ring is
        // empty: this says so, and is true).
        let served = Served { requests, answers, backlog: VecDeque::new(), owed: 0 };
        served.requests.sleep();
        Some(served)
    }

    /// Whether another request may be taken now: fewer than OWED_MAX
    /// owed, and none waiting for room in the answer ring.
    pub fn may_take(&self) -> bool {
        self.owed < OWED_MAX && self.backlog.is_empty()
    }

    /// The next request, copied to the start of `into`, if one may be
    /// taken and one is there. One that is too long, or not a request a
    /// ring takes, is answered BadRequest by the caller - its tag is
    /// known; one too long to be read at all has none, and is skipped
    /// (only a client that broke its own protocol sends one).
    pub fn take(&mut self, into: &mut [u8; MESSAGE_MAX]) -> Result<Option<Taken>, Broken> {
        loop {
            if !self.may_take() {
                return Ok(None);
            }
            match self.requests.next(into) {
                Ok(None) => return Ok(None),
                Ok(Some((tag, length))) => {
                    self.owed += 1;
                    let fine = length > 0 && takes(into[0]) && Request::decode(&into[..length]).is_some();
                    return Ok(Some(if fine { Taken::Serve { tag, length } } else { Taken::Refused { tag } }));
                }
                Err(ring::Error::TooLong) => continue,
                Err(_) => return Err(Broken),
            }
        }
    }

    /// The answer to request `tag`: into the answer ring, or after the
    /// answers waiting for room there. True if the client must be woken
    /// (it said it sleeps).
    pub fn answer(&mut self, tag: u32, bytes: &[u8]) -> Result<bool, Broken> {
        // (Still owed while it waits in the backlog.)
        self.backlog.push_back((tag, bytes.to_vec()));
        self.flush()
    }

    /// The answers waiting for room, written while there is room. True if
    /// the client must be woken. Room that does not come is the client's
    /// affair: when it reads, it rings (the doorbell), and this is asked
    /// again.
    pub fn flush(&mut self) -> Result<bool, Broken> {
        let mut wrote = false;
        while let Some((tag, bytes)) = self.backlog.front() {
            match self.answers.push(*tag, &[bytes]) {
                Ok(()) => {
                    self.backlog.pop_front();
                    self.owed = self.owed.saturating_sub(1);
                    wrote = true;
                }
                Err(ring::Error::Full) => {
                    // Told when it reads: it rings.
                    if self.answers.wait_room() {
                        break;
                    }
                }
                Err(_) => return Err(Broken),
            }
        }
        Ok(wrote && self.answers.wake_needed())
    }

    /// Answers owed (taken, not yet written).
    pub fn owed(&self) -> usize {
        self.owed
    }

    /// Done with what could be taken now: says it sleeps, then looks once
    /// more. True: nothing more - the client rings for the next request.
    /// False: more came (or may be taken once answers are written: never
    /// asleep while it may not take), serve again.
    pub fn sleep(&self) -> bool {
        if !self.may_take() {
            // Not asleep: what it waits for is room, told by the doorbell.
            self.requests.awake();
            return true;
        }
        self.requests.sleep()
    }

    /// Whether a request is waiting that may be taken now.
    pub fn ready(&self) -> bool {
        self.may_take() && self.requests.pending()
    }

    /// After a turn, or after answers were written: whether to serve the
    /// ring again without a doorbell (true), or leave it asleep - its
    /// client rings for its next request - or waiting for answers to be
    /// written (false). Never awake and not ready at once: a client
    /// rings only a service that said it sleeps, and a ring left so
    /// would never be looked at again.
    pub fn after_turn(&self) -> bool {
        self.ready() || !self.sleep()
    }

    /// The word to wake the client on, after `answer` or `flush` said to:
    /// the answer ring's `asleep`.
    pub fn wake_word(&self) -> &core::sync::atomic::AtomicU32 {
        self.answers.asleep_word()
    }
}

/// Why a client's ring cannot be used for a request now.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Refused {
    /// IN_FLIGHT_MAX requests in the ring, or no room: take an answer
    /// first.
    Full,
    /// Not a request a ring takes, or longer than a message.
    NotTaken,
    /// The service broke the ring (or it is gone).
    Broken,
}

/// The client's side of one ring: it writes requests and reads answers.
pub struct Client {
    requests: ring::Producer,
    answers: ring::Consumer,
    next: u32,
    in_flight: usize,
}

// SAFETY: as Served's.
unsafe impl Send for Client {}

impl Client {
    /// The client's side of the rings in the MEMORY bytes at `base`.
    ///
    /// # Safety
    /// As `Served::new`'s, with the service's `Served` the other user.
    pub unsafe fn new(base: *mut u8) -> Option<Client> {
        // SAFETY: the caller's contract.
        let (requests, answers) = unsafe { (ring::Producer::new(base.add(REQUESTS_AT), REQUESTS)?, ring::Consumer::new(base.add(ANSWERS_AT), ANSWERS)?) };
        Some(Client { requests, answers, next: 0, in_flight: 0 })
    }

    /// The request `message` (encoded, not marked HERE) put in the ring:
    /// its tag, and whether the service must be rung (it sleeps).
    pub fn submit(&mut self, message: &[u8]) -> Result<(u32, bool), Refused> {
        if message.is_empty() || message.len() > MESSAGE_MAX || !takes(message[0]) {
            return Err(Refused::NotTaken);
        }
        if self.in_flight >= IN_FLIGHT_MAX {
            return Err(Refused::Full);
        }
        let tag = self.next;
        match self.requests.push(tag, &[message]) {
            Ok(()) => {}
            Err(ring::Error::Full) => return Err(Refused::Full),
            Err(ring::Error::TooLong) => return Err(Refused::NotTaken),
            Err(ring::Error::Broken) => return Err(Refused::Broken),
        }
        self.next = self.next.wrapping_add(1);
        self.in_flight += 1;
        Ok((tag, self.requests.wake_needed()))
    }

    /// The next answer, copied to the start of `into`: its tag and length,
    /// and whether the service must be rung (it waits for room to write
    /// more). None if none has come.
    pub fn answer(&mut self, into: &mut [u8; MESSAGE_MAX]) -> Result<Option<(u32, usize, bool)>, Refused> {
        match self.answers.next(into) {
            Ok(None) => Ok(None),
            Ok(Some((tag, length))) => {
                self.in_flight = self.in_flight.saturating_sub(1);
                Ok(Some((tag, length, self.answers.room_needed())))
            }
            Err(_) => Err(Refused::Broken),
        }
    }

    /// Requests in the ring without their answer read.
    pub fn in_flight(&self) -> usize {
        self.in_flight
    }

    /// Before waiting for an answer: says so, then looks once more. True:
    /// wait on `sleep_word` for 1 (the service clears it, then wakes it).
    pub fn sleep(&self) -> bool {
        self.answers.sleep()
    }

    /// Done waiting.
    pub fn awake(&self) {
        self.answers.awake()
    }

    /// The word a waiting client sleeps on.
    pub fn sleep_word(&self) -> &core::sync::atomic::AtomicU32 {
        self.answers.asleep_word()
    }
}

/// The answer a refused ring request gets.
pub const REFUSED: [u8; 1] = [Status::BadRequest as u8];

/// Most doorbell bytes taken in one turn of a ring (review of
/// k251-rings-1): a client that keeps ringing cannot keep the service
/// draining. What is left is heard again at once - the doorbell is bound
/// again after the turn, and a channel with a message posts at its bind.
pub const DRAIN_MAX: usize = 64;

/// One look at a doorbell.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Rang {
    /// A byte, taken.
    Byte,
    /// Nothing there.
    Empty,
    /// Closed, or something that is not a doorbell's byte: the ring goes.
    Gone,
}

/// The doorbell's bytes taken by `take`, at most DRAIN_MAX: how many, or
/// Broken if it is gone.
pub fn drain(mut take: impl FnMut() -> Rang) -> Result<usize, Broken> {
    for taken in 0..DRAIN_MAX {
        match take() {
            Rang::Byte => {}
            Rang::Empty => return Ok(taken),
            Rang::Gone => return Err(Broken),
        }
    }
    Ok(DRAIN_MAX)
}

/// Whether a ring may be made for open node `node`, the service keeping
/// rings for `nodes`: at most one a node, and RINGS_MAX in all (Busy).
pub fn admit(nodes: impl IntoIterator<Item = u64>, node: u64) -> Result<(), Status> {
    let mut count = 0;
    for kept in nodes {
        if kept == node {
            return Err(Status::Busy);
        }
        count += 1;
    }
    if count >= RINGS_MAX {
        return Err(Status::Busy);
    }
    Ok(())
}

/// Port events served, while a ring waited, for each turn a ready ring
/// gets before the port is looked at again (review of k251-rings-1: a
/// ring served only when the port had nothing could wait for ever while
/// other clients kept it busy).
pub const EVENTS_PER_RING: usize = 4;

/// What the file service's loop does at its top, before the port
/// (`Turns::before`).
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Before {
    /// Run the timed duties due - the commit of files made held back,
    /// the block cache's look - now, whatever the port has.
    pub duties: bool,
    /// Serve a ready ring, not the port.
    pub ring: bool,
}

/// Whose turn it is, between the port and the rings that are ready.
#[derive(Default)]
pub struct Turns {
    /// The ring after the one served last: ready rings are served round.
    next: usize,
    /// Port events served since a ring was, while one was ready.
    events: usize,
}

impl Turns {
    pub const fn new() -> Turns {
        Turns { next: 0, events: 0 }
    }

    /// A port event served while a ring was ready.
    pub fn event(&mut self) {
        self.events += 1;
    }

    /// Whether to serve a ready ring now, before the port: once
    /// EVENTS_PER_RING port events went first.
    pub fn ring_first(&self, any_ready: bool) -> bool {
        any_ready && self.events >= EVENTS_PER_RING
    }

    /// What the loop does before it looks at the port: the timed duties
    /// due, and whether a ready ring goes first.
    pub fn before(&self, any_ready: bool, duties_due: bool) -> Before {
        // The duties run at the top of the loop when due, not only when
        // the port's wait gives up empty - which a busy port never does
        // (the second review: a commit held back for ever, and with
        // rings held back behind it).
        Before { duties: duties_due, ring: self.ring_first(any_ready) }
    }

    /// The next ready ring of `ready`, round from the one after the last
    /// served; None if none is.
    pub fn pick(&mut self, ready: &[bool]) -> Option<usize> {
        let count = ready.len();
        let at = (0..count).map(|k| (self.next + k) % count).find(|&i| ready[i])?;
        self.next = at + 1;
        self.events = 0;
        Some(at)
    }
}

/// A client's doorbell owed (bug 3 of k251-rings-1): a request that found
/// the service asleep is rung for when the client is about to wait, or
/// once BELL_AFTER requests wait - never lost if a ring of it fails.
#[derive(Default)]
pub struct Bell {
    owed: bool,
    unrung: usize,
}

/// Requests a sleeping service is left to sleep through before it is
/// rung anyway: a turn's worth.
pub const BELL_AFTER: usize = TAKE_MAX;

impl Bell {
    /// A request submitted (`wake_needed`: the service said it sleeps):
    /// whether to ring now.
    pub fn submitted(&mut self, wake_needed: bool) -> bool {
        self.owed |= wake_needed;
        if self.owed {
            self.unrung += 1;
        }
        self.owed && self.unrung >= BELL_AFTER
    }

    /// A ring owed now, whatever the requests: the service waits for
    /// room an answer read made.
    pub fn owe(&mut self) {
        self.owed = true;
    }

    /// Whether a ring is owed (before a wait, or a flush).
    pub fn due(&self) -> bool {
        self.owed
    }

    /// Rung: `sent` if the doorbell took the byte (or was full of them -
    /// it rings anyway). Not sent: still owed, rung at the next chance.
    pub fn rung(&mut self, sent: bool) {
        if sent {
            self.owed = false;
            self.unrung = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::alloc::{alloc_zeroed, dealloc, Layout};

    struct Memory(*mut u8, Layout);
    impl Memory {
        fn new() -> Memory {
            let layout = Layout::from_size_align(MEMORY, 4096).unwrap();
            Memory(unsafe { alloc_zeroed(layout) }, layout)
        }
        fn pair(&self) -> (Client, Served) {
            unsafe { (Client::new(self.0).unwrap(), Served::new(self.0).unwrap()) }
        }
        fn word(&self, at: usize) -> &core::sync::atomic::AtomicU32 {
            unsafe { &*(self.0.add(at) as *const core::sync::atomic::AtomicU32) }
        }
    }
    impl Drop for Memory {
        fn drop(&mut self) {
            unsafe { dealloc(self.0, self.1) }
        }
    }

    fn stat(name: &str) -> Vec<u8> {
        let mut out = [0u8; MESSAGE_MAX];
        let n = Request::new(protocol::STAT, name, 0).encode(&mut out).unwrap();
        out[..n].to_vec()
    }

    #[test]
    fn the_memory_holds_both_rings_on_their_own_lines() {
        assert_eq!(REQUESTS_AT % 64, 0);
        assert_eq!(ANSWERS_AT % 64, 0);
        assert!(ANSWERS_AT + ring::size(ANSWERS) <= MEMORY);
        assert_eq!(MEMORY % 4096, 0);
        // A request or an answer of a whole message fits its ring.
        assert!(ring::record_max(REQUESTS) >= MESSAGE_MAX);
        assert!(ring::record_max(ANSWERS) >= MESSAGE_MAX);
    }

    #[test]
    fn requests_and_answers_go_round_both_rings_many_times_in_order() {
        let memory = Memory::new();
        let (mut client, mut served) = memory.pair();
        let mut buffer = [0u8; MESSAGE_MAX];
        let mut expected = 0u32;
        let mut answered = 0u32;
        // Far past 2^16 positions' worth of bytes: every wrap of both.
        for round in 0..3000u32 {
            let count = 1 + round as usize % IN_FLIGHT_MAX;
            let mut tags = Vec::new();
            for n in 0..count {
                let name = std::format!("dir/f{}", (round as usize * 31 + n) % 997);
                match client.submit(&stat(&name)) {
                    Ok((tag, _)) => tags.push((tag, name)),
                    Err(Refused::Full) => break,
                    Err(other) => panic!("{other:?}"),
                }
            }
            assert_eq!(client.in_flight(), tags.len());
            // In turns of at most OWED_MAX, until every one is answered.
            while client.in_flight() > 0 {
                let mut taken = Vec::new();
                while let Some(t) = served.take(&mut buffer).unwrap() {
                    let Taken::Serve { tag, length } = t else { panic!("refused") };
                    let request = Request::decode(&buffer[..length]).unwrap();
                    assert_eq!(request.op, protocol::STAT);
                    taken.push((tag, std::string::String::from(request.name)));
                }
                assert_eq!(taken.len(), client.in_flight().min(OWED_MAX));
                for (tag, name) in &taken {
                    let mut reply = std::vec![Status::Ok as u8];
                    reply.extend_from_slice(name.as_bytes());
                    served.answer(*tag, &reply).unwrap();
                }
                while let Some((tag, length, _)) = client.answer(&mut buffer).unwrap() {
                    assert_eq!(tag, expected, "answers in order");
                    let name = &tags.iter().find(|(t, _)| *t == tag).unwrap().1;
                    assert_eq!(&buffer[1..length], name.as_bytes());
                    expected = expected.wrapping_add(1);
                    answered += 1;
                }
            }
        }
        assert!(answered > 40_000);
    }

    #[test]
    fn a_client_keeps_at_most_in_flight_max_requests() {
        let memory = Memory::new();
        let (mut client, mut served) = memory.pair();
        let mut buffer = [0u8; MESSAGE_MAX];
        for n in 0..IN_FLIGHT_MAX {
            client.submit(&stat("a")).unwrap();
            assert_eq!(client.in_flight(), n + 1);
        }
        assert_eq!(client.submit(&stat("a")), Err(Refused::Full));
        let Some(Taken::Serve { tag, .. }) = served.take(&mut buffer).unwrap() else { panic!() };
        served.answer(tag, &[0]).unwrap();
        assert_eq!(client.submit(&stat("a")), Err(Refused::Full), "an answer not yet read");
        client.answer(&mut buffer).unwrap().unwrap();
        assert_eq!(client.in_flight(), IN_FLIGHT_MAX - 1);
        assert!(client.submit(&stat("a")).is_ok());
    }

    #[test]
    fn a_ring_emptied_by_a_whole_turn_is_asleep_for_the_next_request() {
        let memory = Memory::new();
        let (mut client, mut served) = memory.pair();
        let mut buffer = [0u8; MESSAGE_MAX];
        // Exactly a turn's requests: the first rings, the rest do not.
        for n in 0..TAKE_MAX {
            assert_eq!(client.submit(&stat("a")).unwrap().1, n == 0);
        }
        let mut tags = Vec::new();
        while tags.len() < TAKE_MAX {
            let Some(Taken::Serve { tag, .. }) = served.take(&mut buffer).unwrap() else { panic!() };
            tags.push(tag);
        }
        // All taken in one turn: nothing more, so asleep - the next
        // request rings.
        assert!(!served.after_turn());
        for tag in tags {
            served.answer(tag, &[0]).unwrap();
        }
        while client.answer(&mut buffer).unwrap().is_some() {}
        assert!(!served.after_turn());
        assert_eq!(client.submit(&stat("b")).unwrap().1, true, "a request after an emptying turn rings");
        // Owed answers holding the ring: not asleep while it may not
        // take, and once they are written it looks again.
        let memory = Memory::new();
        let (mut client, mut served) = memory.pair();
        for _ in 0..IN_FLIGHT_MAX {
            client.submit(&stat("a")).unwrap();
        }
        let mut tags = Vec::new();
        while let Some(Taken::Serve { tag, .. }) = served.take(&mut buffer).unwrap() {
            tags.push(tag);
        }
        assert_eq!(tags.len(), OWED_MAX);
        assert!(!served.after_turn());
        for tag in tags {
            served.answer(tag, &[0]).unwrap();
        }
        while client.answer(&mut buffer).unwrap().is_some() {}
        // The answers written, the next turn's requests are there: ready.
        assert!(served.after_turn());
        let mut tags = Vec::new();
        while let Some(Taken::Serve { tag, .. }) = served.take(&mut buffer).unwrap() {
            tags.push(tag);
        }
        assert_eq!(tags.len(), IN_FLIGHT_MAX - OWED_MAX);
        for tag in tags {
            served.answer(tag, &[0]).unwrap();
        }
        while client.answer(&mut buffer).unwrap().is_some() {}
        assert!(!served.after_turn());
        assert_eq!(client.submit(&stat("b")).unwrap().1, true, "a request after answers were written rings");
    }

    #[test]
    fn a_busy_port_does_not_starve_a_ready_ring() {
        // The port always has an event (other clients busy); the ring is
        // always ready (its client keeps it full).
        let mut turns = Turns::new();
        let (mut rings, mut events) = (0, 0);
        for _ in 0..1000 {
            if turns.ring_first(true) {
                assert_eq!(turns.pick(&[true]), Some(0));
                rings += 1;
            } else {
                turns.event();
                events += 1;
            }
        }
        assert!(rings >= 1000 / (EVENTS_PER_RING + 1) - 1, "{rings} ring turns against {events} port events");
        assert!(events >= 1000 * EVENTS_PER_RING / (EVENTS_PER_RING + 1) - 1, "the port still served");
        // Nothing ready: the port only.
        assert!(!Turns { next: 0, events: 100 }.ring_first(false));
    }

    #[test]
    fn ready_rings_take_turns() {
        let mut turns = Turns::new();
        let mut served = [0usize; 3];
        for _ in 0..30 {
            served[turns.pick(&[true, true, true]).unwrap()] += 1;
        }
        assert_eq!(served, [10, 10, 10]);
        // Only the ready ones, still in turn; after one goes (a smaller
        // list), still one of those there.
        let picks: Vec<_> = (0..4).map(|_| turns.pick(&[false, true, false, true]).unwrap()).collect();
        assert!(picks.windows(2).all(|w| w[0] != w[1]), "{picks:?}");
        assert!(turns.pick(&[true]).is_some());
        assert_eq!(turns.pick(&[false, false]), None);
    }

    #[test]
    fn a_duty_that_stays_due_starves_neither_itself_nor_the_rings() {
        // The second review of k251-rings-1: files made wait for their
        // commit (due at tick 10), a ring is always ready, and other
        // clients keep the port busy with reads - each a group that
        // takes the early answer and leaves the commit waiting. The
        // port's wait never gives up empty, so the duties must run at the
        // top of the loop, and a duty due must not hold back the ring.
        const DUE: u64 = 10;
        let mut turns = Turns::new();
        let mut deferred = Some(DUE);
        let (mut committed, mut rings) = (None, 0);
        for now in 0..500u64 {
            let before = turns.before(true, deferred.is_some_and(|when| now >= when));
            if before.duties && deferred.is_some_and(|when| now >= when) {
                deferred = None;
                committed = Some(now);
            }
            if before.ring {
                turns.pick(&[true]).unwrap();
                rings += 1;
            } else {
                turns.event();
            }
        }
        assert_eq!(committed, Some(DUE), "the commit at its time");
        assert!(rings >= 500 / (EVENTS_PER_RING as u64 + 1) - 1, "{rings} ring turns in 500");
        // A duty that stays due - a look whose next time has passed again
        // by the time it is done, on a slow machine - still lets rings in.
        let mut turns = Turns::new();
        let rings = (0..500)
            .filter(|_| {
                let before = turns.before(true, true);
                assert!(before.duties);
                if before.ring {
                    turns.pick(&[true]).unwrap();
                } else {
                    turns.event();
                }
                before.ring
            })
            .count();
        assert!(rings >= 500 / (EVENTS_PER_RING + 1) - 1, "{rings} ring turns in 500 with a duty always due");
        // Nothing due: no duties; nothing ready: the port.
        assert!(!Turns::new().before(true, false).duties);
        assert!(!Turns { next: 0, events: 100 }.before(false, true).ring);
    }

    #[test]
    fn an_endless_doorbell_is_drained_a_bounded_amount() {
        let mut looked = 0;
        let drained = drain(|| {
            looked += 1;
            assert!(looked <= 10 * DRAIN_MAX, "still draining");
            Rang::Byte
        });
        assert_eq!(drained, Ok(DRAIN_MAX));
        let mut left = 3;
        assert_eq!(
            drain(|| {
                left -= 1;
                if left >= 0 { Rang::Byte } else { Rang::Empty }
            }),
            Ok(3)
        );
        assert_eq!(drain(|| Rang::Gone), Err(Broken));
    }

    #[test]
    fn one_ring_a_node_and_rings_max_in_all() {
        assert_eq!(admit([], 5), Ok(()));
        assert_eq!(admit([4, 6], 5), Ok(()));
        assert_eq!(admit([4, 5], 5), Err(Status::Busy), "a second ring on one node");
        let full: Vec<u64> = (100..100 + RINGS_MAX as u64).collect();
        assert_eq!(admit(full, 5), Err(Status::Busy));
    }

    #[test]
    fn a_bell_that_could_not_be_rung_stays_owed() {
        let mut bell = Bell::default();
        assert!(!bell.submitted(false));
        assert!(!bell.due());
        assert!(!bell.submitted(true), "owed, not yet rung");
        assert!(bell.due());
        bell.rung(false);
        assert!(bell.due(), "a failed ring is still owed");
        bell.rung(true);
        assert!(!bell.due());
        // Rung once a turn's requests wait.
        let rings: Vec<bool> = (0..BELL_AFTER).map(|n| bell.submitted(n == 0)).collect();
        assert_eq!(rings.iter().filter(|&&r| r).count(), 1);
        assert!(rings[BELL_AFTER - 1]);
    }

    #[test]
    fn the_tags_wrap_round_u32() {
        let memory = Memory::new();
        let (mut client, mut served) = memory.pair();
        client.next = u32::MAX - 1;
        let mut buffer = [0u8; MESSAGE_MAX];
        for want in [u32::MAX - 1, u32::MAX, 0, 1] {
            let (tag, _) = client.submit(&stat("a")).unwrap();
            assert_eq!(tag, want);
            let Some(Taken::Serve { tag, .. }) = served.take(&mut buffer).unwrap() else { panic!() };
            served.answer(tag, &[0]).unwrap();
            assert_eq!(client.answer(&mut buffer).unwrap().map(|(t, _, _)| t), Some(want));
        }
    }

    #[test]
    fn only_the_requests_a_ring_takes_are_served() {
        let memory = Memory::new();
        let (_, mut served) = memory.pair();
        let mut producer = unsafe { ring::Producer::new(memory.0.add(REQUESTS_AT), REQUESTS).unwrap() };
        let mut out = [0u8; MESSAGE_MAX];
        let mut buffer = [0u8; MESSAGE_MAX];
        for (op, served_as) in [(protocol::OPEN, false), (protocol::MAP, false), (protocol::READ_INTO, false), (protocol::LOCK, false), (protocol::CRASH, false), (protocol::STALL, false), (protocol::DROP_CACHE, false), (protocol::USER_KEY, false), (protocol::STAT | protocol::HERE, false), (protocol::READ, true), (protocol::WRITE, true)] {
            let n = Request::new(op, "x", 0).encode(&mut out).unwrap();
            producer.push(7, &[&out[..n]]).unwrap();
            let taken = served.take(&mut buffer).unwrap().unwrap();
            assert_eq!(matches!(taken, Taken::Serve { .. }), served_as, "op {op}");
            served.answer(7, &REFUSED).unwrap();
        }
        // Not a request at all, or an empty record.
        for junk in [&b""[..], &[protocol::STAT, 9, 0, b'a'][..], &[1u8, 2, 3][..]] {
            producer.push(8, &[junk]).unwrap();
            assert_eq!(served.take(&mut buffer).unwrap(), Some(Taken::Refused { tag: 8 }));
            served.answer(8, &REFUSED).unwrap();
        }
        // And the client's own side refuses them before they go.
        let memory = Memory::new();
        let (mut client, _) = memory.pair();
        let n = Request::new(protocol::OPEN, "x", 0).encode(&mut out).unwrap();
        assert_eq!(client.submit(&out[..n]), Err(Refused::NotTaken));
        assert_eq!(client.submit(&[]), Err(Refused::NotTaken));
    }

    #[test]
    fn a_hostile_clients_positions_are_broken_not_followed() {
        // The request ring's head moved past its capacity, or to a place
        // no record ends: the service gives the ring up.
        for head in [(REQUESTS + 8) as u32, 4, u32::MAX - 7, 0x8000_0000] {
            let memory = Memory::new();
            let (_, mut served) = memory.pair();
            memory.word(REQUESTS_AT).store(head, core::sync::atomic::Ordering::Release);
            let mut buffer = [0u8; MESSAGE_MAX];
            assert_eq!(served.take(&mut buffer), Err(Broken), "head {head:#x}");
        }
        // A record that says it is longer than what was written, or runs
        // past the end.
        let memory = Memory::new();
        let (_, mut served) = memory.pair();
        unsafe {
            let data = memory.0.add(REQUESTS_AT + ring::HEADER);
            core::ptr::write(data as *mut u32, 100);
        }
        memory.word(REQUESTS_AT).store(16, core::sync::atomic::Ordering::Release);
        let mut buffer = [0u8; MESSAGE_MAX];
        assert_eq!(served.take(&mut buffer), Err(Broken));
        // The answer ring's tail moved by the client to where the
        // service never wrote: the next answer finds it broken.
        let memory = Memory::new();
        let (mut client, mut served) = memory.pair();
        client.submit(&stat("a")).unwrap();
        let Some(Taken::Serve { tag, .. }) = served.take(&mut buffer).unwrap() else { panic!() };
        memory.word(ANSWERS_AT + 64).store(4096, core::sync::atomic::Ordering::Release);
        assert_eq!(served.answer(tag, &[0]), Err(Broken));
    }

    #[test]
    fn a_client_that_never_reads_holds_at_most_owed_max_answers() {
        let memory = Memory::new();
        let (_, mut served) = memory.pair();
        let mut producer = unsafe { ring::Producer::new(memory.0.add(REQUESTS_AT), REQUESTS).unwrap() };
        let mut buffer = [0u8; MESSAGE_MAX];
        let request = stat("a");
        let big = std::vec![0u8; MESSAGE_MAX];
        let mut taken = 0;
        // The client writes requests whenever there is room, never reads.
        for _ in 0..1000 {
            while producer.push(1, &[&request]).is_ok() {}
            match served.take(&mut buffer).unwrap() {
                Some(_) => {
                    taken += 1;
                    served.answer(1, &big).unwrap();
                }
                None => break,
            }
        }
        // Three answers of a whole message fill the answer ring; the
        // rest wait, and nothing more is taken.
        assert!(taken <= OWED_MAX, "{taken}");
        assert!(!served.may_take());
        assert!(served.owed() <= OWED_MAX);
        assert!(served.backlog.len() <= OWED_MAX);
        // Not asleep while it may not take: nothing to ring for but room.
        assert!(served.sleep());
        assert!(!served.ready());
    }

    #[test]
    fn room_made_by_a_client_reading_lets_the_backlog_out_and_is_rung_for() {
        let memory = Memory::new();
        let (mut client, mut served) = memory.pair();
        let mut buffer = [0u8; MESSAGE_MAX];
        let big = std::vec![5u8; MESSAGE_MAX];
        for _ in 0..8 {
            client.submit(&stat("a")).unwrap();
        }
        let mut tags = Vec::new();
        while let Some(Taken::Serve { tag, .. }) = served.take(&mut buffer).unwrap() {
            tags.push(tag);
        }
        assert_eq!(tags.len(), 8);
        for &tag in &tags {
            served.answer(tag, &big).unwrap();
        }
        assert!(!served.backlog.is_empty(), "64 KiB of answers do not all fit");
        let mut got = 0;
        loop {
            match client.answer(&mut buffer).unwrap() {
                Some((tag, length, ring)) => {
                    assert_eq!((tag, length), (got, MESSAGE_MAX));
                    got += 1;
                    if ring {
                        // The doorbell: the service writes what waited.
                        served.flush().unwrap();
                    }
                }
                None => break,
            }
        }
        assert_eq!(got, 8);
        assert_eq!(served.owed(), 0);
        assert!(served.may_take());
    }

    #[test]
    fn a_sleeping_side_is_woken_once_and_an_awake_one_never() {
        let memory = Memory::new();
        let (mut client, mut served) = memory.pair();
        let mut buffer = [0u8; MESSAGE_MAX];
        // A new ring's service sleeps: the first request rings; while
        // it has not looked, the next do not.
        assert_eq!(client.submit(&stat("a")).unwrap().1, true);
        assert_eq!(client.submit(&stat("a2")).unwrap().1, false);
        let Some(Taken::Serve { tag, .. }) = served.take(&mut buffer).unwrap() else { panic!() };
        let Some(Taken::Serve { tag: second, .. }) = served.take(&mut buffer).unwrap() else { panic!() };
        served.answer(tag, &[0]).unwrap();
        client.answer(&mut buffer).unwrap().unwrap();
        let tag = second;
        // It sleeps: the next request rings, once.
        assert!(served.sleep());
        assert_eq!(client.submit(&stat("b")).unwrap().1, true);
        assert_eq!(client.submit(&stat("c")).unwrap().1, false);
        // The client awake: no wake for its answer.
        assert_eq!(served.answer(tag, &[0]), Ok(false));
        client.answer(&mut buffer).unwrap().unwrap();
        // It sleeps: the next answer wakes it, and clears its word first.
        assert!(!served.sleep(), "requests are waiting");
        let Some(Taken::Serve { tag, .. }) = served.take(&mut buffer).unwrap() else { panic!() };
        assert!(client.sleep());
        assert_eq!(client.sleep_word().load(core::sync::atomic::Ordering::Relaxed), 1);
        assert_eq!(served.answer(tag, &[0]), Ok(true));
        assert_eq!(client.sleep_word().load(core::sync::atomic::Ordering::Relaxed), 0);
        // A client that looks once more after saying it sleeps finds it.
        let Some(Taken::Serve { tag, .. }) = served.take(&mut buffer).unwrap() else { panic!() };
        served.answer(tag, &[0]).unwrap();
        client.awake();
        assert!(!client.sleep(), "an answer is there");
    }

    #[test]
    fn what_commits_is_judged_as_on_an_open_nodes_channel() {
        use crate::writeback::Commit;
        let encode = |op, name: &str, number| {
            let mut out = [0u8; MESSAGE_MAX];
            let n = Request::new(op, name, number).encode(&mut out).unwrap();
            out[..n].to_vec()
        };
        assert_eq!(judge(&encode(protocol::STAT, "a/b", 0)), Commit::No);
        assert_eq!(judge(&encode(protocol::READ, "a", 0)), Commit::No);
        assert_eq!(judge(&encode(protocol::LIST, "a/", 0)), Commit::No);
        // About the node itself: a plain STAT reads; fsync's commits.
        assert_eq!(judge(&encode(protocol::STAT, "", 0)), Commit::No);
        assert_eq!(judge(&encode(protocol::STAT, "", protocol::STAT_SYNC)), Commit::Now);
        assert_eq!(judge(&encode(protocol::WRITE, "a", 0)), Commit::Defer);
        assert_eq!(judge(&encode(protocol::WRITE_WHOLE, "a", 0)), Commit::Defer);
        assert_eq!(judge(&encode(protocol::TRUNCATE, "", 0)), Commit::Defer);
        assert_eq!(judge(&encode(protocol::REMOVE, "a", 0)), Commit::Now);
        assert_eq!(judge(&[1, 2]), Commit::Now);
        // Every request a ring takes is judged one of the three, and only
        // the plain writes wait.
        for op in 0..=u8::MAX {
            if takes(op) && judge(&encode(op, "x", 0)) == Commit::Defer {
                assert!(matches!(op, protocol::WRITE | protocol::TRUNCATE | protocol::WRITE_WHOLE), "op {op}");
            }
        }
    }
}
