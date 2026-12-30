//! Shared mappings of files (J79, j79-shared-1): what the file service
//! keeps so that `mmap(MAP_SHARED)` of a file is the file - one set of
//! pages for every program mapping it, what one writes seen at once by
//! the others, by read() and by a program started from the file, and
//! written to the file.
//!
//! **The object: one per file.** For a file mapped shared, the service
//! makes one paged object of the file's pages from its start
//! (MEMORY_PAGED with `abi::pager::SWAP | abi::pager::FILE`) - as long as
//! the file, or the longest mapping asked for, if that is longer - and is
//! its pager. Every program mapping the file is given that object (MAP
//! with `protocol::MAP_SHARE`), writable with `protocol::MAP_SHARE_WRITE`
//! on a channel open for writing, and maps it whole: the mapping is at
//! the offset asked for, inside it. A mapping longer than the object
//! makes it longer first (SUPPLY_GROW, `Shared::lengthen`); the mappings
//! made before keep their lengths. So each page of the file has one copy
//! in memory, whoever maps it - nothing to merge between copies. (Before
//! the third review a longer mapping got an object of its own, and three
//! reviews in a row found bytes lost in merging their copies.) Its pages
//! are asked for as they are first touched (`fill_run`: the file's
//! bytes, zeros past its end), so a mapping of any size costs only the
//! pages touched.
//!
//! **Dirty pages, from the kernel.** A FILE object's page is mapped
//! read-only until a mapping writes it: that write faults, and the
//! kernel marks the page dirty as it makes the entry writable. The
//! service takes dirty pages (MEMORY_SUPPLY's SUPPLY_TAKE_DIRTY: the mark
//! cleared, the page write-protected in every mapping, every CPU told,
//! then its bytes copied) and writes only those to the file
//! (`write_back`). A page no mapping wrote is never written back,
//! however stale it is against the file - so nothing the file got by
//! another way (a write() through another object, a stream, a cut) is
//! undone by a page that only held the old bytes. Under pressure the
//! kernel sends a dirty page in a STORE (written to the file, `stored`),
//! a clean one in a DROP (no bytes): both counted, so the service knows
//! which pages are there.
//!
//! **One set of bytes.** While an object lives, its dirty pages are the
//! file's newest bytes; the file on the disk may be older. So before the
//! service serves any request about the file - a read, a STAT, a MAP, an
//! fsync (`msync`), a start of a program from it - it takes and writes
//! the dirty pages (`write_back`); and after a request that changes the
//! file's bytes - by its op, not by its stamp (`changes`) - it puts the
//! bytes changed into the pages there (`written`, SUPPLY_WRITE, in place:
//! the page's mark left as it is). A file that grew has the bytes between
//! its old end and its new one put in too, so a mapping's bytes past the
//! old end never show in a hole. A page not there needs nothing: its
//! next fill reads the file.
//!
//! **A STORE older than a write.** The kernel may be making a STORE of a
//! dirty page while a write() is served: the STORE then brings the
//! page's bytes from before the write, and would put them back in the
//! file after it. SUPPLY_WRITE says how many STOREs and DROPs of the page
//! the kernel has sent (K288's count); the service counts those it has
//! read. A write that finds the page not there while the counts differ,
//! or the page moving, notes a guard: the bytes it wrote, and the count
//! up to which messages are older than it. Such a STORE is written to the
//! file except where the guard is; so is a dirty page taken while a
//! write() waits for it to stop moving (an eviction given up). A guard
//! goes when its message is read, when the page takes the write in
//! place, and when the page goes without a message or comes back from
//! the file (no message older than the file's bytes is left then) - so
//! none outlives its use, and there are at most as many as messages on
//! their way and pages moving (one a page and count, a bit a byte).
//!
//! **A STORE is a merge.** A page's bytes and the file's agree when the
//! page is filled, and every change the file gets after - a write(), a
//! stream, a cut - is put into the page in place, or, if the page is on
//! its way out, guarded. So a STORE's base, the
//! file as the page last agreed with it, is the file now except where a
//! guard is: a byte that differs from the file outside the guards is the
//! mapping's own change, and is written; a guarded byte is the file's
//! newer one, and is kept.
//!
//! **Which file.** An object follows the open files that hold it (their
//! nodes, `follow`): the node table moves a node with a rename of its
//! file or of a directory above it, and sets an open file aside when it
//! is removed or renamed over - so a file put in its place, by a rename
//! onto its name or by a remove and a create, is another file, with
//! another object. A file truly gone (its every holder's node gone)
//! detaches its object: its pages stay, the rest read zeros, and nothing
//! more is written.
//!
//! **Who holds it.** Each open file a mapping was asked on (its node)
//! holds the object: libc keeps a handle of the file, outside the
//! program's descriptors, for as long as the mapping lives. When the last
//! holder closes - the mapping gone, or the program ended, however it
//! ended - the dirty pages are written to the file and the service lets
//! go of its handle; the object goes once no mapping is left either.
//!
//! **Parked (fs-bulk-2).** An object only ever read through (libc's
//! read(), fs-pages-2: never a writable handle given) whose last holder
//! closes is kept - parked - through that holder's node, which the
//! service keeps open, as a lingering file's (`park`): the next open of
//! the file reads the same pages, as Linux reads its page cache after a
//! close and an open. It is the file's while parked as while held: its
//! path is followed through the node, and every change made by a
//! request is put into its pages (`written`). It is unparked - the node
//! given back to close, and the object let go if nobody holds it - when
//! the file is removed, set aside or gone (`unpark_stale`: else the node
//! would keep a removed file's blocks), when a writable handle of it is
//! given (`give_writable`: its dirty pages must be written at its last
//! close), when PARKED_MAX are parked and another would be, when a new
//! object needs its place, and when memory runs low (the service's
//! part). Its pages are the room's, as any: the oldest dropped first.
//!
//! **Errors.** A dirty page that could not be written is noted on its
//! object and told to the next fsync or msync(MS_SYNC) of the file
//! (STAT with `protocol::STAT_SYNC`), as Linux tells a write-back error.
//!
//! **Room.** The service counts the pages it has placed (the kernel says
//! whether a page was placed) less those sent back or dropped. All the
//! objects together keep within a room of pages (`room_pages`). A FILL
//! that finds the room full makes room first: the oldest pages placed,
//! across every file, are dropped by the service itself
//! (SUPPLY_EVICT) - clean ones at once, dirty ones once written back. A
//! touch is never ended because of what others touched: if nothing can
//! be dropped, the FILL waits (`waiting`) and is answered when room is
//! made. A detached object's pages are the room's too, and are dropped
//! like any other: it is no file's, so its dirty pages are taken and let
//! go first. A program's handle cannot be duplicated, so a detached
//! object is mapped only by one that let go of its hold or gave its one
//! handle away (it must be able to travel: the kernel moves it only with
//! TRANSFER).
//!
//! **Which file, by node.** A request finds the object of its file by
//! path, or by the store's identity as it is now - a file given a second
//! name after it was mapped is found through either.

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;

use crate::{Status, Store};

/// What SUPPLY_WRITE found (abi::pager::IN_PLACE_*).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Found {
    /// The page is there: written.
    Done,
    /// Not there: nothing done.
    NotThere,
    /// On its way out or in: nothing done, ask again.
    Moving,
    /// The object is gone (or the call refused): nothing to do.
    Gone,
}

impl Found {
    /// From SUPPLY_WRITE's low byte.
    pub fn from_code(code: u64) -> Found {
        match code {
            0 => Found::Done,
            2 => Found::Moving,
            _ => Found::NotThere,
        }
    }
}

/// What SUPPLY_TAKE_DIRTY found (abi::pager::TAKEN, NONE, MOVING).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Take {
    /// This page was dirty: its bytes copied out, the page clean again.
    Taken(u64),
    /// No dirty page from the one asked on.
    None,
    /// This dirty page is on its way out (its STORE being made) or in.
    Moving(u64),
    /// The object is gone.
    Gone,
    /// The call failed otherwise (the sixth review): nothing taken, the
    /// object still there - asked again later; never taken for settled.
    Failed,
}

impl Take {
    /// From SUPPLY_TAKE_DIRTY's (what, page).
    pub fn from_answer(what: u64, page: u64) -> Take {
        match what {
            0 => Take::Taken(page),
            2 => Take::Moving(page),
            _ => Take::None,
        }
    }
}

/// What a supply of a page did (MEMORY_SUPPLY's answer).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Supply {
    /// The page is placed: counted.
    Placed,
    /// There already, or on its way in or out: nothing placed.
    NotPlaced,
    /// Refused (no memory now): the kernel asks again, or tells its
    /// toucher; nothing placed.
    Refused,
    /// The object is gone.
    Gone,
}

/// What the service's drop of a page did (SUPPLY_EVICT).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Evict {
    /// Dropped: no message comes for it.
    Evicted,
    /// Dirty, not there or moving: left as it was.
    Kept,
    /// The object is gone.
    Gone,
}

/// The kernel's side of an object, as the service sees it: taaj's
/// memory_supply_write, memory_take_dirty, memory_supply_placed,
/// memory_lose and memory_evict in the service, a model in the tests.
pub trait Kernel {
    /// SUPPLY_WRITE: what it found, and the page's count of STOREs and
    /// DROPs sent.
    fn write(&mut self, object: u64, offset: u64, bytes: &[u8]) -> (Found, u16);
    /// SUPPLY_TAKE_DIRTY from offset `from`: what it found (the page's
    /// bytes in `out` if taken), and the object's count of STOREs and
    /// DROPs sent.
    fn take_dirty(&mut self, object: u64, from: u64, out: &mut [u8]) -> (Take, u32);
    /// The answer to a FILL: a page's bytes at `offset`.
    fn supply_page(&mut self, object: u64, offset: u64, bytes: &[u8]) -> Supply;
    /// The page at `offset` cannot be had (its file unreadable, K294):
    /// its toucher is told. False if the object is gone.
    fn lose_page(&mut self, object: u64, offset: u64) -> bool;
    /// SUPPLY_EVICT: the clean page at `offset` dropped by the service.
    fn drop_clean(&mut self, object: u64, offset: u64) -> Evict;
    /// SUPPLY_GROW: the object made `size` bytes long. False if the
    /// kernel had no room (nothing changed).
    fn grow(&mut self, object: u64, size: u64) -> bool;
}

/// A STORE must be read before going on: of page `page` of file `index`
/// (its channel is read, and the work asked again).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pending {
    pub index: usize,
    pub page: u64,
}

/// Bytes of a page that write()s put in the file while the page could
/// not take them - a STORE older than them on its way, or the page
/// moving (the module's "A STORE older than a write"): one guard for each
/// page and count, the bytes a bit each. So there are at most as many as
/// messages on their way, and pages moving, and no guard ever covers a
/// byte no write() changed.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Guard {
    page: u64,
    /// Messages of the page up to this count are older than the writes.
    until: u16,
    /// The bytes guarded, a bit each.
    bytes: Vec<u64>,
}

impl Guard {
    fn covers(&self, at: usize) -> bool {
        self.bytes.get(at / 64).is_some_and(|word| word & (1 << (at % 64)) != 0)
    }
}

/// Where an open file is now (`Shared::follow`).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Located {
    /// At this path (a removed file's, in REMOVED, while it is open).
    At(String),
    /// Gone: removed with nowhere to set it aside.
    Gone,
}

/// A file mapped shared: its object, and what the service knows of it.
pub struct SharedFile {
    /// The pager's number: the key in every FILL, STORE and DROP.
    pub id: u64,
    /// The file's path, followed through its holders' nodes. Which file
    /// it is is asked of the store when needed (`same_file`), never kept:
    /// a file may get a second name, or lose one, while it is mapped.
    pub path: String,
    /// The service's handle for its pager's work (WRITE and PAGER, no
    /// READ: it does not keep the object alive).
    pub object: u64,
    /// Its handle that keeps the object, while `held`; the pager's
    /// channel. The service's to use; the tests leave them 0.
    pub strong: u64,
    pub channel: u64,
    /// The service holds the object - some node holds it - and gives it
    /// to new mappings. Once let go, the object lives only as long as a
    /// mapping does, and it is detached: nothing more is written.
    pub held: bool,
    /// Its pages, from the file's start: as long as its longest mapping
    /// (`Shared::lengthen`), never shorter.
    pub pages: u64,
    /// Pages given at least once, a bit each: what was read of the file.
    given: Vec<u64>,
    /// Pages there now, a bit each, as far as the service knows: placed
    /// (the kernel said so), less those sent back (STORE or DROP) or
    /// dropped by the service.
    present: Vec<u64>,
    /// How many bits of `present` are set: what the room counts.
    pub resident: u64,
    /// STOREs and DROPs read so far of each page that had one, wrapping.
    stores: Vec<(u64, u16)>,
    /// STOREs and DROPs read so far, every page, wrapping: against the
    /// kernel's count, whether one is still on its way.
    sent_read: u32,
    guards: Vec<Guard>,
    /// The open files that hold it: (number in the port's keys, node).
    pub holds: Vec<(u64, usize)>,
    /// The file is gone, or the object let go: pages are filled with
    /// zeros and nothing is written back. Its pages are still the room's,
    /// and dropped to make room (their bytes go: it is no file's).
    pub detached: bool,
    /// A writable handle of it was ever given (MAP_SHARE_WRITE): then its
    /// mappings may write what no request carries, and clients' kept
    /// answers of it are held off (`Shared::pinned`, j115-rest-1). One
    /// only ever given read-only - libc's read() of a file (fs-pages-2)
    /// - changes only by requests, each marked, and is not pinned: a
    /// kept answer of it, and a read through it, hold until a mark.
    pub writable: bool,
    /// The last write-back error (a dirty page that could not be written
    /// to the file), and how many there have been, wrapping: each open
    /// file is told of them once, at its next fsync or msync (`take_error`),
    /// as Linux's errseq tells each open file description.
    pub error: Option<Status>,
    errors: u32,
    /// Whether any open file has been told of the last error: an open made
    /// before that is told of it at its first sync (`opened`).
    error_seen: bool,
    /// The errors each open file (its number in the port's keys) has been
    /// told of, or counted from when it was opened.
    seen: Vec<(u64, u32)>,
    /// Its error count when it began to linger (`Shared::linger`): an
    /// error since is one of its lingering pages (`lingering_failed`).
    lingered_at: u32,
    /// When it was parked (`Shared::park`, a count: the oldest goes
    /// first), 0 if it is not.
    pub parked: u64,
    /// The page a FILL that goes on from the last one asks for, and how
    /// many pages that one read (`Shared::fill`'s read-ahead, fs-bulk-2).
    next_fill: u64,
    window: u64,
}

impl SharedFile {
    pub fn new(id: u64, path: &str, object: u64, pages: u64) -> SharedFile {
        SharedFile {
            id,
            path: String::from(path),
            object,
            strong: 0,
            channel: 0,
            held: true,
            pages,
            given: alloc::vec![0; pages.div_ceil(64) as usize],
            present: alloc::vec![0; pages.div_ceil(64) as usize],
            resident: 0,
            stores: Vec::new(),
            sent_read: 0,
            guards: Vec::new(),
            holds: Vec::new(),
            detached: false,
            writable: false,
            error: None,
            errors: 0,
            error_seen: false,
            seen: Vec::new(),
            lingered_at: 0,
            parked: 0,
            next_fill: u64::MAX,
            window: 0,
        }
    }

    pub fn is_given(&self, page: u64) -> bool {
        page < self.pages && self.given[(page / 64) as usize] & (1 << (page % 64)) != 0
    }

    /// Whether page `page` is there, as far as the service knows.
    pub fn is_present(&self, page: u64) -> bool {
        page < self.pages && self.present[(page / 64) as usize] & (1 << (page % 64)) != 0
    }

    /// Page `page` placed by the kernel (a FILL answered, and the kernel
    /// said it placed it): there now. Counted once, however often said.
    /// Its FILL came after every message of the page sent before it (one
    /// channel, in order), so every guard of the page whose message was
    /// on its way is gone already; one left is for a message that will
    /// never come - an eviction given up - and goes now: the page holds
    /// the file's bytes, and a later STORE of it is the mapping's.
    pub fn supplied(&mut self, page: u64) {
        if page < self.pages {
            self.given[(page / 64) as usize] |= 1 << (page % 64);
            if !self.is_present(page) {
                self.present[(page / 64) as usize] |= 1 << (page % 64);
                self.resident += 1;
            }
            self.forget_guards(page);
        }
    }

    /// Longer, to `pages` pages (its object grown: `Shared::lengthen`).
    fn lengthen(&mut self, pages: u64) {
        if pages > self.pages {
            self.pages = pages;
            self.given.resize(pages.div_ceil(64) as usize, 0);
            self.present.resize(pages.div_ceil(64) as usize, 0);
        }
    }

    /// Page `page` not there any more: sent back, or dropped.
    fn gone(&mut self, page: u64) {
        if self.is_present(page) {
            self.present[(page / 64) as usize] &= !(1 << (page % 64));
            self.resident -= 1;
        }
    }

    /// How many pages were given at least once: what was read of the file.
    pub fn given_count(&self) -> u64 {
        self.given.iter().map(|word| u64::from(word.count_ones())).sum()
    }

    /// STOREs and DROPs of `page` read so far.
    fn stores_read(&self, page: u64) -> u16 {
        self.stores.iter().find(|&&(p, _)| p == page).map_or(0, |&(_, count)| count)
    }

    fn count_store(&mut self, page: u64) -> u16 {
        self.sent_read = self.sent_read.wrapping_add(1);
        self.gone(page);
        match self.stores.iter_mut().find(|(p, _)| *p == page) {
            Some((_, count)) => {
                *count = count.wrapping_add(1);
                *count
            }
            None => {
                self.stores.push((page, 1));
                1
            }
        }
    }

    /// A guard on `start..end` of `page`, for messages up to `until`:
    /// added to the page's guard for that count, if it has one.
    fn guard(&mut self, page: u64, start: usize, end: usize, until: u16) {
        let at = match self.guards.iter().position(|guard| guard.page == page && guard.until == until) {
            Some(at) => at,
            None => {
                self.guards.push(Guard { page, until, bytes: Vec::new() });
                self.guards.len() - 1
            }
        };
        let bytes = &mut self.guards[at].bytes;
        if bytes.len() < end.div_ceil(64) {
            bytes.resize(end.div_ceil(64), 0);
        }
        for i in start..end {
            bytes[i / 64] |= 1 << (i % 64);
        }
    }

    /// The page holds bytes `start..end` of the file now (a write put in
    /// place): no message sent after `sent` can bring older ones there -
    /// those bytes of the guards waiting for later ones go, and only
    /// those (the fourth review: a guard's other bytes may be a write the
    /// page never took, which a later write elsewhere does not change).
    fn written_in_place(&mut self, page: u64, start: usize, end: usize, sent: u16) {
        for guard in self.guards.iter_mut().filter(|guard| guard.page == page && later(guard.until, sent)) {
            for i in start..end.min(guard.bytes.len() * 64) {
                guard.bytes[i / 64] &= !(1 << (i % 64));
            }
        }
        self.guards.retain(|guard| guard.bytes.iter().any(|&word| word != 0));
    }

    /// The page is not there and no message of it is on its way: guards
    /// waiting for a later message are left from an eviction given up,
    /// and go - its next fill reads the file.
    fn forget_later(&mut self, page: u64, sent: u16) {
        self.guards.retain(|guard| guard.page != page || !later(guard.until, sent));
    }

    /// Every guard of `page` gone: the page went without a message (the
    /// service dropped it), or came back from the file (`supplied`) - no
    /// message of it older than the file's bytes is on its way.
    fn forget_guards(&mut self, page: u64) {
        self.guards.retain(|guard| guard.page != page);
    }

    /// Whether byte `at` of `page` is guarded, for a message numbered
    /// `number` (None: any - a dirty page taken, which no message brings).
    fn guarded(&self, page: u64, at: usize, number: Option<u16>) -> bool {
        self.guards.iter().any(|guard| guard.page == page && number.is_none_or(|number| !later(number, guard.until)) && guard.covers(at))
    }

    /// How many guards are kept (for the tests and the service's log).
    pub fn guards(&self) -> usize {
        self.guards.len()
    }

    /// A write-back error: told once to each open file at its next sync.
    pub fn note_error(&mut self, status: Status) {
        self.error = Some(status);
        self.errors = self.errors.wrapping_add(1);
        self.error_seen = false;
    }

    /// How many write-back errors it has had, wrapping.
    pub fn errors(&self) -> u32 {
        self.errors
    }

    /// Whether its last error was told to nobody (every open file of it
    /// closed first): the service's log says so when it lets it go.
    pub fn error_untold(&self) -> bool {
        self.errors != 0 && !self.error_seen
    }

    /// The open file `key` opened now: counted from the errors it has had,
    /// but for one nobody was told of yet, which it is told (Linux's
    /// errseq_sample).
    fn opened(&mut self, key: u64) {
        let from = if self.error_seen || self.errors == 0 { self.errors } else { self.errors.wrapping_sub(1) };
        match self.seen.iter_mut().find(|(k, _)| *k == key) {
            Some(entry) => entry.1 = from,
            None => self.seen.push((key, from)),
        }
    }

    /// The error to tell open file `key` (None: no open file - the root)
    /// at its sync: the last one, if any came since it was told or opened.
    /// An open file the service never saw opened (it was open before the
    /// object was made) counts from no error.
    fn take_error(&mut self, key: Option<u64>) -> Option<Status> {
        let told = match key {
            Some(key) => match self.seen.iter_mut().find(|(k, _)| *k == key) {
                Some(entry) => core::mem::replace(&mut entry.1, self.errors),
                None => {
                    self.seen.push((key, self.errors));
                    0
                }
            },
            None if self.error_seen => self.errors,
            None => self.errors.wrapping_sub(1),
        };
        if told == self.errors {
            return None;
        }
        self.error_seen = true;
        self.error
    }
}

/// Whether count `a` comes after count `b` (wrapping at 2^16).
fn later(a: u16, b: u16) -> bool {
    a != b && a.wrapping_sub(b) < 0x8000
}

/// The shared files.
pub struct Shared {
    pub files: Vec<SharedFile>,
    /// The page size.
    pub page: u64,
    next: u64,
    /// Pages placed, oldest first: (id, page). An entry whose page is not
    /// there any more is passed over (and dropped now and then).
    age: VecDeque<(u64, u64)>,
    /// FILLs that found no room and nothing to drop: (id, page), answered
    /// when room is made (`retry_waiting`).
    waiting: Vec<(u64, u64)>,
    /// The nodes of lingering files removed (`remove`), and of parked
    /// files unparked (`unpark`), for the service to close
    /// (`take_closing`).
    closing: Vec<usize>,
    /// Parkings so far: each parked file's `parked`.
    parkings: u64,
}

/// The most files mapped shared at once: each holds a channel and a port
/// binding.
pub const SHARED_MAX: usize = 64;
/// The places a new read-only object leaves for writable mappings
/// (`Shared::room_for_read_only_object`, fs-pages-2).
pub const READ_ONLY_RESERVE: usize = 16;

/// How far past a file's end (rounded up to a page) a shared mapping may
/// reach (the fourth review): its object's lists cost the service kernel
/// memory by its length, so a mapping of 4 GiB of a file of a page is
/// refused (Busy: libc copies) - but a database that maps ahead of its
/// file, as LMDB and SQLite's -shm do, has room to grow.
pub const PAST_END_MAX: u64 = 64 << 20;

/// Whether a shared mapping that ends at `end` may be made of a file of
/// `size` bytes: within `PAST_END_MAX` of its end rounded up to a page
/// (and never past PAGED_MAX, the most one object holds).
pub fn mapping_allowed(size: u64, end: u64, page: u64) -> bool {
    let whole = size.div_ceil(page.max(1)).saturating_mul(page.max(1));
    end <= whole.saturating_add(PAST_END_MAX) && end <= crate::protocol::PAGED_MAX
}

/// The hold of a file that lingers (`Shared::linger`): no open file's
/// number in the port's keys, which count up from 1.
pub const LINGER: u64 = u64::MAX;

/// The holder's key of a parked object (`Shared::park`, fs-bulk-2): no
/// open file's number, as LINGER's.
pub const PARKED: u64 = u64::MAX - 1;

/// The most objects parked at once: within READ_ONLY_RESERVE's places,
/// so that parked ones leave room for the files being read now.
pub const PARKED_MAX: usize = 16;

/// What one page costs the kernel in a FILE object's lists, at most (the
/// fourth review's charge: kernel64 `Pages::cost` - a 16-byte entry, a
/// dirty bit, a 2-byte STORE count), rounded up.
pub const LIST_BYTES_PER_PAGE: u64 = 24;

/// Whether the objects' lists, `pages` pages of them now, may grow by
/// `more` (charged to the service: its own memory, `limit` and `used`
/// bytes, `used` counting the lists already): all of them within an
/// eighth of what the limit leaves past `headroom` and the service's own
/// use, as /shm's objects are (the fifth review) - so mappings of big
/// files never take the memory the service needs for its own work, and
/// are refused (Busy: the client copies) first. The total, not each
/// grant (the sixth review: an eighth of what each left took ever more).
pub fn lists_fit(pages: u64, more: u64, limit: u64, used: u64, headroom: u64) -> bool {
    let lists = pages.saturating_mul(LIST_BYTES_PER_PAGE);
    let room = limit.saturating_sub(used.saturating_sub(lists)).saturating_sub(headroom);
    pages.saturating_add(more).saturating_mul(LIST_BYTES_PER_PAGE) <= room / 8
}

/// The most objects at once, detached ones too.
pub const OBJECTS_MAX: usize = 2 * SHARED_MAX;

/// The pages the shared objects may hold, all together: half of what the
/// service's limit leaves past `headroom` (the room it keeps for its own
/// work: MAP's MAP_HEADROOM), and never less than ROOM_MIN. Counted in
/// pages there (`resident`), not in the objects' sizes: a big file
/// mapped and touched here and there costs what it touched.
pub fn room_pages(limit: u64, headroom: u64, page: u64) -> u64 {
    (limit.saturating_sub(headroom) / 2 / page.max(1)).max(ROOM_MIN)
}

/// The fewest pages the room has: enough for a few touchers at once.
pub const ROOM_MIN: u64 = 64;

/// The most pages one making of room drops (`make_room`): a FILL's
/// read-ahead, so that the next FILLs find room without each dropping.
pub const DROP_BATCH: u64 = 16;

/// The most pages one FILL reads ahead (fs-bulk-2): a FILL that goes on
/// from where the last one stopped reads twice as many as the last, up
/// to this, as Linux's on-demand read-ahead grows its window on a
/// sequential reader; any other starts again from the service's `ahead`.
pub const AHEAD_MAX: u64 = 256;

/// A FILL's read-ahead (fs-bulk-2): twice the last one's `window`, up to
/// AHEAD_MAX (never under `ahead`), if it asks for `next`, where the
/// last one stopped; `ahead` otherwise.
pub fn read_window(next: u64, window: u64, page: u64, ahead: u64) -> u64 {
    if page == next {
        window.saturating_mul(2).clamp(ahead.max(1), AHEAD_MAX.max(ahead))
    } else {
        ahead
    }
}

/// What became of a FILL (`Shared::fill`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filled {
    /// Answered (or told it cannot be had: its own file unreadable).
    Done,
    /// No room, and nothing could be dropped: it waits, and is answered
    /// when room is made (`retry_waiting`). Its toucher waits too - it is
    /// never ended for what others touched.
    Waiting,
    /// The object is gone.
    Gone,
}

/// A message on an object's channel (`Shared::message`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Message<'a> {
    /// FILL of this page.
    Fill(u64),
    /// STORE of this page, its bytes.
    Store(u64, &'a [u8]),
    /// DROP of this page.
    Drop(u64),
}

/// The bytes a request changes in its file, by its op (`written`'s
/// ranges): a WRITE's or a WRITE_FROM's own bytes (at the end as it was
/// for an APPEND); a WRITE_WHOLE's whole file; and for any request that
/// moved the file's end, the bytes between the old end and the new - a
/// grow's hole and new bytes, a cut's bytes past the new end (zeros
/// now). `before` and `after` are the file's sizes; `length` is a WRITE's
/// data length or WRITE_FROM's (`write_length`). Not by the file's stamp:
/// two writes in one commit leave it as it was.
pub fn changes(op: u8, number: u64, length: u64, before: u64, after: u64) -> Vec<(u64, u64)> {
    use crate::protocol;
    let mut out = Vec::new();
    match op {
        protocol::WRITE | protocol::WRITE_FROM => {
            let at = if number == protocol::APPEND { before } else { number };
            if length > 0 {
                out.push((at, length));
            }
        }
        protocol::WRITE_WHOLE => out.push((0, before.max(after))),
        _ => {}
    }
    if before != after {
        out.push((before.min(after), before.abs_diff(after)));
    }
    out
}

/// A WRITE_FROM's length, from its data ([from: u64] [length: u64]), or
/// a WRITE's data's.
pub fn write_length(op: u8, data: &[u8]) -> u64 {
    match op {
        crate::protocol::WRITE_FROM => data.get(8..16).and_then(crate::protocol::number).unwrap_or(0),
        _ => data.len() as u64,
    }
}

impl Shared {
    pub fn new(page: u64) -> Shared {
        Shared { files: Vec::new(), page, next: 1, age: VecDeque::new(), waiting: Vec::new(), closing: Vec::new(), parkings: 0 }
    }

    /// No file mapped shared, and no node left to close.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.closing.is_empty()
    }

    /// File `index` gone (its object's channel closed): taken out. The
    /// node it lingered through, if it did, is kept for the service to
    /// close (`take_closing`; the sixth review: else that node, and a
    /// removed file set aside for it, stayed until a restart).
    pub fn remove(&mut self, index: usize) -> SharedFile {
        if let Some(node) = self.lingers(index) {
            self.closing.push(node);
        }
        if let Some(node) = self.parked_through(index) {
            self.closing.push(node);
        }
        self.files.swap_remove(index)
    }

    /// The nodes to close: those of lingering files removed.
    pub fn take_closing(&mut self) -> Vec<usize> {
        core::mem::take(&mut self.closing)
    }

    /// The pages of every object's lists, all together: what the service
    /// pays the kernel for them (`lists_fit`).
    pub fn lists_pages(&self) -> u64 {
        self.files.iter().map(|file| file.pages).sum()
    }

    /// A new pager's number; never 0.
    pub fn next_id(&mut self) -> u64 {
        let id = self.next;
        self.next += 1;
        id
    }

    /// The pages all the objects hold now, as far as the service knows:
    /// the room's - a detached object's too (the fourth review: else one
    /// program could fill memory through objects nobody else holds).
    /// Those are dropped like any other to make room: a detached object
    /// is no file's, and its dirty pages are taken and let go first
    /// (`write_back`), so none holds the room for good (the third review's
    /// hang).
    pub fn resident(&self) -> u64 {
        self.files.iter().map(|file| file.resident).sum()
    }

    /// Whether a new object may be made: fewer than SHARED_MAX objects of
    /// files, and fewer than OBJECTS_MAX in all. A detached object no
    /// longer takes a file's place (the fourth review: else objects kept
    /// only by mappings would take every place), but each still holds a
    /// channel and a binding until its last mapping goes.
    pub fn room_for_object(&self) -> bool {
        self.files.iter().filter(|file| !file.detached).count() < SHARED_MAX && self.files.len() < OBJECTS_MAX
    }

    /// Room for a new object asked only to read from (MAP_SHARE_READS,
    /// fs-pages-2: libc's read() asks for one at a descriptor's second
    /// read; a read-only mapping is not counted so): only while
    /// READ_ONLY_RESERVE places are left after it - a program reading
    /// many files never takes the last places from a writable mapping,
    /// which has no other way to be shared.
    pub fn room_for_read_only_object(&self) -> bool {
        let live = self.files.iter().filter(|file| !file.detached).count();
        live + READ_ONLY_RESERVE < SHARED_MAX && self.files.len() + READ_ONLY_RESERVE < OBJECTS_MAX
    }

    /// Every page there of every object only ever read through dropped
    /// (fs-pages-2), when anything may have changed (`all` marked: a
    /// failed commit, a roll back): a held write a failed commit lost
    /// was put into the pages when it was served, and they would show it
    /// to a read after. Their next touch reads the store. A page kept
    /// (moving) is on its way out already: a read-only object's pages
    /// are never dirty. Returns how many went.
    pub fn drop_read_only_pages(&mut self, kernel: &mut impl Kernel) -> u64 {
        let mut dropped = 0;
        for index in 0..self.files.len() {
            let file = &self.files[index];
            if file.writable || file.detached || file.resident == 0 {
                continue;
            }
            let object = file.object;
            for page in 0..file.pages {
                if !self.files[index].is_present(page) {
                    continue;
                }
                if kernel.drop_clean(object, page * self.page) == Evict::Evicted {
                    self.files[index].gone(page);
                    self.files[index].forget_guards(page);
                    dropped += 1;
                }
            }
        }
        dropped
    }

    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.files.iter().position(|file| file.id == id)
    }

    /// Each held object's path from its holders' nodes, as `locate` says
    /// where each node is now: the first holder still there gives it; if
    /// none is, the file is gone and the object detached. An object
    /// nobody holds keeps its path (it is detached anyway).
    pub fn follow(&mut self, mut locate: impl FnMut(usize) -> Located) {
        for file in self.files.iter_mut().filter(|file| !file.detached && !file.holds.is_empty()) {
            let mut at = None;
            for &(_, node) in &file.holds {
                if let Located::At(path) = locate(node) {
                    at = Some(path);
                    break;
                }
            }
            match at {
                Some(path) => file.path = path,
                None => file.detached = true,
            }
        }
    }

    /// The paths whose clients' kept answers are held off
    /// (`Store::pin_changes`): the files with an object a writable
    /// handle of was given, and not detached (a detached one is written
    /// to nothing more). One only read through is not among them
    /// (fs-pages-2, `SharedFile::writable`).
    pub fn pinned(&self) -> Vec<&str> {
        self.files.iter().filter(|file| !file.detached && file.writable).map(|file| file.path.as_str()).collect()
    }

    /// Whether a mapping of `index` asked `writable` changes what is
    /// pinned: the first writable one. Marks it so (`pinned` then has
    /// it): the caller pins again before it answers.
    pub fn give_writable(&mut self, index: usize, writable: bool) -> bool {
        let file = &mut self.files[index];
        let first = writable && !file.writable;
        file.writable |= writable;
        // Parked no more (fs-bulk-2): a writable object's dirty pages are
        // written at its last close, which a parked hold would put off
        // for good. Never let go here, though no open file may hold it
        // yet: the mapping asking is given it, and holds it, next (the
        // review: let go, its writes went nowhere). The caller lets it go
        // if that fails (`unheld`).
        if first && self.files[index].parked != 0 {
            self.end_park(index);
        }
        first
    }

    /// The object of the file at `path`, for a new mapping: the file's
    /// one object, if it has one (made longer if the mapping is:
    /// `lengthen`).
    pub fn find(&self, store: &mut impl Store, path: &str) -> Option<usize> {
        self.of_file(store, path).filter(|&index| self.files[index].held)
    }

    /// The object of the file at `path` - by its path, or by the store's
    /// identity of it as it is now (a second name given since it was
    /// mapped, or the name it was mapped by gone). A file has one at
    /// most: a mapping of it is given that one (`find`), whatever its
    /// length; a detached object is no file's.
    pub fn of_file(&self, store: &mut impl Store, path: &str) -> Option<usize> {
        let identity = store.identity(path);
        (0..self.files.len()).find(|&i| !self.files[i].detached && same_file(store, &self.files[i], path, identity))
    }

    /// File `index`'s object made `pages` long (SUPPLY_GROW), if it is
    /// shorter: for a mapping longer than it. The mappings made before
    /// keep theirs. False if the kernel had no room.
    pub fn lengthen(&mut self, kernel: &mut impl Kernel, index: usize, pages: u64) -> bool {
        let file = &mut self.files[index];
        if pages <= file.pages {
            return true;
        }
        if !kernel.grow(file.object, pages * self.page) {
            return false;
        }
        file.lengthen(pages);
        true
    }

    /// The open file numbered `key` in the port's keys, node `node`,
    /// holds file `index`.
    pub fn hold(&mut self, index: usize, key: u64, node: usize) {
        let holds = &mut self.files[index].holds;
        if !holds.iter().any(|&(k, _)| k == key) {
            holds.push((key, node));
        }
    }

    /// Open file `key` closed: the files it held that nobody holds now.
    pub fn released(&mut self, key: u64) -> Vec<usize> {
        let mut free = Vec::new();
        for (i, file) in self.files.iter_mut().enumerate() {
            file.seen.retain(|&(k, _)| k != key);
            if let Some(at) = file.holds.iter().position(|&(k, _)| k == key) {
                file.holds.swap_remove(at);
                // Its parked hold is no open file (fs-bulk-2): the last
                // open one closed, it is free as before - written back
                // and parked again, or let go.
                if file.holds.iter().all(|&(k, _)| k == PARKED) {
                    free.push(i);
                }
            }
        }
        free
    }

    /// File `index` let go by the service (nobody holds it): detached -
    /// what is left of it lives only while a mapping does, and nothing
    /// more is written to a path that may name another file by then.
    pub fn let_go(&mut self, index: usize) {
        let file = &mut self.files[index];
        file.held = false;
        file.detached = true;
    }

    /// The write-back error file `index`'s object had since open file
    /// `key` was last told (or opened), if any: what its fsync or msync
    /// is told, once (the fifth review: each open file, as errseq).
    pub fn take_error(&mut self, index: usize, key: Option<u64>) -> Option<Status> {
        self.files[index].take_error(key)
    }

    /// Open file `key` opened now on the file at `path`: if the file has
    /// an object, the open counts its errors from now (`opened`).
    pub fn opened(&mut self, store: &mut impl Store, path: &str, key: u64) {
        if let Some(index) = self.of_file(store, path) {
            self.files[index].opened(key);
        }
    }

    /// File `index`, held by nobody now but with pages not yet written
    /// (their write-back never settled), kept held through `node` - the
    /// node of its last holder, kept open by the service - until they
    /// are: its path is followed through it as a holder's (`follow`), so
    /// a rename, a removal or a new file of its name never gets its pages
    /// (the fifth review).
    pub fn linger(&mut self, index: usize, node: usize) {
        let file = &mut self.files[index];
        if !file.holds.iter().any(|&(k, _)| k == LINGER) {
            file.holds.push((LINGER, node));
            // Counted past the note of its never settling (the caller's,
            // made before): only errors after that are its pages' own.
            file.lingered_at = file.errors;
        }
    }

    /// Whether a page of lingering file `index` could not be written since
    /// it began to linger (the seventh review: its own error state, not
    /// one write-back's) - else its pages are all written once it settles.
    pub fn lingering_failed(&self, index: usize) -> bool {
        self.files[index].errors != self.files[index].lingered_at
    }

    /// File `index`'s write-back never settled: DiskError noted, for the
    /// next sync - but not on a file that lingers already (the eighth
    /// check): its note was made when it began to, and `lingering_failed`
    /// counts only its pages' own failures since.
    pub fn never_settled(&mut self, index: usize) {
        if self.lingers(index).is_none() {
            self.files[index].note_error(Status::DiskError);
        }
    }

    /// Whether a node of a lingering file removed is still to close
    /// (`take_closing`): the service's wait ends for it (the seventh review).
    pub fn closing_left(&self) -> bool {
        !self.closing.is_empty()
    }

    /// Whether a receive error on an object's channel means the object is
    /// gone: only PeerClosed (the seventh review). Any other leaves it
    /// there, with its pages - never dropped for a failed call.
    pub fn channel_gone(error: abi::Error) -> bool {
        error == abi::Error::PeerClosed
    }

    /// The node file `index` lingers through, if it does.
    pub fn lingers(&self, index: usize) -> Option<usize> {
        self.files[index].holds.iter().find(|&&(k, _)| k == LINGER).map(|&(_, node)| node)
    }

    /// File `index`'s pages written at last: it lingers no more. The node
    /// it lingered through, for the service to close; and it is let go
    /// if nobody else holds it now.
    pub fn end_linger(&mut self, index: usize) -> Option<usize> {
        let file = &mut self.files[index];
        let at = file.holds.iter().position(|&(k, _)| k == LINGER)?;
        let (_, node) = file.holds.swap_remove(at);
        if file.holds.is_empty() {
            self.let_go(index);
        }
        Some(node)
    }

    /// Whether file `index` may be parked now (fs-bulk-2): held, by no
    /// open file, never given writable, not detached, its file not set
    /// aside (a removed file's node is not kept for it), not lingering
    /// and not parked already, and no write-back error untold (a later
    /// open's fsync is told of it either way; kept simple: not parked).
    pub fn may_park(&self, index: usize) -> bool {
        let file = &self.files[index];
        file.held && file.holds.is_empty() && !file.writable && !file.detached && file.parked == 0 && file.error.is_none() && !crate::nodes::in_removed(&file.path)
    }

    /// File `index` parked through `node`, its last holder's, which the
    /// service keeps open until it is unparked (`take_closing`). The
    /// caller made sure it `may_park`, and that a place is free
    /// (`parked_count` under PARKED_MAX).
    pub fn park(&mut self, index: usize, node: usize) {
        self.parkings += 1;
        let file = &mut self.files[index];
        file.parked = self.parkings;
        file.holds.push((PARKED, node));
    }

    /// How many are parked.
    pub fn parked_count(&self) -> usize {
        self.files.iter().filter(|file| file.parked != 0).count()
    }

    /// The node file `index` is parked through, if it is.
    pub fn parked_through(&self, index: usize) -> Option<usize> {
        self.files[index].holds.iter().find(|&&(k, _)| k == PARKED).map(|&(_, node)| node)
    }

    /// The file parked longest ago, if any is.
    pub fn oldest_parked(&self) -> Option<usize> {
        (0..self.files.len()).filter(|&i| self.files[i].parked != 0).min_by_key(|&i| self.files[i].parked)
    }

    /// File `index` parked no more: its node given back to close
    /// (`take_closing`), and let go if no open file holds it. True if it
    /// was let go: the caller closes its strong handle then.
    pub fn unpark(&mut self, index: usize) -> bool {
        if !self.end_park(index) {
            return false;
        }
        if self.files[index].holds.is_empty() && self.files[index].held {
            self.let_go(index);
            return true;
        }
        false
    }

    /// File `index`'s parked hold taken away, its node given back to
    /// close; never let go. False if it was not parked.
    fn end_park(&mut self, index: usize) -> bool {
        let file = &mut self.files[index];
        file.parked = 0;
        let Some(at) = file.holds.iter().position(|&(k, _)| k == PARKED) else { return false };
        let (_, node) = file.holds.swap_remove(at);
        self.closing.push(node);
        true
    }

    /// Whether file `index` is held by the service with no holder: an
    /// object unparked for a mapping that then failed (`give_writable`).
    /// The caller lets it go then.
    pub fn unheld(&self, index: usize) -> bool {
        self.files[index].held && self.files[index].holds.is_empty()
    }

    /// Whether a new object lacks a place that unparking one gives at
    /// once: SHARED_MAX's (or READ_ONLY_RESERVE's, for one only to read
    /// from) count of files not detached. OBJECTS_MAX counts an object
    /// let go until its last mapping goes, so unparking does not help
    /// there now (the review: every parked one went for nothing).
    pub fn short_of_live_places(&self, reads: bool) -> bool {
        let live = self.files.iter().filter(|file| !file.detached).count();
        live >= SHARED_MAX || (reads && live + READ_ONLY_RESERVE >= SHARED_MAX)
    }

    /// The parked files whose file was removed or set aside (followed to
    /// REMOVED: their node would keep its blocks), or is gone (detached),
    /// unparked; those let go, for the caller to close their strong
    /// handles. After `follow`.
    pub fn unpark_stale(&mut self) -> Vec<usize> {
        let mut gone = Vec::new();
        for index in 0..self.files.len() {
            let file = &self.files[index];
            if file.parked != 0 && (file.detached || crate::nodes::in_removed(&file.path)) && self.unpark(index) {
                gone.push(index);
            }
        }
        gone
    }

    /// A message on the channel of the object `id`, handled: its paths
    /// followed first (`follow`, through `locate`) - a rename or a removal
    /// served since, whatever it named, moved them - then a FILL answered
    /// (`fill`), a STORE written (`stored`), a DROP counted. Gone if the
    /// object is (Filled::Gone); a STORE that could not be written is
    /// noted on it for the next sync.
    #[allow(clippy::too_many_arguments)]
    pub fn message(&mut self, store: &mut impl Store, kernel: &mut impl Kernel, locate: impl FnMut(usize) -> Located, id: u64, message: Message, room: u64, ahead: u64, buffer: &mut Vec<u8>) -> Filled {
        self.follow(locate);
        let Some(index) = self.index_of(id) else { return Filled::Gone };
        match message {
            Message::Fill(page) => self.fill(store, kernel, index, page, room, ahead, buffer),
            Message::Store(page, bytes) => {
                let _ = self.stored(store, index, page, Some(bytes));
                Filled::Done
            }
            Message::Drop(page) => {
                let _ = self.stored(store, index, page, None);
                Filled::Done
            }
        }
    }

    /// A FILL of page `page` of file `index`: the page and up to
    /// `ahead - 1` after it read and supplied, within `room` pages for all
    /// the objects together. The room full, room is made first
    /// (`make_room`); if none can be, the FILL waits. Only pages the
    /// kernel placed are counted. A page whose file cannot be read is lost
    /// (its toucher told: its own file's fault, K294).
    #[allow(clippy::too_many_arguments)]
    pub fn fill(&mut self, store: &mut impl Store, kernel: &mut impl Kernel, index: usize, page: u64, room: u64, ahead: u64, buffer: &mut Vec<u8>) -> Filled {
        if page >= self.files[index].pages {
            return Filled::Done;
        }
        let id = self.files[index].id;
        if self.resident() >= room {
            self.make_room(store, kernel, ahead.clamp(1, DROP_BATCH));
        }
        // `make_room` may have found this object gone.
        let Some(index) = self.index_of(id) else { return Filled::Gone };
        let left = room.saturating_sub(self.resident());
        if left == 0 {
            if !self.waiting.contains(&(id, page)) {
                self.waiting.push((id, page));
            }
            return Filled::Waiting;
        }
        let object = self.files[index].object;
        // The window: doubled for a reader going on in order.
        let window = read_window(self.files[index].next_fill, self.files[index].window, page, ahead);
        let count = match self.fill_run(store, index, page, window.clamp(1, left), buffer) {
            Ok(count) => count,
            Err(_) => return if kernel.lose_page(object, page * self.page) { Filled::Done } else { Filled::Gone },
        };
        // What was read is what the next doubles (the review: a FILL cut
        // short by the room kept doubling a window it never read).
        self.files[index].next_fill = page + count;
        self.files[index].window = count;
        for k in 0..count {
            let at = page + k;
            let bytes = &buffer[(k * self.page) as usize..((k + 1) * self.page) as usize];
            match kernel.supply_page(object, at * self.page, bytes) {
                Supply::Placed => {
                    self.files[index].supplied(at);
                    self.age.push_back((id, at));
                }
                Supply::NotPlaced => {}
                // No memory now: the rest when asked (the kernel asks
                // again for the one asked, or tells its toucher).
                Supply::Refused => break,
                Supply::Gone => return Filled::Gone,
            }
        }
        // Entries of pages gone since, let go now and then.
        if self.age.len() as u64 > 2 * self.resident() + 64 {
            let files = &self.files;
            let mut seen = alloc::collections::BTreeSet::new();
            self.age.retain(|&(id, page)| files.iter().any(|file| file.id == id && file.is_present(page)) && seen.insert((id, page)));
        }
        Filled::Done
    }

    /// Room made for up to `want` pages: the oldest pages placed, across
    /// every file, dropped by the service (SUPPLY_EVICT). A dirty one
    /// cannot be: if too few clean ones were, every file's dirty pages
    /// are written back (they are clean then) and the oldest tried once
    /// more. Returns how many were dropped. A page whose write-back
    /// failed is clean all the same and may be dropped, its bytes gone -
    /// as reclaim's STORE of it would be; the error is told to the next
    /// fsync.
    pub fn make_room(&mut self, store: &mut impl Store, kernel: &mut impl Kernel, want: u64) -> u64 {
        let mut dropped = self.drop_oldest(kernel, want);
        if dropped < want {
            for index in 0..self.files.len() {
                if self.files[index].resident > 0 {
                    // A page moving is on its way out anyway.
                    let _ = self.write_back(store, kernel, index);
                }
            }
            dropped += self.drop_oldest(kernel, want - dropped);
        }
        dropped
    }

    /// `make_room`'s look along the oldest pages: each there is asked to
    /// go; one kept (dirty, or moving) goes to the back.
    fn drop_oldest(&mut self, kernel: &mut impl Kernel, want: u64) -> u64 {
        let mut dropped = 0;
        let mut looks = self.age.len();
        while dropped < want && looks > 0 {
            looks -= 1;
            let Some((id, page)) = self.age.pop_front() else { break };
            let Some(index) = self.index_of(id) else { continue };
            if !self.files[index].is_present(page) {
                continue;
            }
            match kernel.drop_clean(self.files[index].object, page * self.page) {
                Evict::Evicted => {
                    self.files[index].gone(page);
                    self.files[index].forget_guards(page);
                    dropped += 1;
                }
                Evict::Kept => self.age.push_back((id, page)),
                Evict::Gone => {}
            }
        }
        dropped
    }

    /// The FILLs that waited for room, tried again (each `fill`): the ids
    /// of objects found gone meanwhile.
    pub fn retry_waiting(&mut self, store: &mut impl Store, kernel: &mut impl Kernel, room: u64, ahead: u64, buffer: &mut Vec<u8>) -> Vec<u64> {
        let mut gone = Vec::new();
        for (id, page) in core::mem::take(&mut self.waiting) {
            let Some(index) = self.index_of(id) else { continue };
            if self.fill(store, kernel, index, page, room, ahead, buffer) == Filled::Gone {
                gone.push(id);
            }
        }
        gone
    }

    /// FILLs waiting for room (for the service's log and the tests).
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }

    /// The pages a FILL of page `first` of file `index` answers, read into
    /// `buffer` (whole pages): that one and up to `ahead - 1` after it,
    /// never given yet and in the file. Returns how many. A detached
    /// file's are zeros. The caller supplies each and calls `supplied`.
    pub fn fill_run(&mut self, store: &mut impl Store, index: usize, first: u64, ahead: u64, buffer: &mut Vec<u8>) -> Result<u64, Status> {
        let page = self.page;
        let file = &mut self.files[index];
        if first >= file.pages {
            return Err(Status::BadRequest);
        }
        let size = if file.detached { 0 } else { store.size(&file.path)? };
        // Up to a page given before, as a rule: a page that went may have
        // a STORE on its way, whose bytes the file does not have yet. One
        // never given writable has no dirty page, so no STORE: it reads
        // on up to a page there (fs-bulk-2) - a page dropped since it was
        // given comes back with the rest, not one FILL at a time.
        let stops = |file: &SharedFile, n: u64| if file.writable { file.is_given(n) } else { file.is_present(n) };
        let mut count = 1;
        while count < ahead && first + count < file.pages && !stops(file, first + count) && (first + count) * page < size {
            count += 1;
        }
        let length = (count * page) as usize;
        buffer.clear();
        buffer.resize(length, 0);
        let want = size.saturating_sub(first * page).min(length as u64) as usize;
        read_fully(store, &file.path, first * page, &mut buffer[..want])?;
        Ok(count)
    }

    /// A STORE (`bytes`) or a DROP (None) of page `page` of file `index`
    /// read: counted; a STORE's bytes within the file written to it -
    /// except where a guard says a write() came after them. A mapping
    /// never makes the file longer: bytes past its end are dropped, as on
    /// Unix. A write that fails is noted for the next fsync.
    pub fn stored(&mut self, store: &mut impl Store, index: usize, page: u64, bytes: Option<&[u8]>) -> Result<(), Status> {
        let page_size = self.page;
        let file = &mut self.files[index];
        if page >= file.pages || bytes.is_some_and(|bytes| bytes.len() as u64 != page_size) {
            return Err(Status::BadRequest);
        }
        let number = file.count_store(page);
        let result = match bytes {
            Some(bytes) if !file.detached => write_page(store, file, page, page_size, bytes, Some(number)),
            _ => Ok(()),
        };
        // The guards this message caught up with go.
        let file = &mut self.files[index];
        file.guards.retain(|g| g.page != page || later(g.until, number));
        result
    }

    /// The dirty pages of file `index`'s object taken from the kernel and
    /// written to the file - so that what is served next reads what the
    /// mappings wrote. Only dirty pages: a page no mapping wrote is never
    /// written. Each page's bytes are written where they differ from the
    /// file's, but for bytes guarded - a write() the page could not take
    /// yet (it was moving), which the file has and the page not.
    /// Pending if a STORE must be read first - a dirty page on its way
    /// out, or a STORE sent and not read yet (the kernel's count ahead of
    /// the service's) - after the pages taken so far are written; asked
    /// again, it goes on from where the kernel's marks are. A write that
    /// fails is noted on the object, for fsync. A detached object's dirty
    /// pages are taken and their bytes go nowhere - it is no file's; they
    /// are clean then, and the room may drop them (`make_room`).
    pub fn write_back(&mut self, store: &mut impl Store, kernel: &mut impl Kernel, index: usize) -> Result<(), Pending> {
        let page_size = self.page;
        let file = &mut self.files[index];
        let mut bytes = alloc::vec![0u8; page_size as usize];
        // A page taken is the kernel's no more: its write marked in the
        // intent log (fs-meta-1) before any is taken, so a service that
        // dies between the two leaves the log dirty - owed, never lost
        // unsaid.
        if let Some(generation) = store.committed_generation() {
            if let Some(log) = store.intents() {
                log.dirty(generation);
            }
        }
        let mut from = 0;
        while from < file.pages {
            let (take, sent) = kernel.take_dirty(file.object, from * page_size, &mut bytes);
            match take {
                Take::Taken(page) if page >= from && page < file.pages => {
                    // Noted on the object (`write_page`), for fsync.
                    if !file.detached {
                        let _ = write_page(store, file, page, page_size, &bytes, None);
                    }
                    from = page + 1;
                    continue;
                }
                Take::Moving(page) => return Err(Pending { index, page }),
                // A page out of order: a kernel at odds with this one;
                // nothing more asked of this object.
                // Its pages are not known written then: an error noted
                // (the seventh review), so neither a sync nor the settle
                // log says they were. (A detached object's go nowhere.)
                Take::Taken(_) | Take::Gone => {
                    if !file.detached {
                        file.note_error(Status::DiskError);
                    }
                    return Ok(());
                }
                // Not settled: asked again, as for a page moving - a
                // lingering object stays (the sixth review: a failed call
                // taken for "gone" ended it with dirty pages unwritten).
                Take::Failed => return Err(Pending { index, page: from }),
                Take::None => {}
            }
            // The scan's end: every STORE sent so far must have been
            // read, or its bytes are not in the file yet.
            if sent != file.sent_read & abi::pager::TAKE_SENT_MASK {
                return Err(Pending { index, page: from });
            }
            break;
        }
        Ok(())
    }

    /// A request wrote `length` bytes at `offset` of file `index` (or
    /// changed them some other way): those bytes as the file has them
    /// now - zeros past its end - put into its pages there, from page
    /// `from` on, the pages' dirty marks left as they are. A page not
    /// there needs nothing, unless a STORE of it older than this write is
    /// on its way: then a guard. A page moving: a guard too, the rest of
    /// the range put in all the same, and Pending for the first page
    /// moving - asked again from there once the messages that came are
    /// read. So while the caller reads them (and may write pages back to
    /// make room) every page of the range has the bytes or is guarded
    /// (the third review: a write-back then never reverts this write).
    pub fn written(&mut self, store: &mut impl Store, kernel: &mut impl Kernel, index: usize, offset: u64, length: u64, from: u64) -> Result<(), Pending> {
        let page_size = self.page;
        let file = &mut self.files[index];
        if length == 0 || file.detached {
            return Ok(());
        }
        let end = offset.saturating_add(length).min(file.pages * page_size);
        let first = (offset / page_size).max(from);
        let mut bytes = alloc::vec![0u8; page_size as usize];
        let mut moving = None;
        let mut page = first;
        while page * page_size < end {
            if file.is_given(page) {
                let start = offset.max(page * page_size);
                let stop = end.min((page + 1) * page_size);
                let part = &mut bytes[..(stop - start) as usize];
                // Unreadable: zeros, as past the end.
                let _ = read_fully(store, &file.path, start, part);
                let (within_start, within_end) = ((start - page * page_size) as usize, (stop - page * page_size) as usize);
                let (found, sent) = kernel.write(file.object, start, part);
                match found {
                    Found::Done => file.written_in_place(page, within_start, within_end, sent),
                    // Not there: a guard if a STORE of it older than
                    // this write is on its way; else any guard waiting
                    // for a later message is left from an eviction given
                    // up, and goes (the third review).
                    Found::NotThere if sent != file.stores_read(page) => file.guard(page, within_start, within_end, sent),
                    Found::NotThere => file.forget_later(page, sent),
                    Found::Moving => {
                        // The STORE being made, if it is sent, is the next.
                        file.guard(page, within_start, within_end, sent.wrapping_add(1));
                        moving.get_or_insert(page);
                    }
                    Found::Gone => return Ok(()),
                }
            }
            page += 1;
        }
        match moving {
            Some(page) => Err(Pending { index, page }),
            None => Ok(()),
        }
    }
}

/// Whether `file` is the file at `path`, whose identity now is
/// `identity`: the same path, or the same identity asked of the store
/// now for the object's own path (never one kept from when it was made:
/// `ln A B` after A was mapped makes B the same file).
fn same_file(store: &mut impl Store, file: &SharedFile, path: &str, identity: Option<u64>) -> bool {
    file.path == path || identity.is_some_and(|identity| store.identity(&file.path) == Some(identity))
}

/// `out.len()` bytes of `path` at `offset`, zeros past its end.
fn read_fully(store: &mut impl Store, path: &str, offset: u64, out: &mut [u8]) -> Result<(), Status> {
    out.fill(0);
    let mut got = 0;
    while got < out.len() {
        match store.read(path, offset + got as u64, &mut out[got..])? {
            0 => break,
            n => got += n.min(out.len() - got),
        }
    }
    Ok(())
}

/// `now` written at `offset` of `path` where it differs from `was` (the
/// file's bytes there): from the first byte that differs to the last -
/// nothing if none does.
fn write_changed(store: &mut impl Store, path: &str, offset: u64, was: &[u8], now: &[u8]) -> Result<(), Status> {
    let Some(first) = (0..now.len()).find(|&i| now[i] != was[i]) else { return Ok(()) };
    let last = (0..now.len()).rfind(|&i| now[i] != was[i]).unwrap_or(first);
    store.write(path, offset + first as u64, &now[first..=last]).map(|_| ())
}

/// Page `page` of `file` (`bytes`: a STORE's, numbered `number`, or a
/// dirty page taken, None) written to the file within its end, where it
/// differs from the file's bytes - but not a byte guarded for it: there
/// the file has a write() the page did not. A page's bytes and the
/// file's agree when it is filled, and every change of the file after
/// is put into the page or guarded: so a byte that differs and is not
/// guarded is the mapping's own (the module's "A STORE is a merge"). A
/// mapping never makes the file longer: bytes past its end are dropped,
/// as on Unix. A failure is noted on the object, for fsync.
fn write_page(store: &mut impl Store, file: &mut SharedFile, page: u64, page_size: u64, bytes: &[u8], number: Option<u16>) -> Result<(), Status> {
    let result = (|| {
        let size = store.size(&file.path)?;
        let within = size.saturating_sub(page * page_size).min(page_size) as usize;
        let mut now = alloc::vec![0u8; within];
        read_fully(store, &file.path, page * page_size, &mut now)?;
        let mut wanted = now.clone();
        for (i, byte) in wanted.iter_mut().enumerate() {
            if !file.guarded(page, i, number) {
                *byte = bytes[i];
            }
        }
        write_changed(store, &file.path, page * page_size, &now, &wanted)
    })();
    if let Err(status) = result {
        file.note_error(status);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ram::RamStore;
    use std::collections::{HashMap, HashSet};

    const PAGE: u64 = 4096;

    /// The kernel's side of one FILE object: its pages there, which are
    /// dirty (written by a mapping since the pager took them), each page's
    /// count of STOREs and DROPs and the object's, the messages sent and
    /// not read yet - as `memory/paged.rs` keeps them.
    #[derive(Default)]
    struct Object {
        there: HashMap<u64, Vec<u8>>,
        dirty: HashSet<u64>,
        moving: HashMap<u64, u32>,
        sent: HashMap<u64, u16>,
        sent_all: u32,
        queue: Vec<(u64, Option<Vec<u8>>)>,
        /// Pages told lost (K294).
        lost: Vec<u64>,
        /// Its size, as last grown (0 before).
        size: u64,
    }

    /// Every object, by the pager's handle to it.
    #[derive(Default)]
    struct Kernel {
        objects: HashMap<u64, Object>,
        /// Objects gone (their mappings all unmapped).
        gone: HashSet<u64>,
        /// Every SUPPLY_TAKE_DIRTY refused (not gone): Take::Failed.
        fail_takes: bool,
    }

    impl Kernel {
        fn object(&mut self, handle: u64) -> &mut Object {
            self.objects.entry(handle).or_default()
        }
        /// Page `page` given by the pager (a FILL answered): clean.
        fn supply(&mut self, handle: u64, page: u64, bytes: &[u8]) {
            self.object(handle).there.insert(page, bytes.to_vec());
        }
        /// A program writes through its mapping: the page marked dirty.
        fn map_write(&mut self, handle: u64, at: u64, bytes: &[u8]) {
            let object = self.object(handle);
            let page = object.there.get_mut(&(at / PAGE)).expect("touched pages are there");
            let within = (at % PAGE) as usize;
            page[within..within + bytes.len()].copy_from_slice(bytes);
            object.dirty.insert(at / PAGE);
        }
        fn map_read(&mut self, handle: u64, at: u64, length: usize) -> Vec<u8> {
            let page = &self.object(handle).there[&(at / PAGE)];
            page[(at % PAGE) as usize..][..length].to_vec()
        }
        /// Memory runs low: a dirty page sent in a STORE, a clean one in a
        /// DROP, the page dropped either way.
        fn evict(&mut self, handle: u64, page: u64) {
            let object = self.object(handle);
            let bytes = object.there.remove(&page).expect("there");
            let dirty = object.dirty.remove(&page);
            *object.sent.entry(page).or_insert(0) += 1;
            object.sent_all += 1;
            object.queue.push((page, dirty.then_some(bytes)));
        }
    }

    impl super::Kernel for Kernel {
        fn write(&mut self, handle: u64, offset: u64, data: &[u8]) -> (Found, u16) {
            let object = self.object(handle);
            let page = offset / PAGE;
            let sent = object.sent.get(&page).copied().unwrap_or(0);
            if let Some(left) = object.moving.get_mut(&page) {
                if *left > 0 {
                    *left -= 1;
                    return (Found::Moving, sent);
                }
            }
            match object.there.get_mut(&page) {
                Some(bytes) => {
                    let within = (offset % PAGE) as usize;
                    bytes[within..within + data.len()].copy_from_slice(data);
                    (Found::Done, sent)
                }
                None => (Found::NotThere, sent),
            }
        }
        fn take_dirty(&mut self, handle: u64, from: u64, out: &mut [u8]) -> (Take, u32) {
            if self.fail_takes {
                return (Take::Failed, 0);
            }
            if self.gone.contains(&handle) {
                return (Take::Gone, 0);
            }
            let object = self.object(handle);
            let mut dirty: Vec<u64> = object.dirty.iter().copied().filter(|&p| p >= from / PAGE).collect();
            dirty.sort_unstable();
            let sent = object.sent_all;
            let Some(&page) = dirty.first() else { return (Take::None, sent) };
            if let Some(left) = object.moving.get_mut(&page) {
                if *left > 0 {
                    *left -= 1;
                    return (Take::Moving(page), sent);
                }
            }
            out.copy_from_slice(&object.there[&page]);
            object.dirty.remove(&page);
            (Take::Taken(page), sent)
        }
        fn supply_page(&mut self, handle: u64, offset: u64, bytes: &[u8]) -> Supply {
            if self.gone.contains(&handle) {
                return Supply::Gone;
            }
            let object = self.object(handle);
            let page = offset / PAGE;
            if object.there.contains_key(&page) {
                return Supply::NotPlaced;
            }
            object.there.insert(page, bytes.to_vec());
            Supply::Placed
        }
        fn lose_page(&mut self, handle: u64, offset: u64) -> bool {
            self.object(handle).lost.push(offset / PAGE);
            !self.gone.contains(&handle)
        }
        fn drop_clean(&mut self, handle: u64, offset: u64) -> Evict {
            let object = self.object(handle);
            let page = offset / PAGE;
            if object.dirty.contains(&page) || object.moving.get(&page).is_some_and(|&left| left > 0) || object.there.remove(&page).is_none() {
                return Evict::Kept;
            }
            Evict::Evicted
        }
        fn grow(&mut self, handle: u64, size: u64) -> bool {
            let object = self.object(handle);
            object.size = object.size.max(size);
            true
        }
    }

    fn file_of(store: &mut RamStore, path: &str) -> Vec<u8> {
        let size = store.size(path).unwrap() as usize;
        let mut out = vec![0u8; size];
        read_fully(store, path, 0, &mut out).unwrap();
        out
    }

    /// The file "f" of `bytes`, and one object of `pages` pages of it
    /// (handle 7): the service's view, the kernel's, and the store.
    fn mapped_bytes(bytes: &[u8], pages: u64) -> (Shared, Kernel, RamStore) {
        let mut store = RamStore::new();
        store.write("f", 0, bytes).unwrap();
        let mut shared = Shared::new(PAGE);
        let id = shared.next_id();
        shared.files.push(SharedFile::new(id, "f", 7, pages));
        (shared, Kernel::default(), store)
    }

    fn mapped(pages: u64, fill: u8) -> (Shared, Kernel, RamStore) {
        mapped_bytes(&vec![fill; (pages * PAGE) as usize], pages)
    }

    /// A touch of page `page` of object `index`: its FILL answered.
    fn touch(shared: &mut Shared, kernel: &mut Kernel, store: &mut RamStore, index: usize, page: u64) {
        let mut buffer = Vec::new();
        assert_eq!(shared.fill_run(store, index, page, 1, &mut buffer), Ok(1));
        kernel.supply(shared.files[index].object, page, &buffer);
        shared.files[index].supplied(page);
    }

    /// The service reads every STORE and DROP that came for object `index`.
    fn drain(shared: &mut Shared, kernel: &mut Kernel, store: &mut impl Store, index: usize) {
        let handle = shared.files[index].object;
        for (page, bytes) in core::mem::take(&mut kernel.object(handle).queue) {
            let _ = shared.stored(store, index, page, bytes.as_deref());
        }
    }

    /// A request about the file, as serve.rs goes about it: its object's
    /// dirty pages written back (STOREs read when asked), then `change` -
    /// the request - then the bytes its op changed put into the pages.
    fn request(shared: &mut Shared, kernel: &mut Kernel, store: &mut RamStore, op: u8, number: u64, data: &[u8]) {
        let index = shared.of_file(store, "f").expect("mapped");
        for _ in 0..8 {
            match shared.write_back(store, kernel, index) {
                Ok(()) => break,
                Err(pending) => drain(shared, kernel, store, pending.index),
            }
        }
        let before = store.size("f").unwrap_or(0);
        match op {
            crate::protocol::WRITE if number == crate::protocol::APPEND => {
                store.write("f", before, data).unwrap();
            }
            crate::protocol::WRITE => {
                store.write("f", number, data).unwrap();
            }
            crate::protocol::TRUNCATE => store.truncate("f", number).unwrap(),
            _ => {}
        }
        let after = store.size("f").unwrap_or(0);
        for (offset, length) in changes(op, number, write_length(op, data), before, after) {
            assert_eq!(shared.written(store, kernel, index, offset, length, 0), Ok(()));
        }
    }

    #[test]
    fn a_longer_mapping_shares_the_one_object_so_no_copy_is_stale() {
        // The first reviewer's case, as it is now: a mapping of one page,
        // then a longer one - the same object, made longer, so both see
        // one copy of page 0 and nothing is merged.
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        assert_eq!(shared.find(&mut store, "f"), Some(0));
        assert!(shared.lengthen(&mut kernel, 0, 2));
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        touch(&mut shared, &mut kernel, &mut store, 0, 1);
        kernel.map_write(7, 10, b"B");
        kernel.map_write(7, PAGE + 1, b"x");
        request(&mut shared, &mut kernel, &mut store, crate::protocol::READ, 0, b"");
        assert_eq!(file_of(&mut store, "f")[10], b'B');
        assert_eq!(store.size("f"), Ok(PAGE), "a mapping never makes the file longer");
        request(&mut shared, &mut kernel, &mut store, crate::protocol::READ, 0, b"");
        assert_eq!(file_of(&mut store, "f")[10], b'B', "a second look writes nothing old back");
        assert_eq!(shared.files.len(), 1);
    }

    #[test]
    fn a_pwrite_past_the_end_leaves_no_mapping_bytes_in_the_hole() {
        // The reviewer's second case: a 100-byte file, a mapping writing
        // past its end, then a pwrite far past it.
        let (mut shared, mut kernel, mut store) = mapped_bytes(&[b'x'; 100], 2);
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        kernel.map_write(7, 200, b"junk");
        request(&mut shared, &mut kernel, &mut store, crate::protocol::WRITE, 5000, b"0123456789");
        let file = file_of(&mut store, "f");
        assert_eq!(file.len(), 5010);
        assert!(file[100..5000].iter().all(|&b| b == 0), "the hole is zeros");
        assert_eq!(&file[5000..], b"0123456789");
        assert_eq!(kernel.map_read(7, 200, 4), [0; 4], "the mapping reads the file's zeros there too");
        // Nothing of the junk comes back later.
        request(&mut shared, &mut kernel, &mut store, crate::protocol::STAT, 0, b"");
        assert!(file_of(&mut store, "f")[100..5000].iter().all(|&b| b == 0));
        // Written past the end now, it reaches the file: it is in it.
        kernel.map_write(7, 300, b"in");
        request(&mut shared, &mut kernel, &mut store, crate::protocol::STAT, 0, b"");
        assert_eq!(&file_of(&mut store, "f")[300..302], b"in");
    }

    #[test]
    fn two_writes_in_one_commit_both_reach_the_pages() {
        // Within one commit the stamp does not move, nor does the size:
        // each write still says its bytes, by its op.
        use crate::protocol;
        assert_eq!(changes(protocol::WRITE, 0, 4, PAGE, PAGE), vec![(0, 4)]);
        assert_eq!(changes(protocol::WRITE, 8, 4, PAGE, PAGE), vec![(8, 4)]);
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        request(&mut shared, &mut kernel, &mut store, protocol::WRITE, 0, b"one");
        request(&mut shared, &mut kernel, &mut store, protocol::WRITE, 8, b"two");
        assert_eq!(kernel.map_read(7, 0, 11), b"one.....two");
    }

    #[test]
    fn a_write_puts_only_its_own_bytes_into_a_page_a_mapping_writes_meanwhile() {
        // Another program writes through its mapping while the service
        // serves a write() to the same page, after the "before" write-back:
        // the write's bytes go in, the mapping's byte stays.
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0), Ok(()));
        kernel.map_write(7, 10, b"M");
        store.write("f", 40, b"W").unwrap();
        for (offset, length) in changes(crate::protocol::WRITE, 40, 1, PAGE, PAGE) {
            assert_eq!(shared.written(&mut store, &mut kernel, 0, offset, length, 0), Ok(()));
        }
        assert_eq!(kernel.map_read(7, 10, 1), b"M", "the mapping's byte kept");
        assert_eq!(kernel.map_read(7, 40, 1), b"W");
        // And it reaches the file at the next write-back.
        request(&mut shared, &mut kernel, &mut store, crate::protocol::STAT, 0, b"");
        assert_eq!(&file_of(&mut store, "f")[10..11], b"M");
        assert_eq!(&file_of(&mut store, "f")[40..41], b"W");
    }

    #[test]
    fn a_stream_append_while_mapped_is_kept() {
        // `cmd >> f` with f mapped: the stream's bytes go in after the
        // dirty pages are written back, and into the pages after.
        let (mut shared, mut kernel, mut store) = mapped_bytes(b"0123456789", 1);
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        kernel.map_write(7, 2, b"M");
        request(&mut shared, &mut kernel, &mut store, crate::protocol::WRITE, crate::protocol::APPEND, b"appended");
        assert_eq!(file_of(&mut store, "f"), b"01M3456789appended");
        assert_eq!(kernel.map_read(7, 10, 8), b"appended");
        // The mapping writes again, before the end: the appended bytes stay.
        kernel.map_write(7, 3, b"N");
        request(&mut shared, &mut kernel, &mut store, crate::protocol::STAT, 0, b"");
        assert_eq!(file_of(&mut store, "f"), b"01MN456789appended");
        // A stream's change is the file's growth: (before, after).
        assert_eq!(changes(crate::protocol::STREAM_OUT, 0, 0, 10, 18), vec![(10, 8)]);
    }

    #[test]
    fn a_clean_page_is_never_written_back_however_stale() {
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        // The file changed by a way that told no page (a model of any
        // way missed): the page is stale, and clean.
        store.write("f", 0, b"newer").unwrap();
        let stamp = store.stamp("f").unwrap();
        request(&mut shared, &mut kernel, &mut store, crate::protocol::STAT, 0, b"");
        assert_eq!(&file_of(&mut store, "f")[..5], b"newer");
        assert_eq!(store.stamp("f").unwrap(), stamp, "nothing written");
        // Evicted clean: a DROP, nothing written.
        kernel.evict(7, 0);
        drain(&mut shared, &mut kernel, &mut store, 0);
        assert_eq!(&file_of(&mut store, "f")[..5], b"newer");
        assert_eq!(shared.files[0].resident, 0);
    }

    #[test]
    fn a_file_renamed_over_or_recreated_is_another_file() {
        let (mut shared, mut kernel, mut store) = mapped(1, b'o');
        shared.hold(0, 1, 5);
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        kernel.map_write(7, 0, b"old's");
        // A new file renamed over "f": the node table sets the open one
        // aside (nodes.rs), its node now there.
        store.make_directory("REMOVED").unwrap();
        store.rename("f", "REMOVED/0").unwrap();
        store.write("f", 0, b"replacement").unwrap();
        let mut node_at = |node: usize| if node == 5 { Located::At(String::from("REMOVED/0")) } else { Located::Gone };
        shared.follow(&mut node_at);
        assert_eq!(shared.files[0].path, "REMOVED/0");
        assert_eq!(shared.of_file(&mut store, "f"), None, "the new file has no object yet");
        assert_eq!(shared.find(&mut store, "f"), None, "a mapping of it gets a new one");
        // The old object's pages go to the old file, never to the new.
        assert_eq!(shared.of_file(&mut store, "REMOVED/0"), Some(0));
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0), Ok(()));
        assert_eq!(file_of(&mut store, "f"), b"replacement");
        assert_eq!(&file_of(&mut store, "REMOVED/0")[..5], b"old's");
        // Removed with nowhere to set it aside: detached.
        shared.follow(|_| Located::Gone);
        assert!(shared.files[0].detached);
        kernel.map_write(7, 0, b"late");
        kernel.evict(7, 0);
        drain(&mut shared, &mut kernel, &mut store, 0);
        assert_eq!(&file_of(&mut store, "REMOVED/0")[..5], b"old's", "nothing written once detached");
    }

    /// A store whose writes fail when told to.
    struct Failing {
        inner: RamStore,
        fail: bool,
    }

    impl Store for Failing {
        fn list(&mut self, directory: &str, from: usize, each: &mut dyn FnMut(&str, crate::Kind, u64) -> bool) -> Result<(), Status> {
            self.inner.list(directory, from, each)
        }
        fn stat(&mut self, path: &str) -> Result<(crate::Kind, u64), Status> {
            self.inner.stat(path)
        }
        fn stamp(&mut self, path: &str) -> Result<u64, Status> {
            self.inner.stamp(path)
        }
        fn make_directory(&mut self, path: &str) -> Result<(), Status> {
            self.inner.make_directory(path)
        }
        fn touch(&mut self, path: &str) -> Result<(), Status> {
            self.inner.touch(path)
        }
        fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
            self.inner.read(name, offset, out)
        }
        fn write(&mut self, name: &str, offset: u64, data: &[u8]) -> Result<u64, Status> {
            if self.fail {
                return Err(Status::DiskError);
            }
            self.inner.write(name, offset, data)
        }
        fn truncate(&mut self, name: &str, length: u64) -> Result<(), Status> {
            self.inner.truncate(name, length)
        }
        fn remove(&mut self, name: &str) -> Result<(), Status> {
            self.inner.remove(name)
        }
        fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
            self.inner.rename(from, to)
        }
    }

    #[test]
    fn a_write_back_that_failed_is_told_to_the_next_sync_once() {
        let (mut shared, mut kernel, store) = mapped(2, b'.');
        let mut store = Failing { inner: store, fail: true };
        let mut buffer = Vec::new();
        for page in 0..2 {
            shared.fill_run(&mut store, 0, page, 1, &mut buffer).unwrap();
            kernel.supply(7, page, &buffer);
            shared.files[0].supplied(page);
        }
        shared.files[0].opened(1);
        kernel.map_write(7, 0, b"lost?");
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0), Ok(()));
        assert_eq!(shared.take_error(0, Some(1)), Some(Status::DiskError), "msync's MS_SYNC is told");
        assert_eq!(shared.take_error(0, Some(1)), None, "once");
        // A STORE that fails is told too.
        kernel.map_write(7, PAGE, b"s");
        kernel.evict(7, 1);
        drain(&mut shared, &mut kernel, &mut store, 0);
        assert_eq!(shared.take_error(0, Some(1)), Some(Status::DiskError));
        store.fail = false;
        kernel.map_write(7, 0, b"kept!");
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0), Ok(()));
        assert_eq!(shared.take_error(0, Some(1)), None);
        assert_eq!(&file_of(&mut store.inner, "f")[..5], b"kept!");
    }

    #[test]
    fn each_open_file_is_told_of_an_error_once_as_errseq() {
        // The fifth review: every open file open at the error is told,
        // once each; one opened after an error someone was told is not;
        // one opened after an error nobody was told is.
        let (mut shared, _kernel, mut store) = mapped(1, b'.');
        shared.opened(&mut store, "f", 1);
        shared.opened(&mut store, "f", 2);
        shared.files[0].note_error(Status::DiskError);
        assert_eq!(shared.take_error(0, Some(1)), Some(Status::DiskError));
        assert_eq!(shared.take_error(0, Some(1)), None, "once for each");
        shared.opened(&mut store, "f", 3);
        assert_eq!(shared.take_error(0, Some(3)), None, "opened after it was told");
        assert_eq!(shared.take_error(0, Some(2)), Some(Status::DiskError), "the other open file too");
        assert_eq!(shared.take_error(0, Some(2)), None);
        // An error nobody is told of: the next open is.
        shared.files[0].note_error(Status::DiskError);
        let _ = shared.released(1);
        let _ = shared.released(2);
        let _ = shared.released(3);
        assert!(shared.files[0].error_untold());
        shared.opened(&mut store, "f", 4);
        assert_eq!(shared.take_error(0, Some(4)), Some(Status::DiskError));
        assert!(!shared.files[0].error_untold());
        assert_eq!(shared.take_error(0, None), None, "the root: told already");
    }

    #[test]
    fn a_lingering_object_follows_its_file_and_never_writes_a_new_one_of_its_name() {
        // The fifth review: a write-back given up at the last close (a
        // page moving for good), then `rm f` and a new f. The object
        // lingers through its last node, followed to where the old file
        // went; the new f is another file: its own object, its own bytes.
        let (mut shared, mut kernel, mut store) = mapped(1, b'o');
        shared.hold(0, 1, 5);
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        kernel.map_write(7, 0, b"old's");
        kernel.object(7).moving.insert(0, 1);
        assert!(shared.write_back(&mut store, &mut kernel, 0).is_err(), "given up");
        assert_eq!(shared.released(1), [0]);
        shared.linger(0, 5);
        store.make_directory("REMOVED").unwrap();
        store.rename("f", "REMOVED/0").unwrap();
        store.write("f", 0, b"new file").unwrap();
        shared.follow(|node| if node == 5 { Located::At(String::from("REMOVED/0")) } else { Located::Gone });
        assert_eq!(shared.files[0].path, "REMOVED/0");
        assert_eq!(shared.of_file(&mut store, "f"), None, "the new f has no object yet");
        assert_eq!(shared.find(&mut store, "f"), None, "and a new mapping of it is not given the old one");
        // It settles: the old pages reach the old file only.
        kernel.object(7).moving.clear();
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0), Ok(()));
        assert_eq!(shared.end_linger(0), Some(5), "its node for the service to close");
        assert!(shared.files[0].detached && !shared.files[0].held);
        assert_eq!(file_of(&mut store, "f"), b"new file");
        assert_eq!(&file_of(&mut store, "REMOVED/0")[..5], b"old's");
        assert_eq!(shared.lingers(0), None);
    }

    #[test]
    fn a_lingering_object_another_holds_again_is_not_let_go_when_it_settles() {
        let (mut shared, _kernel, _store) = mapped(1, b'o');
        shared.hold(0, 1, 5);
        let _ = shared.released(1);
        shared.linger(0, 5);
        shared.linger(0, 5);
        shared.hold(0, 2, 6);
        assert_eq!(shared.released(1), Vec::<usize>::new());
        assert_eq!(shared.end_linger(0), Some(5));
        assert!(shared.files[0].held && !shared.files[0].detached, "held by open file 2 still");
        assert_eq!(shared.end_linger(0), None);
        assert_eq!(shared.released(2), [0]);
    }

    #[test]
    fn lists_fit_in_an_eighth_of_the_room_past_the_headroom() {
        let mib = 1 << 20;
        // 64 MiB of limit, 16 used, 16 headroom: 32 left, 4 MiB for lists.
        assert!(lists_fit(0, 4 * mib / LIST_BYTES_PER_PAGE, 64 * mib, 16 * mib, 16 * mib));
        assert!(!lists_fit(0, 4 * mib / LIST_BYTES_PER_PAGE + 1, 64 * mib, 16 * mib, 16 * mib));
        assert!(!lists_fit(0, 1, 16 * mib, 16 * mib, 16 * mib), "no room left");
        assert!(lists_fit(0, 0, 0, 0, 0));
        assert!(!lists_fit(0, u64::MAX, u64::MAX, 0, 0), "never wraps");
        assert!(!lists_fit(u64::MAX, 1, u64::MAX, u64::MAX, 0), "nor the total");
    }

    #[test]
    fn many_objects_lists_stay_within_the_eighth_all_together() {
        // The sixth review's: grants one after another, each charged to
        // the service (`used` grows by it). The total stays within an
        // eighth of the room the service had for them, never 1-(7/8)^n.
        let mib = 1 << 20;
        let (limit, own, headroom) = (64 * mib, 16 * mib, 16 * mib);
        let room = limit - own - headroom;
        let (mut pages, mut grants) = (0u64, 0);
        let each = 1000;
        while lists_fit(pages, each, limit, own + pages * LIST_BYTES_PER_PAGE, headroom) {
            pages += each;
            grants += 1;
            assert!(grants < 10_000);
        }
        assert!(pages * LIST_BYTES_PER_PAGE <= room / 8);
        assert!((pages + each) * LIST_BYTES_PER_PAGE > room / 8, "and close to it: {grants} grants");
    }

    #[test]
    fn a_lingering_file_removed_leaves_its_node_to_close() {
        let (mut shared, _kernel, _store) = mapped(1, b'o');
        shared.hold(0, 1, 5);
        let _ = shared.released(1);
        shared.linger(0, 5);
        assert!(shared.take_closing().is_empty());
        let file = shared.remove(0);
        assert_eq!(file.id, 1);
        assert!(!shared.is_empty(), "a node still to close");
        assert_eq!(shared.take_closing(), [5]);
        assert!(shared.is_empty());
        // One that did not linger leaves none.
        let id = shared.next_id();
        shared.files.push(SharedFile::new(id, "g", 8, 1));
        let _ = shared.remove(0);
        assert!(shared.take_closing().is_empty());
    }

    /// fs-bulk-2: an object only ever read through is parked at its last
    /// close, through that node; the next open holds it again, and its
    /// close parks it again - one node kept, never two.
    #[test]
    fn a_read_only_object_is_parked_at_its_last_close_and_held_again() {
        let (mut shared, mut kernel, mut store) = mapped(2, b'p');
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        shared.hold(0, 1, 5);
        assert_eq!(shared.released(1), [0]);
        assert!(shared.may_park(0));
        shared.park(0, 5);
        assert_eq!(shared.parked_through(0), Some(5));
        assert!(!shared.may_park(0), "parked already");
        assert!(shared.files[0].held && shared.find(&mut store, "f") == Some(0), "the next open finds it");
        assert!(shared.files[0].is_present(0), "with its pages");
        // A second open and its close: free again, still parked.
        shared.hold(0, 2, 6);
        assert_eq!(shared.released(2), [0], "its last open file closed");
        assert_eq!(shared.parked_through(0), Some(5));
        assert!(shared.take_closing().is_empty(), "the parked node stays open");
        // Unparked: its node to close, and let go.
        assert!(shared.unpark(0));
        assert_eq!(shared.take_closing(), [5]);
        assert!(!shared.files[0].held && shared.files[0].detached);
        assert_eq!(shared.parked_count(), 0);
    }

    /// What may not be parked: a writable one, one still held, one
    /// detached, one set aside in REMOVED, one with an error.
    #[test]
    fn only_a_clean_file_held_by_nobody_may_be_parked() {
        let (mut shared, _kernel, _store) = mapped(1, b'q');
        assert!(shared.may_park(0));
        shared.hold(0, 1, 5);
        assert!(!shared.may_park(0), "held by an open file");
        let _ = shared.released(1);
        shared.files[0].writable = true;
        assert!(!shared.may_park(0), "given writable");
        shared.files[0].writable = false;
        shared.files[0].detached = true;
        assert!(!shared.may_park(0), "detached");
        shared.files[0].detached = false;
        shared.files[0].path = alloc::format!("{}/7", crate::nodes::REMOVED);
        assert!(!shared.may_park(0), "set aside");
        shared.files[0].path = String::from("f");
        shared.files[0].note_error(Status::DiskError);
        assert!(!shared.may_park(0), "an error");
    }

    /// A parked file given writable is parked no more (its dirty pages
    /// are written at its last close); the open file asking holds it -
    /// after: as serve.rs asks, the writable mark first (the review).
    #[test]
    fn a_parked_file_given_writable_is_unparked_and_held() {
        let (mut shared, _kernel, _store) = mapped(1, b'r');
        shared.park(0, 5);
        assert!(shared.give_writable(0, true));
        assert!(shared.files[0].held && !shared.files[0].detached, "never let go before its holder comes");
        assert!(shared.unheld(0), "held by nobody yet: let go by the caller if the mapping fails");
        assert_eq!(shared.pinned(), ["f"]);
        shared.hold(0, 1, 6);
        assert!(!shared.unheld(0));
        assert_eq!(shared.parked_through(0), None);
        assert_eq!(shared.take_closing(), [5]);
        assert!(shared.files[0].held && !shared.files[0].detached, "held by the open file");
        assert_eq!(shared.released(1), [0], "and free at its close, to be written back");
        assert!(!shared.may_park(0));
    }

    /// A parked file removed (followed into REMOVED) or gone is unparked:
    /// its node closed, so the removed file's blocks go.
    #[test]
    fn a_parked_file_removed_or_gone_is_unparked() {
        let (mut shared, _kernel, _store) = mapped(1, b's');
        let id = shared.next_id();
        shared.files.push(SharedFile::new(id, "g", 8, 1));
        let id = shared.next_id();
        shared.files.push(SharedFile::new(id, "h", 9, 1));
        shared.park(0, 5);
        shared.park(1, 6);
        shared.park(2, 7);
        let removed = alloc::format!("{}/1", crate::nodes::REMOVED);
        shared.follow(|node| match node {
            5 => Located::At(removed.clone()),
            6 => Located::Gone,
            _ => Located::At(String::from("h")),
        });
        let mut gone = shared.unpark_stale();
        gone.sort_unstable();
        assert_eq!(gone, [0, 1]);
        let mut closing = shared.take_closing();
        closing.sort_unstable();
        assert_eq!(closing, [5, 6]);
        assert_eq!(shared.parked_through(2), Some(7), "the one still there stays parked");
    }

    /// The oldest parked goes first; a parked object removed (its
    /// channel closed) leaves its node to close.
    #[test]
    fn the_oldest_parked_goes_first_and_a_removed_one_leaves_its_node() {
        let (mut shared, _kernel, _store) = mapped(1, b't');
        for (name, handle) in [("g", 8), ("h", 9)] {
            let id = shared.next_id();
            shared.files.push(SharedFile::new(id, name, handle, 1));
        }
        shared.park(1, 6);
        shared.park(0, 5);
        shared.park(2, 7);
        assert_eq!(shared.parked_count(), 3);
        assert_eq!(shared.oldest_parked(), Some(1));
        assert!(shared.unpark(1));
        assert_eq!(shared.oldest_parked(), Some(0));
        let _ = shared.remove(2);
        let mut closing = shared.take_closing();
        closing.sort_unstable();
        assert_eq!(closing, [6, 7]);
        assert_eq!(shared.parked_count(), 1);
    }

    /// fs-bulk-2: a reader going on in order has its read-ahead doubled
    /// at each FILL, up to AHEAD_MAX; a FILL elsewhere starts again from
    /// the service's `ahead`.
    #[test]
    fn read_ahead_doubles_for_a_reader_in_order_and_starts_again_elsewhere() {
        let pages = 256;
        let (mut shared, mut kernel, mut store) = mapped(pages, b'a');
        let mut buffer = Vec::new();
        let (room, ahead) = (10 * pages, 1);
        let mut at = 0;
        let mut sizes = Vec::new();
        while at < pages {
            assert_eq!(shared.fill(&mut store, &mut kernel, 0, at, room, ahead, &mut buffer), Filled::Done);
            let mut next = at;
            while next < pages && shared.files[0].is_present(next) {
                next += 1;
            }
            sizes.push(next - at);
            at = next;
        }
        assert_eq!(sizes, [1, 2, 4, 8, 16, 32, 64, 128, 1], "the last cut by the end");
        assert!((0..pages).all(|page| shared.files[0].is_present(page)));
        // The window's growth stops at AHEAD_MAX, and never goes under
        // `ahead`.
        assert_eq!(read_window(10, AHEAD_MAX, 10, 16), AHEAD_MAX);
        assert_eq!(read_window(10, AHEAD_MAX / 2 + 1, 10, 16), AHEAD_MAX);
        assert_eq!(read_window(10, 0, 10, 16), 16);
        assert_eq!(read_window(10, 64, 11, 16), 16);
        assert_eq!(read_window(10, 64, 10, 512), 512, "a service asking more than AHEAD_MAX gets it");
        let ahead = 4;
        // Elsewhere: the window from `ahead` again.
        let (mut shared, mut kernel, mut store) = mapped(pages, b'a');
        assert_eq!(shared.fill(&mut store, &mut kernel, 0, 0, room, ahead, &mut buffer), Filled::Done);
        assert_eq!(shared.fill(&mut store, &mut kernel, 0, 100, room, ahead, &mut buffer), Filled::Done);
        assert!((100..104).all(|page| shared.files[0].is_present(page)) && !shared.files[0].is_present(104));
    }

    /// A parked object is the file's as a held one is: a write through
    /// another open file goes into its pages, and a failed commit's drop
    /// of read-only pages takes them.
    #[test]
    fn a_parked_object_takes_writes_and_a_failed_commits_drop() {
        use crate::protocol;
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        shared.park(0, 5);
        request(&mut shared, &mut kernel, &mut store, protocol::WRITE, 0, b"new");
        assert_eq!(kernel.map_read(7, 0, 5), b"new..");
        assert_eq!(shared.drop_read_only_pages(&mut kernel), 1);
        assert!(!shared.files[0].is_present(0));
    }

    /// A page given and gone since: an object only ever read reads it
    /// again with the rest of a run (no STORE can be on its way); a
    /// writable one stops before it, as before.
    #[test]
    fn a_read_only_object_reads_ahead_over_pages_gone_a_writable_one_stops() {
        for writable in [false, true] {
            let (mut shared, mut kernel, mut store) = mapped(8, b'g');
            shared.files[0].writable = writable;
            let mut buffer = Vec::new();
            assert_eq!(shared.fill(&mut store, &mut kernel, 0, 0, 100, 8, &mut buffer), Filled::Done);
            assert!((0..8).all(|page| shared.files[0].is_present(page)));
            // Pages 2..8 dropped (by the kernel: a DROP each, read).
            for page in 2..8 {
                shared.files[0].gone(page);
                kernel.object(shared.files[0].object).there.remove(&page);
            }
            assert_eq!(shared.fill_run(&mut store, 0, 2, 8, &mut buffer), Ok(if writable { 1 } else { 6 }), "writable {writable}");
            assert!(buffer.iter().all(|&b| b == b'g'));
        }
    }

    #[test]
    fn only_peer_closed_means_an_objects_channel_is_gone() {
        assert!(Shared::channel_gone(abi::Error::PeerClosed));
        for error in [abi::Error::Interrupted, abi::Error::InvalidArgument, abi::Error::OutOfMemory, abi::Error::QueueFull] {
            assert!(!Shared::channel_gone(error), "{error:?}");
        }
    }

    #[test]
    fn a_lingering_file_tells_whether_its_own_pages_failed() {
        // The seventh review: the settle log goes by the file's own
        // errors since it began to linger.
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        shared.hold(0, 1, 5);
        let _ = shared.released(1);
        shared.files[0].note_error(Status::DiskError); // never settled
        shared.linger(0, 5);
        assert!(!shared.lingering_failed(0), "the never-settled note is not its pages' failing");
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        kernel.map_write(7, 0, b"late");
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0), Ok(()));
        assert!(!shared.lingering_failed(0), "written after all");
        // The object gone under it: not written after all.
        kernel.map_write(7, 0, b"lost");
        kernel.gone.insert(7);
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0), Ok(()));
        assert!(shared.lingering_failed(0));
    }

    #[test]
    fn a_lingering_files_never_settling_again_is_not_its_pages_failing() {
        // The eighth check: a request naming a lingering file's path
        // gives up on its write-back again; that is not a page that
        // failed since it began to linger.
        let (mut shared, _kernel, _store) = mapped(1, b'.');
        shared.hold(0, 1, 5);
        let _ = shared.released(1);
        shared.never_settled(0);
        assert_eq!(shared.files[0].errors(), 1, "noted before it lingers");
        shared.linger(0, 5);
        shared.never_settled(0);
        assert_eq!(shared.files[0].errors(), 1);
        assert!(!shared.lingering_failed(0));
    }

    #[test]
    fn a_failed_take_is_never_taken_for_settled() {
        // The sixth review: a refused call is not the object gone - its
        // dirty pages are asked again, never left unwritten as settled.
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        kernel.map_write(7, 0, b"dirty");
        kernel.fail_takes = true;
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0), Err(Pending { index: 0, page: 0 }));
        kernel.fail_takes = false;
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0), Ok(()));
        assert_eq!(&file_of(&mut store, "f")[..5], b"dirty");
    }

    #[test]
    fn a_fill_reads_the_file_and_zeros_past_it_and_reads_ahead_only_new_pages() {
        let (mut shared, _kernel, mut store) = mapped_bytes(&vec![3u8; (PAGE * 2 + 100) as usize], 8);
        let mut buffer = Vec::new();
        assert_eq!(shared.fill_run(&mut store, 0, 0, 16, &mut buffer), Ok(3));
        assert!(buffer[..(2 * PAGE + 100) as usize].iter().all(|&b| b == 3));
        assert!(buffer[(2 * PAGE + 100) as usize..].iter().all(|&b| b == 0), "zeros past the end");
        shared.files[0].supplied(1);
        assert_eq!(shared.fill_run(&mut store, 0, 0, 16, &mut buffer), Ok(1), "a page given is not read ahead");
        assert_eq!(shared.fill_run(&mut store, 0, 5, 16, &mut buffer), Ok(1), "past the end: the page alone, zeros");
        assert!(buffer.iter().all(|&b| b == 0));
        assert_eq!(shared.fill_run(&mut store, 0, 8, 16, &mut buffer), Err(Status::BadRequest));
        shared.files[0].detached = true;
        assert_eq!(shared.fill_run(&mut store, 0, 0, 16, &mut buffer), Ok(1));
        assert!(buffer.iter().all(|&b| b == 0), "a detached file's pages are zeros");
    }

    #[test]
    fn a_store_writes_its_page_within_the_file_and_a_cut_file_reads_zeros() {
        let (mut shared, mut kernel, mut store) = mapped(2, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0, 1);
        kernel.map_write(7, PAGE + 1, b"evicted");
        kernel.evict(7, 1);
        drain(&mut shared, &mut kernel, &mut store, 0);
        assert_eq!(&file_of(&mut store, "f")[(PAGE + 1) as usize..][..7], b"evicted");
        request(&mut shared, &mut kernel, &mut store, crate::protocol::TRUNCATE, PAGE + 4, b"");
        touch(&mut shared, &mut kernel, &mut store, 0, 1);
        assert_eq!(kernel.map_read(7, PAGE, 8), b".evi\0\0\0\0", "zeros past the end");
        kernel.map_write(7, PAGE + 100, b"lost");
        kernel.evict(7, 1);
        drain(&mut shared, &mut kernel, &mut store, 0);
        assert_eq!(store.size("f").unwrap(), PAGE + 4, "a mapping never makes the file longer");
    }

    #[test]
    fn a_cut_puts_zeros_in_pages_there_past_the_new_end() {
        let (mut shared, mut kernel, mut store) = mapped(2, b'a');
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        touch(&mut shared, &mut kernel, &mut store, 0, 1);
        request(&mut shared, &mut kernel, &mut store, crate::protocol::TRUNCATE, 10, b"");
        assert!(kernel.map_read(7, 0, 10).iter().all(|&b| b == b'a'));
        assert!(kernel.map_read(7, 10, (PAGE - 10) as usize).iter().all(|&b| b == 0));
        assert!(kernel.map_read(7, PAGE, PAGE as usize).iter().all(|&b| b == 0));
        // Grown again by a cut: zeros, as Linux.
        request(&mut shared, &mut kernel, &mut store, crate::protocol::TRUNCATE, 2 * PAGE, b"");
        assert!(file_of(&mut store, "f")[10..].iter().all(|&b| b == 0));
    }

    #[test]
    fn a_store_older_than_a_write_does_not_undo_it() {
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        kernel.map_write(7, 100, b"mine");
        // Evicted - its STORE on its way, not read - and then a write()
        // to the same page, elsewhere in it.
        kernel.evict(7, 0);
        store.write("f", 10, b"write").unwrap();
        shared.written(&mut store, &mut kernel, 0, 10, 5, 0).unwrap();
        assert_eq!(shared.files[0].guards(), 1);
        drain(&mut shared, &mut kernel, &mut store, 0);
        let file = file_of(&mut store, "f");
        assert_eq!(&file[10..15], b"write", "the write kept");
        assert_eq!(&file[100..104], b"mine", "the mapping's bytes from the STORE");
        assert_eq!(shared.files[0].guards(), 0, "caught up");
        // A later STORE is not guarded: what the mapping wrote over the
        // write's bytes wins.
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        kernel.map_write(7, 10, b"later");
        kernel.evict(7, 0);
        drain(&mut shared, &mut kernel, &mut store, 0);
        assert_eq!(&file_of(&mut store, "f")[10..15], b"later");
        // A DROP catches a guard up too, writing nothing.
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        kernel.evict(7, 0);
        store.write("f", 0, b"w").unwrap();
        shared.written(&mut store, &mut kernel, 0, 0, 1, 0).unwrap();
        assert_eq!(shared.files[0].guards(), 1);
        drain(&mut shared, &mut kernel, &mut store, 0);
        assert_eq!(shared.files[0].guards(), 0);
        assert_eq!(file_of(&mut store, "f")[0], b'w');
    }

    #[test]
    fn a_page_moving_is_asked_again_and_its_store_guarded() {
        let (mut shared, mut kernel, mut store) = mapped(2, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        touch(&mut shared, &mut kernel, &mut store, 0, 1);
        kernel.map_write(7, PAGE + 50, b"old");
        kernel.object(7).moving.insert(1, 1);
        store.write("f", PAGE + 40, b"new bytes").unwrap();
        assert_eq!(shared.written(&mut store, &mut kernel, 0, 40, PAGE - 40, 0), Ok(()), "page 0 only");
        assert_eq!(shared.written(&mut store, &mut kernel, 0, PAGE + 40, 9, 0), Err(Pending { index: 0, page: 1 }));
        kernel.evict(7, 1);
        drain(&mut shared, &mut kernel, &mut store, 0);
        assert_eq!(shared.written(&mut store, &mut kernel, 0, PAGE + 40, 9, 1), Ok(()));
        assert_eq!(&file_of(&mut store, "f")[(PAGE + 40) as usize..][..9], b"new bytes");
        assert_eq!(shared.files[0].guards(), 0);
    }

    #[test]
    fn a_page_moving_that_stays_drops_its_guard_once_written_in_place() {
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        kernel.object(7).moving.insert(0, 1);
        store.write("f", 0, b"w").unwrap();
        assert!(shared.written(&mut store, &mut kernel, 0, 0, 1, 0).is_err());
        assert_eq!(shared.files[0].guards(), 1);
        assert_eq!(shared.written(&mut store, &mut kernel, 0, 0, 1, 0), Ok(()));
        assert_eq!(kernel.map_read(7, 0, 1), b"w");
        assert_eq!(shared.files[0].guards(), 0, "no STORE can be older now");
        kernel.map_write(7, 0, b"m");
        kernel.evict(7, 0);
        drain(&mut shared, &mut kernel, &mut store, 0);
        assert_eq!(file_of(&mut store, "f")[0], b'm');
    }

    #[test]
    fn write_back_waits_for_a_store_on_its_way_and_a_dirty_page_moving() {
        let (mut shared, mut kernel, mut store) = mapped(2, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        touch(&mut shared, &mut kernel, &mut store, 0, 1);
        kernel.map_write(7, 0, b"zero");
        kernel.map_write(7, PAGE, b"gone");
        kernel.evict(7, 1);
        // Page 0 taken and written; page 1's STORE not read yet.
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0), Err(Pending { index: 0, page: 1 }));
        assert_eq!(&file_of(&mut store, "f")[..4], b"zero", "what was taken is written first");
        drain(&mut shared, &mut kernel, &mut store, 0);
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0), Ok(()));
        assert_eq!(&file_of(&mut store, "f")[PAGE as usize..][..4], b"gone");
        touch(&mut shared, &mut kernel, &mut store, 0, 1);
        kernel.map_write(7, PAGE, b"m");
        kernel.object(7).moving.insert(1, 1);
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0), Err(Pending { index: 0, page: 1 }), "moving: asked again");
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0), Ok(()));
        assert_eq!(file_of(&mut store, "f")[PAGE as usize], b'm');
    }

    #[test]
    fn holders_finding_letting_go_and_the_room() {
        let (mut shared, mut kernel, mut store) = mapped(2, b'.');
        assert_eq!(shared.find(&mut store, "f"), Some(0));
        assert_eq!(shared.find(&mut store, "g"), None);
        // A longer mapping: the same object, made longer.
        assert!(shared.lengthen(&mut kernel, 0, 5));
        assert_eq!((shared.files[0].pages, kernel.objects[&7].size), (5, 5 * PAGE));
        assert!(shared.lengthen(&mut kernel, 0, 3), "never shorter");
        assert_eq!(shared.files[0].pages, 5);
        shared.hold(0, 5, 50);
        shared.hold(0, 5, 50);
        shared.hold(0, 6, 60);
        assert_eq!(shared.files[0].holds.len(), 2);
        assert!(shared.released(5).is_empty());
        assert_eq!(shared.released(6), vec![0]);
        shared.let_go(0);
        assert_eq!(shared.find(&mut store, "f"), None, "a new mapping gets a new object");
        assert_eq!(shared.of_file(&mut store, "f"), None, "and nothing more is written through this one");
        // The room: pages there, not sizes.
        assert_eq!(room_pages(1 << 30, 16 << 20, PAGE), ((1 << 30) - (16 << 20)) / 2 / PAGE);
        assert_eq!(room_pages(0, 16 << 20, PAGE), ROOM_MIN, "never none");
        let mut file = SharedFile::new(1, "f", 7, 4);
        file.supplied(0);
        file.supplied(1);
        file.supplied(1);
        assert_eq!(file.resident, 2, "a page counted once");
        file.count_store(0);
        assert_eq!((file.resident, file.given_count()), (1, 2));
        file.count_store(0);
        assert_eq!(file.resident, 1, "a message for a page not there counts nothing");
    }

    /// A store with hard links: `link(name, to)` gives the file `to` the
    /// name `name` too (every op on it goes to `to`); identity is Some for
    /// a file with more than one name, as DiskStore's.
    struct Linked {
        inner: RamStore,
        links: Vec<(String, String)>,
    }

    impl Linked {
        fn link(&mut self, name: &str, to: &str) {
            self.links.push((String::from(name), String::from(to)));
        }
        fn real(&self, path: &str) -> String {
            self.links.iter().find(|(name, _)| name == path).map_or_else(|| String::from(path), |(_, to)| to.clone())
        }
    }

    impl Store for Linked {
        fn list(&mut self, directory: &str, from: usize, each: &mut dyn FnMut(&str, crate::Kind, u64) -> bool) -> Result<(), Status> {
            self.inner.list(directory, from, each)
        }
        fn stat(&mut self, path: &str) -> Result<(crate::Kind, u64), Status> {
            let real = self.real(path);
            self.inner.stat(&real)
        }
        fn stamp(&mut self, path: &str) -> Result<u64, Status> {
            let real = self.real(path);
            self.inner.stamp(&real)
        }
        fn make_directory(&mut self, path: &str) -> Result<(), Status> {
            self.inner.make_directory(path)
        }
        fn touch(&mut self, path: &str) -> Result<(), Status> {
            let real = self.real(path);
            self.inner.touch(&real)
        }
        fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
            let real = self.real(name);
            self.inner.read(&real, offset, out)
        }
        fn write(&mut self, name: &str, offset: u64, data: &[u8]) -> Result<u64, Status> {
            let real = self.real(name);
            self.inner.write(&real, offset, data)
        }
        fn truncate(&mut self, name: &str, length: u64) -> Result<(), Status> {
            let real = self.real(name);
            self.inner.truncate(&real, length)
        }
        fn remove(&mut self, name: &str) -> Result<(), Status> {
            self.inner.remove(name)
        }
        /// A rename of a file that has another name moves only its own
        /// name: the bytes stay the file's (a link's target renamed takes
        /// its links with it).
        fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
            if let Some(link) = self.links.iter_mut().find(|(name, _)| name == from) {
                link.0 = String::from(to);
                return Ok(());
            }
            self.inner.rename(from, to)?;
            for link in &mut self.links {
                if link.1 == from {
                    link.1 = String::from(to);
                }
            }
            Ok(())
        }
        fn identity(&mut self, path: &str) -> Option<u64> {
            let real = self.real(path);
            let names = self.links.iter().filter(|(_, to)| *to == real).count();
            (names > 0).then(|| 1 + real.bytes().map(u64::from).sum::<u64>())
        }
    }

    #[test]
    fn a_write_that_finds_its_page_moving_is_never_undone_by_its_store_or_its_take() {
        // The second review's case, as it is with one object: a write()
        // while the page, dirty at byte 30, is on its way out. Its STORE,
        // made before the write, comes: the write's byte stays.
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        kernel.map_write(7, 30, b"b");
        kernel.object(7).moving.insert(0, 1);
        store.write("f", 20, b"W").unwrap();
        assert_eq!(shared.written(&mut store, &mut kernel, 0, 20, 1, 0), Err(Pending { index: 0, page: 0 }));
        kernel.evict(7, 0);
        drain(&mut shared, &mut kernel, &mut store, 0);
        let file = file_of(&mut store, "f");
        assert_eq!((file[20], file[30]), (b'W', b'b'), "the mapping's change written, the write's kept");
        assert_eq!(shared.written(&mut store, &mut kernel, 0, 20, 1, 0), Ok(()));
        assert_eq!(shared.files[0].guards(), 0);
        // Given up instead (the page stays, dirty, without the write's
        // byte) and taken by a write-back meanwhile: its old byte is not
        // written back over the write's.
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        kernel.map_write(7, 30, b"b");
        kernel.object(7).moving.insert(0, 1);
        store.write("f", 20, b"W").unwrap();
        assert_eq!(shared.written(&mut store, &mut kernel, 0, 20, 1, 0), Err(Pending { index: 0, page: 0 }));
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0), Ok(()));
        let file = file_of(&mut store, "f");
        assert_eq!((file[20], file[30]), (b'W', b'b'));
        assert_eq!(shared.written(&mut store, &mut kernel, 0, 20, 1, 0), Ok(()));
        assert_eq!((kernel.map_read(7, 20, 1), shared.files[0].guards()), (b"W".to_vec(), 0));
    }

    #[test]
    fn rv3_a_guard_left_by_an_eviction_given_up_goes_when_the_service_drops_the_page() {
        // The third review's: a write() finds the page moving (a guard
        // for the STORE being made); the eviction is given up, and the
        // service drops the page itself - no message ever comes. Refilled,
        // written by a mapping, then sent in a STORE: its byte is written.
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        kernel.object(7).moving.insert(0, 1);
        store.write("f", 20, b"W").unwrap();
        assert!(shared.written(&mut store, &mut kernel, 0, 20, 1, 0).is_err());
        let id = shared.files[0].id;
        shared.age.push_back((id, 0));
        assert_eq!(shared.drop_oldest(&mut kernel, 1), 1);
        let guards_left = shared.files[0].guards();
        assert_eq!(shared.written(&mut store, &mut kernel, 0, 20, 1, 0), Ok(()), "not there now");
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        assert_eq!(kernel.map_read(7, 20, 1), b"W", "refilled from the file");
        kernel.map_write(7, 20, b"Z");
        kernel.evict(7, 0);
        drain(&mut shared, &mut kernel, &mut store, 0);
        assert_eq!((guards_left, file_of(&mut store, "f")[20]), (0, b'Z'), "no guard left; the STORE's byte written");
    }

    #[test]
    fn a_guard_left_by_an_eviction_given_up_goes_when_a_write_finds_the_page_gone_or_refilled() {
        // As above, the page gone without a message some other way: a
        // write that finds it not there, with nothing on its way, ends
        // the guard; so does a refill.
        for refill_first in [false, true] {
            let (mut shared, mut kernel, mut store) = mapped(1, b'.');
            touch(&mut shared, &mut kernel, &mut store, 0, 0);
            kernel.object(7).moving.insert(0, 1);
            store.write("f", 20, b"W").unwrap();
            assert!(shared.written(&mut store, &mut kernel, 0, 20, 1, 0).is_err());
            kernel.object(7).there.remove(&0);
            if refill_first {
                touch(&mut shared, &mut kernel, &mut store, 0, 0);
            } else {
                assert_eq!(shared.written(&mut store, &mut kernel, 0, 20, 1, 0), Ok(()));
                assert_eq!(shared.files[0].guards(), 0, "gone before any refill: none is kept for nothing");
                touch(&mut shared, &mut kernel, &mut store, 0, 0);
            }
            assert_eq!(shared.files[0].guards(), 0, "refill first: {refill_first}");
            kernel.map_write(7, 20, b"Z");
            kernel.evict(7, 0);
            drain(&mut shared, &mut kernel, &mut store, 0);
            assert_eq!(file_of(&mut store, "f")[20], b'Z');
        }
    }

    #[test]
    fn rv3_make_room_inside_a_pending_written_undoes_the_write() {
        let (mut shared, mut kernel, mut store) = mapped(2, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        touch(&mut shared, &mut kernel, &mut store, 0, 1);
        // The request: a write across pages 0 and 1 (its write-back before found nothing).
        store.write("f", 4090, b"WWWWWWWWWW").unwrap();
        // Meanwhile a mapping writes elsewhere in page 1.
        kernel.map_write(7, 5000, b"m");
        kernel.object(7).moving.insert(0, 1);
        assert_eq!(shared.written(&mut store, &mut kernel, 0, 4090, 10, 0), Err(Pending { index: 0, page: 0 }));
        // shared_written reads the channel: a FILL with the room full makes room.
        shared.make_room(&mut store, &mut kernel, 1);
        assert_eq!(&file_of(&mut store, "f")[4096..4100], b"WWWW", "the write() kept");
        assert_eq!(file_of(&mut store, "f")[5000], b'm');
    }

    #[test]
    fn guards_of_one_page_and_count_are_one_and_cover_only_written_bytes() {
        let mut file = SharedFile::new(1, "f", 7, 1);
        file.guard(0, 10, 12, 3);
        file.guard(0, 20, 21, 3);
        file.guard(0, 11, 15, 3);
        file.guard(0, 40, 41, 4);
        assert_eq!(file.guards(), 2);
        let covered: Vec<usize> = (0..64).filter(|&i| file.guarded(0, i, None)).collect();
        assert_eq!(covered, vec![10, 11, 12, 13, 14, 20, 40]);
        assert!(file.guarded(0, 40, Some(4)) && !file.guarded(0, 10, Some(4)), "a message after a guard's count is not held by it");
    }

    #[test]
    fn a_detached_objects_pages_are_the_rooms_and_never_hold_it() {
        // The third review's hang: an object detached with every page
        // dirty. A FILL of another file is answered: the detached pages
        // are taken (their bytes go nowhere) and dropped.
        let (mut shared, mut kernel, mut store) = mapped(2, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        touch(&mut shared, &mut kernel, &mut store, 0, 1);
        let detached = shared.files[0].id;
        shared.age.push_back((detached, 0));
        shared.age.push_back((detached, 1));
        kernel.map_write(7, 0, b"a");
        kernel.map_write(7, PAGE, b"b");
        shared.let_go(0);
        assert_eq!(shared.resident(), 2, "the room's still");
        store.write("g", 0, &[b'g'; PAGE as usize]).unwrap();
        let id = shared.next_id();
        shared.files.push(SharedFile::new(id, "g", 9, 1));
        let mut buffer = Vec::new();
        assert_eq!(shared.fill(&mut store, &mut kernel, 1, 0, 2, 1, &mut buffer), Filled::Done);
        assert_eq!(kernel.map_read(9, 0, 1), b"g");
        assert!(shared.resident() <= 2);
        assert_eq!(file_of(&mut store, "f")[0], b'.', "nothing written for a detached object");
    }

    #[test]
    fn a_detached_object_never_passes_the_room() {
        // The fourth review's: a detached object touched all over, the
        // room two pages: never more than two there.
        let (mut shared, mut kernel, mut store) = mapped_bytes(b"x", 1000);
        shared.let_go(0);
        let mut buffer = Vec::new();
        for page in 0..1000 {
            assert_eq!(shared.fill(&mut store, &mut kernel, 0, page, 2, 1, &mut buffer), Filled::Done);
            assert!(shared.resident() <= 2, "page {page}");
        }
        assert!(kernel.objects[&7].there.len() <= 2);
    }

    #[test]
    fn a_mapping_reaches_at_most_its_margin_past_the_files_end() {
        assert!(mapping_allowed(1, PAGE, PAGE));
        assert!(mapping_allowed(1, PAGE + PAST_END_MAX, PAGE));
        assert!(!mapping_allowed(1, PAGE + PAST_END_MAX + PAGE, PAGE), "4 GiB of a page is refused");
        assert!(mapping_allowed(0, PAST_END_MAX, PAGE));
        assert!(!mapping_allowed(crate::protocol::PAGED_MAX, crate::protocol::PAGED_MAX + PAGE, PAGE));
        assert!(!mapping_allowed(u64::MAX, u64::MAX, PAGE), "never wraps");
    }

    #[test]
    fn a_detached_object_takes_no_files_place() {
        let mut shared = Shared::new(PAGE);
        for i in 0..SHARED_MAX {
            let id = shared.next_id();
            shared.files.push(SharedFile::new(id, "f", i as u64, 1));
        }
        assert!(!shared.room_for_object());
        shared.let_go(0);
        assert!(shared.room_for_object(), "a detached object frees its file's place at once");
        while shared.files.len() < OBJECTS_MAX {
            let id = shared.next_id();
            shared.files.push(SharedFile::new(id, "g", 0, 1));
            shared.let_go(shared.files.len() - 1);
        }
        assert!(!shared.room_for_object(), "but not past OBJECTS_MAX in all");
    }

    #[test]
    fn a_give_up_guard_is_kept_by_a_later_write_elsewhere_in_the_page() {
        // The fourth review's: a write() whose page never stopped moving
        // (given up: guarded); a later write() elsewhere in the same page
        // is put in place. The first write's byte stays guarded: the
        // page's old byte there is never written back over it.
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        kernel.object(7).moving.insert(0, 1);
        store.write("f", 20, b"W").unwrap();
        assert!(shared.written(&mut store, &mut kernel, 0, 20, 1, 0).is_err());
        // Given up: the page stayed, without the write's byte.
        store.write("f", 40, b"X").unwrap();
        assert_eq!(shared.written(&mut store, &mut kernel, 0, 40, 1, 0), Ok(()));
        assert_eq!(shared.files[0].guards(), 1, "byte 20 still guarded");
        kernel.map_write(7, 60, b"m");
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0), Ok(()));
        let file = file_of(&mut store, "f");
        assert_eq!((file[20], file[40], file[60]), (b'W', b'X', b'm'));
        // A write over byte 20 itself: the page has it now, the guard goes.
        store.write("f", 20, b"V").unwrap();
        assert_eq!(shared.written(&mut store, &mut kernel, 0, 20, 1, 0), Ok(()));
        assert_eq!(shared.files[0].guards(), 0);
    }

    #[test]
    fn a_message_follows_a_rename_that_named_another_file() {
        // (A): `mv new dst` while dst is mapped: the node table sets the
        // open dst aside. A FILL then reads the old file, a STORE writes to
        // it - never to the new dst.
        let (mut shared, mut kernel, mut store) = mapped_bytes(b"old file", 2);
        shared.files[0].path = String::from("dst");
        store.rename("f", "dst").unwrap();
        shared.hold(0, 1, 5);
        let mut buffer = Vec::new();
        let at = |path: &'static str| move |node: usize| if node == 5 { Located::At(String::from(path)) } else { Located::Gone };
        assert_eq!(shared.message(&mut store, &mut kernel, at("dst"), 1, Message::Fill(0), 64, 1, &mut buffer), Filled::Done);
        kernel.map_write(7, 0, b"OLD");
        store.write("new", 0, b"new file").unwrap();
        store.make_directory("REMOVED").unwrap();
        store.rename("dst", "REMOVED/0").unwrap();
        store.rename("new", "dst").unwrap();
        // Page 1's FILL, and page 0's STORE, after the rename.
        assert_eq!(shared.message(&mut store, &mut kernel, at("REMOVED/0"), 1, Message::Fill(1), 64, 1, &mut buffer), Filled::Done);
        assert_eq!(shared.files[0].path, "REMOVED/0");
        kernel.evict(7, 0);
        let (page, bytes) = kernel.object(7).queue.pop().unwrap();
        let bytes = bytes.unwrap();
        assert_eq!(shared.message(&mut store, &mut kernel, at("REMOVED/0"), 1, Message::Store(page, &bytes), 64, 1, &mut buffer), Filled::Done);
        assert_eq!(file_of(&mut store, "dst"), b"new file", "the new file untouched");
        assert_eq!(file_of(&mut store, "REMOVED/0"), b"OLD file");
        // (B): `mv dir dir2` above a mapped file: its FILL reads it there.
        let (mut shared, mut kernel, mut store) = mapped_bytes(b"in a directory", 1);
        store.make_directory("dir2").unwrap();
        store.rename("f", "dir2/f").unwrap();
        shared.files[0].path = String::from("dir/f");
        shared.hold(0, 1, 5);
        assert_eq!(shared.message(&mut store, &mut kernel, at("dir2/f"), 1, Message::Fill(0), 64, 1, &mut buffer), Filled::Done);
        assert!(kernel.object(7).lost.is_empty(), "not lost");
        assert_eq!(kernel.map_read(7, 0, 14), b"in a directory");
    }

    #[test]
    fn a_mapper_touching_everything_never_ends_anyone_else() {
        // The second review: a big file mapped and every page touched; the
        // room is full of it. Another object's FILL drops its oldest pages
        // - clean ones at once, dirty ones written back first - and nobody
        // is lost.
        let (mut shared, mut kernel, mut store) = mapped(200, b'h');
        store.write("g", 0, &[b'g'; PAGE as usize]).unwrap();
        let id = shared.next_id();
        shared.files.push(SharedFile::new(id, "g", 9, 1));
        let room = 64;
        let mut buffer = Vec::new();
        for page in 0..200 {
            assert_eq!(shared.fill(&mut store, &mut kernel, 0, page, room, 1, &mut buffer), Filled::Done);
            assert!(shared.resident() <= room);
            if page % 2 == 0 {
                kernel.map_write(7, page * PAGE, b"H");
            }
        }
        assert!(kernel.object(7).lost.is_empty());
        assert_eq!(shared.fill(&mut store, &mut kernel, 1, 0, room, 1, &mut buffer), Filled::Done);
        assert_eq!(kernel.map_read(9, 0, 1), b"g");
        assert!(shared.resident() <= room);
        assert!(kernel.object(9).lost.is_empty(), "the other program's touch answered");
        // The dirty pages dropped were written back first.
        let file = file_of(&mut store, "f");
        for page in (0..200).step_by(2) {
            let there = kernel.object(7).there.contains_key(&page);
            assert!(there || file[(page * PAGE) as usize] == b'H', "page {page}'s write kept");
        }
    }

    #[test]
    fn a_fill_with_nothing_to_drop_waits_and_is_answered_once_room_is_made() {
        let (mut shared, mut kernel, mut store) = mapped(4, b'w');
        let room = 2;
        let mut buffer = Vec::new();
        for page in 0..2 {
            assert_eq!(shared.fill(&mut store, &mut kernel, 0, page, room, 1, &mut buffer), Filled::Done);
            kernel.object(7).moving.insert(page, 100);
        }
        // Every page there is on its way out: nothing can be dropped.
        assert_eq!(shared.fill(&mut store, &mut kernel, 0, 2, room, 1, &mut buffer), Filled::Waiting);
        assert_eq!(shared.waiting(), 1);
        assert!(kernel.object(7).lost.is_empty(), "never lost");
        // Their evictions end: DROPs come, and the FILL is answered.
        kernel.object(7).moving.clear();
        kernel.evict(7, 0);
        drain(&mut shared, &mut kernel, &mut store, 0);
        assert!(shared.retry_waiting(&mut store, &mut kernel, room, 1, &mut buffer).is_empty());
        assert_eq!(shared.waiting(), 0);
        assert_eq!(kernel.map_read(7, 2 * PAGE, 1), b"w");
    }

    #[test]
    fn only_pages_the_kernel_placed_are_counted() {
        // A FILL queued while read-ahead placed its page: the kernel says
        // it placed nothing, and nothing is counted.
        let (mut shared, mut kernel, mut store) = mapped(4, b'c');
        let mut buffer = Vec::new();
        assert_eq!(shared.fill(&mut store, &mut kernel, 0, 0, 64, 2, &mut buffer), Filled::Done);
        assert_eq!(shared.resident(), 2);
        // fill_run reads page 1 again only if it was never given: a FILL of
        // it now is answered alone, and the kernel has it already.
        assert_eq!(shared.fill(&mut store, &mut kernel, 0, 1, 64, 1, &mut buffer), Filled::Done);
        assert_eq!(shared.resident(), 2, "not counted twice");
        kernel.evict(7, 0);
        kernel.evict(7, 1);
        drain(&mut shared, &mut kernel, &mut store, 0);
        assert_eq!(shared.resident(), 0, "no drift");
        // Filled again after its DROP: counted again.
        assert_eq!(shared.fill(&mut store, &mut kernel, 0, 1, 64, 1, &mut buffer), Filled::Done);
        assert_eq!(shared.resident(), 1);
    }

    #[test]
    fn a_second_name_given_after_mapping_finds_the_object() {
        // `ln a b` after a was mapped (one name then: no identity): a
        // write() through b is a write of the mapped file.
        let mut store = Linked { inner: RamStore::new(), links: Vec::new() };
        store.write("a", 0, &[b'.'; PAGE as usize]).unwrap();
        let mut shared = Shared::new(PAGE);
        let mut kernel = Kernel::default();
        let id = shared.next_id();
        shared.files.push(SharedFile::new(id, "a", 7, 1));
        let mut buffer = Vec::new();
        assert_eq!(shared.fill(&mut store, &mut kernel, 0, 0, 64, 1, &mut buffer), Filled::Done);
        kernel.map_write(7, 0, b"mapped");
        store.link("b", "a");
        assert_eq!(shared.of_file(&mut store, "b"), Some(0), "found through b");
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0), Ok(()));
        store.write("b", 10, b"W").unwrap();
        assert_eq!(shared.written(&mut store, &mut kernel, 0, 10, 1, 0), Ok(()));
        assert_eq!(kernel.map_read(7, 0, 11), b"mapped....W");
        // The name it was mapped by removed (set aside by the node table):
        // still found through b.
        shared.hold(0, 1, 5);
        store.make_directory("REMOVED").unwrap();
        store.rename("a", "REMOVED/0").unwrap();
        shared.follow(|_| Located::At(String::from("REMOVED/0")));
        assert_eq!(shared.of_file(&mut store, "b"), Some(0));
        assert_eq!(shared.of_file(&mut store, "c"), None);
    }

    #[test]
    fn the_bytes_each_op_changes() {
        use crate::protocol;
        assert_eq!(changes(protocol::WRITE, 100, 3, 0, 103), vec![(100, 3), (0, 103)]);
        assert_eq!(changes(protocol::WRITE, protocol::APPEND, 3, 50, 53), vec![(50, 3), (50, 3)]);
        assert_eq!(changes(protocol::WRITE, 5000, 10, 100, 5010), vec![(5000, 10), (100, 4910)], "the hole too");
        let mut from = [0u8; 16];
        from[8..].copy_from_slice(&7u64.to_le_bytes());
        assert_eq!(write_length(protocol::WRITE_FROM, &from), 7);
        assert_eq!(write_length(protocol::WRITE, b"abc"), 3);
        assert_eq!(changes(protocol::WRITE_FROM, 9, 7, 16, 16), vec![(9, 7)]);
        assert_eq!(changes(protocol::TRUNCATE, 0, 0, 9, 0), vec![(0, 9)]);
        assert_eq!(changes(protocol::WRITE_WHOLE, 0, 0, 9, 4), vec![(0, 9), (4, 5)]);
        assert!(changes(protocol::TOUCH, 0, 0, 9, 9).is_empty(), "a stamp alone changes no byte");
        assert_eq!(Take::from_answer(0, 5), Take::Taken(5));
        assert_eq!(Take::from_answer(2, 5), Take::Moving(5));
        assert_eq!(Take::from_answer(1, 5), Take::None);
    }

    /// fs-pages-2: an object only ever given read-only is not pinned; the
    /// first writable handle pins it (and says so once), a detached one
    /// never is.
    #[test]
    fn only_writable_objects_are_pinned_fs_pages_2() {
        let mut shared = Shared::new(4096);
        shared.files.push(SharedFile::new(1, "r", 7, 1));
        shared.files.push(SharedFile::new(2, "w", 8, 1));
        assert!(shared.pinned().is_empty(), "nothing writable given yet");
        assert!(!shared.give_writable(0, false), "a read-only handle pins nothing");
        assert!(shared.give_writable(1, true), "the first writable handle");
        assert!(!shared.give_writable(1, true), "said once");
        assert!(!shared.give_writable(1, false), "a read-only one after keeps it pinned");
        assert_eq!(shared.pinned(), vec!["w"]);
        shared.files[1].detached = true;
        assert!(shared.pinned().is_empty(), "detached: written to nothing more");
    }


    /// fs-pages-2: a read-only object's pages are dropped when anything
    /// may have changed; a writable or detached one's are left; a page
    /// the kernel keeps (moving) stays counted.
    #[test]
    fn read_only_pages_dropped_fs_pages_2() {
        let mut shared = Shared::new(PAGE);
        let mut kernel = Kernel::default();
        for (id, path, handle) in [(1, "r", 7), (2, "w", 8), (3, "d", 9)] {
            shared.files.push(SharedFile::new(id, path, handle, 3));
            let index = shared.files.len() - 1;
            for page in 0..2 {
                super::Kernel::supply_page(&mut kernel, handle, page * PAGE, &[1u8; PAGE as usize]);
                shared.files[index].supplied(page);
            }
        }
        shared.give_writable(1, true);
        shared.files[2].detached = true;
        kernel.object(7).moving.insert(1, 1);
        assert_eq!(shared.drop_read_only_pages(&mut kernel), 1, "page 0 of r; page 1 moving");
        assert!(!shared.files[0].is_present(0) && shared.files[0].is_present(1));
        assert_eq!(shared.files[0].resident, 1);
        assert_eq!(shared.files[1].resident, 2, "a writable object's pages stay");
        assert_eq!(shared.files[2].resident, 2, "a detached one's stay");
        assert!(!kernel.object(7).there.contains_key(&0) && kernel.object(8).there.contains_key(&0));
        assert_eq!(shared.drop_read_only_pages(&mut kernel), 0, "nothing more to drop");
    }

    /// fs-pages-2: a read-only object leaves READ_ONLY_RESERVE places.
    #[test]
    fn read_only_objects_leave_places_fs_pages_2() {
        let mut shared = Shared::new(PAGE);
        let last = SHARED_MAX - READ_ONLY_RESERVE - 1;
        for id in 0..last as u64 {
            shared.files.push(SharedFile::new(id + 1, "f", id, 1));
        }
        assert!(shared.room_for_read_only_object() && shared.room_for_object());
        shared.files.push(SharedFile::new(1000, "g", 1000, 1));
        assert!(!shared.room_for_read_only_object(), "the reserve is reached");
        assert!(shared.room_for_object(), "a writable mapping still finds a place");
        shared.files[0].detached = true;
        assert!(shared.room_for_read_only_object(), "a detached one counts only within OBJECTS_MAX");
    }

}
