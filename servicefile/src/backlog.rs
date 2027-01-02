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
/// rather than piling up while init takes nothing. Forgets always go in -
/// a forget dropped is a channel kept for ever - and are bounded by the
/// names, one owed a name.
pub const KEEPS_MAX: usize = 256;
/// The most handle copies the owed keeps hold in all: well below the
/// kernel's HANDLES_MAX (1024 a process), so a service whose keeps wait
/// still has room to make channels and copies (keeper-leak-1's third
/// review: 128 keeps of 8 handles would have filled its table). Past it a
/// keep is refused, as past KEEPS_MAX.
pub const HANDLES_OWED_MAX: usize = 192;
const _: () = assert!(HANDLES_OWED_MAX * 4 <= abi::HANDLES_MAX, "well below a process's handle table");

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
    /// Each owed op, by its place: its name, and the handle copies a
    /// keep holds.
    order: BTreeMap<u64, (String, Op<P>, usize)>,
    next_place: u64,
    keeps: usize,
    /// The handle copies the owed keeps hold.
    handles: usize,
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
        Owed { places: BTreeMap::new(), order: BTreeMap::new(), next_place: 0, keeps: 0, handles: 0, next_try: 0, wait: 0 }
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// What is owed under `name`, if anything.
    pub fn owed(&self, name: &str) -> Option<&Op<P>> {
        self.places.get(name).and_then(|place| self.order.get(place)).map(|(_, op, _)| op)
    }

    /// The names owed, with what.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Op<P>)> {
        self.order.values().map(|(name, op, _)| (name.as_str(), op))
    }

    /// The handle copies the owed keeps hold, in all.
    pub fn handles(&self) -> usize {
        self.handles
    }

    fn uncount(&mut self, op: &Op<P>, handles: usize) {
        if matches!(op, Op::Keep(_)) {
            self.keeps -= 1;
            self.handles -= handles;
        }
    }

    fn take(&mut self, name: &str) -> Option<Op<P>> {
        let place = self.places.remove(name)?;
        let (_, op, handles) = self.order.remove(&place)?;
        self.uncount(&op, handles);
        Some(op)
    }

    /// `op` owed under `name`, last, in place of whatever was owed under
    /// it - whose keep's payload is given back (Ok(Some)), for the caller
    /// to let go. `handles`: the handle copies a keep holds. A keep past
    /// KEEPS_MAX keeps or HANDLES_OWED_MAX handles (counting out a keep it
    /// replaces) is refused: Err(its payload), and what was owed under
    /// the name stays.
    pub fn owe(&mut self, name: &str, op: Op<P>, handles: usize, now: u64) -> Result<Option<P>, P> {
        if let Op::Keep(payload) = op {
            let (keeps, held) = match self.places.get(name).and_then(|place| self.order.get(place)) {
                Some((_, Op::Keep(_), old)) => (self.keeps - 1, self.handles - old),
                _ => (self.keeps, self.handles),
            };
            if keeps >= KEEPS_MAX || held + handles > HANDLES_OWED_MAX {
                return Err(payload);
            }
            return Ok(self.put(name, Op::Keep(payload), handles, now));
        }
        Ok(self.put(name, op, 0, now))
    }

    fn put(&mut self, name: &str, op: Op<P>, handles: usize, now: u64) -> Option<P> {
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
            self.handles += handles;
        }
        let place = self.next_place;
        self.next_place += 1;
        self.places.insert(String::from(name), place);
        self.order.insert(place, (String::from(name), op, handles));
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
        while let Some((&place, (name, op, _))) = self.order.first_key_value() {
            let tried = send(name, op);
            if tried == Try::Full {
                self.wait = if sent_any { FIRST_WAIT } else { (self.wait * 2).clamp(FIRST_WAIT, MOST_WAIT) };
                self.next_try = now + self.wait;
                break;
            }
            sent_any |= tried == Try::Sent;
            let (name, op, handles) = self.order.remove(&place).expect("first");
            self.places.remove(&name);
            self.uncount(&op, handles);
            if let Op::Keep(payload) = op {
                done.push((tried == Try::Sent, payload));
            }
        }
        done
    }

    /// Everything owed sent before the service ends (accept-keep-1):
    /// flushed, and while any still waits, `wait_room` - false once the
    /// caller's limit has passed - then flushed again; not `flush`'s
    /// backoff, as nothing comes back later to try again. What is still
    /// owed then ends with the process: a keep lost leaves keeper the
    /// record before it, so the count a restarted network service takes
    /// back is lower than its program's (a connection asked for is never
    /// handed over). Whether nothing is left owed; each keep's payload
    /// given back, as `flush` gives them. `wait_room` is told whether the
    /// flush before it moved anything: one that did not, after a wait
    /// that said there was room, must not be tried again at once (the
    /// review: a queue said writable that still refuses would spin).
    pub fn settle(&mut self, mut now: impl FnMut() -> u64, mut send: impl FnMut(&str, &Op<P>) -> Try, mut wait_room: impl FnMut(bool) -> bool) -> (bool, Vec<(bool, P)>) {
        let mut done = Vec::new();
        loop {
            let before = self.len();
            done.extend(self.flush(now(), &mut send));
            if self.is_empty() {
                return (true, done);
            }
            if !wait_room(self.len() < before) {
                return (false, done);
            }
        }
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
        assert_eq!(owed.owe("watch.1", Op::Forget, 0, 100), Ok(None));
        assert_eq!(owed.owe("live.2", Op::Forget, 0, 101), Ok(None));
        assert_eq!(owed.owe("watch.1", Op::Forget, 0, 102), Ok(None));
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
        owed.owe("port.4", Op::Forget, 0, 400).unwrap();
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
        assert_eq!(owed.owe("key", Op::Forget, 0, 1), Ok(None));
        assert_eq!(owed.owe("watch.9", Op::Forget, 0, 1), Ok(None));
        assert_eq!(owed.owe("key", Op::Keep(7), 0, 1), Ok(None));
        assert_eq!(owed.owe("node", Op::Keep(8), 0, 1), Ok(None));
        assert_eq!(owed.owe("node", Op::Forget, 0, 1), Ok(Some(8)), "the keep's payload given back");
        assert_eq!(owed.owe("sock", Op::Keep(1), 0, 1), Ok(None));
        assert_eq!(owed.owe("sock", Op::Keep(2), 0, 1), Ok(Some(1)));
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
            assert_eq!(owed.owe(&format!("k.{n}"), Op::Keep(n), 0, 0), Ok(None));
        }
        assert_eq!(owed.owe("one.more", Op::Keep(9), 0, 0), Err(9));
        assert_eq!(owed.owe("k.3", Op::Keep(99), 0, 0), Ok(Some(3)), "in place of one owed: no more owed");
        assert_eq!(owed.owe("k.4", Op::Forget, 0, 0), Ok(Some(4)));
        assert_eq!(owed.owe("one.more", Op::Keep(9), 0, 0), Ok(None), "a place freed");
        // At the bound, a keep where a forget is owed: refused, and the
        // forget stays owed (keeper must still let the old record go).
        assert_eq!(owed.owe("k.4", Op::Keep(44), 0, 0), Err(44));
        assert_eq!(owed.owed("k.4"), Some(&Op::Forget));
        for n in 0..5000 {
            assert_eq!(owed.owe(&format!("f.{n}"), Op::Forget, 0, 0), Ok(None));
        }
        assert_eq!(owed.len(), KEEPS_MAX + 5001);
        // Refused for good: the payload given back, not sent.
        let done = owed.flush(1, |name, _| if name == "k.0" { Try::Failed } else { Try::Sent });
        assert_eq!(done.iter().filter(|(sent, _)| !sent).count(), 1);
        assert_eq!(done.iter().find(|(sent, _)| !sent), Some(&(false, 0)));
        assert!(owed.is_empty());
        // Sent, they no longer count: the bound is whole again.
        for n in 0..KEEPS_MAX {
            assert_eq!(owed.owe(&format!("again.{n}"), Op::Keep(n), 0, 2), Ok(None));
        }
    }

    /// The handle copies owed keeps hold are bounded well below a
    /// process's handle table: 8-handle keeps stop at 24, not 128.
    #[test]
    fn the_handles_owed_keeps_hold_are_bounded() {
        let mut owed: Owed<usize> = Owed::new();
        let fit = HANDLES_OWED_MAX / 8;
        for n in 0..fit {
            assert_eq!(owed.owe(&format!("w.{n}"), Op::Keep(n), 8, 0), Ok(None));
        }
        assert_eq!(owed.handles(), fit * 8);
        assert_eq!(owed.owe("one.more", Op::Keep(1), 1, 0), Err(1), "one handle past the bound");
        assert_eq!(owed.owe("bytes.only", Op::Keep(2), 0, 0), Ok(None), "a keep with no handles still fits");
        // In place of an owed keep: its handles counted out first.
        assert_eq!(owed.owe("w.0", Op::Keep(100), 8, 0), Ok(Some(0)));
        assert_eq!(owed.owe("w.1", Op::Keep(101), 9, 0), Err(101), "one more than the keep it replaces");
        assert_eq!(owed.owe("w.1", Op::Forget, 0, 0), Ok(Some(1)));
        assert_eq!(owed.handles(), fit * 8 - 8);
        assert_eq!(owed.owe("one.more", Op::Keep(3), 8, 0), Ok(None), "the forget's place freed its handles");
        // Sent or refused, their handles no longer count.
        owed.flush(1, |name, _| if name == "w.2" { Try::Failed } else { Try::Sent });
        assert_eq!(owed.handles(), 0);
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

    /// A service's keeps of one record's count through its hold, as
    /// `Hold::put` makes them: sent if nothing is owed and init has room,
    /// else owed in place of the one owed before.
    fn keep_count(owed: &mut Owed<u32>, keeper: &mut Keeper, name: &str, count: u32) {
        let mut send = |name: &str, op: &Op<u32>| match op {
            Op::Keep(count) => keeper.offer(&(true, String::from(name), *count)),
            Op::Forget => keeper.offer(&(false, String::from(name), 0)),
        };
        assert!(owed.flush(0, &mut send).iter().all(|&(sent, _)| sent));
        if owed.is_empty() && send(name, &Op::Keep(count)) == Try::Sent {
            return;
        }
        assert!(owed.owe(name, Op::Keep(count), 1, 0).is_ok());
    }

    /// accept-keep-1: a listener's count raised eight times while init's
    /// queue (two here) is full, then the service ends. Without a settle
    /// the keeps owed end with it, and keeper's record is the count two
    /// asks in - six connections the program asked for are never handed
    /// over after the restart. Settled, keeper ends with the count.
    #[test]
    fn an_end_settles_what_is_owed_or_its_count_is_lost() {
        let asks = |owed: &mut Owed<u32>, keeper: &mut Keeper| {
            for count in 1..=8 {
                keep_count(owed, keeper, "listen.80", count);
            }
        };
        // Before: the process ends with its owed list.
        let mut keeper = Keeper::new(2);
        let mut owed = Owed::new();
        asks(&mut owed, &mut keeper);
        assert_eq!(owed.owed("listen.80"), Some(&Op::Keep(8)));
        drop(owed);
        keeper.file(usize::MAX);
        assert_eq!(keeper.kept.get("listen.80"), Some(&2), "the count kept is behind the program's");
        // Now: settled, keeper filing one each wait for room.
        let mut keeper = Keeper::new(2);
        let mut owed = Owed::new();
        asks(&mut owed, &mut keeper);
        let keeper = core::cell::RefCell::new(keeper);
        let mut waits = 0;
        let (all, done) = owed.settle(
            || 5,
            |name, op| match op {
                Op::Keep(count) => keeper.borrow_mut().offer(&(true, String::from(name), *count)),
                Op::Forget => keeper.borrow_mut().offer(&(false, String::from(name), 0)),
            },
            |moved| {
                assert!(!moved, "init's queue full: nothing moved before the wait");
                waits += 1;
                keeper.borrow_mut().file(1);
                true
            },
        );
        assert!(all && owed.is_empty());
        assert_eq!(done, [(true, 8)], "the newest count alone, sent");
        assert_eq!(waits, 1);
        let mut keeper = keeper.into_inner();
        keeper.file(usize::MAX);
        assert_eq!(keeper.kept.get("listen.80"), Some(&8));
    }

    /// The limit passed with init's queue still full: nothing sent, the
    /// keep given back unsent (its handle copies the caller's to close),
    /// and said to be still owed. One refused for good is dropped, not
    /// waited for.
    #[test]
    fn a_settle_stops_at_its_limit_and_drops_what_is_refused_for_good() {
        let mut owed: Owed<u32> = Owed::new();
        assert_eq!(owed.owe("listen.80", Op::Keep(3), 1, 0), Ok(None));
        let mut waits = 0;
        let (all, done) = owed.settle(|| 1, |_, _| Try::Full, |moved| {
            assert!(!moved);
            waits += 1;
            waits < 3
        });
        assert!(!all);
        assert_eq!(waits, 3);
        assert!(done.is_empty());
        assert_eq!(owed.owed("listen.80"), Some(&Op::Keep(3)), "still owed: the caller says so");
        assert_eq!(owed.owe("udp.53", Op::Forget, 0, 0), Ok(None));
        let (all, done) = owed.settle(|| 2, |_, _| Try::Failed, |_| panic!("waited after a refusal for good"));
        assert!(all && owed.is_empty());
        assert_eq!(done, [(false, 3)]);
        // Two owed, room for one: the wait is told the flush moved one.
        assert_eq!(owed.owe("a", Op::Keep(1), 0, 0), Ok(None));
        assert_eq!(owed.owe("b", Op::Keep(2), 0, 0), Ok(None));
        let room = core::cell::Cell::new(1);
        let mut told = vec![];
        let (all, done) = owed.settle(
            || 3,
            |_, _| {
                if room.get() == 0 {
                    return Try::Full;
                }
                room.set(room.get() - 1);
                Try::Sent
            },
            |moved| {
                told.push(moved);
                room.set(1);
                true
            },
        );
        assert_eq!(told, [true]);
        assert!(all && owed.is_empty());
        assert_eq!(done, [(true, 1), (true, 2)]);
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

    /// The last of keeper-leak-1's code its tests had not run (stack-night-5's
    /// full test64: servicefile at 99.2% of its lines, under its floor of
    /// 100): a request refused for good is neither sent nor waited for;
    /// Owed made by Default, and its names listed in the order owed.
    #[test]
    fn a_request_refused_for_good_is_not_waited_for_and_owed_lists_its_names() {
        let mut empty: Backlog<u32> = Backlog::new();
        let (sent, failed) = settle(&mut empty, |_| Try::Sent, || Try::Failed, || panic!("waited after a refusal for good"));
        assert!(!sent && failed.is_empty());
        let mut owed: Owed<u32> = Owed::default();
        assert!(owed.is_empty());
        assert_eq!(owed.owe("watch.1", Op::Forget, 0, 1), Ok(None));
        assert_eq!(owed.owe("key", Op::Keep(7), 1, 1), Ok(None));
        let listed: Vec<(&str, &Op<u32>)> = owed.iter().collect();
        assert_eq!(listed, [("watch.1", &Op::Forget), ("key", &Op::Keep(7))]);
    }
}
