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
use alloc::vec::Vec;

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

/// The most keeps owed at once (hold-rekeep-1's review): past it, a new
/// keep is counted lost - said in the burst's line - rather than the list
/// growing without limit while init takes nothing. Forgets always go in:
/// a forget dropped leaves a stale record, which a restart would serve
/// as a second copy of a client's channel; they are bounded anyway, by
/// the closes and the names taken back.
pub const OWED_MAX: usize = 4096;

#[derive(Debug, Default)]
pub struct Owed {
    /// What is owed under each name, and its place in the order owed.
    owed: BTreeMap<String, (u64, Owe)>,
    /// The names by their place: sent in the order they were owed.
    order: BTreeMap<u64, String>,
    next_place: u64,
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
        self.owed.get(&node_name(id)).is_some_and(|&(_, owe)| owe == Owe::Keep(id))
    }

    /// The open nodes whose keeps are owed, by number.
    pub fn keep_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.owed.values().filter_map(|&(_, owe)| match owe {
            Owe::Keep(id) => Some(id),
            Owe::Forget => None,
        })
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

    /// `owe` under `name`: in its place if something is owed there
    /// already (coalesced), else last - or, a keep with OWED_MAX owed,
    /// lost (a forget never).
    fn put(&mut self, name: String, owe: Owe, now: u64) {
        self.begin(now);
        if let Some(slot) = self.owed.get_mut(&name) {
            slot.1 = owe;
            return;
        }
        if owe != Owe::Forget && self.owed.len() >= OWED_MAX {
            self.lost += 1;
            return;
        }
        let place = self.next_place;
        self.next_place += 1;
        self.order.insert(place, name.clone());
        self.owed.insert(name, (place, owe));
    }

    /// Open node `id`'s keep is owed: init had no room for it (or others
    /// wait before it).
    pub fn owe(&mut self, id: u64, now: u64) {
        self.put(node_name(id), Owe::Keep(id), now);
    }

    /// The forget of `name` is owed: in place of a keep owed under it,
    /// which is then never sent.
    pub fn owe_forget(&mut self, name: String, now: u64) {
        self.put(name, Owe::Forget, now);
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

    /// Tries each owed keep or forget in the order owed with `attempt`
    /// (by name), until one finds no room. Then the rest wait: FIRST_WAIT
    /// if this flush sent any (init is taking them: drained as fast as it
    /// takes), else twice as long as before, at most MOST_WAIT. The
    /// burst, once nothing is owed any more: None while some still wait,
    /// or if none ever waited or was lost.
    pub fn flush(&mut self, now: u64, mut attempt: impl FnMut(&str, Owe) -> Attempt) -> Option<Burst> {
        self.since?;
        let mut sent_any = false;
        while let Some((&place, name)) = self.order.first_key_value() {
            let name = name.clone();
            let owe = self.owed[&name].1;
            match attempt(&name, owe) {
                Attempt::NoRoom => {
                    self.wait = if sent_any { FIRST_WAIT } else { (self.wait * 2).clamp(FIRST_WAIT, MOST_WAIT) };
                    self.next_try = now + self.wait;
                    return None;
                }
                Attempt::Kept => {
                    self.waited += 1;
                    sent_any = true;
                }
                Attempt::Gone => {}
                Attempt::Refused => self.lost += 1,
            }
            self.order.remove(&place);
            self.owed.remove(&name);
        }
        let since = self.since.take()?;
        let burst = Burst { waited: self.waited, lost: self.lost, ticks: now.saturating_sub(since) };
        (self.waited, self.lost) = (0, 0);
        (burst.waited > 0 || burst.lost > 0).then_some(burst)
    }
}

/// How long an open node waits before it is kept in the hold, in ticks
/// (fs-pages-1): 10 to 20 ms at 100 ticks a second.
pub const YOUNG_TICKS: u64 = 2;

/// Open nodes not kept in the hold yet (fs-pages-1).
///
/// Every OPEN sent init a keep, with a copy of the node's channel, and
/// every close a forget. A program that opens, reads and closes a file
/// in 60 us sent two messages to a process on the other CPU for nothing;
/// in a loop of them init's queue filled, the keeps and forgets waited
/// as owed (`Owed`), and the file service spent about 45% of its own time
/// going over them. So a node is kept once it has been open YOUNG_TICKS
/// - or at once when it is asked for anything past plain reads, writes
///   and its status (`plain`), or before any commit, or before the
///   service stops - and a node closed before that is never kept, nor
///   forgotten: no message at all.
///
/// What this gives up: a node younger than YOUNG_TICKS is not taken back
/// by a service started after this one *died* (a crash, a kill): its
/// client's next request on it fails, as one whose keep was owed when
/// init's queue was full always did. A clean stop keeps every node
/// first. No write is lost without a word: what the service held is
/// told at the next fsync by the crash mark, which does not depend on
/// the node being kept, and an fsync is a commit, before which every
/// young node is kept.
#[derive(Debug, Default)]
pub struct Young {
    /// Each young node, by number: the tick it was opened at.
    by_id: BTreeMap<u64, u64>,
    /// The same, in the order they age: (tick opened, number).
    by_age: alloc::collections::BTreeSet<(u64, u64)>,
}

impl Young {
    pub fn new() -> Young {
        Young::default()
    }

    /// Open node `id` opened at tick `now`: to be kept once it has aged.
    pub fn opened(&mut self, id: u64, now: u64) {
        if let Some(old) = self.by_id.insert(id, now) {
            self.by_age.remove(&(old, id));
        }
        self.by_age.insert((now, id));
    }

    /// Open node `id` closed: true if it was young (never kept: nothing
    /// to forget), false if it was kept (its forget is owed).
    pub fn closed(&mut self, id: u64) -> bool {
        self.take(id)
    }

    /// Open node `id` taken out to be kept now; true if it was young.
    pub fn take(&mut self, id: u64) -> bool {
        match self.by_id.remove(&id) {
            Some(since) => {
                self.by_age.remove(&(since, id));
                true
            }
            None => false,
        }
    }

    pub fn contains(&self, id: u64) -> bool {
        self.by_id.contains_key(&id)
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    /// When the oldest young node is to be kept, if there is one.
    pub fn deadline(&self) -> Option<u64> {
        self.by_age.first().map(|&(since, _)| since.saturating_add(YOUNG_TICKS))
    }

    pub fn due(&self, now: u64) -> bool {
        self.deadline().is_some_and(|when| now >= when)
    }

    /// The nodes that have aged by `now`, taken out, oldest first: to be
    /// kept now.
    pub fn aged(&mut self, now: u64) -> Vec<u64> {
        let mut aged = Vec::new();
        while let Some(&(since, id)) = self.by_age.first() {
            if now < since.saturating_add(YOUNG_TICKS) {
                break;
            }
            self.by_age.pop_first();
            self.by_id.remove(&id);
            aged.push(id);
        }
        aged
    }

    /// Every young node, taken out, oldest first: before a commit or a
    /// stop.
    pub fn all(&mut self) -> Vec<u64> {
        self.by_id.clear();
        core::mem::take(&mut self.by_age).into_iter().map(|(_, id)| id).collect()
    }
}

/// Whether a request on an open file's channel, `op` with `number`, may
/// leave its node young (`Young`): plain reads, writes, cuts and status.
/// Anything else - a mapping, a lock, a ring, a stream, an fsync, a
/// change of its modes or names, anything not known - keeps it first, so
/// whatever the request ties to the node is taken back with it.
pub fn plain(op: u8, number: u64) -> bool {
    use crate::protocol;
    match op {
        protocol::READ | protocol::READ_INTO | protocol::READ_INTO_AT | protocol::WRITE | protocol::WRITE_FROM | protocol::TRUNCATE | protocol::SPACE | protocol::ATTRS | protocol::ATTR_READ => true,
        protocol::STAT => number & protocol::STAT_SYNC == 0,
        _ => false,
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
        assert_eq!(tried, [(String::from("node.7"), 7)], "the first owed first");
        assert_eq!(owed.deadline(), Some(103));
        assert_eq!(owed.flush(103, |_, _| Attempt::NoRoom), None);
        assert_eq!(owed.deadline(), Some(107));
        // Room for one, then full again: the first is kept, in order -
        // and init taking them, the next try at once, not later.
        let mut tried = Vec::new();
        assert_eq!(owed.flush(107, |_, owe| { tried.push(id(owe)); if id(owe) == 7 { Attempt::Kept } else { Attempt::NoRoom } }), None);
        assert_eq!(tried, [7, 3]);
        assert!(!owed.owes_keep(7) && owed.owes_keep(3) && owed.owes_keep(5));
        assert_eq!(owed.deadline(), Some(107 + FIRST_WAIT));
        // Full again with nothing sent: doubling from the first wait.
        assert_eq!(owed.flush(108, |_, _| Attempt::NoRoom), None);
        assert_eq!(owed.deadline(), Some(110));
        // A node owed meanwhile joins the burst at its end, its time unchanged.
        owed.owe(9, 109);
        assert_eq!(owed.deadline(), Some(110));
        // The rest: one closed meanwhile, two kept; one line for all.
        let mut tried = Vec::new();
        let burst = owed.flush(110, |_, owe| { tried.push(id(owe)); if id(owe) == 3 { Attempt::Gone } else { Attempt::Kept } });
        assert_eq!(tried, [3, 5, 9]);
        assert_eq!(burst, Some(Burst { waited: 3, lost: 0, ticks: 10 }));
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
        assert_eq!(sent, [(String::from("node.4"), Owe::Forget), (String::from("node.6"), Owe::Keep(6)), (String::from("node.900"), Owe::Forget)], "in the order owed, the forget in its keep's place");
        assert_eq!(burst, Some(Burst { waited: 3, lost: 0, ticks: 1 }));
        // A forget alone, nothing else owed: a burst of its own, its time
        // set - never left owed with nothing to send it.
        owed.owe_forget(node_name(8), 20);
        assert!(!owed.is_empty());
        assert_eq!(owed.deadline(), Some(21));
        assert_eq!(owed.flush(21, |name, owe| { assert_eq!((name, owe), ("node.8", Owe::Forget)); Attempt::Kept }), Some(Burst { waited: 1, lost: 0, ticks: 1 }));
    }

    /// The review's case: a big rename's keeps are drained as fast as init
    /// takes them - a queue's worth a tick - not one queue's worth per
    /// longest wait.
    #[test]
    fn a_long_burst_drains_at_inits_pace() {
        let mut owed = Owed::new();
        for n in 0..1000 {
            owed.owe(n, 0);
        }
        assert_eq!(owed.keep_ids().count(), 1000);
        // Each flush at the deadline the one before left: `now` is set
        // at the top of every pass, and read after the loop.
        let mut now;
        let mut flushes = 0;
        let burst = loop {
            now = owed.deadline().unwrap();
            flushes += 1;
            // init has room for 32 a try.
            let mut room = 32;
            let got = owed.flush(now, |_, _| if room > 0 { room -= 1; Attempt::Kept } else { Attempt::NoRoom });
            if let Some(burst) = got {
                break burst;
            }
        };
        assert_eq!(burst.waited, 1000);
        assert_eq!(flushes, 32);
        assert_eq!(now, 32, "a tick a flush: about 1000/32 ticks in all");
    }

    #[test]
    fn past_the_most_owed_a_keep_is_counted_lost() {
        let mut owed = Owed::new();
        for n in 0..OWED_MAX as u64 {
            owed.owe(n, 0);
        }
        owed.owe(5, 0); // already owed: coalesced, not lost
        owed.owe(OWED_MAX as u64, 0);
        assert_eq!(owed.len(), OWED_MAX);
        // A forget past it still goes in, last: dropped, its stale record
        // would be served twice at a restart.
        owed.owe_forget(String::from("watch.1"), 0);
        assert_eq!(owed.len(), OWED_MAX + 1);
        let mut last = None;
        let burst = owed.flush(1, |name, owe| {
            last = Some((String::from(name), owe));
            Attempt::Kept
        });
        assert_eq!(last, Some((String::from("watch.1"), Owe::Forget)));
        assert_eq!(burst, Some(Burst { waited: OWED_MAX as u32 + 1, lost: 1, ticks: 1 }));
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

    #[test]
    fn a_node_closed_young_is_never_kept_nor_forgotten() {
        let mut young = Young::new();
        assert_eq!((young.deadline(), young.due(u64::MAX)), (None, false));
        young.opened(7, 100);
        young.opened(8, 101);
        assert_eq!(young.deadline(), Some(100 + YOUNG_TICKS));
        assert!(young.contains(7) && young.contains(8));
        // Closed before it aged: young, so nothing to forget.
        assert!(young.closed(7));
        assert!(!young.contains(7));
        // Closed again (or one never young): kept, its forget owed.
        assert!(!young.closed(7));
        assert!(!young.closed(99));
        assert_eq!(young.deadline(), Some(101 + YOUNG_TICKS));
        assert_eq!(young.len(), 1);
    }

    #[test]
    fn nodes_are_kept_once_they_have_aged_oldest_first() {
        let mut young = Young::new();
        young.opened(3, 10);
        young.opened(1, 10);
        young.opened(2, 11);
        young.opened(4, 13);
        assert!(!young.due(10 + YOUNG_TICKS - 1));
        assert_eq!(young.aged(10 + YOUNG_TICKS - 1), Vec::<u64>::new());
        assert!(young.due(10 + YOUNG_TICKS));
        // Exactly those opened YOUNG_TICKS ago or more, by age then number.
        assert_eq!(young.aged(11 + YOUNG_TICKS), [1, 3, 2]);
        assert!(!young.contains(1) && !young.contains(2) && young.contains(4));
        assert_eq!(young.deadline(), Some(13 + YOUNG_TICKS));
        // A node opened again under its number (never, but safe) ages
        // from the second time.
        young.opened(4, 20);
        assert_eq!(young.aged(13 + YOUNG_TICKS), Vec::<u64>::new());
        assert_eq!(young.aged(20 + YOUNG_TICKS), [4]);
        assert!(young.is_empty());
        assert_eq!(young.deadline(), None);
    }

    #[test]
    fn all_takes_every_young_node_and_take_one() {
        let mut young = Young::new();
        for (id, at) in [(5, 3), (6, 1), (7, 2)] {
            young.opened(id, at);
        }
        assert!(young.take(7));
        assert!(!young.take(7));
        assert_eq!(young.all(), [6, 5]);
        assert!(young.is_empty() && young.deadline().is_none());
        // Ticks near the end of u64 do not wrap into "due".
        young.opened(9, u64::MAX - 1);
        assert_eq!(young.deadline(), Some(u64::MAX));
        assert!(!young.due(u64::MAX - 1));
        assert_eq!(young.aged(u64::MAX), [9]);
    }

    #[test]
    fn only_plain_requests_leave_a_node_young() {
        use crate::protocol;
        for op in [protocol::READ, protocol::READ_INTO, protocol::READ_INTO_AT, protocol::WRITE, protocol::WRITE_FROM, protocol::TRUNCATE, protocol::SPACE, protocol::ATTRS, protocol::ATTR_READ] {
            assert!(plain(op, 0), "op {op}");
        }
        assert!(plain(protocol::STAT, 0));
        assert!(plain(protocol::WRITE, protocol::APPEND));
        // An fsync keeps it first, as does anything that ties more to it.
        assert!(!plain(protocol::STAT, protocol::STAT_SYNC));
        for op in [protocol::MAP, protocol::LOCK, protocol::FLOCK, protocol::CHMOD, protocol::CHOWN, protocol::UTIMES, protocol::OPEN, protocol::ATTR_WRITE, protocol::ATTR_REMOVE, 0, 255] {
            assert!(!plain(op, 0), "op {op}");
        }
    }
}

