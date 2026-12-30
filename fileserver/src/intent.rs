//! The intent log (fs-meta-1): the changes answered and held since the
//! last commit, kept where the file service's own end does not take them
//! - a memory object in init's hold - so that a service that dies alone
//! (a crash, a kill), with programs still running, loses none of them.
//! The next service puts them on the disk again before it answers
//! anything: a file made, written or removed and told so stays so, as
//! a journaling file system's log keeps what its cache held.
//!
//! # What is logged
//!
//! Every change a held window may answer before its commit
//! (`writeback`'s Defer, and REMOVE where a log is kept): a WRITE (the
//! bytes too), a WRITE_WHOLE, a TRUNCATE, a REMOVE - made through
//! `changes::Marked`, which logs each one after the store made it, with
//! the disk's commit number at the time. Any other change "spoils" the
//! window, and so does a window too big for the log: nothing more is
//! published until the next commit (`Log::publish` false). The request
//! loop then answers as it did before the log - writes early, every open
//! file owed an error if the service dies (`writeback::HELD_MARK`) - and
//! commits first where the window holds a REMOVE, which only the log
//! lets it hold.
//!
//! # When a record counts
//!
//! - **Published** (`Log::publish`): the request loop publishes what was
//!   appended just before it sends answers early. A record not published
//!   was never answered, and is never replayed: a client whose request
//!   went unanswered may ask again, and an APPEND would be made twice.
//!   (A service that dies between the publish and the answers leaves
//!   records whose answers never went: replayed all the same, as a
//!   commit just before such a death always was.)
//! - **Of the disk's commit**: a record carries the commit number the
//!   disk was at. Replayed only onto that commit: once the disk moved
//!   past it, the change is on the disk already.
//! - **Dirty**: the header says, with the commit number, that a change
//!   was made and not yet published (`Log::dirty`, set before the change
//!   by `Marked::mark`). A service that died so may have lost changes it
//!   took from somewhere else than a request (a shared file's pages):
//!   the next one owes every open file an error at its next fsync, as
//!   write-batch-1's `HELD_MARK` says - and only then.
//!
//! # What it is not
//!
//! Not for a power cut: the log is memory, lost with it, and the disk is
//! then at its last commit - copy-on-write's whole prefix of the requests
//! made, as before. fsync and O_SYNC are unchanged: they commit.
//!
//! # Layout
//!
//! A header of `HEADER` bytes - `MAGIC`, the published bytes, the dirty
//! commit number + 1 (0: clean), the commit it was begun after - then
//! the records, each: the op (u8),
//! the commit number (u64), the number (offset, length; u64), the path's
//! length (u16), the data's length (u32), the path, the data. Little
//! endian throughout.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use crate::{Status, Store};

/// The header's first word.
pub const MAGIC: u64 = u64::from_le_bytes(*b"TAAJINT1");
/// The header's size.
pub const HEADER: usize = 64;
/// A record's fixed part.
const RECORD_HEAD: usize = 1 + 8 + 8 + 2 + 4;
/// The memory object's size: a window of small changes, each with its
/// bytes. Its pages are the service's from the start (MEMORY_CREATE
/// charges them all): 256 KiB, not a held window's most (HELD_MOST, 16
/// MiB), which on a small machine took memory hibernation needed - nor
/// the 2 MiB of before, with which hibernate64's two-CPU image ran out
/// of memory at its write 2 runs in 8 (the image 500 to 1000 pages
/// bigger than without the log). A window of small changes - creates,
/// removes, small writes - fits; a window past it (bulk writes) is
/// answered as before the log (the request loop's `may_wait`), or
/// committed first if it holds a REMOVE.
pub const BYTES: u64 = 256 << 10;
/// Its name in init's hold.
pub const HOLD: &str = "fs.intents";

/// What a record changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Op {
    /// `Store::write(path, number, data)`.
    Write = 1,
    /// `Store::write_whole(path, data)`.
    WriteWhole = 2,
    /// `Store::truncate(path, number)`.
    Truncate = 3,
    /// `Store::remove(path)`.
    Remove = 4,
}

impl Op {
    fn from_u8(byte: u8) -> Option<Op> {
        match byte {
            1 => Some(Op::Write),
            2 => Some(Op::WriteWhole),
            3 => Some(Op::Truncate),
            4 => Some(Op::Remove),
            _ => None,
        }
    }
}

/// One change, as logged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub op: Op,
    /// The disk's commit number when it was made.
    pub generation: u64,
    pub number: u64,
    pub path: String,
    pub data: Vec<u8>,
}

/// Where the log is kept: the memory object (the service's, by
/// MEMORY_READ and MEMORY_WRITE), or bytes in memory (the tests').
pub trait Memory {
    /// `bytes` at `offset`; false if they could not be written.
    fn write(&mut self, offset: u64, bytes: &[u8]) -> bool;
    /// `out.len()` bytes from `offset`; false if they could not be read.
    fn read(&self, offset: u64, out: &mut [u8]) -> bool;
    /// How many bytes it has.
    fn size(&self) -> u64;
}

impl Memory for Vec<u8> {
    fn write(&mut self, offset: u64, bytes: &[u8]) -> bool {
        let Some(end) = usize::try_from(offset).ok().and_then(|at| at.checked_add(bytes.len())) else { return false };
        match self.get_mut(offset as usize..end) {
            Some(place) => {
                place.copy_from_slice(bytes);
                true
            }
            None => false,
        }
    }
    fn read(&self, offset: u64, out: &mut [u8]) -> bool {
        let Some(end) = usize::try_from(offset).ok().and_then(|at| at.checked_add(out.len())) else { return false };
        match self.get(offset as usize..end) {
            Some(place) => {
                out.copy_from_slice(place);
                true
            }
            None => false,
        }
    }
    fn size(&self) -> u64 {
        self.len() as u64
    }
}

/// The service's side: records appended as changes are made, published
/// before their answers go.
pub struct Log {
    memory: Box<dyn Memory + Send>,
    /// Bytes of records after the header.
    appended: u64,
    published: u64,
    /// The dirty mark written, for this commit number.
    dirty: Option<u64>,
    /// A change that cannot be logged since the last commit.
    spoiled: bool,
    /// The memory could not be written: nothing is published again.
    broken: bool,
    /// The disk's commit when it was last begun.
    base: u64,
}

impl Log {
    /// A log on `memory`, empty, for a disk at commit `generation`.
    pub fn new(memory: Box<dyn Memory + Send>, generation: u64) -> Log {
        let mut log = Log { memory, appended: 0, published: 0, dirty: None, spoiled: false, broken: false, base: generation };
        log.begin(generation);
        log
    }

    fn header(&mut self, magic: u64, published: u64, dirty: Option<u64>) -> bool {
        let mut header = [0u8; HEADER];
        header[..8].copy_from_slice(&magic.to_le_bytes());
        header[8..16].copy_from_slice(&published.to_le_bytes());
        header[16..24].copy_from_slice(&dirty.map_or(0, |generation| generation.wrapping_add(1)).to_le_bytes());
        header[24..32].copy_from_slice(&self.base.to_le_bytes());
        let written = self.memory.write(0, &header);
        if !written && !self.broken {
            // Unreadable from now on, if the memory takes that much: a
            // header left as it was could read as clean.
            self.broken = true;
            let _ = self.memory.write(0, &[0u8; 8]);
        }
        written
    }

    /// Empty again: after a commit, at `generation`, which put everything
    /// before it on the disk.
    /// Not once discarded, or its memory failed: it stays unreadable.
    pub fn begin(&mut self, generation: u64) {
        if self.broken {
            return;
        }
        self.base = generation;
        self.appended = 0;
        self.published = 0;
        self.dirty = None;
        self.spoiled = false;
        self.header(MAGIC, 0, None);
    }

    /// A change is about to be made at commit `generation`, and will not
    /// be published before it is: said in the header first.
    pub fn dirty(&mut self, generation: u64) {
        if self.dirty != Some(generation) && !self.broken {
            self.dirty = Some(generation);
            self.header(MAGIC, self.published, Some(generation));
        }
    }

    /// A change made that is not logged: nothing published until the
    /// next commit.
    pub fn spoil(&mut self, generation: u64) {
        self.dirty(generation);
        self.spoiled = true;
    }

    /// The change `op` made at commit `generation`, logged (unpublished).
    /// One that does not fit spoils the window instead.
    pub fn append(&mut self, op: Op, generation: u64, path: &str, number: u64, data: &[u8]) {
        self.dirty(generation);
        if self.spoiled || self.broken {
            return;
        }
        let length = RECORD_HEAD + path.len() + data.len();
        let at = HEADER as u64 + self.appended;
        let (Ok(path_length), Ok(data_length)) = (u16::try_from(path.len()), u32::try_from(data.len())) else {
            self.spoiled = true;
            return;
        };
        if at + length as u64 > self.memory.size() {
            self.spoiled = true;
            return;
        }
        let mut head = Vec::with_capacity(RECORD_HEAD + path.len());
        head.push(op as u8);
        head.extend_from_slice(&generation.to_le_bytes());
        head.extend_from_slice(&number.to_le_bytes());
        head.extend_from_slice(&path_length.to_le_bytes());
        head.extend_from_slice(&data_length.to_le_bytes());
        head.extend_from_slice(path.as_bytes());
        // No bytes (a REMOVE's, a TRUNCATE's): no second write - a system
        // call each in the service (fs-small-1).
        if !self.memory.write(at, &head) || !(data.is_empty() || self.memory.write(at + head.len() as u64, data)) {
            // As a header that cannot be written: unreadable, if it can be.
            self.broken = true;
            let _ = self.memory.write(0, &[0u8; 8]);
            return;
        }
        self.appended += length as u64;
    }

    /// Everything appended counts from now on - called just before the
    /// answers of what was appended go. False if it cannot: the window
    /// was spoiled, or the memory failed; the caller does not count on the log for it.
    pub fn publish(&mut self) -> bool {
        if self.spoiled || self.broken {
            return false;
        }
        if self.appended == self.published && self.dirty.is_none() {
            return true;
        }
        if !self.header(MAGIC, self.appended, None) {
            return false;
        }
        self.published = self.appended;
        self.dirty = None;
        true
    }

    /// Nothing in it counts: a commit failed, and the service ends with
    /// what was held lost - told as write-batch-1 tells it.
    pub fn discard(&mut self) {
        self.header(0, 0, None);
        self.broken = true;
    }
}

/// What a log left by a service before holds for the disk at commit
/// `generation`.
#[derive(Debug, PartialEq, Eq)]
pub struct Left {
    /// The published records made at `generation`, in order.
    pub records: Vec<Record>,
    /// A change made at `generation` and never published: the service
    /// may have lost one it was not asked for.
    pub dirty: bool,
}

/// The log in `memory`, for a disk at commit `generation`: None if there
/// is no log (never written, discarded). A log that cannot be read whole
/// is dirty, with what could be read before.
pub fn left(memory: &dyn Memory, generation: u64) -> Option<Left> {
    let mut header = [0u8; HEADER];
    if !memory.read(0, &mut header) || u64::from_le_bytes(header[..8].try_into().ok()?) != MAGIC {
        return None;
    }
    // Never past the memory, whatever the header says.
    let published = u64::from_le_bytes(header[8..16].try_into().ok()?).min(memory.size().saturating_sub(HEADER as u64));
    let dirty_word = u64::from_le_bytes(header[16..24].try_into().ok()?);
    let base = u64::from_le_bytes(header[24..32].try_into().ok()?);
    // A disk behind the commit the log was begun after (it fell back to
    // an older root): what came after is not known - dirty, nothing to
    // make again.
    if generation < base {
        return Some(Left { records: Vec::new(), dirty: true });
    }
    // Dirty at this commit - or at a later one the disk does not have
    // (a store's own commit inside a window, then that root lost).
    let mut dirty = dirty_word != 0 && dirty_word.wrapping_sub(1) >= generation;
    let mut records = Vec::new();
    let mut at = 0u64;
    while at < published {
        match record(memory, HEADER as u64 + at, published - at) {
            Some((record, length)) => {
                at += length;
                if record.generation == generation {
                    records.push(record);
                } else if record.generation > generation {
                    // Made on a commit the disk does not have: not made
                    // again, and owed.
                    dirty = true;
                }
            }
            None => {
                dirty = true;
                break;
            }
        }
    }
    Some(Left { records, dirty })
}

/// The record at `offset`, within `room` bytes: it and its length.
fn record(memory: &dyn Memory, offset: u64, room: u64) -> Option<(Record, u64)> {
    let mut head = [0u8; RECORD_HEAD];
    if room < RECORD_HEAD as u64 || !memory.read(offset, &mut head) {
        return None;
    }
    let op = Op::from_u8(head[0])?;
    let generation = u64::from_le_bytes(head[1..9].try_into().ok()?);
    let number = u64::from_le_bytes(head[9..17].try_into().ok()?);
    let path_length = u16::from_le_bytes(head[17..19].try_into().ok()?) as u64;
    let data_length = u32::from_le_bytes(head[19..23].try_into().ok()?) as u64;
    let length = RECORD_HEAD as u64 + path_length + data_length;
    if length > room {
        return None;
    }
    let mut path = alloc::vec![0u8; path_length as usize];
    let mut data = alloc::vec![0u8; data_length as usize];
    let base = offset + RECORD_HEAD as u64;
    if !memory.read(base, &mut path) || !memory.read(base + path_length, &mut data) {
        return None;
    }
    Some((Record { op, generation, number, path: String::from_utf8(path).ok()?, data }, length))
}

/// `records` made again on `store`, in order. The first that fails ends
/// it: its status.
pub fn replay(store: &mut impl Store, records: &[Record]) -> Result<(), Status> {
    for record in records {
        match record.op {
            Op::Write => store.write(&record.path, record.number, &record.data).map(|_| ())?,
            Op::WriteWhole => store.write_whole(&record.path, &record.data).map(|_| ())?,
            Op::Truncate => store.truncate(&record.path, record.number)?,
            Op::Remove => store.remove(&record.path)?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn memory(bytes: usize) -> Box<dyn Memory + Send> {
        Box::new(vec![0u8; bytes])
    }

    /// The log's own memory, to read as the next service would.
    fn bytes_of(log: &Log) -> Vec<u8> {
        let mut out = vec![0u8; log.memory.size() as usize];
        assert!(log.memory.read(0, &mut out));
        out
    }

    #[test]
    fn only_published_records_of_the_disks_commit_count() {
        let mut log = Log::new(memory(4096), 0);
        assert_eq!(left(&bytes_of(&log), 5), Some(Left { records: vec![], dirty: false }), "empty and clean");
        log.append(Op::Write, 5, "a/f", 0, b"bytes");
        log.append(Op::Remove, 5, "a/g", 0, b"");
        let seen = left(&bytes_of(&log), 5).unwrap();
        assert!(seen.records.is_empty() && seen.dirty, "appended, not published: none, and dirty");
        assert!(log.publish());
        let seen = left(&bytes_of(&log), 5).unwrap();
        assert_eq!(seen.records.len(), 2);
        assert_eq!((seen.records[0].op, seen.records[0].path.as_str(), &seen.records[0].data[..]), (Op::Write, "a/f", &b"bytes"[..]));
        assert_eq!((seen.records[1].op, seen.records[1].path.as_str()), (Op::Remove, "a/g"));
        assert!(!seen.dirty);
        // Another commit on the disk: nothing of it counts.
        assert_eq!(left(&bytes_of(&log), 6), Some(Left { records: vec![], dirty: false }));
        // Begun again after a commit: empty.
        log.begin(5);
        assert_eq!(left(&bytes_of(&log), 5), Some(Left { records: vec![], dirty: false }));
        log.discard();
        assert_eq!(left(&bytes_of(&log), 5), None, "discarded: no log");
        assert!(!log.publish(), "and nothing published again");
    }

    #[test]
    fn a_spoiled_or_full_window_is_not_published() {
        let mut log = Log::new(memory(HEADER + 64), 0);
        log.append(Op::Write, 1, "f", 0, b"x");
        log.spoil(1);
        assert!(!log.publish(), "spoiled");
        log.begin(2);
        assert!(log.publish(), "a commit later: clean again");
        log.append(Op::Write, 2, "f", 0, &[7u8; 64]);
        assert!(!log.publish(), "did not fit: spoiled");
        let seen = left(&bytes_of(&log), 2).unwrap();
        assert!(seen.records.is_empty() && seen.dirty);
        // A commit gives the room back: what fit once fits again.
        log.begin(3);
        for round in 0..3 {
            log.append(Op::Write, 3, "f", 0, &[1u8; 30]);
            assert!(log.publish(), "round {round}: fits after the commit");
            log.begin(3);
        }
    }

    #[test]
    fn dirty_is_said_before_and_cleared_by_publishing() {
        let mut log = Log::new(memory(4096), 0);
        log.dirty(3);
        assert!(left(&bytes_of(&log), 3).unwrap().dirty, "said at once");
        assert!(!left(&bytes_of(&log), 4).unwrap().dirty, "of another commit: not");
        assert!(log.publish());
        assert!(!left(&bytes_of(&log), 3).unwrap().dirty);
    }

    #[test]
    fn a_torn_log_is_dirty_with_what_came_before() {
        let mut log = Log::new(memory(4096), 0);
        log.append(Op::Truncate, 9, "t", 4, b"");
        log.append(Op::Write, 9, "w", 1, b"abc");
        assert!(log.publish());
        let mut bytes = bytes_of(&log);
        // The second record's op made nonsense.
        bytes[HEADER + RECORD_HEAD + 1] = 99;
        let seen = left(&bytes, 9).unwrap();
        assert_eq!((seen.records.len(), seen.dirty), (1, true));
        assert_eq!((seen.records[0].op, seen.records[0].number), (Op::Truncate, 4));
    }

    /// The review's case: a disk that fell back behind the commit the
    /// log was begun after says dirty, and nothing is made again; a
    /// header that says more than the memory holds is read no further.
    #[test]
    fn a_disk_behind_the_log_is_dirty_and_a_lying_header_is_cut() {
        let mut log = Log::new(memory(4096), 7);
        assert_eq!(left(&bytes_of(&log), 7), Some(Left { records: vec![], dirty: false }));
        assert_eq!(left(&bytes_of(&log), 6), Some(Left { records: vec![], dirty: true }), "fell back");
        assert_eq!(left(&bytes_of(&log), 9), Some(Left { records: vec![], dirty: false }), "ahead: committed since");
        log.append(Op::Write, 7, "f", 0, b"x");
        assert!(log.publish());
        let mut bytes = bytes_of(&log);
        bytes[8..16].copy_from_slice(&u64::MAX.to_le_bytes());
        let seen = left(&bytes, 7).unwrap();
        assert_eq!((seen.records.len(), seen.dirty), (1, true), "the record, then nothing more that reads");
    }


    /// A discarded log is never read again, not even after a begin.
    #[test]
    fn a_discarded_log_stays_unread() {
        let mut log = Log::new(memory(4096), 1);
        log.append(Op::Remove, 1, "f", 0, &[]);
        assert!(log.publish());
        log.discard();
        assert_eq!(left(&bytes_of(&log), 1), None);
        log.begin(2);
        assert_eq!(left(&bytes_of(&log), 2), None, "a begin does not bring it back");
        log.append(Op::Remove, 2, "g", 0, &[]);
        assert!(!log.publish());
    }


    /// Records or a dirty mark of a commit the disk does not have (a
    /// store's own commit inside the window, its root then lost): owed.
    #[test]
    fn a_later_commits_records_are_owed() {
        let mut log = Log::new(memory(4096), 4);
        log.append(Op::Write, 4, "f", 0, b"a");
        log.append(Op::Write, 5, "f", 1, b"b");
        assert!(log.publish());
        let seen = left(&bytes_of(&log), 4).unwrap();
        assert_eq!((seen.records.len(), seen.dirty), (1, true), "G+1's record owed");
        let seen = left(&bytes_of(&log), 5).unwrap();
        assert_eq!((seen.records.len(), seen.dirty), (1, false));
        log.dirty(6);
        assert!(left(&bytes_of(&log), 5).unwrap().dirty, "dirty at a later commit");
    }


    /// A memory that fails a record's write: the log is unreadable from
    /// then on (its magic cleared), never left reading as clean.
    #[test]
    fn a_log_whose_memory_fails_is_never_read_as_clean() {
        struct Failing(Vec<u8>, u64);
        impl Memory for Failing {
            fn write(&mut self, offset: u64, bytes: &[u8]) -> bool {
                if offset >= self.1 {
                    return false;
                }
                Memory::write(&mut self.0, offset, bytes)
            }
            fn read(&self, offset: u64, out: &mut [u8]) -> bool {
                Memory::read(&self.0, offset, out)
            }
            fn size(&self) -> u64 {
                self.0.len() as u64
            }
        }
        let mut log = Log::new(Box::new(Failing(vec![0u8; 4096], HEADER as u64)), 1);
        log.append(Op::Write, 1, "f", 0, b"x");
        assert!(!log.publish(), "broken");
        log.begin(2);
        let mut bytes = vec![0u8; 4096];
        assert!(log.memory.read(0, &mut bytes));
        assert_eq!(left(&bytes, 2), None, "unreadable, not clean");
    }

}
