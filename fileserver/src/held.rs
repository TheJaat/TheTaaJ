//! The open nodes' keeps and forgets a file service owes its hold
//! (K146, hold-rekeep-1): each one init's queue had no room for, sent
//! again later instead of being dropped. Kept here, apart from the
//! service, to be tested on the host.
//!
//! A keep is owed by the open node's number in the service (`node.ID`'s
//! ID), not by its bytes: what is sent is the node as it is when it is
//! sent, so a node moved again while it waits is sent once, as it is now.
//! A node closed meanwhile is not kept (`Attempt::Gone`). A forget is
//! owed by its name - a closed node's, or an old one's taken back at a
//! start: dropped, init would hold the record until the next restart,
//! which would take it back (a node whose file is gone, or one served
//! twice).

use abi::Error;
use alloc::collections::BTreeMap;
use alloc::string::String;

/// The first try again, in ticks after the first refusal of a burst.
pub const FIRST_WAIT: u64 = 1;
/// The longest wait between two tries (320 ms at 100 ticks a second).
pub const MOST_WAIT: u64 = 32;

/// Whether a refused keep may be sent again later: init's queue was full,
/// or memory or the handle table was short for the copies. Anything else
/// (init's end gone, a handle not there) never will be.
pub fn for_room(error: Error) -> bool {
    matches!(error, Error::QueueFull | Error::OutOfMemory | Error::TooManyHandles)
}

/// What is owed under a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owe {
    /// Open node ID kept, as it is when sent.
    Keep(u64),
    /// The name let go.
    Forget,
}

/// The name an open node is kept under.
pub fn node_name(id: u64) -> String {
    alloc::format!("node.{id}")
}

/// What one try to send an owed keep or forget came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attempt {
    /// Sent.
    Kept,
    /// Still no room: the rest wait for the next try.
    NoRoom,
    /// No such open node any more (closed), or nothing to keep of it.
    Gone,
    /// Refused for good (`for_room` false).
    Refused,
}

/// What a burst of refused keeps and forgets came to, said in one line
/// when it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Burst {
    /// Keeps and forgets that waited for room, and were sent.
    pub waited: u32,
    /// Keeps and forgets refused for good.
    pub lost: u32,
    /// Ticks from the burst's first refusal to its end.
    pub ticks: u64,
}

#[derive(Debug, Default)]
pub struct Owed {
    owed: BTreeMap<String, Owe>,
    /// When to try again, while anything is owed or a loss is unsaid.
    next_try: u64,
    wait: u64,
    /// When the burst began, if one is under way.
    since: Option<u64>,
    waited: u32,
    lost: u32,
}

impl Owed {
    pub fn new() -> Owed {
        Owed::default()
    }

    /// Nothing owed and nothing to say: keeps may be tried at once.
    pub fn is_empty(&self) -> bool {
        self.since.is_none()
    }

    /// Whether open node `id`'s keep is owed.
    pub fn owes_keep(&self, id: u64) -> bool {
        self.owed.get(&node_name(id)) == Some(&Owe::Keep(id))
    }

    pub fn len(&self) -> usize {
        self.owed.len()
    }

    fn begin(&mut self, now: u64) {
        if self.since.is_none() {
            self.since = Some(now);
            self.wait = FIRST_WAIT;
            self.next_try = now + FIRST_WAIT;
        }
    }

    /// Open node `id`'s keep is owed: init had no room for it (or others
    /// wait before it).
    pub fn owe(&mut self, id: u64, now: u64) {
        self.begin(now);
        self.owed.insert(node_name(id), Owe::Keep(id));
    }

    /// The forget of `name` is owed: in place of a keep owed under it,
    /// which is then never sent.
    pub fn owe_forget(&mut self, name: String, now: u64) {
        self.begin(now);
        self.owed.insert(name, Owe::Forget);
    }

    /// A keep refused for good, said with the burst's line.
    pub fn refused(&mut self, now: u64) {
        self.begin(now);
        self.lost += 1;
    }

    /// When `flush` should run next, if it should.
    pub fn deadline(&self) -> Option<u64> {
        self.since.map(|_| self.next_try)
    }

    pub fn due(&self, now: u64) -> bool {
        self.deadline().is_some_and(|when| now >= when)
    }

    /// Tries each owed keep or forget in turn with `attempt` (by name), until one finds no
    /// room - then the rest wait, twice as long as before (at most
    /// MOST_WAIT). The burst, once nothing is owed any more: None while
    /// some still wait, or if none ever waited or was lost.
    pub fn flush(&mut self, now: u64, mut attempt: impl FnMut(&str, Owe) -> Attempt) -> Option<Burst> {
        self.since?;
        while let Some((name, &owe)) = self.owed.first_key_value() {
            let name = name.clone();
            match attempt(&name, owe) {
                Attempt::NoRoom => {
                    self.wait = (self.wait * 2).clamp(FIRST_WAIT, MOST_WAIT);
                    self.next_try = now + self.wait;
                    return None;
                }
                Attempt::Kept => self.waited += 1,
                Attempt::Gone => {}
                Attempt::Refused => self.lost += 1,
            }
            self.owed.remove(&name);
        }
        let since = self.since.take()?;
        let burst = Burst { waited: self.waited, lost: self.lost, ticks: now.saturating_sub(since) };
        (self.waited, self.lost) = (0, 0);
        (burst.waited > 0 || burst.lost > 0).then_some(burst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    /// The node an owed keep is for (a test's owed are keeps).
    fn id(owe: Owe) -> u64 {
        match owe {
            Owe::Keep(id) => id,
            Owe::Forget => panic!("a forget"),
        }
    }

    #[test]
    fn nothing_owed_nothing_due() {
        let mut owed = Owed::new();
        assert!(owed.is_empty());
        assert_eq!(owed.deadline(), None);
        assert!(!owed.due(u64::MAX));
        assert_eq!(owed.flush(5, |_, _| panic!("nothing to try")), None);
    }

    #[test]
    fn a_burst_waits_doubling_then_ends_in_one_summary() {
        let mut owed = Owed::new();
        for n in [7, 3, 5] {
            owed.owe(n, 100);
        }
        owed.owe(3, 100); // coalesced
        assert_eq!(owed.len(), 3);
        assert!(!owed.is_empty());
        assert_eq!(owed.deadline(), Some(101));
        assert!(!owed.due(100));
        assert!(owed.due(101));
        // Still full: nothing sent, the next try twice as far.
        let mut tried = Vec::new();
        assert_eq!(owed.flush(101, |name, owe| { tried.push((String::from(name), id(owe))); Attempt::NoRoom }), None);
        assert_eq!(tried, [(String::from("node.3"), 3)]);
        assert_eq!(owed.deadline(), Some(103));
        assert_eq!(owed.flush(103, |_, _| Attempt::NoRoom), None);
        assert_eq!(owed.deadline(), Some(107));
        // Room for one, then full again: the first is kept, in order.
        let mut tried = Vec::new();
        assert_eq!(owed.flush(107, |_, owe| { tried.push(id(owe)); if id(owe) == 3 { Attempt::Kept } else { Attempt::NoRoom } }), None);
        assert_eq!(tried, [3, 5]);
        assert!(!owed.owes_keep(3) && owed.owes_keep(5) && owed.owes_keep(7));
        assert_eq!(owed.deadline(), Some(107 + 8));
        // A node owed meanwhile joins the burst, its time unchanged.
        owed.owe(9, 110);
        assert_eq!(owed.deadline(), Some(115));
        // The rest: one closed meanwhile, two kept; one line for all.
        let mut tried = Vec::new();
        let burst = owed.flush(115, |_, owe| { tried.push(id(owe)); if id(owe) == 7 { Attempt::Gone } else { Attempt::Kept } });
        assert_eq!(tried, [5, 7, 9]);
        assert_eq!(burst, Some(Burst { waited: 3, lost: 0, ticks: 15 }));
        assert!(owed.is_empty());
        assert_eq!(owed.deadline(), None);
        // A new burst starts afresh: the first wait again, counts at 0.
        owed.owe(11, 200);
        assert_eq!(owed.deadline(), Some(201));
        assert_eq!(owed.flush(201, |_, _| Attempt::Kept), Some(Burst { waited: 1, lost: 0, ticks: 1 }));
    }

    #[test]
    fn a_forget_replaces_a_keep_owed_and_is_sent_too() {
        let mut owed = Owed::new();
        owed.owe(4, 10);
        owed.owe(6, 10);
        // Node 4 closed while its keep waited: its forget, not its keep.
        owed.owe_forget(node_name(4), 10);
        assert!(!owed.owes_keep(4) && owed.owes_keep(6));
        // An old name taken back at a start, its forget refused for room.
        owed.owe_forget(String::from("node.900"), 10);
        assert_eq!(owed.len(), 3);
        let mut sent = Vec::new();
        let burst = owed.flush(11, |name, owe| {
            sent.push((String::from(name), owe));
            Attempt::Kept
        });
        assert_eq!(sent, [(String::from("node.4"), Owe::Forget), (String::from("node.6"), Owe::Keep(6)), (String::from("node.900"), Owe::Forget)]);
        assert_eq!(burst, Some(Burst { waited: 3, lost: 0, ticks: 1 }));
        // A forget alone, nothing else owed: a burst of its own, its time
        // set - never left owed with nothing to send it.
        owed.owe_forget(node_name(8), 20);
        assert!(!owed.is_empty());
        assert_eq!(owed.deadline(), Some(21));
        assert_eq!(owed.flush(21, |name, owe| { assert_eq!((name, owe), ("node.8", Owe::Forget)); Attempt::Kept }), Some(Burst { waited: 1, lost: 0, ticks: 1 }));
    }

    #[test]
    fn the_wait_stops_growing_at_its_most() {
        let mut owed = Owed::new();
        owed.owe(1, 0);
        let mut now = 0;
        for _ in 0..20 {
            now = owed.deadline().unwrap();
            assert_eq!(owed.flush(now, |_, _| Attempt::NoRoom), None);
        }
        assert_eq!(owed.deadline(), Some(now + MOST_WAIT));
    }

    #[test]
    fn a_loss_is_said_never_dropped() {
        let mut owed = Owed::new();
        // Refused at once, nothing owed: still said, at the next flush.
        owed.refused(50);
        assert!(!owed.is_empty());
        assert_eq!(owed.deadline(), Some(51));
        assert_eq!(owed.flush(51, |_, _| panic!("nothing owed")), Some(Burst { waited: 0, lost: 1, ticks: 1 }));
        assert!(owed.is_empty());
        // Refused for good while owed: counted with the kept.
        owed.owe(1, 60);
        owed.owe(2, 60);
        assert_eq!(owed.flush(61, |_, owe| if id(owe) == 1 { Attempt::Refused } else { Attempt::Kept }), Some(Burst { waited: 1, lost: 1, ticks: 1 }));
        // Only gone: nothing to say.
        owed.owe(3, 70);
        assert_eq!(owed.flush(71, |_, _| Attempt::Gone), None);
        assert!(owed.is_empty());
    }

    #[test]
    fn only_room_is_waited_for() {
        assert!(for_room(Error::QueueFull));
        assert!(for_room(Error::OutOfMemory));
        assert!(for_room(Error::TooManyHandles));
        for error in [Error::PeerClosed, Error::InvalidHandle, Error::InvalidArgument, Error::AccessDenied, Error::WrongType] {
            assert!(!for_room(error), "{error:?}");
        }
    }
}
