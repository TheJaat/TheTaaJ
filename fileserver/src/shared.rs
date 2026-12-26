//! Shared mappings of files (J79, j79-shared-1): what the file service
//! keeps so that `mmap(MAP_SHARED)` of a file is the file - one set of
//! pages for every program mapping it, what one writes seen at once by
//! the others, by read() and by a program started from the file, and
//! written to the file.
//!
//! **The object.** For a file mapped shared, the service makes one paged
//! object of the file's pages from its start (MEMORY_PAGED with
//! `abi::pager::SWAP | abi::pager::FILE`) - as long as the file, or the
//! longest mapping asked for, if that is longer - and is its pager. Every
//! program mapping the file is given that object (MAP with
//! `protocol::MAP_SHARE`), writable with `protocol::MAP_SHARE_WRITE` on a
//! channel open for writing, and maps it whole: the mapping is at the
//! offset asked for, inside it. Its pages are asked for as they are first
//! touched (`fill_run`: the file's bytes, zeros past its end), so a
//! mapping of any size costs only the pages touched.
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
//! **Two objects of one file.** A mapping longer than the file's object,
//! made while it lives, gets an object of its own (an object cannot be
//! made longer, nor mapped from an offset). Their dirty pages are taken
//! together; a page dirty in both is merged byte by byte against the
//! file (each object's changes kept, the later one's where both changed
//! a byte); the result goes to the file and into every object's page
//! there - only the bytes that differ from what that page held, so a
//! mapping's write made meanwhile elsewhere in the page stays. An
//! object whose page is on its way out when those bytes come (its STORE
//! being made) gets a guard, as for a write() (below), and the bytes are
//! put into it again once its STORE is read (`redo`): its STORE, made
//! before them, never undoes them.
//!
//! **A STORE older than a write.** The kernel may be making a STORE of a
//! dirty page while a write() is served: the STORE then brings the
//! page's bytes from before the write, and would put them back in the
//! file after it. SUPPLY_WRITE says how many STOREs and DROPs of the page
//! the kernel has sent (K288's count); the service counts those it has
//! read. A write that finds the page not there while the counts differ,
//! or the page moving, notes a guard: the bytes it wrote, and the count
//! up to which messages are older than it. Such a STORE is written to the
//! file except where the guard is.
//!
//! **A STORE is a merge.** A page's bytes and the file's agree when the
//! page is filled, and every change the file gets after - a write(),
//! another object's write-back, a stream - is put into the page in place,
//! or, if the page is on its way out, guarded. So a STORE's base, the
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
//! **Errors.** A dirty page that could not be written is noted on its
//! object and told to the next fsync or msync(MS_SYNC) of the file
//! (STAT with `protocol::STAT_SYNC`), as Linux tells a write-back error.
//!
//! **Room.** The service counts the pages it has placed (the kernel says
//! whether a page was placed) less those sent back or dropped. All the
//! objects together keep within a room of pages (`room_pages`). A FILL
//! that finds the room full makes room first: the oldest pages placed,
//! across every object, are dropped by the service itself
//! (SUPPLY_EVICT) - clean ones at once, dirty ones once written back. A
//! touch is never ended because of what others touched: if nothing can
//! be dropped, the FILL waits (`waiting`) and is answered when room is
//! made.
//!
//! **Which file, by node.** A request finds the objects of its file by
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
    /// The object is gone (or the call refused).
    Gone,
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
}

/// A STORE must be read before going on: of page `page` of file `index`
/// (its channel is read, and the work asked again).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pending {
    pub index: usize,
    pub page: u64,
}

/// Bytes of a page a write() put in the file while a STORE older than it
/// was on its way (the module's "A STORE older than a write").
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Guard {
    page: u64,
    start: usize,
    end: usize,
    /// Messages of the page up to this count are older than the write.
    until: u16,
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
    /// Its pages, from the file's start.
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
    /// zeros, and nothing is written back.
    pub detached: bool,
    /// A dirty page that could not be written to the file, kept for the
    /// next fsync or msync to be told.
    pub error: Option<Status>,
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
            error: None,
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
    pub fn supplied(&mut self, page: u64) {
        if page < self.pages {
            self.given[(page / 64) as usize] |= 1 << (page % 64);
            if !self.is_present(page) {
                self.present[(page / 64) as usize] |= 1 << (page % 64);
                self.resident += 1;
            }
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

    /// A guard on `start..end` of `page`, for messages up to `until`.
    fn guard(&mut self, page: u64, start: usize, end: usize, until: u16) {
        self.guards.push(Guard { page, start, end, until });
    }

    /// The page is there and holds the write: no message sent after
    /// `sent` can be older than it - guards waiting for later ones go.
    fn written_in_place(&mut self, page: u64, sent: u16) {
        self.guards.retain(|guard| guard.page != page || !later(guard.until, sent));
    }

    /// How many guards are kept (for the tests and the service's log).
    pub fn guards(&self) -> usize {
        self.guards.len()
    }

    fn note_error(&mut self, status: Status) {
        self.error.get_or_insert(status);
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
    /// Bytes of the file to put into an object's pages again: (id,
    /// offset, length) - another object's write-back, or a write(), that
    /// found the page moving. Done first at the next write-back of that
    /// object, so no dirty page of it is taken with old bytes there.
    redo: Vec<(u64, u64, u64)>,
}

/// The most files mapped shared at once: each holds a channel and a port
/// binding.
pub const SHARED_MAX: usize = 64;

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
        Shared { files: Vec::new(), page, next: 1, age: VecDeque::new(), waiting: Vec::new(), redo: Vec::new() }
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// A new pager's number; never 0.
    pub fn next_id(&mut self) -> u64 {
        let id = self.next;
        self.next += 1;
        id
    }

    /// The pages all the objects hold now, as far as the service knows.
    pub fn resident(&self) -> u64 {
        self.files.iter().map(|file| file.resident).sum()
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

    /// The file's object for a mapping that ends at `end`: the newest one
    /// of this file long enough, if any.
    pub fn find(&self, store: &mut impl Store, path: &str, end: u64) -> Option<usize> {
        let identity = store.identity(path);
        (0..self.files.len()).rev().find(|&i| {
            let file = &self.files[i];
            file.held && !file.detached && file.pages * self.page >= end && same_file(store, file, path, identity)
        })
    }

    /// The objects of the file at `path` - by its path, or by the store's
    /// identity of it as it is now (a second name given since it was
    /// mapped, or the name it was mapped by gone).
    pub fn of_file(&self, store: &mut impl Store, path: &str) -> Vec<usize> {
        let identity = store.identity(path);
        (0..self.files.len()).filter(|&i| !self.files[i].detached && same_file(store, &self.files[i], path, identity)).collect()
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
            if let Some(at) = file.holds.iter().position(|&(k, _)| k == key) {
                file.holds.swap_remove(at);
                if file.holds.is_empty() {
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

    /// The first write-back error of the file's objects, taken: what an
    /// fsync or msync of it is told.
    pub fn take_error(&mut self, group: &[usize]) -> Option<Status> {
        let mut first = None;
        for &index in group {
            if let Some(status) = self.files[index].error.take() {
                first.get_or_insert(status);
            }
        }
        first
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
        let count = match self.fill_run(store, index, page, ahead.clamp(1, left), buffer) {
            Ok(count) => count,
            Err(_) => return if kernel.lose_page(object, page * self.page) { Filled::Done } else { Filled::Gone },
        };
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
    /// every object, dropped by the service (SUPPLY_EVICT). A dirty one
    /// cannot be: if too few clean ones were, every object's dirty pages
    /// are written back (they are clean then) and the oldest tried once
    /// more. Returns how many were dropped.
    pub fn make_room(&mut self, store: &mut impl Store, kernel: &mut impl Kernel, want: u64) -> u64 {
        let mut dropped = self.drop_oldest(kernel, want);
        if dropped < want {
            // Each file's objects together, as `write_back` wants them.
            let mut groups: Vec<Vec<usize>> = Vec::new();
            for index in 0..self.files.len() {
                if self.files[index].detached || self.files[index].resident == 0 || groups.iter().any(|group| group.contains(&index)) {
                    continue;
                }
                let path = self.files[index].path.clone();
                groups.push(self.of_file(store, &path));
            }
            for group in groups {
                // A page moving is on its way out anyway.
                let _ = self.write_back(store, kernel, &group);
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

    /// `length` bytes at `offset` of the file of object `id` to put into
    /// its pages again before its next write-back takes any (`redo`): a
    /// `written` that gave up on a page that stayed moving.
    pub fn defer(&mut self, id: u64, offset: u64, length: u64) {
        self.redo.push((id, offset, length));
    }

    /// The `redo` of the objects `group`, done (`written` each): Pending
    /// if a page is moving still - what is left stays for the next time.
    fn redo_for(&mut self, store: &mut impl Store, kernel: &mut impl Kernel, group: &[usize]) -> Result<(), Pending> {
        let ids: Vec<u64> = group.iter().map(|&index| self.files[index].id).collect();
        let mut at = 0;
        while at < self.redo.len() {
            let (id, offset, length) = self.redo[at];
            if !ids.contains(&id) {
                at += 1;
                continue;
            }
            if let Some(index) = self.index_of(id) {
                self.written(store, kernel, index, offset, length, 0)?;
            }
            self.redo.remove(at);
        }
        Ok(())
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
        let mut count = 1;
        while count < ahead && first + count < file.pages && !file.is_given(first + count) && (first + count) * page < size {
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
        let guards: Vec<Guard> = file.guards.iter().copied().filter(|g| g.page == page && !later(number, g.until)).collect();
        // The guards this message caught up with go.
        file.guards.retain(|g| g.page != page || later(g.until, number));
        let Some(bytes) = bytes else { return Ok(()) };
        if file.detached {
            return Ok(());
        }
        let size = match store.size(&file.path) {
            Ok(size) => size,
            Err(status) => {
                file.note_error(status);
                return Err(status);
            }
        };
        let within = size.saturating_sub(page * page_size).min(page_size) as usize;
        let mut start = 0;
        // Each run between guards, written where it differs.
        let mut cuts: Vec<(usize, usize)> = guards.iter().map(|g| (g.start, g.end)).collect();
        cuts.sort_unstable();
        for (cut_start, cut_end) in cuts.into_iter().chain(core::iter::once((within, within))) {
            let end = cut_start.min(within);
            if start < end {
                if let Err(status) = write_differing(store, &file.path, page * page_size + start as u64, &bytes[start..end]) {
                    file.note_error(status);
                    return Err(status);
                }
            }
            start = start.max(cut_end);
        }
        Ok(())
    }

    /// The dirty pages of the file's objects `group` (every object of one
    /// file, `of_file`) taken from the kernel and written to the file -
    /// so that what is served next reads what the mappings wrote. Only
    /// dirty pages: a page no mapping wrote is never written. A page
    /// dirty in more than one object is merged (the module's "Two objects
    /// of one file"); what one object wrote goes into the others' pages
    /// there. Pending if a STORE must be read first - a dirty page on its
    /// way out, or a STORE sent and not read yet (the kernel's count
    /// ahead of the service's) - after the pages taken so far are
    /// written; asked again, it goes on from where the kernel's marks
    /// are. A write that fails is noted on the object, for fsync.
    pub fn write_back(&mut self, store: &mut impl Store, kernel: &mut impl Kernel, group: &[usize]) -> Result<(), Pending> {
        let page_size = self.page;
        // Bytes still to put into a page first: until they are, a take of
        // that page would bring old bytes to the merge.
        self.redo_for(store, kernel, group)?;
        let mut taken: Vec<(usize, u64, Vec<u8>)> = Vec::new();
        let mut pending = None;
        'objects: for &index in group {
            let file = &self.files[index];
            let mut from = 0;
            while from < file.pages {
                let mut bytes = alloc::vec![0u8; page_size as usize];
                let (take, sent) = kernel.take_dirty(file.object, from * page_size, &mut bytes);
                match take {
                    Take::Taken(page) if page >= from && page < file.pages => {
                        taken.push((index, page, bytes));
                        from = page + 1;
                        continue;
                    }
                    // A page out of order: a kernel at odds with this
                    // one; nothing more asked of this object.
                    Take::Taken(_) | Take::Gone => {}
                    Take::Moving(page) => {
                        pending = Some(Pending { index, page });
                        break 'objects;
                    }
                    Take::None => {}
                }
                // The scan's end: every STORE sent so far must have been
                // read, or its bytes are not in the file yet.
                if sent != file.sent_read & abi::pager::TAKE_SENT_MASK && take == Take::None {
                    pending = Some(Pending { index, page: from });
                    break 'objects;
                }
                break;
            }
        }
        self.put_back(store, kernel, group, taken);
        match pending {
            Some(pending) => Err(pending),
            None => Ok(()),
        }
    }

    /// `write_back`'s second half: each page taken, merged with the same
    /// page taken from the group's other objects, written to the file
    /// (within it), and put into every object of the group whose page is
    /// there, where it differs from what that page holds.
    fn put_back(&mut self, store: &mut impl Store, kernel: &mut impl Kernel, group: &[usize], mut taken: Vec<(usize, u64, Vec<u8>)>) {
        let page_size = self.page;
        // In page order, each page's takes in the group's order (stable).
        taken.sort_by_key(|&(_, page, _)| page);
        let mut at = 0;
        while at < taken.len() {
            let page = taken[at].1;
            let end = at + taken[at..].iter().take_while(|&&(_, p, _)| p == page).count();
            let file = &self.files[taken[at].0];
            if file.detached {
                at = end;
                continue;
            }
            let path = file.path.clone();
            let size = store.size(&path).unwrap_or(0);
            let within = size.saturating_sub(page * page_size).min(page_size) as usize;
            // The file's bytes now: what every object's clean page holds,
            // and what each dirty one changed from.
            let mut base = alloc::vec![0u8; within];
            let read = read_fully(store, &path, page * page_size, &mut base);
            let mut merged = base.clone();
            for (_, _, bytes) in &taken[at..end] {
                for i in 0..within {
                    if bytes[i] != base[i] {
                        merged[i] = bytes[i];
                    }
                }
            }
            if let Err(status) = read.and_then(|()| write_changed(store, &path, page * page_size, &base, &merged)) {
                for &(index, _, _) in &taken[at..end] {
                    self.files[index].note_error(status);
                }
            }
            // Every object's page there made the merged bytes: a dirty
            // one's own bytes compared, a clean one's the file's.
            for &index in group {
                if page >= self.files[index].pages || self.files[index].detached {
                    continue;
                }
                let was = taken[at..end].iter().find(|&&(i, _, _)| i == index).map_or(&base[..], |(_, _, bytes)| &bytes[..within]);
                let object = self.files[index].object;
                let mut i = 0;
                while i < within {
                    if was[i] == merged[i] {
                        i += 1;
                        continue;
                    }
                    let run = i + (i..within).take_while(|&j| was[j] != merged[j]).count();
                    let offset = page * page_size + i as u64;
                    let (found, sent) = kernel.write(object, offset, &merged[i..run]);
                    let file = &mut self.files[index];
                    match found {
                        Found::Done => file.written_in_place(page, sent),
                        // Not there: its next fill reads the file - but a
                        // STORE of it made before these bytes may still
                        // be on its way, and must not undo them.
                        Found::NotThere => {
                            if sent != file.stores_read(page) {
                                file.guard(page, i, run, sent);
                            }
                        }
                        // On its way out (the second review): its STORE,
                        // made before these bytes, is guarded - and if
                        // the page stays after all, the bytes are put in
                        // again before its next take (`redo`).
                        Found::Moving => {
                            file.guard(page, i, run, sent.wrapping_add(1));
                            let id = file.id;
                            self.redo.push((id, offset, (run - i) as u64));
                        }
                        Found::Gone => {}
                    }
                    i = run;
                }
            }
            at = end;
        }
    }

    /// A request wrote `length` bytes at `offset` of file `index` (or
    /// changed them some other way): those bytes as the file has them
    /// now - zeros past its end - put into its pages there, from page
    /// `from` on, the pages' dirty marks left as they are. A page not
    /// there needs nothing, unless a STORE of it older than this write is
    /// on its way: then a guard. A page moving: a guard too, and Pending -
    /// asked again from that page once the messages that came are read.
    pub fn written(&mut self, store: &mut impl Store, kernel: &mut impl Kernel, index: usize, offset: u64, length: u64, from: u64) -> Result<(), Pending> {
        let page_size = self.page;
        let file = &mut self.files[index];
        if length == 0 || file.detached {
            return Ok(());
        }
        let end = offset.saturating_add(length).min(file.pages * page_size);
        let first = (offset / page_size).max(from);
        let mut bytes = alloc::vec![0u8; page_size as usize];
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
                    Found::Done => file.written_in_place(page, sent),
                    Found::NotThere => {
                        if sent != file.stores_read(page) {
                            file.guard(page, within_start, within_end, sent);
                        }
                    }
                    Found::Moving => {
                        // The STORE being made, if it is sent, is the next.
                        file.guard(page, within_start, within_end, sent.wrapping_add(1));
                        return Err(Pending { index, page });
                    }
                    Found::Gone => return Ok(()),
                }
            }
            page += 1;
        }
        Ok(())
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

/// `bytes` written at `offset` of `path` where the file has other bytes.
fn write_differing(store: &mut impl Store, path: &str, offset: u64, bytes: &[u8]) -> Result<(), Status> {
    let mut was = alloc::vec![0u8; bytes.len()];
    read_fully(store, path, offset, &mut was)?;
    write_changed(store, path, offset, &was, bytes)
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
    }

    /// Every object, by the pager's handle to it.
    #[derive(Default)]
    struct Kernel {
        objects: HashMap<u64, Object>,
        /// Objects gone (their mappings all unmapped).
        gone: HashSet<u64>,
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

    /// A second object of the same file, of `pages` pages (handle 8).
    fn second_object(shared: &mut Shared, pages: u64) -> usize {
        let id = shared.next_id();
        shared.files.push(SharedFile::new(id, "f", 8, pages));
        shared.files.len() - 1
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

    /// A request about the file, as serve.rs goes about it: every object's
    /// dirty pages written back (STOREs read when asked), then `change` -
    /// the request - then the bytes its op changed put into the pages.
    fn request(shared: &mut Shared, kernel: &mut Kernel, store: &mut RamStore, op: u8, number: u64, data: &[u8]) {
        let group = shared.of_file(store, "f");
        for _ in 0..8 {
            match shared.write_back(store, kernel, &group) {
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
            for &index in &group {
                assert_eq!(shared.written(store, kernel, index, offset, length, 0), Ok(()));
            }
        }
    }

    #[test]
    fn two_objects_of_one_file_a_stale_page_never_undoes_the_others_write() {
        // The reviewer's case: A of one page, then a longer mapping, B,
        // its own object. Both have page 0 there.
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        let b = second_object(&mut shared, 2);
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        touch(&mut shared, &mut kernel, &mut store, b, 0);
        kernel.map_write(8, 10, b"B");
        // A read() of the file: B's write is in it, A's stale page is not
        // written over it, and A's page has it now.
        request(&mut shared, &mut kernel, &mut store, crate::protocol::READ, 0, b"");
        assert_eq!(file_of(&mut store, "f")[10], b'B');
        assert_eq!(kernel.map_read(7, 10, 1), b"B", "what one object wrote is in the other");
        request(&mut shared, &mut kernel, &mut store, crate::protocol::READ, 0, b"");
        assert_eq!(file_of(&mut store, "f")[10], b'B', "a second look writes nothing old back");
        // Both write the same page, other bytes: both kept.
        kernel.map_write(7, 20, b"A");
        kernel.map_write(8, 30, b"b");
        request(&mut shared, &mut kernel, &mut store, crate::protocol::STAT, 0, b"");
        let file = file_of(&mut store, "f");
        assert_eq!((file[10], file[20], file[30]), (b'B', b'A', b'b'));
        for handle in [7, 8] {
            assert_eq!(kernel.map_read(handle, 10, 21), file[10..31].to_vec(), "object {handle}");
            assert!(kernel.objects[&handle].dirty.is_empty());
        }
        // The same byte by both: the later object in the file's order.
        kernel.map_write(7, 40, b"1");
        kernel.map_write(8, 40, b"2");
        request(&mut shared, &mut kernel, &mut store, crate::protocol::STAT, 0, b"");
        assert_eq!(file_of(&mut store, "f")[40], b'2');
        assert_eq!(kernel.map_read(7, 40, 1), b"2");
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
        let group = shared.of_file(&mut store, "f");
        assert_eq!(shared.write_back(&mut store, &mut kernel, &group), Ok(()));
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
        assert!(shared.of_file(&mut store, "f").is_empty(), "the new file has no object yet");
        assert_eq!(shared.find(&mut store, "f", PAGE), None, "a mapping of it gets a new one");
        // The old object's pages go to the old file, never to the new.
        let group = shared.of_file(&mut store, "REMOVED/0");
        assert_eq!(shared.write_back(&mut store, &mut kernel, &group), Ok(()));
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
        kernel.map_write(7, 0, b"lost?");
        assert_eq!(shared.write_back(&mut store, &mut kernel, &[0]), Ok(()));
        assert_eq!(shared.take_error(&[0]), Some(Status::DiskError), "msync's MS_SYNC is told");
        assert_eq!(shared.take_error(&[0]), None, "once");
        // A STORE that fails is told too.
        kernel.map_write(7, PAGE, b"s");
        kernel.evict(7, 1);
        drain(&mut shared, &mut kernel, &mut store, 0);
        assert_eq!(shared.take_error(&[0]), Some(Status::DiskError));
        store.fail = false;
        kernel.map_write(7, 0, b"kept!");
        assert_eq!(shared.write_back(&mut store, &mut kernel, &[0]), Ok(()));
        assert_eq!(shared.take_error(&[0]), None);
        assert_eq!(&file_of(&mut store.inner, "f")[..5], b"kept!");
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
        assert_eq!(shared.write_back(&mut store, &mut kernel, &[0]), Err(Pending { index: 0, page: 1 }));
        assert_eq!(&file_of(&mut store, "f")[..4], b"zero", "what was taken is written first");
        drain(&mut shared, &mut kernel, &mut store, 0);
        assert_eq!(shared.write_back(&mut store, &mut kernel, &[0]), Ok(()));
        assert_eq!(&file_of(&mut store, "f")[PAGE as usize..][..4], b"gone");
        touch(&mut shared, &mut kernel, &mut store, 0, 1);
        kernel.map_write(7, PAGE, b"m");
        kernel.object(7).moving.insert(1, 1);
        assert_eq!(shared.write_back(&mut store, &mut kernel, &[0]), Err(Pending { index: 0, page: 1 }), "moving: asked again");
        assert_eq!(shared.write_back(&mut store, &mut kernel, &[0]), Ok(()));
        assert_eq!(file_of(&mut store, "f")[PAGE as usize], b'm');
    }

    #[test]
    fn holders_finding_letting_go_and_the_room() {
        let (mut shared, _kernel, mut store) = mapped(2, b'.');
        assert_eq!(shared.find(&mut store, "f", 2 * PAGE), Some(0));
        assert_eq!(shared.find(&mut store, "f", 2 * PAGE + 1), None, "longer: another object");
        assert_eq!(shared.find(&mut store, "g", PAGE), None);
        shared.hold(0, 5, 50);
        shared.hold(0, 5, 50);
        shared.hold(0, 6, 60);
        assert_eq!(shared.files[0].holds.len(), 2);
        assert!(shared.released(5).is_empty());
        assert_eq!(shared.released(6), vec![0]);
        shared.let_go(0);
        assert_eq!(shared.find(&mut store, "f", PAGE), None, "a new mapping gets a new object");
        assert!(shared.of_file(&mut store, "f").is_empty(), "and nothing more is written through this one");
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
    fn review_cross_object_store_in_flight_undoes_other_objects_write() {
        // The second review's case: O1 and O2 map one file; O1's page 0
        // dirty at byte 20, O2's dirty at byte 30 and on its way out (its
        // STORE being made). O1's byte must stay in the file.
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        let b = second_object(&mut shared, 2);
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        touch(&mut shared, &mut kernel, &mut store, b, 0);
        kernel.map_write(7, 20, b"A");
        kernel.map_write(8, 30, b"b");
        // Its take and the write of O1's byte into it both find it moving.
        kernel.object(8).moving.insert(0, 2);
        let group = shared.of_file(&mut store, "f");
        assert_eq!(shared.write_back(&mut store, &mut kernel, &group), Err(Pending { index: b, page: 0 }));
        assert_eq!(file_of(&mut store, "f")[20], b'A');
        // Its STORE, made before O1's byte, comes.
        kernel.evict(8, 0);
        drain(&mut shared, &mut kernel, &mut store, b);
        let file = file_of(&mut store, "f");
        assert_eq!((file[20], file[30]), (b'A', b'b'), "O2's change written, O1's not undone");
        assert_eq!(shared.write_back(&mut store, &mut kernel, &group), Ok(()));
        touch(&mut shared, &mut kernel, &mut store, b, 0);
        assert_eq!(kernel.map_read(8, 20, 11), file[20..31].to_vec(), "O2 filled again: both");
        assert_eq!(file_of(&mut store, "f")[20], b'A');
    }

    #[test]
    fn another_objects_store_already_sent_never_undoes_a_write_back() {
        // O2's page left already (its STORE sent, not read yet) when O1's
        // write-back puts O1's byte in the file: the STORE, older than
        // that byte, is guarded there.
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        let b = second_object(&mut shared, 2);
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        touch(&mut shared, &mut kernel, &mut store, b, 0);
        kernel.map_write(7, 20, b"A");
        kernel.map_write(8, 30, b"b");
        kernel.evict(8, 0);
        let group = shared.of_file(&mut store, "f");
        assert_eq!(shared.write_back(&mut store, &mut kernel, &group), Err(Pending { index: b, page: 0 }), "its STORE read first");
        drain(&mut shared, &mut kernel, &mut store, b);
        let file = file_of(&mut store, "f");
        assert_eq!((file[20], file[30]), (b'A', b'b'));
        assert_eq!(shared.write_back(&mut store, &mut kernel, &group), Ok(()));
    }

    #[test]
    fn a_page_moving_that_stays_gets_the_other_objects_bytes_before_its_take() {
        // As above, but O2's eviction is given up (its channel full): the
        // page stays, dirty, without O1's byte. It is put in before O2's
        // page is taken, so its old byte never goes back to the file.
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        let b = second_object(&mut shared, 2);
        touch(&mut shared, &mut kernel, &mut store, 0, 0);
        touch(&mut shared, &mut kernel, &mut store, b, 0);
        kernel.map_write(7, 20, b"A");
        kernel.map_write(8, 30, b"b");
        kernel.object(8).moving.insert(0, 2);
        let group = shared.of_file(&mut store, "f");
        assert_eq!(shared.write_back(&mut store, &mut kernel, &group), Err(Pending { index: b, page: 0 }));
        // No STORE came: it stayed.
        assert_eq!(shared.write_back(&mut store, &mut kernel, &group), Ok(()));
        let file = file_of(&mut store, "f");
        assert_eq!((file[20], file[30]), (b'A', b'b'));
        assert_eq!(kernel.map_read(8, 20, 1), b"A");
        assert_eq!(shared.files[b].guards(), 0, "its guard gone once the byte is in");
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
        let group = shared.of_file(&mut store, "b");
        assert_eq!(group, vec![0], "found through b");
        assert_eq!(shared.write_back(&mut store, &mut kernel, &group), Ok(()));
        store.write("b", 10, b"W").unwrap();
        assert_eq!(shared.written(&mut store, &mut kernel, 0, 10, 1, 0), Ok(()));
        assert_eq!(kernel.map_read(7, 0, 11), b"mapped....W");
        // The name it was mapped by removed (set aside by the node table):
        // still found through b.
        shared.hold(0, 1, 5);
        store.make_directory("REMOVED").unwrap();
        store.rename("a", "REMOVED/0").unwrap();
        shared.follow(|_| Located::At(String::from("REMOVED/0")));
        assert_eq!(shared.of_file(&mut store, "b"), vec![0]);
        assert!(shared.of_file(&mut store, "c").is_empty());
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
}
