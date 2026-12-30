//! Advisory locks (K261's next step, locks-1): `flock`'s and `fcntl`'s,
//! kept by the file service, in memory, for every store alike - TaajFS,
//! files in memory, FAT - since a lock is the service's, not the disk's.
//!
//! Two families, which never see each other (as on Linux):
//!
//!   - **FLOCK**: the whole file, shared or exclusive;
//!   - **LOCK** (fcntl's record locks): a range of bytes, to read
//!     (shared) or to write (exclusive). A lock over a range the same
//!     owner holds already replaces it there, splitting what it held;
//!     neighbouring ranges of the same kind are merged; an unlock may cut
//!     a hole.
//!
//! **The owner** of an flock is the channel of an open file or directory
//! (`nodes::NodeId`): every descriptor that shares it - a dup, one a
//! child was handed - as Linux's flock is owned by the open file.
//!
//! **An fcntl lock's owner** is the process, as POSIX says - but the
//! service sees channels, not processes. So the client says which
//! process it is: libc sends a key of its own, 64 random bits made once
//! per program, with each LOCK (`lock::DATA_OWNED`). Locks with the same
//! key are one owner's whichever descriptor took them - SQLite's two
//! connections to one database in one program never fight - and the
//! close of any channel a key used on a file lets go of every lock that
//! key holds on it: POSIX's rule. A program gets a key of its own, so a
//! child does not inherit its parent's locks. A key is not proof - a
//! program could send another's, if it knew it - but these locks are
//! advisory: only programs that ask are held to them. A LOCK without a
//! key (`lock::DATA`) is owned by its channel, as Linux's open file
//! description locks are. A lock asked for on the root's channels,
//! which everybody shares, is refused (BadRequest).
//!
//! **The same file**: the store's number for it, where a file can have
//! more than one name (`Store::identity`: TaajFS's inode table, J109) -
//! two names of one file share their locks - and otherwise the same path
//! (`nodes` keeps every open node's path right through renames and
//! removals). Worked out at each request, so a name that has become a
//! second name of a file since a lock was taken counts at once.
//!
//! **Let go** when the owner's channel closes (`release`) - the last
//! descriptor of it closed, or the program ended, or crashed.
//!
//! **Waiting** (FLOCK without NOWAIT, LOCK's SET_WAIT): the request is
//! not answered until the lock can be had. The service keeps the
//! waiter's reply channel (a `token` here); each time a lock is let go,
//! the waiters are looked at in the order they came, and each that can
//! now have its lock gets it, and its answer. **A waiter that gives up**
//! - its program interrupted by a signal (EINTR), or gone - closes its
//! answer channel: the service, watching it, drops the waiter, never
//! granting it (`cancel`). One that gave up just as it was granted is
//! found when its answer cannot be sent, and the lock is let go again
//! (`settle`).
//!
//! **Deadlock**: before a request waits, the owners in its way are
//! followed - what each of them is waiting for, and what is in the way of
//! that - and if that comes back to the one asking, waiting would never
//! end: Deadlock (EDEADLK), as Linux says it for POSIX locks. It sees
//! every wait in this service, for either family; not one through
//! another service's files, which it does not know about.

use alloc::vec::Vec;

use crate::nodes::{NodeId, Nodes, ROOT, ROOT_READ_ONLY};
use crate::Store;
use crate::protocol::{flock, lock, Request, Status, FLOCK, LOCK};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Flock,
    Record,
}

/// Who holds a lock: the channel it was taken through, and for fcntl's
/// the process's key, if it sent one. Two owners are one when both have
/// a key and it is the same; otherwise when the channel is.
#[derive(Debug, Clone, Copy)]
struct Owner {
    node: NodeId,
    key: Option<u64>,
}

impl PartialEq for Owner {
    fn eq(&self, other: &Owner) -> bool {
        match (self.key, other.key) {
            (Some(mine), Some(theirs)) => mine == theirs,
            (None, None) => self.node == other.node,
            _ => false,
        }
    }
}

impl Owner {
    fn channel(node: NodeId) -> Owner {
        Owner { node, key: None }
    }
}

/// One lock: who holds it (or wants it), on what bytes, of what kind.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lock {
    owner: Owner,
    family: Family,
    write: bool,
    start: u64,
    /// Past the last byte; u64::MAX for "to the end, however far".
    end: u64,
}

impl Lock {
    fn overlaps(&self, other: &Lock) -> bool {
        self.start < other.end && other.start < self.end
    }
}

struct Waiter {
    token: u64,
    want: Lock,
}

/// What a request comes to: an answer now (its length in the reply), or
/// a wait - the token its answer will be sent under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Answer(usize),
    Wait(u64),
}

/// Every lock the service holds for its clients, and every request
/// waiting for one.
#[derive(Default)]
pub struct Locks {
    held: Vec<Lock>,
    waiting: Vec<Waiter>,
    next: u64,
    /// The keys each channel took fcntl locks with: its close lets go of
    /// what they hold on its file.
    keys: Vec<(NodeId, u64)>,
    /// Waiters woken whose answers have not yet been sent (`settle`).
    granted: Vec<(u64, Lock)>,
}

impl Locks {
    pub const fn new() -> Locks {
        Locks { held: Vec::new(), waiting: Vec::new(), next: 0, keys: Vec::new(), granted: Vec::new() }
    }

    /// Whether `message` is a request for this module.
    pub fn asks(message: &[u8]) -> bool {
        matches!(message.first(), Some(&FLOCK) | Some(&LOCK))
    }

    /// How many requests wait for a lock.
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }

    /// A FLOCK or LOCK on node `node`'s channel: answered now in `reply`,
    /// or left waiting. With it, the tokens of waiters an unlock let have
    /// their locks: each is answered Ok.
    pub fn serve(&mut self, nodes: &Nodes, store: &mut impl Store, node: NodeId, message: &[u8], reply: &mut [u8]) -> (Outcome, Vec<u64>) {
        let files = self.files(nodes, store, &[node]);
        let mut woken = Vec::new();
        let outcome = match self.request(&files, node, message, reply, &mut woken) {
            Ok(outcome) => outcome,
            Err(status) => {
                reply[0] = status as u8;
                Outcome::Answer(1)
            }
        };
        (outcome, woken)
    }

    fn request(&mut self, files: &Files, node: NodeId, message: &[u8], reply: &mut [u8], woken: &mut Vec<u64>) -> Result<Outcome, Status> {
        let request = Request::decode(message).ok_or(Status::BadRequest)?;
        // A lock needs an owner of its own: an opened file or directory,
        // not the root's channels, which every client shares.
        if node == ROOT || node == ROOT_READ_ONLY || !files.open(node) || !request.name.is_empty() {
            return Err(Status::BadRequest);
        }
        let ok = |reply: &mut [u8]| {
            reply[0] = Status::Ok as u8;
            Ok(Outcome::Answer(1))
        };
        match request.op {
            FLOCK => {
                let flags = request.number;
                let kind = flags & (flock::SHARED | flock::EXCLUSIVE | flock::UNLOCK);
                if flags & !(flock::SHARED | flock::EXCLUSIVE | flock::UNLOCK | flock::NOWAIT) != 0 || kind.count_ones() != 1 {
                    return Err(Status::BadRequest);
                }
                if kind == flock::UNLOCK {
                    self.held.retain(|held| !(held.owner == Owner::channel(node) && held.family == Family::Flock));
                    woken.extend(self.wake(files));
                    return ok(reply);
                }
                let want = Lock { owner: Owner::channel(node), family: Family::Flock, write: kind == flock::EXCLUSIVE, start: 0, end: u64::MAX };
                Ok(self.acquire(files, want, flags & flock::NOWAIT != 0, reply))
            }
            LOCK => {
                let key = match request.data.len() {
                    lock::DATA => None,
                    lock::DATA_OWNED => Some(u64::from_le_bytes(request.data[lock::DATA..].try_into().unwrap_or([0; 8]))),
                    _ => return Err(Status::BadRequest),
                };
                let kind = request.data[0];
                let number = |at: usize| u64::from_le_bytes(request.data[at..at + 8].try_into().unwrap_or([0; 8]));
                let (start, length) = (number(1), number(9));
                let end = match length {
                    0 => u64::MAX,
                    length => start.checked_add(length).ok_or(Status::BadRequest)?,
                };
                if kind > lock::UNLOCK {
                    return Err(Status::BadRequest);
                }
                let owner = Owner { node, key };
                if let Some(key) = key {
                    if !self.keys.contains(&(node, key)) {
                        self.keys.push((node, key));
                    }
                }
                let want = Lock { owner, family: Family::Record, write: kind == lock::WRITE, start, end };
                // A write lock needs the file open to write, as POSIX
                // says (EBADF); flock's do not.
                if want.write && request.number != lock::GET && files.read_only(node) {
                    return Err(Status::ReadOnly);
                }
                match request.number {
                    lock::GET if kind == lock::UNLOCK => Err(Status::BadRequest),
                    lock::GET => {
                        // The first lock in the way, or none: UNLOCK, and
                        // the range asked about.
                        let found = self.conflicts(files, &want).next().copied();
                        let (kind, start, end) = match found {
                            Some(held) => (if held.write { lock::WRITE } else { lock::READ }, held.start, held.end),
                            None => (lock::UNLOCK, want.start, want.end),
                        };
                        reply[0] = Status::Ok as u8;
                        reply[1] = kind;
                        reply[2..10].copy_from_slice(&start.to_le_bytes());
                        let length = if end == u64::MAX { 0 } else { end - start };
                        reply[10..18].copy_from_slice(&length.to_le_bytes());
                        Ok(Outcome::Answer(18))
                    }
                    lock::SET | lock::SET_WAIT if kind == lock::UNLOCK => {
                        self.cut(owner, Family::Record, start, end);
                        woken.extend(self.wake(files));
                        ok(reply)
                    }
                    lock::SET | lock::SET_WAIT => Ok(self.acquire(files, want, request.number == lock::SET, reply)),
                    _ => Err(Status::BadRequest),
                }
            }
            _ => Err(Status::BadRequest),
        }
    }

    /// The lock, now (Ok); refused (WouldBlock) if it may not wait; or
    /// waiting - unless that would never end (Deadlock).
    fn acquire(&mut self, files: &Files, want: Lock, nowait: bool, reply: &mut [u8]) -> Outcome {
        let status = if self.conflicts(files, &want).next().is_none() {
            self.apply(want);
            Status::Ok
        } else if nowait {
            Status::WouldBlock
        } else if self.deadlocks(files, &want) {
            Status::Deadlock
        } else {
            let token = self.next;
            self.next += 1;
            self.waiting.push(Waiter { token, want });
            return Outcome::Wait(token);
        };
        reply[0] = status as u8;
        Outcome::Answer(1)
    }

    /// The locks other owners hold on the same file that `want` may not
    /// be had with: overlapping, of its family, one of them a writer's.
    fn conflicts<'a>(&'a self, files: &'a Files, want: &'a Lock) -> impl Iterator<Item = &'a Lock> + 'a {
        self.held.iter().filter(move |held| {
            held.owner != want.owner
                && held.family == want.family
                && (held.write || want.write)
                && held.overlaps(want)
                && files.same(held.owner.node, want.owner.node)
        })
    }

    /// Whether `want`, waiting, would wait for ever: an owner in its way
    /// waits - perhaps through others - for its own owner.
    fn deadlocks(&self, files: &Files, want: &Lock) -> bool {
        let mut seen: Vec<Owner> = Vec::new();
        let mut next: Vec<Owner> = self.conflicts(files, want).map(|held| held.owner).collect();
        while let Some(owner) = next.pop() {
            if owner == want.owner {
                return true;
            }
            if seen.contains(&owner) {
                continue;
            }
            seen.push(owner);
            for waiter in self.waiting.iter().filter(|waiter| waiter.want.owner == owner) {
                next.extend(self.conflicts(files, &waiter.want).map(|held| held.owner));
            }
        }
        false
    }

    /// Takes the lock: an flock in place of the owner's flock; a record
    /// lock in place of what the owner held of those bytes, merged with
    /// its neighbours of the same kind.
    fn apply(&mut self, want: Lock) {
        match want.family {
            Family::Flock => self.held.retain(|held| !(held.owner == want.owner && held.family == Family::Flock)),
            Family::Record => self.cut(want.owner, Family::Record, want.start, want.end),
        }
        self.held.push(want);
        if want.family == Family::Record {
            self.merge(want.owner);
        }
    }

    /// The owner's locks of `family` no longer cover start..end: each
    /// that did is cut back, or split in two.
    fn cut(&mut self, owner: Owner, family: Family, start: u64, end: u64) {
        let gap = Lock { owner, family, write: false, start, end };
        let mut kept = Vec::with_capacity(self.held.len() + 1);
        for held in self.held.drain(..) {
            if held.owner != owner || held.family != family || !held.overlaps(&gap) {
                kept.push(held);
                continue;
            }
            if held.start < start {
                kept.push(Lock { end: start, ..held });
            }
            if end < held.end {
                kept.push(Lock { start: end, ..held });
            }
        }
        self.held = kept;
    }

    /// The owner's record locks that touch, of the same kind, made one.
    fn merge(&mut self, owner: Owner) {
        let (mut mine, others): (Vec<Lock>, Vec<Lock>) =
            self.held.drain(..).partition(|held| held.owner == owner && held.family == Family::Record);
        mine.sort_by_key(|held| held.start);
        let mut merged: Vec<Lock> = Vec::with_capacity(mine.len());
        for held in mine {
            match merged.last_mut() {
                Some(last) if last.write == held.write && last.end >= held.start => last.end = last.end.max(held.end),
                _ => merged.push(held),
            }
        }
        self.held = others;
        self.held.extend(merged);
    }

    /// The waiters, in the order they came, that may now have their
    /// locks: each takes it, and its token is returned, to be answered.
    fn wake(&mut self, files: &Files) -> Vec<u64> {
        let mut woken = Vec::new();
        let mut index = 0;
        while index < self.waiting.len() {
            let want = self.waiting[index].want;
            if self.conflicts(files, &want).next().is_none() {
                let waiter = self.waiting.remove(index);
                self.apply(want);
                self.granted.push((waiter.token, want));
                woken.push(waiter.token);
            } else {
                index += 1;
            }
        }
        woken
    }

    /// Node `node`'s channel closed: every lock it held is let go, and
    /// its waits end. Returns the waiters that may now have their locks
    /// (to be answered Ok), and those of `node` that end unanswered (their
    /// reply channels to be closed). Before the node leaves `nodes`.
    pub fn release(&mut self, nodes: &Nodes, store: &mut impl Store, node: NodeId) -> (Vec<u64>, Vec<u64>) {
        // No lock held and none waited for (fs-small-1): nothing to let
        // go, and no file to look up - each close walked its path for
        // `files` before.
        if self.held.is_empty() && self.waiting.is_empty() {
            self.keys.retain(|(on, _)| *on != node);
            return (Vec::new(), Vec::new());
        }
        let files = self.files(nodes, store, &[node]);
        let had = self.held.len();
        // What it held through this channel, and - POSIX's rule - every
        // fcntl lock of each key it used, on its file.
        let keys: Vec<u64> = self.keys.iter().filter(|(on, _)| *on == node).map(|&(_, key)| key).collect();
        self.held.retain(|held| {
            let through = held.owner.node == node && held.owner.key.is_none();
            let keyed = held.family == Family::Record
                && held.owner.key.is_some_and(|key| keys.contains(&key))
                && files.same(held.owner.node, node);
            !(through || keyed)
        });
        self.keys.retain(|(on, _)| *on != node);
        let mut ended = Vec::new();
        self.waiting.retain(|waiter| {
            let mine = waiter.want.owner.node == node;
            if mine {
                ended.push(waiter.token);
            }
            !mine
        });
        let woken = if self.held.len() != had { self.wake(&files) } else { Vec::new() };
        (woken, ended)
    }

    /// The waiter `token` gave up - its answer channel closed: a signal
    /// cut its wait short (EINTR), or its program ended. It is dropped,
    /// never granted. Returns any waiters that may now have their locks.
    pub fn cancel(&mut self, nodes: &Nodes, store: &mut impl Store, token: u64) -> Vec<u64> {
        let before = self.waiting.len();
        self.waiting.retain(|waiter| waiter.token != token);
        if self.waiting.len() == before {
            return Vec::new();
        }
        let files = self.files(nodes, store, &[]);
        self.wake(&files)
    }

    /// The waiter `token`, woken, was told (`delivered`) - or its answer
    /// channel had closed meanwhile, and it never will be: then the lock
    /// it was given is let go again, as if never granted (what it took
    /// the place of, of the owner's own, is not given back). Returns any
    /// waiters that may now have their locks.
    pub fn settle(&mut self, nodes: &Nodes, store: &mut impl Store, token: u64, delivered: bool) -> Vec<u64> {
        let Some(at) = self.granted.iter().position(|(granted, _)| *granted == token) else { return Vec::new() };
        let (_, lock) = self.granted.remove(at);
        if delivered {
            return Vec::new();
        }
        match lock.family {
            Family::Flock => self.held.retain(|held| !(held.owner == lock.owner && held.family == Family::Flock)),
            Family::Record => self.cut(lock.owner, Family::Record, lock.start, lock.end),
        }
        let files = self.files(nodes, store, &[]);
        self.wake(&files)
    }

    /// Which file each node a lock or a wait names is open on, and
    /// `more`'s: worked out now, since a name may have become a second
    /// name of a file (a hard link) since the lock was taken.
    fn files(&self, nodes: &Nodes, store: &mut impl Store, more: &[NodeId]) -> Files {
        let mut ids: Vec<NodeId> = self.held.iter().map(|held| held.owner.node).collect();
        ids.extend(self.waiting.iter().map(|waiter| waiter.want.owner.node));
        ids.extend_from_slice(more);
        ids.sort_unstable();
        ids.dedup();
        let mut files = Files { known: Vec::with_capacity(ids.len()) };
        for id in ids {
            if let Some(node) = nodes.get(id) {
                let file = match store.identity(&node.path) {
                    Some(number) => File::Numbered(number),
                    None => File::Named(node.path.clone()),
                };
                files.known.push((id, file, node.access == crate::Access::ReadOnly));
            }
        }
        files
    }
}

/// Which file a node is open on: the store's number for it, where a file
/// can have more than one name (`Store::identity`), or its path.
#[derive(Debug, Clone, PartialEq, Eq)]
enum File {
    Numbered(u64),
    Named(alloc::string::String),
}

/// The files of the nodes a request concerns (`Locks::files`), and
/// whether each was opened only to read.
struct Files {
    known: Vec<(NodeId, File, bool)>,
}

impl Files {
    fn of(&self, node: NodeId) -> Option<&(NodeId, File, bool)> {
        self.known.iter().find(|(id, _, _)| *id == node)
    }

    /// Whether two nodes are open on one file.
    fn same(&self, a: NodeId, b: NodeId) -> bool {
        a == b || matches!((self.of(a), self.of(b)), (Some((_, x, _)), Some((_, y, _))) if x == y)
    }

    fn open(&self, node: NodeId) -> bool {
        self.of(node).is_some()
    }

    fn read_only(&self, node: NodeId) -> bool {
        self.of(node).is_some_and(|(_, _, read_only)| *read_only)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{self, MESSAGE_MAX};
    use crate::{RamStore, Store};

    fn open(nodes: &mut Nodes, store: &mut impl Store, name: &str) -> NodeId {
        let mut message = [0u8; MESSAGE_MAX];
        let length = Request::new(protocol::OPEN, name, protocol::open::READ | protocol::open::WRITE).encode(&mut message).expect("fits");
        let mut reply = [0u8; MESSAGE_MAX];
        let (_, node) = nodes.open(store, ROOT, &message[..length], &mut reply);
        node.expect("opened")
    }

    /// A store with the files a and b, and the table.
    fn setup() -> (RamStore, Nodes) {
        let mut store = RamStore::new();
        for name in ["a", "b"] {
            store.write(name, 0, b"0123456789").expect("written");
        }
        let nodes = Nodes::new(&mut store);
        (store, nodes)
    }

    fn ask(locks: &mut Locks, nodes: &Nodes, store: &mut impl Store, node: NodeId, op: u8, number: u64, data: &[u8]) -> (Outcome, Vec<u8>, Vec<u64>) {
        let mut message = [0u8; MESSAGE_MAX];
        let length = Request { op, name: "", number, data }.encode(&mut message).expect("fits");
        let mut reply = [0u8; MESSAGE_MAX];
        let (outcome, woken) = locks.serve(nodes, store, node, &message[..length], &mut reply);
        let bytes = match outcome {
            Outcome::Answer(n) => reply[..n].to_vec(),
            Outcome::Wait(_) => Vec::new(),
        };
        (outcome, bytes, woken)
    }

    fn flock(locks: &mut Locks, nodes: &Nodes, store: &mut impl Store, node: NodeId, flags: u64) -> (Outcome, Option<Status>, Vec<u64>) {
        let (outcome, bytes, woken) = ask(locks, nodes, store, node, FLOCK, flags, &[]);
        (outcome, bytes.first().map(|&b| Status::from_u8(b)), woken)
    }

    fn range(kind: u8, start: u64, length: u64) -> [u8; lock::DATA] {
        let mut data = [0u8; lock::DATA];
        data[0] = kind;
        data[1..9].copy_from_slice(&start.to_le_bytes());
        data[9..17].copy_from_slice(&length.to_le_bytes());
        data
    }

    fn set(locks: &mut Locks, nodes: &Nodes, store: &mut impl Store, node: NodeId, command: u64, kind: u8, start: u64, length: u64) -> (Outcome, Option<Status>, Vec<u64>) {
        let (outcome, bytes, woken) = ask(locks, nodes, store, node, LOCK, command, &range(kind, start, length));
        (outcome, bytes.first().map(|&b| Status::from_u8(b)), woken)
    }

    /// F_GETLK: the type, start and length in the way.
    fn get(locks: &mut Locks, nodes: &Nodes, store: &mut impl Store, node: NodeId, kind: u8, start: u64, length: u64) -> (u8, u64, u64) {
        let (_, bytes, _) = ask(locks, nodes, store, node, LOCK, lock::GET, &range(kind, start, length));
        assert_eq!(Status::from_u8(bytes[0]), Status::Ok);
        let number = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
        (bytes[1], number(2), number(10))
    }

    const OK: Option<Status> = Some(Status::Ok);
    const NOW: Outcome = Outcome::Answer(1);

    #[test]
    fn shared_locks_share_and_an_exclusive_one_waits_for_them() {
        let (mut store, mut nodes) = setup();
        let (x, y, z) = (open(&mut nodes, &mut store, "a"), open(&mut nodes, &mut store, "a"), open(&mut nodes, &mut store, "a"));
        let mut locks = Locks::new();
        assert_eq!(flock(&mut locks, &nodes, &mut store, x, flock::SHARED), (NOW, OK, vec![]));
        assert_eq!(flock(&mut locks, &nodes, &mut store, y, flock::SHARED), (NOW, OK, vec![]));
        assert_eq!(flock(&mut locks, &nodes, &mut store, z, flock::EXCLUSIVE | flock::NOWAIT).1, Some(Status::WouldBlock));
        let (waits, _, _) = flock(&mut locks, &nodes, &mut store, z, flock::EXCLUSIVE);
        let Outcome::Wait(token) = waits else { panic!("the exclusive lock should wait: {waits:?}") };
        // One shared lock let go: still the other's in the way.
        assert_eq!(flock(&mut locks, &nodes, &mut store, x, flock::UNLOCK), (NOW, OK, vec![]));
        // The last let go: the waiter has it, and is answered.
        assert_eq!(flock(&mut locks, &nodes, &mut store, y, flock::UNLOCK), (NOW, OK, vec![token]));
        assert_eq!(flock(&mut locks, &nodes, &mut store, x, flock::SHARED | flock::NOWAIT).1, Some(Status::WouldBlock));
        // Another file is another lock.
        let other = open(&mut nodes, &mut store, "b");
        assert_eq!(flock(&mut locks, &nodes, &mut store, other, flock::EXCLUSIVE | flock::NOWAIT).1, OK);
    }

    #[test]
    fn a_closed_channel_lets_go_and_its_waits_end() {
        let (mut store, mut nodes) = setup();
        let (x, y, z) = (open(&mut nodes, &mut store, "a"), open(&mut nodes, &mut store, "a"), open(&mut nodes, &mut store, "a"));
        let mut locks = Locks::new();
        assert_eq!(flock(&mut locks, &nodes, &mut store, x, flock::EXCLUSIVE).1, OK);
        let Outcome::Wait(first) = flock(&mut locks, &nodes, &mut store, y, flock::EXCLUSIVE).0 else { panic!() };
        let Outcome::Wait(second) = flock(&mut locks, &nodes, &mut store, z, flock::SHARED).0 else { panic!() };
        assert_eq!(locks.waiting(), 2);
        // y goes before it is served: its wait ends; nothing is let go.
        assert_eq!(locks.release(&nodes, &mut store, y), (vec![], vec![first]));
        nodes.close(&mut store, y);
        // x's program ends: z, waiting, has the file.
        assert_eq!(locks.release(&nodes, &mut store, x), (vec![second], vec![]));
        nodes.close(&mut store, x);
        assert_eq!(locks.waiting(), 0);
        assert_eq!(set(&mut locks, &nodes, &mut store, z, lock::SET, lock::WRITE, 0, 0).1, OK, "flock and fcntl locks do not see each other");
    }

    #[test]
    fn ranges_split_merge_and_say_who_is_in_the_way() {
        let (mut store, mut nodes) = setup();
        let (x, y) = (open(&mut nodes, &mut store, "a"), open(&mut nodes, &mut store, "a"));
        let mut locks = Locks::new();
        // x writes 0..100; reading 100.. is anyone's.
        assert_eq!(set(&mut locks, &nodes, &mut store, x, lock::SET, lock::WRITE, 0, 100).1, OK);
        assert_eq!(set(&mut locks, &nodes, &mut store, y, lock::SET, lock::READ, 100, 0).1, OK);
        assert_eq!(set(&mut locks, &nodes, &mut store, y, lock::SET, lock::READ, 99, 1).1, Some(Status::WouldBlock));
        assert_eq!(get(&mut locks, &nodes, &mut store, y, lock::READ, 50, 10), (lock::WRITE, 0, 100), "F_GETLK: the holder's whole lock");
        assert_eq!(get(&mut locks, &nodes, &mut store, x, lock::WRITE, 150, 10), (lock::READ, 100, 0), "to the end");
        assert_eq!(get(&mut locks, &nodes, &mut store, x, lock::WRITE, 0, 50), (lock::UNLOCK, 0, 50), "its own lock is not in its way");
        // x unlocks 40..60: two locks left, and the hole is free.
        assert_eq!(set(&mut locks, &nodes, &mut store, x, lock::SET, lock::UNLOCK, 40, 20).1, OK);
        assert_eq!(get(&mut locks, &nodes, &mut store, y, lock::WRITE, 40, 20), (lock::UNLOCK, 40, 20), "the hole is free");
        assert_eq!(get(&mut locks, &nodes, &mut store, y, lock::WRITE, 45, 10), (lock::UNLOCK, 45, 10));
        assert_eq!(get(&mut locks, &nodes, &mut store, y, lock::READ, 30, 20), (lock::WRITE, 0, 40));
        assert_eq!(get(&mut locks, &nodes, &mut store, y, lock::READ, 55, 10), (lock::WRITE, 60, 40));
        // x writes 40..60 again: one lock 0..100, merged.
        assert_eq!(set(&mut locks, &nodes, &mut store, x, lock::SET, lock::WRITE, 40, 20).1, OK);
        assert_eq!(get(&mut locks, &nodes, &mut store, y, lock::READ, 50, 1), (lock::WRITE, 0, 100));
        // x makes 20..30 a read lock: three of its own, and y may read there.
        assert_eq!(set(&mut locks, &nodes, &mut store, x, lock::SET, lock::READ, 20, 10).1, OK);
        assert_eq!(get(&mut locks, &nodes, &mut store, y, lock::READ, 20, 10), (lock::UNLOCK, 20, 10));
        assert_eq!(get(&mut locks, &nodes, &mut store, y, lock::READ, 10, 20), (lock::WRITE, 0, 20));
        assert_eq!(get(&mut locks, &nodes, &mut store, y, lock::WRITE, 20, 10), (lock::READ, 20, 10));
    }

    #[test]
    fn a_waiter_is_woken_when_its_range_is_let_go() {
        let (mut store, mut nodes) = setup();
        let (x, y, z) = (open(&mut nodes, &mut store, "a"), open(&mut nodes, &mut store, "a"), open(&mut nodes, &mut store, "a"));
        let mut locks = Locks::new();
        assert_eq!(set(&mut locks, &nodes, &mut store, x, lock::SET, lock::WRITE, 0, 10).1, OK);
        assert_eq!(set(&mut locks, &nodes, &mut store, x, lock::SET, lock::WRITE, 20, 10).1, OK);
        let Outcome::Wait(first) = set(&mut locks, &nodes, &mut store, y, lock::SET_WAIT, lock::READ, 5, 20).0 else { panic!() };
        let Outcome::Wait(second) = set(&mut locks, &nodes, &mut store, z, lock::SET_WAIT, lock::WRITE, 0, 5).0 else { panic!() };
        // 0..10 let go: z, which wanted 0..5, has it; y still meets 20..30.
        assert_eq!(set(&mut locks, &nodes, &mut store, x, lock::SET, lock::UNLOCK, 0, 10), (NOW, OK, vec![second]));
        // 20..30 let go too: y has 5..25.
        assert_eq!(set(&mut locks, &nodes, &mut store, x, lock::SET, lock::UNLOCK, 20, 10), (NOW, OK, vec![first]));
        assert_eq!(get(&mut locks, &nodes, &mut store, x, lock::WRITE, 0, 0), (lock::WRITE, 0, 5), "z's, first in the file");
        assert_eq!(get(&mut locks, &nodes, &mut store, z, lock::WRITE, 5, 0), (lock::READ, 5, 20));
    }

    #[test]
    fn two_waiting_for_each_other_is_a_deadlock() {
        let (mut store, mut nodes) = setup();
        let (x, y, z) = (open(&mut nodes, &mut store, "a"), open(&mut nodes, &mut store, "a"), open(&mut nodes, &mut store, "a"));
        let mut locks = Locks::new();
        assert_eq!(set(&mut locks, &nodes, &mut store, x, lock::SET, lock::WRITE, 0, 1).1, OK);
        assert_eq!(set(&mut locks, &nodes, &mut store, y, lock::SET, lock::WRITE, 1, 1).1, OK);
        // x waits for y's byte; y asking for x's would wait for x: never.
        let Outcome::Wait(token) = set(&mut locks, &nodes, &mut store, x, lock::SET_WAIT, lock::WRITE, 1, 1).0 else { panic!() };
        assert_eq!(set(&mut locks, &nodes, &mut store, y, lock::SET_WAIT, lock::WRITE, 0, 1).1, Some(Status::Deadlock));
        // Through a third: z holds 2, y waits for it, and z asking for 0 (x's, who waits for y) is a cycle.
        assert_eq!(set(&mut locks, &nodes, &mut store, z, lock::SET, lock::WRITE, 2, 1).1, OK);
        let Outcome::Wait(_) = set(&mut locks, &nodes, &mut store, y, lock::SET_WAIT, lock::WRITE, 2, 1).0 else { panic!() };
        assert_eq!(set(&mut locks, &nodes, &mut store, z, lock::SET_WAIT, lock::WRITE, 0, 1).1, Some(Status::Deadlock));
        // No cycle: a reader of 5 waits for nothing.
        assert_eq!(set(&mut locks, &nodes, &mut store, z, lock::SET_WAIT, lock::READ, 5, 1).1, OK);
        // flock's too: two shared holders both wanting the file to themselves.
        let (p, q) = (open(&mut nodes, &mut store, "b"), open(&mut nodes, &mut store, "b"));
        assert_eq!(flock(&mut locks, &nodes, &mut store, p, flock::SHARED).1, OK);
        assert_eq!(flock(&mut locks, &nodes, &mut store, q, flock::SHARED).1, OK);
        let Outcome::Wait(_) = flock(&mut locks, &nodes, &mut store, p, flock::EXCLUSIVE).0 else { panic!() };
        assert_eq!(flock(&mut locks, &nodes, &mut store, q, flock::EXCLUSIVE).1, Some(Status::Deadlock));
        let _ = token;
    }

    #[test]
    fn two_names_of_one_file_share_their_locks() {
        use crate::DiskStore;
        use taajfs::{format_volume, MemDevice};
        let mut device = MemDevice::new(512);
        format_volume(&mut device, 512).unwrap();
        let mut store = DiskStore::mount(device).unwrap();
        store.write("a", 0, b"0123456789").expect("written");
        store.write("c", 0, b"other").expect("written");
        let mut nodes = Nodes::new(&mut store);
        let mut locks = Locks::new();
        let x = open(&mut nodes, &mut store, "a");
        assert_eq!(flock(&mut locks, &nodes, &mut store, x, flock::EXCLUSIVE).1, OK);
        assert_eq!(set(&mut locks, &nodes, &mut store, x, lock::SET, lock::WRITE, 0, 10).1, OK);
        // A second name, made after the lock: the same file.
        store.link("a", "b").expect("linked");
        let y = open(&mut nodes, &mut store, "b");
        assert_eq!(flock(&mut locks, &nodes, &mut store, y, flock::SHARED | flock::NOWAIT).1, Some(Status::WouldBlock), "flock through the other name");
        assert_eq!(get(&mut locks, &nodes, &mut store, y, lock::READ, 5, 1), (lock::WRITE, 0, 10), "F_GETLK through the other name");
        // Another file is not.
        let z = open(&mut nodes, &mut store, "c");
        assert_eq!(flock(&mut locks, &nodes, &mut store, z, flock::EXCLUSIVE | flock::NOWAIT).1, OK);
        // Through the second name, waiting for the first: woken when it goes.
        let Outcome::Wait(token) = flock(&mut locks, &nodes, &mut store, y, flock::EXCLUSIVE).0 else { panic!("y should wait") };
        assert_eq!(locks.release(&nodes, &mut store, x), (vec![token], vec![]));
    }

    #[test]
    fn a_waiter_that_gives_up_is_never_granted_and_the_next_is() {
        let (mut store, mut nodes) = setup();
        let (x, y, z) = (open(&mut nodes, &mut store, "a"), open(&mut nodes, &mut store, "a"), open(&mut nodes, &mut store, "a"));
        let mut locks = Locks::new();
        assert_eq!(set(&mut locks, &nodes, &mut store, x, lock::SET, lock::WRITE, 0, 1).1, OK);
        let Outcome::Wait(first) = set(&mut locks, &nodes, &mut store, y, lock::SET_WAIT, lock::WRITE, 0, 1).0 else { panic!() };
        let Outcome::Wait(second) = set(&mut locks, &nodes, &mut store, z, lock::SET_WAIT, lock::WRITE, 0, 1).0 else { panic!() };
        // y's program is interrupted (EINTR): its wait is dropped.
        assert_eq!(locks.cancel(&nodes, &mut store, first), vec![]);
        assert_eq!(locks.waiting(), 1);
        // x lets go: z, not y, has it.
        assert_eq!(set(&mut locks, &nodes, &mut store, x, lock::SET, lock::UNLOCK, 0, 1), (NOW, OK, vec![second]));
        assert_eq!(locks.settle(&nodes, &mut store, second, true), vec![]);
        assert_eq!(get(&mut locks, &nodes, &mut store, x, lock::WRITE, 0, 1).0, lock::WRITE, "z's");
        assert_eq!(get(&mut locks, &nodes, &mut store, z, lock::WRITE, 0, 1).0, lock::UNLOCK, "z's own");
        // A grant that cannot be told - its waiter gave up just then - is let go again.
        let Outcome::Wait(third) = set(&mut locks, &nodes, &mut store, y, lock::SET_WAIT, lock::WRITE, 0, 1).0 else { panic!() };
        let Outcome::Wait(fourth) = set(&mut locks, &nodes, &mut store, x, lock::SET_WAIT, lock::READ, 0, 1).0 else { panic!() };
        assert_eq!(set(&mut locks, &nodes, &mut store, z, lock::SET, lock::UNLOCK, 0, 1), (NOW, OK, vec![third]));
        assert_eq!(locks.settle(&nodes, &mut store, third, false), vec![fourth], "y's lock let go again: x, waiting, has its own");
        assert_eq!(get(&mut locks, &nodes, &mut store, z, lock::WRITE, 0, 1).0, lock::READ, "x's read lock, not y's write lock");
        assert_eq!(locks.cancel(&nodes, &mut store, 999), vec![], "a token not waiting: nothing");
    }

    fn keyed(locks: &mut Locks, nodes: &Nodes, store: &mut impl Store, node: NodeId, command: u64, kind: u8, start: u64, length: u64, key: u64) -> (Outcome, Option<Status>) {
        let mut data = [0u8; lock::DATA_OWNED];
        data[..lock::DATA].copy_from_slice(&range(kind, start, length));
        data[lock::DATA..].copy_from_slice(&key.to_le_bytes());
        let (outcome, bytes, _) = ask(locks, nodes, store, node, LOCK, command, &data);
        (outcome, bytes.first().map(|&b| Status::from_u8(b)))
    }

    #[test]
    fn a_process_key_owns_its_locks_on_every_channel_and_any_close_lets_go() {
        let (mut store, mut nodes) = setup();
        let (a1, a2, b1) = (open(&mut nodes, &mut store, "a"), open(&mut nodes, &mut store, "a"), open(&mut nodes, &mut store, "a"));
        let mut locks = Locks::new();
        const ME: u64 = 0x1111;
        const THEY: u64 = 0x2222;
        // One program's two channels: one owner (SQLite's two connections).
        assert_eq!(keyed(&mut locks, &nodes, &mut store, a1, lock::SET, lock::WRITE, 0, 10, ME).1, OK);
        assert_eq!(keyed(&mut locks, &nodes, &mut store, a2, lock::SET, lock::WRITE, 5, 10, ME).1, OK, "its own lock is not in its way");
        assert_eq!(keyed(&mut locks, &nodes, &mut store, b1, lock::SET, lock::READ, 12, 1, THEY).1, Some(Status::WouldBlock), "merged: 0..15");
        // Another program's channel - or a channel with no key - is another owner.
        assert_eq!(set(&mut locks, &nodes, &mut store, a2, lock::SET, lock::READ, 0, 1).1, Some(Status::WouldBlock), "a2 without the key is its channel");
        // a2 closes: every lock ME holds on the file goes, a1's too (POSIX).
        let (woken, _) = locks.release(&nodes, &mut store, a2);
        assert!(woken.is_empty());
        nodes.close(&mut store, a2);
        assert_eq!(keyed(&mut locks, &nodes, &mut store, b1, lock::SET, lock::WRITE, 0, 0, THEY).1, OK, "nothing of ME's left");
        // An unkeyed lock on a1 stays with a1 alone.
        assert_eq!(keyed(&mut locks, &nodes, &mut store, b1, lock::SET, lock::UNLOCK, 0, 0, THEY).1, OK);
        assert_eq!(set(&mut locks, &nodes, &mut store, a1, lock::SET, lock::WRITE, 0, 1).1, OK);
        assert_eq!(keyed(&mut locks, &nodes, &mut store, b1, lock::SET, lock::WRITE, 0, 1, THEY).1, Some(Status::WouldBlock));
    }

    /// fs-small-1: a close with no lock held anywhere takes the quick
    /// way out of `release` - and still forgets the channel's keys, or a
    /// later channel given its number would let go of that program's
    /// locks when it closed.
    #[test]
    fn a_close_with_nothing_held_forgets_its_keys() {
        let (mut store, mut nodes) = setup();
        let (a1, b1) = (open(&mut nodes, &mut store, "a"), open(&mut nodes, &mut store, "a"));
        let mut locks = Locks::new();
        const ME: u64 = 0x1111;
        assert_eq!(keyed(&mut locks, &nodes, &mut store, a1, lock::SET, lock::WRITE, 0, 10, ME).1, OK);
        assert_eq!(keyed(&mut locks, &nodes, &mut store, a1, lock::SET, lock::UNLOCK, 0, 0, ME).1, OK);
        assert!(locks.held.is_empty() && locks.waiting.is_empty());
        assert!(locks.keys.contains(&(a1, ME)), "kept while the channel is open");
        assert_eq!(locks.release(&nodes, &mut store, a1), (vec![], vec![]));
        nodes.close(&mut store, a1);
        assert!(!locks.keys.iter().any(|&(on, _)| on == a1), "a1's keys forgotten");
        assert_eq!(locks.release(&nodes, &mut store, b1), (vec![], vec![]));
    }

    #[test]
    fn a_renamed_file_keeps_its_locks_and_the_root_has_none() {
        let (mut store, mut nodes) = setup();
        let (x, y) = (open(&mut nodes, &mut store, "a"), open(&mut nodes, &mut store, "a"));
        let mut locks = Locks::new();
        assert_eq!(flock(&mut locks, &nodes, &mut store, x, flock::EXCLUSIVE).1, OK);
        let mut message = [0u8; MESSAGE_MAX];
        let length = Request { op: protocol::RENAME, name: "a", number: 0, data: b"c" }.encode(&mut message).unwrap();
        let mut reply = [0u8; MESSAGE_MAX];
        nodes.serve(&mut store, ROOT, &message[..length], &mut reply);
        assert_eq!(Status::from_u8(reply[0]), Status::Ok);
        assert_eq!(flock(&mut locks, &nodes, &mut store, y, flock::SHARED | flock::NOWAIT).1, Some(Status::WouldBlock), "both nodes followed the file to its new name");
        assert_eq!(flock(&mut locks, &nodes, &mut store, ROOT, flock::SHARED).1, Some(Status::BadRequest));
        assert_eq!(set(&mut locks, &nodes, &mut store, x, lock::SET, 7, 0, 1).1, Some(Status::BadRequest));
        assert_eq!(set(&mut locks, &nodes, &mut store, x, lock::SET, lock::WRITE, u64::MAX, 2).1, Some(Status::BadRequest), "a range past u64");
        assert_eq!(flock(&mut locks, &nodes, &mut store, x, flock::SHARED | flock::EXCLUSIVE).1, Some(Status::BadRequest));
        // Open only to read: a read lock, not a write lock; flock's either.
        let mut message = [0u8; MESSAGE_MAX];
        let length = Request::new(protocol::OPEN, "b", protocol::open::READ).encode(&mut message).unwrap();
        let (_, reader) = nodes.open(&mut store, ROOT, &message[..length], &mut reply);
        let reader = reader.expect("opened");
        assert_eq!(set(&mut locks, &nodes, &mut store, reader, lock::SET, lock::READ, 0, 1).1, OK);
        assert_eq!(set(&mut locks, &nodes, &mut store, reader, lock::SET, lock::WRITE, 0, 1).1, Some(Status::ReadOnly));
        assert_eq!(flock(&mut locks, &nodes, &mut store, reader, flock::EXCLUSIVE).1, OK);
    }
}
