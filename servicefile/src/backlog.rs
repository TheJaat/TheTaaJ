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
//! - A service's forgets its hold had no room for (`Forgets`, in
//!   `Hold`): a forget carries no handle, only a name, so it can always
//!   wait. A keep of the same name sent meanwhile replaces whatever is
//!   kept under it, so the older forget is not sent after it.
//!
//! Kept here, apart from init and the runtime, to be tested on the host.

use alloc::collections::VecDeque;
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

/// The first try again after a forget found no room, in ticks.
pub const FIRST_WAIT: u64 = 1;
/// The longest wait between two tries.
pub const MOST_WAIT: u64 = 32;

/// A service's forgets its hold had no room for, by name, oldest first.
#[derive(Debug, Default)]
pub struct Forgets {
    names: VecDeque<String>,
    next_try: u64,
    wait: u64,
}

impl Forgets {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// Whether `name`'s forget waits: for the service, nothing is kept
    /// under it any more.
    pub fn owes(&self, name: &str) -> bool {
        self.names.iter().any(|owed| owed == name)
    }

    /// The forget of `name` waits for room (once, however often asked).
    pub fn owe(&mut self, name: &str, now: u64) {
        if self.names.is_empty() {
            self.wait = FIRST_WAIT;
            self.next_try = now + FIRST_WAIT;
        }
        if !self.owes(name) {
            self.names.push_back(String::from(name));
        }
    }

    /// A keep of `name` was sent: it replaces what was kept under the
    /// name, so an older forget of it must not follow it.
    pub fn kept(&mut self, name: &str) {
        self.names.retain(|owed| owed != name);
    }

    /// When to try again, if anything waits.
    pub fn deadline(&self) -> Option<u64> {
        (!self.names.is_empty()).then_some(self.next_try)
    }

    /// Sends the waiting forgets, oldest first, until one finds no room;
    /// then the rest wait - FIRST_WAIT if this try sent any, else twice
    /// as long as last time, at most MOST_WAIT. One refused for good is
    /// dropped (its other end is gone: nothing is kept there). How many
    /// were sent.
    pub fn flush(&mut self, now: u64, mut send: impl FnMut(&str) -> Try) -> usize {
        let mut sent = 0;
        while let Some(name) = self.names.front() {
            match send(name) {
                Try::Full => {
                    self.wait = if sent > 0 { FIRST_WAIT } else { (self.wait * 2).clamp(FIRST_WAIT, MOST_WAIT) };
                    self.next_try = now + self.wait;
                    return sent;
                }
                Try::Sent => sent += 1,
                Try::Failed => {}
            }
            self.names.pop_front();
        }
        sent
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
        let mut offer = |m: &u32, room: &mut usize, out: &mut Vec<u32>| {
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
    fn forgets_wait_in_order_once_each_and_back_off() {
        let mut forgets = Forgets::new();
        assert_eq!(forgets.deadline(), None);
        forgets.owe("watch.1", 100);
        forgets.owe("live.2", 101);
        forgets.owe("watch.1", 102);
        assert_eq!(forgets.len(), 2);
        assert!(forgets.owes("watch.1") && forgets.owes("live.2") && !forgets.owes("live.3"));
        assert_eq!(forgets.deadline(), Some(101));
        assert_eq!(forgets.flush(101, |_| Try::Full), 0);
        assert_eq!(forgets.deadline(), Some(103));
        assert_eq!(forgets.flush(103, |_| Try::Full), 0);
        assert_eq!(forgets.deadline(), Some(107));
        for _ in 0..10 {
            forgets.flush(200, |_| Try::Full);
        }
        assert_eq!(forgets.deadline(), Some(200 + MOST_WAIT));
        // One sent, then full: tried again soon.
        let mut sent = Vec::new();
        assert_eq!(
            forgets.flush(300, |name| {
                if sent.is_empty() {
                    sent.push(String::from(name));
                    Try::Sent
                } else {
                    Try::Full
                }
            }),
            1
        );
        assert_eq!(sent, ["watch.1"]);
        assert_eq!(forgets.deadline(), Some(300 + FIRST_WAIT));
        assert_eq!(forgets.flush(301, |_| Try::Sent), 1);
        assert!(forgets.is_empty());
        assert_eq!(forgets.deadline(), None);
        // A new burst starts at FIRST_WAIT again.
        forgets.owe("port.4", 400);
        assert_eq!(forgets.deadline(), Some(401));
        assert_eq!(forgets.flush(401, |_| Try::Failed), 0);
        assert!(forgets.is_empty());
    }

    #[test]
    fn a_keep_sent_takes_the_place_of_an_older_forget() {
        let mut forgets = Forgets::new();
        forgets.owe("power", 1);
        forgets.owe("watch.9", 1);
        forgets.kept("power");
        assert!(!forgets.owes("power"));
        let mut sent = vec![];
        forgets.flush(2, |name| {
            sent.push(String::from(name));
            Try::Sent
        });
        assert_eq!(sent, ["watch.9"]);
    }
}
