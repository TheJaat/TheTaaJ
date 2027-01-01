//! Write-back (write-batch-1): plain writes held in memory and committed
//! together, as Linux's page cache holds them - kept here, apart from the
//! request loop (user/src/bin/common/serve.rs), to be tested on the host.
//!
//! # Why
//!
//! Until this step every request that changed a file was on the disk
//! before it was answered: the loop served the requests waiting together
//! (J71's groups) and committed them in one TaajFS commit. A C program
//! sends one request a `write` and waits for its answer, so each write
//! was a group of one: a commit of its own - the data, the tree's path
//! to it, the free map, the commit's record and the superblock, with the
//! disk's cache flushed - about 290 us under KVM, where Linux's write is
//! a copy into its page cache (bench-1: 50-300 times slower).
//!
//! # The rule
//!
//! Each request is judged (`judge`):
//! - **No**: it only reads - nothing of it to commit, and it asks
//!   nothing of what is held.
//! - **Defer**: a plain write - WRITE, WRITE_FROM, WRITE_WHOLE, TRUNCATE,
//!   STREAM_OUT and the bytes that come on its stream
//!   (and, judged by what it did, an OPEN that made or emptied a file):
//!   answered at once, its change held with the others.
//! - **Now**: everything else - fsync's STAT (`protocol::STAT_SYNC`),
//!   a rename, a removal, a directory made, modes, owners, times,
//!   attributes, links, snapshots, clones, roll backs, quotas, keys,
//!   DROP_CACHE, the admin requests, and anything not known: everything
//!   held, and the request's own change, committed before its answer.
//!
//! What is held is committed (`must_commit_now`, and the loop's
//! deadline) at the first of:
//! - a request judged Now, from anyone: so a rename-over of a file
//!   written and not synced - the atomic replace - commits the file's
//!   data with the rename, in the same commit;
//! - `WRITE_BACK_TICKS` (50 ms) after the first change held: the most
//!   a power cut can lose of what was answered and never synced;
//! - `HELD_MOST` bytes of blocks held, or as many as are left free:
//!   the memory a writer can make the service hold is bounded, and a
//!   writer past it waits for the commit (back-pressure);
//! - a stop (SIGTERM: a switch-off, a reset, `service stop` or
//!   `restart`), a suspend, a hibernation (its DROP_CACHE first), the
//!   service ending.
//!
//! # What stays as it was
//!
//! - **Crash consistency.** TaajFS is copy-on-write: a commit puts one
//!   whole tree on the disk with one superblock, so what lands after a
//!   power cut is always a tree some prefix of the requests made -
//!   never part of a request, never a change without the ones before
//!   it. Holding longer changes which prefix, not that it is one. So a
//!   file replaced by writing a new one and renaming it over is the old
//!   file or the new one after a crash, never empty or partly written
//!   (ext4 needs `auto_da_alloc` for that; here it follows from the
//!   order). An O_TRUNC rewrite without a rename is the old bytes or the
//!   new only when it falls in one commit: its emptying is held with its
//!   writes, but a deadline or the size limit can come between them, and
//!   a crash then finds the file empty or partly written - as on Linux.
//!   A program that wants all or nothing writes beside and renames.
//! - **What others see.** A held change is in the volume's held tree,
//!   which every request reads: a write is seen by the next read, from
//!   any program, at once - its bytes, its size, its time. The changes
//!   table (`changes::Marked`) marks a path when the store changes it,
//!   before the commit.
//! - **Space and quotas.** TaajFS gives a change its blocks, and counts
//!   it against its owner's quota, when it is made: a write past the
//!   space or a quota is refused at `write()`, never at the commit.
//! - **A commit that fails.** The service ends, as on any failed
//!   commit, and init starts it again from what the disk holds. The
//!   open files that had a held change lost (`Unsaved`) are left in the
//!   hold under `LOST_HOLD`, and the next service answers each one's
//!   next fsync DiskError, once - Linux's errseq. (There is no close to
//!   answer: a close sends no answer here.)
//! - **A service that dies holding** (crashed, killed): what it held is
//!   lost, as with a power cut. Which open files had it is not known,
//!   so `HELD_MARK` says only that something was: the next service
//!   answers every open file's next fsync DiskError, once.

use alloc::collections::BTreeSet;
use alloc::string::String;
use alloc::vec::Vec;

use crate::protocol::{self, Request};

/// The longest a change answered and held waits for its commit, in
/// ticks (100 a second): 50 ms. The deadline is set by the first change
/// held, never moved by later ones, so this is the most a power cut can
/// lose of what was answered. Each deadline costs one commit (~300 us
/// under KVM), so a program writing without pause pays at most 0.6% of
/// its time for it; Linux holds for 5 s (its journal's commit) to 30 s
/// (dirty data), which a desktop machine's power cut loses.
pub const WRITE_BACK_TICKS: u64 = 5;

/// The most bytes of blocks the changes held may have been given before
/// they are committed at once: 16 MiB. A commit of that much writes for
/// about 50 ms at virtio's 300 MB/s here, the same as the deadline,
/// during which nobody else is answered; and the file service's block
/// cache keeps far more, so the blocks held stay in memory until then.
pub const HELD_MOST: u64 = 16 << 20;

/// Write-behind (speed-write-1): once this many bytes of blocks are
/// held and not yet sent, the loop - its answers sent - has the store
/// send the runs of them that are whole (`Store::write_early`): 1 MiB.
/// Sent early, a run is on its way to the disk while the writer makes
/// its next write, where before every held byte waited for the commit
/// and the writer with it. Smaller would mean more passes over what is
/// held for the same bytes; larger, less of a commit's data sent ahead.
pub const EARLY_FROM: u64 = 1 << 20;

/// The shortest run of neighbouring blocks sent early, in blocks: 128
/// KiB, one request to the disk (the file service's windows, `Region`).
/// A run's tail shorter than this waits for the blocks that follow it -
/// a file being written sequentially is sent in whole requests, and
/// scattered blocks (a directory's, the tree's) wait for the commit.
pub const EARLY_RUN: usize = 32;

/// Whether the loop should have the store send held blocks early: it
/// holds `unsent` bytes not yet sent (`Store::unsent_bytes`).
pub fn should_write_early(unsent: u64) -> bool {
    unsent >= EARLY_FROM
}

/// What a request asks of what is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Commit {
    /// It only reads: nothing to commit, and what is held may wait.
    No,
    /// A plain write: answered at once, its change held.
    Defer,
    /// Everything held, and its own change, on the disk before its answer.
    Now,
}

/// Whether request `message` reads only. The same list on every channel
/// - the root's, an open file's or directory's, a ring's - since none of
/// these asks for anything held to be on the disk. An OPEN is a read
/// here: what it did (made a file, emptied one) is judged after it.
fn reads(op: u8) -> bool {
    matches!(
        op,
        protocol::STAT
            | protocol::READ
            | protocol::LIST
            | protocol::READLINK
            | protocol::ATTRS
            | protocol::ATTR_READ
            | protocol::ACCESS
            | protocol::MAP
            | protocol::READ_INTO
            | protocol::READ_INTO_AT
            | protocol::SPACE
            | protocol::QUERY
            | protocol::INDEXES
            | protocol::LIVE
            | protocol::QUOTA_GET
            | protocol::WATCH
            | protocol::OPEN
            // /shm is in memory only: nothing of it is committed.
            | protocol::SHM_OPEN
            | protocol::SHM_SIZE
            | protocol::SHM_UNLINK
            // A connection changes nothing of the store.
            | protocol::SOCK_CONNECT
            // The table of changes is handed out, nothing changed
            // (j115-rest-1).
            | protocol::CHANGES
    )
}

/// What request `message` asks of what is held (the module's rule).
/// A message that is not a request of this protocol's version 2 or
/// later: Now, as anything not known is.
pub fn judge(message: &[u8]) -> Commit {
    let Some(request) = Request::decode(message) else {
        return Commit::Now;
    };
    match request.op {
        // fsync, fdatasync, syncfs, sync: on an open file's channel or a
        // root's. (STAT_FOLLOW, 1, is not it.)
        protocol::STAT if request.number & protocol::STAT_SYNC != 0 => Commit::Now,
        protocol::WRITE | protocol::WRITE_FROM | protocol::WRITE_WHOLE | protocol::TRUNCATE | protocol::STREAM_OUT => Commit::Defer,
        op if reads(op) => Commit::No,
        _ => Commit::Now,
    }
}

/// `judge`, for a store whose changes are logged (fs-meta-1, `intent`):
/// a REMOVE (not a wiping one) is held as a plain write is - the log
/// makes it again if the service dies alone, and a power cut leaves the
/// last commit, a prefix of the requests as ever. A REMOVE asked on the
/// disk first (REMOVE_COMMIT: a program's ordering step, `Files::remove`)
/// is judged as before the log: Now.
pub fn judge_logged(message: &[u8], logged: bool) -> Commit {
    match judge(message) {
        Commit::Now if logged && Request::decode(message).is_some_and(|request| request.op == protocol::REMOVE && protocol::remove_held(request.number)) => Commit::Defer,
        commit => commit,
    }
}

/// Whether what is held must be committed now, not at its deadline:
/// `held` bytes of blocks given to held changes, `free` bytes left free
/// on the volume. Past HELD_MOST (memory); or as many as are free - the
/// blocks the held changes replace are still the committed tree's until
/// the commit, so holding more than is left free could refuse a write
/// for want of space that the commit would give back.
pub fn must_commit_now(held: u64, free: u64) -> bool {
    held > 0 && (held >= HELD_MOST || held >= free)
}

/// The most paths `Unsaved` keeps by name; past it, every open node is
/// taken to have had a change held (`Unsaved::all`).
pub const UNSAVED_MOST: usize = 1024;

/// What had changes held since the last commit, to tell if the commit
/// fails (errseq): the open nodes written through, and the paths written
/// by name. An open node renamed after its write is still known by its
/// number; one opened on a path written by name, by the path.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Unsaved {
    nodes: BTreeSet<u64>,
    paths: BTreeSet<String>,
    /// Too many to keep, or written where the path is not known (a
    /// shared mapping's pages): every open node counts.
    all: bool,
}

impl Unsaved {
    pub const fn new() -> Unsaved {
        Unsaved { nodes: BTreeSet::new(), paths: BTreeSet::new(), all: false }
    }

    /// A change held through open node `id` (its number in the port's
    /// keys), of the file at `path`.
    pub fn wrote_node(&mut self, id: u64, path: Option<&str>) {
        if self.nodes.contains(&id) {
            // Known already.
        } else if self.nodes.len() >= UNSAVED_MOST {
            self.all = true;
        } else {
            self.nodes.insert(id);
        }
        if let Some(path) = path {
            self.wrote_path(path);
        }
    }

    /// A change held of the file at `path` (a path from the root).
    pub fn wrote_path(&mut self, path: &str) {
        if self.paths.contains(path) {
            return;
        }
        if self.paths.len() >= UNSAVED_MOST {
            self.all = true;
        } else {
            self.paths.insert(String::from(path));
        }
    }

    /// A change held whose file is not known here: every open node is
    /// told if it is lost.
    pub fn wrote_somewhere(&mut self) {
        self.all = true;
    }

    /// Nothing held any more: it is on the disk.
    pub fn committed(&mut self) {
        self.nodes.clear();
        self.paths.clear();
        self.all = false;
    }

    /// Whether anything was noted since the last commit.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.paths.is_empty() && !self.all
    }

    /// The commit failed: which of the open nodes `open` - (number, its
    /// path now, if it has one) - lost a change held, and are owed the
    /// error at their next fsync.
    pub fn lost(&self, open: impl IntoIterator<Item = (u64, Option<String>)>) -> Vec<u64> {
        open.into_iter()
            .filter(|(id, path)| self.all || self.nodes.contains(id) || path.as_ref().is_some_and(|path| self.paths.contains(path)))
            .map(|(id, _)| id)
            .collect()
    }
}

/// The hold's name for the open nodes a failed commit lost changes of
/// (`Unsaved::lost`), for the next service to answer their fsync.
pub const LOST_HOLD: &str = "lost-writes";

/// The hold's mark that writes are answered and held: kept, with the
/// number of the last commit on the disk (`Store::committed_generation`,
/// `mark_bytes`), before the first of them is answered early. Never let
/// go after a commit: a commit - the loop's, the deadline's, or one the
/// store made itself (a key slot changed) - moves the disk's number past
/// the mark's, and a stale mark says nothing (`mark_owes`) of the writes
/// held before it. Writes held after a commit the store made itself, in
/// the same window, are marked anew with the newer number. A service
/// that finds it current when it starts follows one that ended -
/// crashed, killed - with writes answered and never committed: which
/// ones it cannot know, so every open file it takes back is owed the
/// error at its next fsync (as `LOST_HOLD`'s are). One message to init
/// a held window, none at its commit; and since the mark is the same
/// whether or not a message about it was taken, init's queue full can
/// neither keep a false one nor drop a true one (a mark that could not
/// be kept is not held for: those writes are committed before their
/// answers).
pub const HELD_MARK: &str = "writes-held";

/// HELD_MARK's bytes: the disk's last commit when the writes began to be
/// held.
pub fn mark_bytes(generation: u64) -> [u8; 8] {
    generation.to_le_bytes()
}

/// Whether a HELD_MARK of `bytes` found at start means writes were lost:
/// the disk has had no commit since it was kept - or is older than it (a
/// mount that fell back to the superblock before: what came after is
/// gone). A mark of another shape (none of this version's) is taken to:
/// an error too many, never one too few.
pub fn mark_owes(bytes: &[u8], generation: Option<u64>) -> bool {
    match (<[u8; 8]>::try_from(bytes), generation) {
        (Ok(kept), Some(now)) => now <= u64::from_le_bytes(kept),
        _ => true,
    }
}

/// The most open nodes LOST_HOLD names one by one: what fits in a
/// hold's record (abi::keeper::DATA_MAX, 2048 bytes, its name with it).
/// Past it the record says LOST_ALL.
pub const LOST_MOST: usize = 240;

/// LOST_HOLD's "every open node" (no node is numbered so).
pub const LOST_ALL: u64 = u64::MAX;

/// `ids` as LOST_HOLD's bytes: each a u64, little-endian; LOST_ALL
/// alone if there are more than LOST_MOST.
pub fn lost_to_bytes(ids: &[u64]) -> Vec<u8> {
    if ids.len() > LOST_MOST {
        return LOST_ALL.to_le_bytes().to_vec();
    }
    ids.iter().flat_map(|id| id.to_le_bytes()).collect()
}

/// LOST_HOLD's bytes read back; a part that is not a whole u64 is left
/// out.
pub fn lost_from_bytes(bytes: &[u8]) -> BTreeSet<u64> {
    bytes.chunks_exact(8).map(|chunk| u64::from_le_bytes(chunk.try_into().expect("8 bytes"))).collect()
}

/// Whether open node `id` of the service before is owed the error, by
/// LOST_HOLD's `lost`.
pub fn owed(lost: &BTreeSet<u64>, id: u64) -> bool {
    lost.contains(&LOST_ALL) || lost.contains(&id)
}

/// The open node number a hold name `node.ID` (`held::node_name`) is
/// kept under; None for any other name.
pub fn held_node_id(name: &str) -> Option<u64> {
    name.strip_prefix("node.")?.parse().ok()
}

/// Whether request `message` is fsync's: a STAT asking `STAT_SYNC`.
pub fn is_sync(message: &[u8]) -> bool {
    Request::decode(message).is_some_and(|request| request.op == protocol::STAT && request.number & protocol::STAT_SYNC != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::MESSAGE_MAX;

    fn message(op: u8, name: &str, number: u64) -> Vec<u8> {
        let mut bytes = [0u8; MESSAGE_MAX];
        let n = Request { op, name, number, data: b"data" }.encode(&mut bytes).unwrap();
        bytes[..n].to_vec()
    }

    /// fs-meta-1: with a log, a plain REMOVE waits too; a wiping one, and
    /// everything else, as before; without a log, all as before.
    #[test]
    fn a_logged_store_holds_removes() {
        assert_eq!(judge_logged(&message(protocol::REMOVE, "x", 0), true), Commit::Defer);
        assert_eq!(judge_logged(&message(protocol::REMOVE, "x", 0), false), Commit::Now);
        assert_eq!(judge_logged(&message(protocol::REMOVE, "x", protocol::REMOVE_WIPED), true), Commit::Now, "a wipe commits");
        assert_eq!(judge_logged(&message(protocol::REMOVE, "x", protocol::REMOVE_COMMIT), true), Commit::Now, "asked on the disk first: an ordering step");
        assert_eq!(judge_logged(&message(protocol::REMOVE, "x", protocol::REMOVE_FILE), true), Commit::Defer, "unlink's, held");
        assert_eq!(judge_logged(&message(protocol::REMOVE, "x", protocol::REMOVE_DIRECTORY), true), Commit::Defer, "rmdir's, held");
        assert_eq!(judge_logged(&message(protocol::REMOVE, "x", protocol::REMOVE_FILE | protocol::REMOVE_COMMIT), true), Commit::Now);
        assert_eq!(judge_logged(&message(protocol::REMOVE, "x", protocol::REMOVE_FILE), false), Commit::Now, "no log");
        for op in [protocol::RENAME, protocol::MKDIR, protocol::LINK, protocol::CHMOD] {
            assert_eq!(judge_logged(&message(op, "x", 0), true), Commit::Now, "op {op}");
        }
        assert_eq!(judge_logged(&message(protocol::WRITE, "x", 0), true), Commit::Defer);
        assert_eq!(judge_logged(&message(protocol::READ, "x", 0), true), Commit::No);
        assert_eq!(judge_logged(&message(protocol::STAT, "", protocol::STAT_SYNC), true), Commit::Now, "fsync");
    }

    #[test]
    fn plain_writes_wait_reads_ask_nothing_and_everything_else_commits() {
        for op in [protocol::WRITE, protocol::WRITE_FROM, protocol::WRITE_WHOLE, protocol::TRUNCATE, protocol::STREAM_OUT] {
            assert_eq!(judge(&message(op, "", 0)), Commit::Defer, "op {op}");
            assert_eq!(judge(&message(op, "a/b", 7)), Commit::Defer, "op {op} by name");
        }
        for op in [protocol::READ_INTO_AT, protocol::SPACE, protocol::QUERY, protocol::INDEXES, protocol::LIVE, protocol::QUOTA_GET, protocol::READ, protocol::LIST, protocol::READLINK, protocol::ATTRS, protocol::ATTR_READ, protocol::ACCESS, protocol::MAP, protocol::READ_INTO, protocol::WATCH, protocol::OPEN, protocol::CHANGES, protocol::SHM_OPEN, protocol::SHM_SIZE, protocol::SHM_UNLINK, protocol::SOCK_CONNECT] {
            assert_eq!(judge(&message(op, "", 0)), Commit::No, "op {op}");
        }
        assert_eq!(judge(&message(protocol::STAT, "", 0)), Commit::No, "fstat");
        assert_eq!(judge(&message(protocol::STAT, "x", protocol::STAT_FOLLOW)), Commit::No, "stat");
        assert_eq!(judge(&message(protocol::STAT, "", protocol::STAT_SYNC)), Commit::Now, "fsync");
        assert_eq!(judge(&message(protocol::STAT, "", protocol::STAT_SYNC | protocol::STAT_FOLLOW)), Commit::Now);
        for op in [protocol::RENAME, protocol::REMOVE, protocol::MKDIR, protocol::TOUCH, protocol::DROP_CACHE, protocol::STREAM_IN, protocol::STALL, protocol::CHMOD, protocol::LINK, protocol::SYMLINK, protocol::SNAPSHOT, protocol::ROLLBACK, protocol::CLONE, protocol::USER_KEY, protocol::QUOTA_SET, protocol::RESIZE, protocol::ATTR_WRITE, protocol::RING, protocol::SOCK_BIND, protocol::CRASH] {
            assert_eq!(judge(&message(op, "x", 0)), Commit::Now, "op {op}");
        }
        assert_eq!(judge(&[]), Commit::Now, "nothing");
        assert_eq!(judge(&[protocol::WRITE]), Commit::Now, "cut short");
        assert_eq!(judge(&[3, 0, 0]), Commit::Now, "version 1's form");
        assert!(is_sync(&message(protocol::STAT, "", protocol::STAT_SYNC)));
        assert!(!is_sync(&message(protocol::STAT, "", protocol::STAT_FOLLOW)));
        assert!(!is_sync(&message(protocol::WRITE, "", protocol::STAT_SYNC)));
        assert!(!is_sync(&[]));
    }

    #[test]
    fn what_is_held_commits_at_once_past_the_most_or_the_space_left() {
        assert!(!must_commit_now(0, 0), "nothing held: nothing to commit");
        assert!(!must_commit_now(HELD_MOST - 4096, u64::MAX));
        assert!(must_commit_now(HELD_MOST, u64::MAX), "the most");
        assert!(must_commit_now(HELD_MOST + 1, u64::MAX));
        assert!(!must_commit_now(4096, 8192));
        assert!(must_commit_now(8192, 8192), "as much held as is free");
        assert!(must_commit_now(4096, 0), "nothing free");
    }

    #[test]
    fn a_lost_commit_is_owed_to_the_nodes_written_through_or_on_a_path_written() {
        let mut unsaved = Unsaved::new();
        assert!(unsaved.is_empty());
        unsaved.wrote_node(5, Some("a"));
        unsaved.wrote_path("b/c");
        assert!(!unsaved.is_empty());
        let open = || vec![(5, Some(String::from("moved"))), (6, Some(String::from("a"))), (7, Some(String::from("b/c"))), (8, Some(String::from("d"))), (9, None)];
        assert_eq!(unsaved.lost(open()), vec![5, 6, 7], "5 by its number though renamed; 6 and 7 by path");
        unsaved.committed();
        assert!(unsaved.is_empty());
        assert_eq!(unsaved.lost(open()), Vec::<u64>::new(), "committed: nothing owed");
        unsaved.wrote_somewhere();
        assert_eq!(unsaved.lost(open()), vec![5, 6, 7, 8, 9], "not known where: all");
        unsaved.committed();
        unsaved.wrote_node(1, None);
        assert_eq!(unsaved.lost(vec![(1, None), (2, None)]), vec![1]);
    }

    #[test]
    fn too_many_to_keep_owes_every_node() {
        let mut unsaved = Unsaved::new();
        for n in 0..UNSAVED_MOST {
            unsaved.wrote_path(&alloc::format!("f{n}"));
        }
        assert_eq!(unsaved.lost(vec![(1, Some(String::from("g")))]), Vec::<u64>::new(), "all kept by name");
        unsaved.wrote_path("f0");
        assert_eq!(unsaved.lost(vec![(1, Some(String::from("g")))]), Vec::<u64>::new(), "one again is not one more");
        unsaved.wrote_path("g2");
        assert_eq!(unsaved.lost(vec![(1, Some(String::from("g")))]), vec![1], "past the most: all");
        let mut unsaved = Unsaved::new();
        for n in 0..=UNSAVED_MOST as u64 {
            unsaved.wrote_node(n, None);
        }
        assert_eq!(unsaved.lost(vec![(u64::MAX, None)]), vec![u64::MAX]);
    }

    #[test]
    fn a_mark_owes_only_until_the_next_commit() {
        assert!(mark_owes(&mark_bytes(41), Some(41)), "no commit since: lost");
        assert!(!mark_owes(&mark_bytes(41), Some(42)), "committed since, by anyone");
        assert!(mark_owes(&mark_bytes(41), Some(40)), "the disk fell back past it: lost");
        assert!(mark_owes(&[], Some(41)), "a mark of another shape: owed");
        assert!(mark_owes(&mark_bytes(41), None), "a store with no number: owed");
    }

    #[test]
    fn the_lost_nodes_go_through_the_hold_and_back() {
        let ids = [3u64, u64::MAX, 0, 77];
        let back = lost_from_bytes(&lost_to_bytes(&ids));
        assert_eq!(back, ids.into_iter().collect());
        let mut cut = lost_to_bytes(&[1, 2]);
        cut.pop();
        assert_eq!(lost_from_bytes(&cut), [1u64].into_iter().collect(), "a part left out");
        let many: Vec<u64> = (0..=LOST_MOST as u64).collect();
        let all = lost_from_bytes(&lost_to_bytes(&many));
        assert_eq!(all, [LOST_ALL].into_iter().collect(), "too many for the record: all");
        assert!(owed(&all, 12345));
        let some = lost_from_bytes(&lost_to_bytes(&many[..LOST_MOST]));
        assert_eq!(some.len(), LOST_MOST, "as many as fit, one by one");
        assert!(owed(&some, 3) && !owed(&some, LOST_MOST as u64));
        assert!(lost_to_bytes(&many[..LOST_MOST]).len() + LOST_HOLD.len() < 2048, "fits a hold's record");
        assert_eq!(held_node_id("node.42"), Some(42));
        assert_eq!(held_node_id(&crate::held::node_name(9)), Some(9));
        assert_eq!(held_node_id("watch.42"), None);
        assert_eq!(held_node_id("node.x"), None);
    }
}
