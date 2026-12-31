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

/// The hold's record of the service's lost-writes epoch (swap-restart-2):
/// a u64, the process number of the last start that found writes lost.
pub const EPOCH_HOLD: &str = "lost-epoch";

/// This service's lost-writes epoch, said after the Described in every
/// answer to a STAT_SYNC (`put_sync_epoch`); 0 says none (a service that
/// commits each change before it answers, or one whose epoch could not
/// be kept for the next one). Set once at the start, before anything is
/// answered.
pub static SYNC_EPOCH: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// The lost-writes epoch a service starts with (swap-restart-2): its own
/// process number `me` - new, and greater than any before it in this
/// boot - if its start found writes answered and lost (`owes`: a mark
/// that owes, a LOST_HOLD, or init not saying), or none was kept; else
/// the one kept, unchanged: a restart that lost nothing (a clean stop,
/// an intent log that made everything again) is not a change a client
/// must write again for.
pub fn epoch_from(owes: bool, kept: Option<&[u8]>, me: u64) -> u64 {
    match kept.and_then(|bytes| <[u8; 8]>::try_from(bytes).ok()).map(u64::from_le_bytes) {
        Some(epoch) if !owes && epoch != 0 => epoch,
        _ => me,
    }
}

/// Whether a start found writes answered and lost, for its epoch
/// (swap-restart-2): asked before anything the start does commits.
/// `mark`: HELD_MARK's bytes, None if none was kept, Err if init did not
/// say; `lost`: whether a LOST_HOLD was kept (empty or not), Err if init
/// did not say; `generation`: the disk's last commit now. A mark that
/// owes by its number (`mark_owes`), any LOST_HOLD, or either not said:
/// lost. (The intent log may make those writes again; a new epoch then
/// costs the clients one write more, never a loss.)
pub fn start_owes<E>(mark: Result<Option<&[u8]>, E>, lost: Result<bool, E>, generation: Option<u64>) -> bool {
    let marked = match mark {
        Ok(Some(bytes)) => mark_owes(bytes, generation),
        Ok(None) => false,
        Err(_) => true,
    };
    marked || lost.unwrap_or(true)
}

/// The epoch put after a STAT answer's `n` bytes in `out`, if the request's
/// `number` asks STAT_SYNC and there is one (`epoch` not 0): how many
/// bytes more. A client from before reads the Described and stops.
pub fn put_sync_epoch(out: &mut [u8], number: u64, epoch: u64) -> usize {
    if number & protocol::STAT_SYNC == 0 || epoch == 0 || out.len() < 8 {
        return 0;
    }
    out[..8].copy_from_slice(&epoch.to_le_bytes());
    8
}

/// The epoch a STAT_SYNC's answer `payload` says; None from a service
/// before swap-restart-2, or one with none.
pub fn sync_epoch(payload: &[u8]) -> Option<u64> {
    let bytes = payload.get(protocol::STAT_SIZE..protocol::STAT_SIZE + 8)?;
    Some(u64::from_le_bytes(bytes.try_into().ok()?)).filter(|&epoch| epoch != 0)
}

/// How many times `durably` writes before it gives up.
pub const DURABLY_TRIES: usize = 3;

/// Writes by path made durable across a restart of the file service
/// (swap-restart-2): `probe()` - a STAT_SYNC, everything held committed,
/// and the epoch it said - then `write()`, then `probe()` again. The same
/// epoch both times: what was written is on the disk. A different one,
/// or one side with none and the other with one: a service between lost
/// writes it had answered, maybe these - written again, up to
/// DURABLY_TRIES times, then `lost` returned. None both times: a service
/// from before swap-restart-2, or one that says none (it answers writes
/// after their commit, or its epoch is not kept yet) - nothing to redo.
/// An error `passing` says of (the service gone or not answering: a
/// restart cut the request off) is a try spent and the writes made
/// again; at the last try it is returned. Any other error is returned at
/// once. `write` must be safe to repeat: whole files, or bytes at a
/// place, not appends.
pub fn durably<T, E>(mut probe: impl FnMut() -> Result<Option<u64>, E>, mut write: impl FnMut() -> Result<T, E>, passing: impl Fn(&E) -> bool, lost: E) -> Result<T, E> {
    let mut last = lost;
    for _ in 0..DURABLY_TRIES {
        let round = probe().and_then(|before| write().and_then(|done| probe().map(|after| (before == after).then_some(done))));
        match round {
            Ok(Some(done)) => return Ok(done),
            Ok(None) => {}
            Err(error) if passing(&error) => last = error,
            Err(error) => return Err(error),
        }
    }
    Err(last)
}

/// A write-then-rename save made durable across a restart of the file
/// service (durable-saves-1): the temporary file written whole, then
/// renamed over the target, so that the target is always the old whole
/// file or the new whole one - never a short or empty one a restart left
/// - and Ok means the new one is on the disk. Each try:
///
/// 1. `probe()` - everything held committed; its epoch.
/// 2. `write()` - the temporary file, from empty (safe to repeat).
/// 3. `probe()` - the temporary file committed. Another epoch: a service
///    between lost answered writes, maybe these, and the rename is **not
///    made** - the next service would rename whatever its disk has over
///    the target. The try is spent, the whole save made again.
/// 4. `rename()` - the temporary file, whole on the disk, over the target.
/// 5. `probe()` - another epoch than step 1's: made again (the rename made
///    or not, the target is whole either way).
///
/// The same epoch all three times: Ok, with what `write` said. An error
/// `passing` says of (a request a restart cut off) is a try spent; at
/// the last try it is returned. Any other error is returned at once (the
/// caller removes the temporary file). After DURABLY_TRIES tries, `lost`.
/// No epoch on any side (a service from before swap-restart-2, or one
/// that commits each change as it answers): write, sync, rename, sync.
pub fn durably_renamed<T, E>(
    mut probe: impl FnMut() -> Result<Option<u64>, E>,
    mut write: impl FnMut() -> Result<T, E>,
    mut rename: impl FnMut() -> Result<(), E>,
    passing: impl Fn(&E) -> bool,
    lost: E,
) -> Result<T, E> {
    let mut last = lost;
    for _ in 0..DURABLY_TRIES {
        match renamed_once(&mut probe, &mut write, &mut rename) {
            Ok(Some(done)) => return Ok(done),
            Ok(None) => {}
            Err(error) if passing(&error) => last = error,
            Err(error) => return Err(error),
        }
    }
    Err(last)
}

/// One try of `durably_renamed`: Some if it was made with one epoch
/// throughout, None if the epoch moved (made again).
fn renamed_once<T, E>(probe: &mut impl FnMut() -> Result<Option<u64>, E>, write: &mut impl FnMut() -> Result<T, E>, rename: &mut impl FnMut() -> Result<(), E>) -> Result<Option<T>, E> {
    let before = probe()?;
    let done = write()?;
    if probe()? != before {
        return Ok(None);
    }
    rename()?;
    Ok((probe()? == before).then_some(done))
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
    fn a_start_keeps_the_epoch_unless_it_found_writes_lost() {
        let kept = 41u64.to_le_bytes();
        assert_eq!(epoch_from(false, Some(&kept), 90), 41, "nothing lost: the same epoch");
        assert_eq!(epoch_from(true, Some(&kept), 90), 90, "writes lost: a new one");
        assert_eq!(epoch_from(false, None, 90), 90, "none kept: its own");
        assert_eq!(epoch_from(false, Some(&[1, 2, 3]), 90), 90, "of another shape: its own");
        assert_eq!(epoch_from(false, Some(&0u64.to_le_bytes()), 90), 90, "0 is none");
        // What owes: asked before the start's own commits.
        let mark = mark_bytes(41);
        assert!(start_owes::<()>(Ok(Some(&mark)), Ok(false), Some(41)), "a current mark");
        assert!(!start_owes::<()>(Ok(Some(&mark)), Ok(false), Some(42)), "a mark committed past");
        assert!(start_owes::<()>(Ok(None), Ok(true), Some(42)), "a LOST_HOLD, even empty");
        assert!(!start_owes::<()>(Ok(None), Ok(false), Some(42)), "nothing: the same epoch");
        assert!(start_owes(Err(()), Ok(false), Some(42)), "the mark not said");
        assert!(start_owes(Ok(None), Err(()), Some(42)), "LOST_HOLD not said");
    }

    #[test]
    fn the_epoch_follows_a_sync_answer_only() {
        let mut out = [0u8; protocol::STAT_SIZE + 16];
        assert_eq!(put_sync_epoch(&mut out[protocol::STAT_SIZE..], protocol::STAT_SYNC, 77), 8);
        assert_eq!(sync_epoch(&out[..protocol::STAT_SIZE + 8]), Some(77));
        assert_eq!(sync_epoch(&out[..protocol::STAT_SIZE]), None, "a service from before: none");
        assert_eq!(sync_epoch(&out[..protocol::STAT_SIZE + 7]), None, "cut short: none");
        assert_eq!(put_sync_epoch(&mut out[protocol::STAT_SIZE..], protocol::STAT_FOLLOW, 77), 0, "a plain STAT: nothing");
        assert_eq!(put_sync_epoch(&mut out[protocol::STAT_SIZE..], protocol::STAT_SYNC, 0), 0, "no epoch: nothing");
        assert_eq!(put_sync_epoch(&mut out[..4], protocol::STAT_SYNC, 77), 0, "no room: nothing");
        out[protocol::STAT_SIZE..protocol::STAT_SIZE + 8].copy_from_slice(&0u64.to_le_bytes());
        assert_eq!(sync_epoch(&out[..protocol::STAT_SIZE + 8]), None, "0 is none");
    }

    /// File services one after another, written by path: a write is
    /// answered before its commit, a probe (STAT_SYNC) commits and says
    /// the epoch. A restart before request `at` - losing what was held
    /// (a new epoch), or with its intent log making it all again (the
    /// same) - or a service from before (no epoch, loses nothing it
    /// answered: it commits first).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Start {
        Lost,
        Replayed,
    }

    struct PathServices {
        committed: Option<u8>,
        held: Option<u8>,
        epoch: Option<u64>,
        next: u64,
        calls: usize,
        restarts: Vec<(usize, Start)>,
    }

    impl PathServices {
        fn new(epoch: Option<u64>, restarts: Vec<(usize, Start)>) -> PathServices {
            PathServices { committed: None, held: None, epoch, next: 100, calls: 0, restarts }
        }

        fn restart(&mut self, how: Start) {
            match how {
                Start::Lost => {
                    self.held = None;
                    self.next += 1;
                    self.epoch = self.epoch.map(|_| self.next);
                }
                Start::Replayed => self.committed = self.held.take().or(self.committed),
            }
        }

        fn request(&mut self) {
            self.calls += 1;
            for (at, how) in self.restarts.clone() {
                if at == self.calls {
                    self.restart(how);
                }
            }
        }

        fn write(&mut self, n: u8) -> Result<(), &'static str> {
            self.request();
            if self.epoch.is_some() {
                self.held = Some(n);
            } else {
                self.committed = Some(n);
            }
            Ok(())
        }

        fn probe(&mut self) -> Result<Option<u64>, &'static str> {
            self.request();
            if let Some(n) = self.held.take() {
                self.committed = Some(n);
            }
            Ok(self.epoch)
        }
    }

    #[test]
    fn written_durably_it_is_on_the_disk_or_said_lost_whatever_restarts() {
        let mut cases = 0;
        for epoch in [Some(7), None] {
            for first in 1..=6 {
                for second in [None, Some(first + 1), Some(first + 3)] {
                    for how in [Start::Lost, Start::Replayed] {
                        let mut restarts = vec![(first, how)];
                        if let Some(second) = second {
                            restarts.push((second, Start::Lost));
                        }
                        let services = core::cell::RefCell::new(PathServices::new(epoch, restarts));
                        let done = durably(|| services.borrow_mut().probe(), || services.borrow_mut().write(5), |e| *e == "gone", "lost");
                        let mut s = services.into_inner();
                        // One restart, or two of which the second comes in
                            // the next try: written within the tries.
                            if second.is_none() || second == Some(first + 1) {
                                assert!(done.is_ok(), "gave up too soon: {epoch:?} {first} {second:?} {how:?}");
                            }
                            match done {
                            Ok(()) => {
                                // On the disk: a death now loses nothing.
                                s.restart(Start::Lost);
                                assert_eq!(s.committed, Some(5), "said written and lost: {epoch:?} {first} {second:?} {how:?}");
                            }
                            Err(e) => assert_eq!(e, "lost"),
                            }
                        cases += 1;
                    }
                }
            }
        }
        assert_eq!(cases, 2 * 6 * 3 * 2, "every case run");
        // Restarts that lose writes again and again: said lost, not
        // looped for ever.
        let services = core::cell::RefCell::new(PathServices::new(Some(7), (1..40).map(|at| (at, Start::Lost)).collect()));
        assert_eq!(durably(|| services.borrow_mut().probe(), || services.borrow_mut().write(5), |e| *e == "gone", "lost"), Err("lost"));
        assert_eq!(services.borrow().calls, 3 * DURABLY_TRIES);
        // No restart: one write, two probes.
        let services = core::cell::RefCell::new(PathServices::new(Some(7), Vec::new()));
        assert_eq!(durably(|| services.borrow_mut().probe(), || services.borrow_mut().write(5), |e| *e == "gone", "lost"), Ok(()));
        assert_eq!(services.borrow().calls, 3);
        // A request a restart cut off: a try spent, written again.
        let mut calls = 0;
        assert_eq!(
            durably(
                || Ok::<_, &str>(Some(7)),
                || {
                    calls += 1;
                    if calls == 1 { Err("gone") } else { Ok(()) }
                },
                |e| *e == "gone",
                "lost"
            ),
            Ok(())
        );
        assert_eq!(calls, 2);
        assert_eq!(durably(|| Ok::<_, &str>(Some(7)), || Err::<(), &str>("gone"), |e| *e == "gone", "lost"), Err("gone"), "the last try's error");
        // Another error from either is returned as it is.
        assert_eq!(durably(|| Err::<Option<u64>, &str>("probe"), || Ok(()), |e| *e == "gone", "lost"), Err("probe"));
        assert_eq!(durably(|| Ok(Some(1)), || Err::<(), &str>("write"), |e| *e == "gone", "lost"), Err("write"));
    }

    /// A service between that lost writes and has no epoch (its own could
    /// not be kept): one side with an epoch, the other without, is taken
    /// as a change.
    #[test]
    fn an_epoch_on_one_side_only_is_a_change() {
        let mut answers = [Some(7), None, Some(7), Some(7)].into_iter();
        let mut writes = 0;
        assert_eq!(durably(|| Ok::<_, &str>(answers.next().unwrap()), || { writes += 1; Ok(()) }, |e| *e == "gone", "lost"), Ok(()));
        assert_eq!(writes, 2, "written again");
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

    /// How a file service ends under a save (durable-saves-1's model).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Ends {
        /// Before the request: what was held lost, a new epoch.
        Lost,
        /// Before the request: its intent log makes all it held again.
        Replayed,
        /// Before the request, lost, and the next service has no epoch
        /// it can keep (it commits each change as it answers).
        Unkept,
        /// The request cut off before it was served: lost, "gone".
        CutBefore,
        /// The request served, then the service lost what it held before
        /// it answered: "gone".
        CutAfter,
    }

    const OLD: &[u8] = b"old settings";
    const NEW: &[u8] = b"the new settings, whole";
    const TARGET: &str = "etc/settings";
    const TEMPORARY: &str = "etc/settings.new";

    #[derive(Clone, Debug)]
    enum Held {
        Empty(&'static str),
        Append(&'static str, Vec<u8>),
    }

    /// File services one after another, by path, as the real one: a write
    /// is held, answered before its commit; a STAT_SYNC commits all held
    /// and says the epoch; a RENAME commits all held and itself at once.
    struct SaveServices {
        committed: alloc::collections::BTreeMap<&'static str, Vec<u8>>,
        held: Vec<Held>,
        epoch: Option<u64>,
        next: u64,
        calls: usize,
        renames: usize,
        ends: Vec<(usize, Ends)>,
    }

    impl SaveServices {
        fn new(epoch: Option<u64>, ends: Vec<(usize, Ends)>) -> SaveServices {
            let mut committed = alloc::collections::BTreeMap::new();
            committed.insert(TARGET, OLD.to_vec());
            SaveServices { committed, held: Vec::new(), epoch, next: 100, calls: 0, renames: 0, ends }
        }

        fn apply(files: &mut alloc::collections::BTreeMap<&'static str, Vec<u8>>, held: &Held) {
            match held {
                Held::Empty(name) => {
                    files.insert(name, Vec::new());
                }
                Held::Append(name, bytes) => files.entry(name).or_default().extend_from_slice(bytes),
            }
        }

        /// What a reader sees now: the disk with what is held on it.
        fn seen(&self) -> alloc::collections::BTreeMap<&'static str, Vec<u8>> {
            let mut files = self.committed.clone();
            for held in &self.held {
                Self::apply(&mut files, held);
            }
            files
        }

        fn commit(&mut self) {
            for held in core::mem::take(&mut self.held) {
                Self::apply(&mut self.committed, &held);
            }
        }

        fn end(&mut self, how: Ends) {
            match how {
                Ends::Replayed => self.commit(),
                Ends::Unkept => {
                    self.held.clear();
                    self.epoch = None;
                }
                Ends::Lost | Ends::CutBefore | Ends::CutAfter => {
                    self.held.clear();
                    self.next += 1;
                    self.epoch = self.epoch.map(|_| self.next);
                }
            }
            self.whole();
        }

        /// The save's promise, after every step: the target - on the disk
        /// and as a reader sees it - is the old whole file or the new one.
        fn whole(&self) {
            for (what, files) in [("on the disk", self.committed.clone()), ("seen", self.seen())] {
                let target = files.get(TARGET).map(Vec::as_slice);
                assert!(target == Some(OLD) || target == Some(NEW), "the target {what} is {target:?}");
            }
        }

        /// A request, `serve` its effect: Err("gone") if a service's end
        /// cut it off.
        fn request<T>(&mut self, serve: impl FnOnce(&mut Self) -> Result<T, &'static str>) -> Result<T, &'static str> {
            self.calls += 1;
            let now: Vec<Ends> = self.ends.iter().filter(|(at, _)| *at == self.calls).map(|&(_, how)| how).collect();
            for &how in &now {
                if how != Ends::CutAfter {
                    self.end(how);
                }
            }
            if now.contains(&Ends::CutBefore) {
                return Err("gone");
            }
            let served = serve(self);
            self.whole();
            if now.contains(&Ends::CutAfter) {
                self.end(Ends::CutAfter);
                return served.and(Err("gone"));
            }
            served
        }

        fn hold(&mut self, held: Held) {
            self.held.push(held);
            if self.epoch.is_none() {
                self.commit();
            }
        }

        fn probe(&mut self) -> Result<Option<u64>, &'static str> {
            self.request(|s| {
                s.commit();
                Ok(s.epoch)
            })
        }

        /// The temporary file written whole, in pieces (pkg's put_whole):
        /// emptied, then appended to - a short file whenever cut.
        fn write(&mut self) -> Result<usize, &'static str> {
            self.request(|s| Ok(s.hold(Held::Empty(TEMPORARY))))?;
            for piece in NEW.chunks(8) {
                self.request(|s| Ok(s.hold(Held::Append(TEMPORARY, piece.to_vec()))))?;
            }
            Ok(NEW.len())
        }

        fn rename(&mut self) -> Result<(), &'static str> {
            self.request(|s| {
                s.commit();
                let file = s.committed.remove(TEMPORARY).ok_or("not found")?;
                s.committed.insert(TARGET, file);
                s.renames += 1;
                Ok(())
            })
        }
    }

    fn save(services: &core::cell::RefCell<SaveServices>) -> Result<usize, &'static str> {
        durably_renamed(|| services.borrow_mut().probe(), || services.borrow_mut().write(), || services.borrow_mut().rename(), |e| *e == "gone", "lost")
    }

    /// Requests in one try of the model's save: three probes, the
    /// temporary file emptied and written in three pieces, the rename.
    const TRY_CALLS: usize = 3 + 1 + 3 + 1;

    #[test]
    fn a_save_leaves_the_old_file_or_the_new_one_whatever_restarts() {
        const HOWS: [Ends; 5] = [Ends::Lost, Ends::Replayed, Ends::Unkept, Ends::CutBefore, Ends::CutAfter];
        let mut cases = 0;
        for epoch in [Some(7), None] {
            for first in 1..=DURABLY_TRIES * TRY_CALLS {
                for how in HOWS {
                    let mut seconds = alloc::vec![None];
                    for second in first..=first + TRY_CALLS {
                        for again in HOWS {
                            seconds.push(Some((second, again)));
                        }
                    }
                    for second in seconds {
                        let mut ends = alloc::vec![(first, how)];
                        ends.extend(second);
                        let services = core::cell::RefCell::new(SaveServices::new(epoch, ends.clone()));
                        let done = save(&services);
                        let mut s = services.into_inner();
                        // At most two restarts spoil two tries: the
                        // third is whole.
                        assert_eq!(done, Ok(NEW.len()), "{epoch:?} {ends:?}");
                        // On the disk: an end now loses nothing.
                        s.end(Ends::Lost);
                        assert_eq!(s.committed.get(TARGET).map(Vec::as_slice), Some(NEW), "said saved and lost: {epoch:?} {ends:?}");
                        cases += 1;
                    }
                }
            }
        }
        assert_eq!(cases, 2 * DURABLY_TRIES * TRY_CALLS * 5 * (1 + (TRY_CALLS + 1) * 5), "every case run");
    }

    /// A file service that restarts at every request, losing what it
    /// held: never renamed, said lost after DURABLY_TRIES, the old file
    /// whole; and one cut off at every request: its error.
    #[test]
    fn a_service_that_restarts_at_every_request_keeps_the_old_file() {
        for how in [Ends::Lost, Ends::Unkept, Ends::CutBefore, Ends::CutAfter] {
            let services = core::cell::RefCell::new(SaveServices::new(Some(7), (1..200).map(|at| (at, how)).collect()));
            let done = save(&services);
            let s = services.into_inner();
            match how {
                Ends::Lost => {
                    assert_eq!(done, Err("lost"));
                    assert_eq!(s.calls, DURABLY_TRIES * (1 + 4 + 1), "each try stops before its rename");
                }
                // The first end leaves no epoch; then nothing moves.
                Ends::Unkept => assert_eq!(done, Ok(NEW.len())),
                _ => assert_eq!(done, Err("gone"), "{how:?}"),
            }
            if how != Ends::Unkept {
                assert_eq!(s.renames, 0, "{how:?}: nothing renamed");
                assert_eq!(s.committed.get(TARGET).map(Vec::as_slice), Some(OLD));
            }
        }
    }

    /// The steps in order, once, with nothing restarting; a temporary
    /// file lost under an unchanged epoch could only be a service's bug,
    /// and its rename's error is returned as it is.
    #[test]
    fn a_quiet_save_is_three_syncs_a_write_and_a_rename() {
        let services = core::cell::RefCell::new(SaveServices::new(Some(7), Vec::new()));
        assert_eq!(save(&services), Ok(NEW.len()));
        let s = services.into_inner();
        assert_eq!((s.calls, s.renames), (TRY_CALLS, 1));
        assert!(s.held.is_empty() && !s.committed.contains_key(TEMPORARY));
        // The order: probe, write, probe, rename, probe.
        let steps = core::cell::RefCell::new(Vec::new());
        let mut epochs = [Some(1), Some(1), Some(1)].into_iter();
        let done = durably_renamed(
            || {
                steps.borrow_mut().push('p');
                Ok::<_, &str>(epochs.next().unwrap())
            },
            || {
                steps.borrow_mut().push('w');
                Ok(())
            },
            || {
                steps.borrow_mut().push('r');
                Ok(())
            },
            |e| *e == "gone",
            "lost",
        );
        assert_eq!(done, Ok(()));
        assert_eq!(steps.into_inner(), ['p', 'w', 'p', 'r', 'p']);
        // An epoch moved after the rename: made again, then Ok.
        let mut epochs = [Some(1), Some(1), Some(2), Some(2), Some(2), Some(2)].into_iter();
        let mut renames = 0;
        let done = durably_renamed(|| Ok::<_, &str>(epochs.next().unwrap()), || Ok(()), || Ok(renames += 1), |e| *e == "gone", "lost");
        assert_eq!((done, renames), (Ok(()), 2));
        // Other errors at once.
        assert_eq!(durably_renamed(|| Ok(Some(1)), || Ok(()), || Err::<(), &str>("not found"), |e| *e == "gone", "lost"), Err("not found"));
        assert_eq!(durably_renamed(|| Ok(Some(1)), || Err::<(), &str>("full"), || Ok(()), |e| *e == "gone", "lost"), Err("full"));
        assert_eq!(durably_renamed(|| Err::<Option<u64>, &str>("probe"), || Ok(()), || Ok(()), |e| *e == "gone", "lost"), Err("probe"));
        // One side with an epoch, the other without: a change.
        let mut epochs = [Some(7), None, None, None, None].into_iter();
        let mut renames = 0;
        let done = durably_renamed(|| Ok::<_, &str>(epochs.next().unwrap()), || Ok(()), || Ok(renames += 1), |e| *e == "gone", "lost");
        assert_eq!((done, renames), (Ok(()), 1), "not renamed in the try whose epoch moved");
    }
}
