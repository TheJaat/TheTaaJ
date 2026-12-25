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
//! mapping's write made meanwhile elsewhere in the page stays.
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

/// The kernel's side of an object, as the service sees it: taaj's
/// memory_supply_write and memory_take_dirty in the service, a model in
/// the tests.
pub trait Kernel {
    /// SUPPLY_WRITE: what it found, and the page's count of STOREs and
    /// DROPs sent.
    fn write(&mut self, object: u64, offset: u64, bytes: &[u8]) -> (Found, u16);
    /// SUPPLY_TAKE_DIRTY from offset `from`: what it found (the page's
    /// bytes in `out` if taken), and the object's count of STOREs and
    /// DROPs sent.
    fn take_dirty(&mut self, object: u64, from: u64, out: &mut [u8]) -> (Take, u32);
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
    /// The file's path, followed through its holders' nodes.
    pub path: String,
    /// The file's identity (Store::identity) when the object was made, if
    /// the store has one (a file with more than one name): requests
    /// through another name of the same file find it too.
    pub identity: Option<u64>,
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
    /// Pages there now, as far as the service knows: given, less those
    /// sent back (STORE or DROP). What the room counts.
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
    pub fn new(id: u64, path: &str, identity: Option<u64>, object: u64, pages: u64) -> SharedFile {
        SharedFile {
            id,
            path: String::from(path),
            identity,
            object,
            strong: 0,
            channel: 0,
            held: true,
            pages,
            given: alloc::vec![0; pages.div_ceil(64) as usize],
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

    /// Page `page` given to the kernel (a FILL answered): there now.
    pub fn supplied(&mut self, page: u64) {
        if page < self.pages {
            self.given[(page / 64) as usize] |= 1 << (page % 64);
            self.resident += 1;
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
        self.resident = self.resident.saturating_sub(1);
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
}

/// The most files mapped shared at once: each holds a channel and a port
/// binding.
pub const SHARED_MAX: usize = 64;

/// The pages the shared objects may hold, all together: half of what the
/// service's limit leaves past `headroom` (the room it keeps for its own
/// work: MAP's MAP_HEADROOM). Counted in pages there (`resident`), not
/// in the objects' sizes: a big file mapped and touched here and there
/// costs what it touched.
pub fn room_pages(limit: u64, headroom: u64, page: u64) -> u64 {
    limit.saturating_sub(headroom) / 2 / page.max(1)
}

/// How a FILL is answered (`fill_budget`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Budget {
    /// Up to this many pages (the one asked for and those after it).
    Run(u64),
    /// The page asked for alone would take the service past its own
    /// headroom: it is lost - its toucher ended and told, "a page lost"
    /// - rather than the service left without memory for everyone.
    Lose,
}

/// A FILL's budget: the page asked for and up to `ahead - 1` more, as
/// long as the objects' pages there (`resident`) stay within `room`
/// pages; past the room, the page asked for alone, while the service's
/// memory (`used` of `limit`) keeps `headroom` free after it; past that,
/// Lose.
pub fn fill_budget(resident: u64, room: u64, ahead: u64, used: u64, limit: u64, headroom: u64, page: u64) -> Budget {
    let left = room.saturating_sub(resident);
    if left > 0 {
        return Budget::Run(ahead.clamp(1, left));
    }
    if used.saturating_add(page).saturating_add(headroom) <= limit {
        Budget::Run(1)
    } else {
        Budget::Lose
    }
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
        Shared { files: Vec::new(), page, next: 1 }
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
    pub fn find(&self, path: &str, identity: Option<u64>, end: u64) -> Option<usize> {
        self.files.iter().rposition(|file| file.held && !file.detached && same_file(file, path, identity) && file.pages * self.page >= end)
    }

    /// The objects of the file at `path` (whose identity is `identity`).
    pub fn of_file(&self, path: &str, identity: Option<u64>) -> Vec<usize> {
        (0..self.files.len()).filter(|&i| !self.files[i].detached && same_file(&self.files[i], path, identity)).collect()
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
                    // Not there, or moving: its next fill, or the STORE
                    // on its way, is read with the file's bytes after it.
                    let _ = kernel.write(object, page * page_size + i as u64, &merged[i..run]);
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

fn same_file(file: &SharedFile, path: &str, identity: Option<u64>) -> bool {
    match (file.identity, identity) {
        (Some(a), Some(b)) => a == b,
        _ => file.path == path,
    }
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
    }

    /// Every object, by the pager's handle to it.
    #[derive(Default)]
    struct Kernel {
        objects: HashMap<u64, Object>,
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
        shared.files.push(SharedFile::new(id, "f", store.identity("f"), 7, pages));
        (shared, Kernel::default(), store)
    }

    fn mapped(pages: u64, fill: u8) -> (Shared, Kernel, RamStore) {
        mapped_bytes(&vec![fill; (pages * PAGE) as usize], pages)
    }

    /// A second object of the same file, of `pages` pages (handle 8).
    fn second_object(shared: &mut Shared, pages: u64) -> usize {
        let id = shared.next_id();
        shared.files.push(SharedFile::new(id, "f", None, 8, pages));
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
        let group = shared.of_file("f", None);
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
        let group = shared.of_file("f", None);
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
        assert!(shared.of_file("f", None).is_empty(), "the new file has no object yet");
        assert_eq!(shared.find("f", None, PAGE), None, "a mapping of it gets a new one");
        // The old object's pages go to the old file, never to the new.
        let group = shared.of_file("REMOVED/0", None);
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
        // Found by identity through another name (a hard link's).
        let mut other = Shared::new(PAGE);
        other.files.push(SharedFile::new(1, "a", Some(42), 7, 1));
        assert_eq!(other.of_file("b", Some(42)), vec![0]);
        assert!(other.of_file("a", Some(43)).is_empty());
        assert_eq!(other.of_file("a", None), vec![0], "no number now: by its path");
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
        let (mut shared, _kernel, store) = mapped(2, b'.');
        let identity = { store }.identity("f");
        assert_eq!(shared.find("f", identity, 2 * PAGE), Some(0));
        assert_eq!(shared.find("f", identity, 2 * PAGE + 1), None, "longer: another object");
        assert_eq!(shared.find("g", None, PAGE), None);
        shared.hold(0, 5, 50);
        shared.hold(0, 5, 50);
        shared.hold(0, 6, 60);
        assert_eq!(shared.files[0].holds.len(), 2);
        assert!(shared.released(5).is_empty());
        assert_eq!(shared.released(6), vec![0]);
        shared.let_go(0);
        assert_eq!(shared.find("f", None, PAGE), None, "a new mapping gets a new object");
        assert!(shared.of_file("f", None).is_empty(), "and nothing more is written through this one");
        // The room: pages there, not sizes.
        assert_eq!(room_pages(1 << 30, 16 << 20, PAGE), ((1 << 30) - (16 << 20)) / 2 / PAGE);
        assert_eq!(room_pages(0, 16 << 20, PAGE), 0);
        assert_eq!(fill_budget(0, 100, 16, 0, 1000 * PAGE, 0, PAGE), Budget::Run(16));
        assert_eq!(fill_budget(95, 100, 16, 0, 1000 * PAGE, 0, PAGE), Budget::Run(5), "read ahead within the room");
        assert_eq!(fill_budget(95, 100, 0, 0, 1000 * PAGE, 0, PAGE), Budget::Run(1));
        assert_eq!(fill_budget(100, 100, 16, 10 * PAGE, 20 * PAGE, 9 * PAGE, PAGE), Budget::Run(1), "past the room: the page alone");
        assert_eq!(fill_budget(100, 100, 16, 11 * PAGE, 20 * PAGE, 9 * PAGE, PAGE), Budget::Lose, "never into the service's headroom");
        let mut file = SharedFile::new(1, "f", None, 7, 4);
        file.supplied(0);
        file.supplied(1);
        assert_eq!(file.resident, 2);
        file.count_store(0);
        assert_eq!((file.resident, file.given_count()), (1, 2));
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
