//! Keeps and forgets that found no room, sent later and in order, never
//! dropped (keeper-leak-1). Two places use it, each with a channel whose
//! queue may be full:
//!
//! - init's KEEPs and FORGETs to keeper (`Backlog`): its own, and those
//!   it forwards from each service's hold. Before, one that found
//!   keeper's queue full past a pass's wait was dropped; a FORGET dropped
//!   left keeper holding the copies of a channel nobody would take back -
//!   intremap64 under load: keeper 19 channels more at the last `ps`.
//!   While anything waits here init serves no hold, so the holds' own
//!   queues fill and their services wait instead (the file service's
//!   `Owed`), and what waits here is at most a request or two.
//! - A service's keeps and forgets its hold had no room for (`Owed`, in
//!   `Hold` and the registry): owed by name, the newest asked under a
//!   name in place of an older one - keeper files only the last (a KEEP
//!   replaces what is kept under the name, a FORGET lets it go), so the
//!   last asked is all it needs, and an older one is never sent after a
//!   newer. While any is owed, a new one is owed too, behind them.
//! - init's turn among the holds (`Turns`): the kernel's wait gives the
//!   lowest ready handle, so a busy hold early in the list would be
//!   served every time and one late in it never (keeper-leak-1's second
//!   review).
//!
//! Kept here, apart from init and the runtime, to be tested on the host.

use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::vec::Vec;

/// What one try to send came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Try {
    Sent,
    /// No room now: the message waits, and so does everything after it.
    Full,
    /// Refused for good (the other end gone): given back to the caller.
    Failed,
}

/// Messages waiting for room, sent in the order they were given.
#[derive(Debug)]
pub struct Backlog<M> {
    waiting: VecDeque<M>,
}

impl<M> Default for Backlog<M> {
    fn default() -> Self {
        Backlog { waiting: VecDeque::new() }
    }
}

impl<M> Backlog<M> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    pub fn len(&self) -> usize {
        self.waiting.len()
    }

    /// Sends what waits, oldest first, until one finds no room. The
    /// messages refused for good are given back (their handles are the
    /// caller's to close).
    pub fn flush(&mut self, mut send: impl FnMut(&M) -> Try) -> Vec<M> {
        let mut failed = Vec::new();
        while let Some(message) = self.waiting.front() {
            match send(message) {
                Try::Full => break,
                Try::Sent => {
                    self.waiting.pop_front();
                }
                Try::Failed => failed.extend(self.waiting.pop_front()),
            }
        }
        failed
    }

    /// `message` sent after all that waits: what waits is tried first;
    /// if any still waits, or there is no room, `message` waits behind
    /// it - never sent ahead of an older one. What was refused for good
    /// is given back, as `flush` does.
    pub fn send(&mut self, message: M, mut send: impl FnMut(&M) -> Try) -> Vec<M> {
        let mut failed = self.flush(&mut send);
        if !self.waiting.is_empty() {
            self.waiting.push_back(message);
            return failed;
        }
        match send(&message) {
            Try::Sent => {}
            Try::Full => self.waiting.push_back(message),
            Try::Failed => failed.push(message),
        }
        failed
    }
}

/// Before a request whose answer must be of after everything waiting (a
/// TAKE, a LIST): what waits sent first, then the request, waiting for
/// room (`wait_room`: false once the caller's deadline passed) - not
/// sent into a full queue nor ahead of one waiting (keeper-leak-1's
/// second review: a TAKE refused for room read as "nothing kept").
/// Whether the request was sent; what was refused for good given back.
pub fn settle<M>(backlog: &mut Backlog<M>, mut send_waiting: impl FnMut(&M) -> Try, mut send_request: impl FnMut() -> Try, mut wait_room: impl FnMut() -> bool) -> (bool, Vec<M>) {
    let mut failed = Vec::new();
    loop {
        failed.extend(backlog.flush(&mut send_waiting));
        if backlog.is_empty() {
            match send_request() {
                Try::Sent => return (true, failed),
                Try::Failed => return (false, failed),
                Try::Full => {}
            }
        }
        if !wait_room() {
            return (false, failed);
        }
    }
}

/// Whose turn it is among `count` things served in a list the kernel
/// waits on lowest first: the list starts at the one after the last
/// served, so each ready one is served within `count` turns.
#[derive(Debug, Default, Clone, Copy)]
pub struct Turns {
    next: usize,
}

impl Turns {
    pub fn new() -> Turns {
        Turns::default()
    }

    /// The order to list them in, this pass: `count` places from the one
    /// whose turn it is, around.
    pub fn order(&self, count: usize) -> impl Iterator<Item = usize> {
        let start = if count == 0 { 0 } else { self.next % count };
        (0..count).map(move |n| (start + n) % count)
    }

    /// Place `n` was served: the next pass starts after it.
    pub fn served(&mut self, n: usize) {
        self.next = n + 1;
    }
}

/// The first try again after one found no room, in ticks.
pub const FIRST_WAIT: u64 = 1;
/// The longest wait between two tries.
pub const MOST_WAIT: u64 = 32;
/// The most keeps owed at once: past it a keep is refused (and said),
/// rather than handle copies piling up while init takes nothing. Forgets
/// always go in - a forget dropped is a channel kept for ever - and are
/// bounded by the names, one owed a name.
pub const KEEPS_MAX: usize = 1024;

/// What is owed under a name.
#[derive(Debug, PartialEq, Eq)]
pub enum Op<P> {
    /// Kept: what the caller sends (its bytes, its handle copies).
    Keep(P),
    Forget,
}

/// A service's keeps and forgets its hold had no room for: one a name,
/// the newest asked, sent in the order owed.
#[derive(Debug)]
pub struct Owed<P> {
    /// Each name's place in `order`.
    places: BTreeMap<String, u64>,
    order: BTreeMap<u64, (String, Op<P>)>,
    next_place: u64,
    keeps: usize,
    next_try: u64,
    wait: u64,
}

impl<P> Default for Owed<P> {
    fn default() -> Self {
        Owed::new()
    }
}

impl<P> Owed<P> {
    pub const fn new() -> Self {
        Owed { places: BTreeMap::new(), order: BTreeMap::new(), next_place: 0, keeps: 0, next_try: 0, wait: 0 }
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// What is owed under `name`, if anything.
    pub fn owed(&self, name: &str) -> Option<&Op<P>> {
        self.places.get(name).and_then(|place| self.order.get(place)).map(|(_, op)| op)
    }

    /// The names owed, with what.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Op<P>)> {
        self.order.values().map(|(name, op)| (name.as_str(), op))
    }

    fn take(&mut self, name: &str) -> Option<Op<P>> {
        let place = self.places.remove(name)?;
        let (_, op) = self.order.remove(&place)?;
        if matches!(op, Op::Keep(_)) {
            self.keeps -= 1;
        }
        Some(op)
    }

    /// `op` owed under `name`, last, in place of whatever was owed under
    /// it - whose keep's payload is given back (Ok(Some)), for the caller
    /// to let go. A keep with KEEPS_MAX owed is refused: Err(its payload),
    /// and what was owed under the name stays.
    pub fn owe(&mut self, name: &str, op: Op<P>, now: u64) -> Result<Option<P>, P> {
        if let Op::Keep(payload) = op {
            let replaces_keep = matches!(self.owed(name), Some(Op::Keep(_)));
            if self.keeps >= KEEPS_MAX && !replaces_keep {
                return Err(payload);
            }
            return Ok(self.put(name, Op::Keep(payload), now));
        }
        Ok(self.put(name, op, now))
    }

    fn put(&mut self, name: &str, op: Op<P>, now: u64) -> Option<P> {
        if self.order.is_empty() {
            self.wait = FIRST_WAIT;
            self.next_try = now + FIRST_WAIT;
        }
        let old = match self.take(name) {
            Some(Op::Keep(payload)) => Some(payload),
            _ => None,
        };
        if matches!(op, Op::Keep(_)) {
            self.keeps += 1;
        }
        let place = self.next_place;
        self.next_place += 1;
        self.places.insert(String::from(name), place);
        self.order.insert(place, (String::from(name), op));
        old
    }

    /// When to try again, if anything is owed.
    pub fn deadline(&self) -> Option<u64> {
        (!self.order.is_empty()).then_some(self.next_try)
    }

    /// Sends what is owed, oldest first, until one finds no room; then
    /// the rest wait - FIRST_WAIT if this try sent any, else twice as
    /// long as last time, at most MOST_WAIT. One refused for good is
    /// dropped. Each keep's payload is given back, with whether it was
    /// sent (its handles gone with it) or refused (the caller's to close).
    pub fn flush(&mut self, now: u64, mut send: impl FnMut(&str, &Op<P>) -> Try) -> Vec<(bool, P)> {
        let mut done = Vec::new();
        let mut sent_any = false;
        while let Some((&place, (name, op))) = self.order.first_key_value() {
            let tried = send(name, op);
            if tried == Try::Full {
                self.wait = if sent_any { FIRST_WAIT } else { (self.wait * 2).clamp(FIRST_WAIT, MOST_WAIT) };
                self.next_try = now + self.wait;
                break;
            }
            sent_any |= tried == Try::Sent;
            let (name, op) = self.order.remove(&place).expect("first");
            self.places.remove(&name);
            if let Op::Keep(payload) = op {
                self.keeps -= 1;
                done.push((tried == Try::Sent, payload));
            }
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeMap;
    use alloc::format;
    use alloc::vec;

    /// keeper, as init sees it: a queue of `room` messages, and what it
    /// has filed by name (each name's channel copies, here a number).
    struct Keeper {
        room: usize,
        queue: VecDeque<(bool, String, u32)>,
        kept: BTreeMap<String, u32>,
    }

    impl Keeper {
        fn new(room: usize) -> Keeper {
            Keeper { room, queue: VecDeque::new(), kept: BTreeMap::new() }
        }

        fn offer(&mut self, message: &(bool, String, u32)) -> Try {
            if self.queue.len() >= self.room {
                return Try::Full;
            }
            self.queue.push_back(message.clone());
            Try::Sent
        }

        /// keeper runs: files `n` of what is queued.
        fn file(&mut self, n: usize) {
            for _ in 0..n {
                let Some((keep, name, copy)) = self.queue.pop_front() else { return };
                if keep {
                    self.kept.insert(name, copy);
                } else {
                    self.kept.remove(&name);
                }
            }
        }
    }

    /// A service opening and closing `files` files, one keep and one
    /// forget each, forwarded by init through a backlog to a keeper that
    /// files only `pace` a pass (a loaded machine): nothing is left kept,
    /// and nothing was dropped - each forget came after its keep.
    fn opens_and_closes(files: u32, pace: usize) -> Keeper {
        let mut keeper = Keeper::new(32);
        let mut backlog = Backlog::new();
        let mut requests: VecDeque<(bool, String, u32)> = VecDeque::new();
        for n in 0..files {
            requests.push_back((true, format!("held.fs.node.{n}"), n));
            requests.push_back((false, format!("held.fs.node.{n}"), 0));
        }
        let mut passes = 0;
        while !requests.is_empty() || !backlog.is_empty() || !keeper.queue.is_empty() {
            passes += 1;
            assert!(passes < 100_000, "never drained");
            // init's pass: what waits first; a hold served only when
            // nothing waits, up to 32 of its requests.
            assert!(backlog.flush(|m| keeper.offer(m)).is_empty());
            for _ in 0..32 {
                if !backlog.is_empty() {
                    break;
                }
                let Some(request) = requests.pop_front() else { break };
                assert!(backlog.send(request, |m| keeper.offer(m)).is_empty());
            }
            assert!(backlog.len() <= 1, "init holds at most the request it took");
            keeper.file(pace);
        }
        keeper
    }

    #[test]
    fn a_loaded_keeper_drops_nothing_and_keeps_nothing_closed() {
        for pace in [1, 3, 16, 32, 64] {
            let keeper = opens_and_closes(300, pace);
            assert!(keeper.kept.is_empty(), "pace {pace}: left kept: {:?}", keeper.kept.keys().collect::<Vec<_>>());
        }
    }

    /// The rule before keeper-leak-1, for the record: what found keeper's
    /// queue full was dropped. The same service, the same keeper: the
    /// forgets dropped leave copies kept for ever - the leak.
    #[test]
    fn dropping_what_finds_no_room_leaks() {
        let mut keeper2 = Keeper::new(32);
        let mut leaked = 0;
        // init forwarding a burst of 64 (32 opens, then their 32 closes)
        // with keeper not running: the closes find no room.
        for n in 0..32u32 {
            assert_eq!(keeper2.offer(&(true, format!("node.{n}"), n)), Try::Sent);
        }
        for n in 0..32u32 {
            if keeper2.offer(&(false, format!("node.{n}"), 0)) == Try::Full {
                leaked += 1;
            }
        }
        keeper2.file(usize::MAX);
        assert_eq!(leaked, 32);
        assert_eq!(keeper2.kept.len(), 32, "every dropped forget is a channel kept for ever");
        // Through a backlog, the same burst leaves nothing.
        let mut keeper3 = Keeper::new(32);
        let mut backlog = Backlog::new();
        for n in 0..32u32 {
            assert!(backlog.send((true, format!("node.{n}"), n), |m| keeper3.offer(m)).is_empty());
        }
        for n in 0..32u32 {
            assert!(backlog.send((false, format!("node.{n}"), 0), |m| keeper3.offer(m)).is_empty());
        }
        assert_eq!(backlog.len(), 32);
        while !backlog.is_empty() || !keeper3.queue.is_empty() {
            keeper3.file(5);
            assert!(backlog.flush(|m| keeper3.offer(m)).is_empty());
        }
        assert!(keeper3.kept.is_empty());
    }

    #[test]
    fn a_backlog_keeps_the_order_given() {
        let mut backlog = Backlog::new();
        let mut room = 2;
        let mut out = Vec::new();
        let offer = |m: &u32, room: &mut usize, out: &mut Vec<u32>| {
            if *room == 0 {
                return Try::Full;
            }
            *room -= 1;
            out.push(*m);
            Try::Sent
        };
        for m in 1..=5 {
            assert!(backlog.send(m, |m| offer(m, &mut room, &mut out)).is_empty());
        }
        assert_eq!(out, [1, 2]);
        assert_eq!(backlog.len(), 3);
        // Room for one: the oldest goes, not the newest given.
        room = 1;
        assert!(backlog.send(6, |m| offer(m, &mut room, &mut out)).is_empty());
        assert_eq!(out, [1, 2, 3]);
        assert_eq!(backlog.len(), 3);
        room = 10;
        assert!(backlog.flush(|m| offer(m, &mut room, &mut out)).is_empty());
        assert_eq!(out, [1, 2, 3, 4, 5, 6]);
        assert!(backlog.is_empty());
    }

    /// Room that comes between two tries (keeper ran meanwhile) goes to
    /// the oldest waiting, never to the message being sent.
    #[test]
    fn a_message_never_goes_ahead_of_one_waiting() {
        let mut backlog = Backlog::new();
        assert!(backlog.send(1, |_| Try::Full).is_empty());
        let mut tries = 0;
        let mut out = Vec::new();
        assert!(backlog
            .send(2, |&m| {
                tries += 1;
                if tries == 1 {
                    return Try::Full;
                }
                out.push(m);
                Try::Sent
            })
            .is_empty());
        assert_eq!(out, Vec::<u32>::new(), "2 sent ahead of 1");
        assert_eq!(backlog.len(), 2);
        assert!(backlog.flush(|&m| {
            out.push(m);
            Try::Sent
        })
        .is_empty());
        assert_eq!(out, [1, 2]);
    }

    #[test]
    fn what_is_refused_for_good_is_given_back_and_the_rest_go_on() {
        let mut backlog = Backlog::new();
        assert!(backlog.send(1, |_| Try::Full).is_empty());
        assert!(backlog.send(2, |_| Try::Full).is_empty());
        assert!(backlog.send(3, |_| Try::Full).is_empty());
        let mut sent = Vec::new();
        let failed = backlog.send(4, |&m| {
            if m == 2 {
                Try::Failed
            } else {
                sent.push(m);
                Try::Sent
            }
        });
        assert_eq!(failed, [2]);
        assert_eq!(sent, [1, 3, 4]);
        assert!(backlog.is_empty());
        // Nothing waiting, refused at once: given back, nothing waits.
        assert_eq!(backlog.send(5, |_| Try::Failed), [5]);
        assert!(backlog.is_empty());
    }

    #[test]
    fn owed_wait_in_order_once_a_name_and_back_off() {
        let mut owed: Owed<u32> = Owed::new();
        assert_eq!(owed.deadline(), None);
        assert_eq!(owed.owe("watch.1", Op::Forget, 100), Ok(None));
        assert_eq!(owed.owe("live.2", Op::Forget, 101), Ok(None));
        assert_eq!(owed.owe("watch.1", Op::Forget, 102), Ok(None));
        assert_eq!(owed.len(), 2);
        assert_eq!(owed.owed("watch.1"), Some(&Op::Forget));
        assert_eq!(owed.owed("live.3"), None);
        assert_eq!(owed.deadline(), Some(101), "the first owe sets the time, not the later ones");
        assert!(owed.flush(101, |_, _| Try::Full).is_empty());
        assert_eq!(owed.deadline(), Some(103));
        owed.flush(103, |_, _| Try::Full);
        assert_eq!(owed.deadline(), Some(107));
        for _ in 0..10 {
            owed.flush(200, |_, _| Try::Full);
        }
        assert_eq!(owed.deadline(), Some(200 + MOST_WAIT));
        // One sent, then full: tried again soon. watch.1 was owed again
        // after live.2: it is last now.
        let mut sent = Vec::new();
        owed.flush(300, |name, _| {
            if sent.is_empty() {
                sent.push(String::from(name));
                Try::Sent
            } else {
                Try::Full
            }
        });
        assert_eq!(sent, ["live.2"]);
        assert_eq!(owed.deadline(), Some(300 + FIRST_WAIT));
        owed.flush(301, |_, _| Try::Sent);
        assert!(owed.is_empty());
        assert_eq!(owed.deadline(), None);
        // A new burst starts at FIRST_WAIT again; refused for good: gone.
        owed.owe("port.4", Op::Forget, 400).unwrap();
        assert_eq!(owed.deadline(), Some(401));
        assert!(owed.flush(401, |_, _| Try::Failed).is_empty());
        assert!(owed.is_empty());
    }

    /// The last asked under a name is what keeper must end with: a forget
    /// after a keep owed takes its place (the keep's copies let go), a
    /// keep after a forget owed takes its place - never the older sent
    /// after the newer.
    #[test]
    fn the_newest_under_a_name_takes_the_place_of_the_older() {
        let mut owed: Owed<u32> = Owed::new();
        assert_eq!(owed.owe("key", Op::Forget, 1), Ok(None));
        assert_eq!(owed.owe("watch.9", Op::Forget, 1), Ok(None));
        assert_eq!(owed.owe("key", Op::Keep(7), 1), Ok(None));
        assert_eq!(owed.owe("node", Op::Keep(8), 1), Ok(None));
        assert_eq!(owed.owe("node", Op::Forget, 1), Ok(Some(8)), "the keep's payload given back");
        assert_eq!(owed.owe("sock", Op::Keep(1), 1), Ok(None));
        assert_eq!(owed.owe("sock", Op::Keep(2), 1), Ok(Some(1)));
        let mut sent = vec![];
        let done = owed.flush(2, |name, op| {
            sent.push((String::from(name), matches!(op, Op::Keep(_))));
            Try::Sent
        });
        assert_eq!(sent, [(String::from("watch.9"), false), (String::from("key"), true), (String::from("node"), false), (String::from("sock"), true)]);
        assert_eq!(done, [(true, 7), (true, 2)]);
    }

    #[test]
    fn keeps_are_bounded_forgets_are_not() {
        let mut owed: Owed<usize> = Owed::new();
        for n in 0..KEEPS_MAX {
            assert_eq!(owed.owe(&format!("k.{n}"), Op::Keep(n), 0), Ok(None));
        }
        assert_eq!(owed.owe("one.more", Op::Keep(9), 0), Err(9));
        assert_eq!(owed.owe("k.3", Op::Keep(99), 0), Ok(Some(3)), "in place of one owed: no more owed");
        assert_eq!(owed.owe("k.4", Op::Forget, 0), Ok(Some(4)));
        assert_eq!(owed.owe("one.more", Op::Keep(9), 0), Ok(None), "a place freed");
        // At the bound, a keep where a forget is owed: refused, and the
        // forget stays owed (keeper must still let the old record go).
        assert_eq!(owed.owe("k.4", Op::Keep(44), 0), Err(44));
        assert_eq!(owed.owed("k.4"), Some(&Op::Forget));
        for n in 0..5000 {
            assert_eq!(owed.owe(&format!("f.{n}"), Op::Forget, 0), Ok(None));
        }
        assert_eq!(owed.len(), KEEPS_MAX + 5001);
        // Refused for good: the payload given back, not sent.
        let done = owed.flush(1, |name, _| if name == "k.0" { Try::Failed } else { Try::Sent });
        assert_eq!(done.iter().filter(|(sent, _)| !sent).count(), 1);
        assert_eq!(done.iter().find(|(sent, _)| !sent), Some(&(false, 0)));
        assert!(owed.is_empty());
        // Sent, they no longer count: the bound is whole again.
        for n in 0..KEEPS_MAX {
            assert_eq!(owed.owe(&format!("again.{n}"), Op::Keep(n), 2), Ok(None));
        }
    }

    #[test]
    fn settle_sends_what_waits_then_the_request_waiting_for_room() {
        let mut backlog = Backlog::new();
        let mut keeper = Keeper::new(2);
        for n in 0..4u32 {
            backlog.send((true, format!("n.{n}"), n), |m| keeper.offer(m));
        }
        assert_eq!(backlog.len(), 2);
        // keeper files one each wait; the TAKE goes only once all four
        // are in, and finds room.
        let mut asked = false;
        let (sent, failed) = {
            let keeper = core::cell::RefCell::new(&mut keeper);
            settle(
                &mut backlog,
                |m| keeper.borrow_mut().offer(m),
                || {
                    let keeper = keeper.borrow_mut();
                    assert_eq!(keeper.kept.len() + keeper.queue.len(), 4, "the request ahead of one waiting");
                    if keeper.queue.len() >= keeper.room {
                        return Try::Full;
                    }
                    asked = true;
                    Try::Sent
                },
                || {
                    keeper.borrow_mut().file(1);
                    true
                },
            )
        };
        assert!(sent && asked && failed.is_empty());
        // The deadline passed with no room: not sent.
        let mut never = Backlog::new();
        assert!(never.send(1u32, |_| Try::Full).is_empty());
        let mut waits = 0;
        let (sent, _) = settle(&mut never, |_| Try::Full, || panic!("ahead of one waiting"), || {
            waits += 1;
            waits < 3
        });
        assert!(!sent);
        assert_eq!(waits, 3);
        // The queue empty but full of others' messages: waits for room
        // for the request itself (the second review's M2).
        let mut empty: Backlog<u32> = Backlog::new();
        let room = core::cell::Cell::new(false);
        let (sent, _) = settle(&mut empty, |_| Try::Sent, || if room.get() { Try::Sent } else { Try::Full }, || {
            room.set(true);
            true
        });
        assert!(sent);
    }

    /// The kernel's wait gives the lowest ready: with the list rotated
    /// after each one served, every busy hold is served in turn.
    #[test]
    fn turns_serve_every_busy_hold() {
        let mut turns = Turns::new();
        let busy = [true, true, false, true, true];
        let mut served = [0u32; 5];
        for _ in 0..100 {
            let order: Vec<usize> = turns.order(busy.len()).collect();
            let Some(&first) = order.iter().find(|&&n| busy[n]) else { break };
            served[first] += 1;
            turns.served(first);
        }
        assert_eq!(served, [25, 25, 0, 25, 25]);
        assert_eq!(Turns::new().order(0).count(), 0);
        // Without the rotation the first busy one alone would be served.
        let order: Vec<usize> = Turns::new().order(3).collect();
        assert_eq!(order, [0, 1, 2]);
    }
}
