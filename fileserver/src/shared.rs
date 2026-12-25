//! Shared mappings of files (J79, j79-shared-1): what the file service
//! keeps so that `mmap(MAP_SHARED)` of a file is the file - one set of
//! pages for every program mapping it, what one writes seen at once by
//! the others, by read() and by a program started from the file, and
//! written to the file.
//!
//! **The object.** For a file mapped shared, the service makes one paged
//! object (`abi::pager::SWAP`, MEMORY_PAGED) of the file's pages from its
//! start - as long as the file, or the longest mapping asked for, if
//! that is longer - and is its pager. Every program mapping the file is
//! given that object (MAP with `protocol::MAP_SHARE`), writable with
//! `protocol::MAP_SHARE_WRITE` on a channel open for writing, and maps it
//! whole: the mapping is at the offset asked for, inside it. Its pages
//! are asked for as they are first touched (`fill_run`: the file's
//! bytes, zeros past its end), so a mapping of any size costs only the
//! pages touched. When memory runs low the kernel sends a page to the
//! service before it drops it (STORE): written to the file (`stored`).
//! The pages are counted against the service, within a room of its own
//! (`room_for`).
//!
//! **One set of bytes.** While an object lives, its pages there are the
//! file's newest bytes; the file on the disk may be older. So before the
//! service serves any request about the file - a read, a STAT, a MAP, an
//! fsync (`msync`), a start of a program from it - it writes every page
//! there that differs from the file to the file (`write_back`); and after
//! a request changed the file, it puts the bytes changed into the pages
//! there (`written`, MEMORY_PAGED_ACCESS's write, in place). A page not
//! there needs nothing: its next fill reads the file.
//!
//! **A STORE older than a write.** The kernel may be making a STORE of a
//! page (its bytes copied, the page dropped) while a write() is served: the
//! STORE then brings the page's bytes from before the write, and would
//! put them back in the file after it. MEMORY_PAGED_ACCESS says how many
//! STOREs of the page the kernel has sent (K288's count); the service
//! counts those it has read (`stored`). A write that finds the page not
//! there while the counts differ, or the page moving, notes a guard: the
//! bytes it wrote, and the count up to which STOREs are older than it.
//! Such a STORE is written to the file except where the guard is.
//!
//! **Who holds it.** Each open file a mapping was asked on (its node)
//! holds the object: libc keeps a descriptor of the file for as long as
//! the mapping lives. When the last holder closes - the mapping gone, or
//! the program ended, however it ended - the pages there are written to
//! the file and the service lets go of its handle; the object goes once
//! no mapping is left either.

use alloc::string::String;
use alloc::vec::Vec;

use crate::{Status, Store};

/// What MEMORY_PAGED_ACCESS found (abi::pager::IN_PLACE_*).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Found {
    /// The page is there: read or written.
    Done,
    /// Not there: nothing done.
    NotThere,
    /// On its way out or in: nothing done, ask again.
    Moving,
    /// The object is gone (or the call refused): nothing to do.
    Gone,
}

impl Found {
    /// From MEMORY_PAGED_ACCESS's low byte.
    pub fn from_code(code: u64) -> Found {
        match code {
            0 => Found::Done,
            2 => Found::Moving,
            _ => Found::NotThere,
        }
    }
}

/// The kernel's side of an object, as the service sees it: taaj's
/// memory_paged_read and memory_paged_write in the service, a model in
/// the tests. Each answers what it found and the page's STORE count.
pub trait InPlace {
    fn read(&mut self, object: u64, offset: u64, out: &mut [u8]) -> (Found, u16);
    fn write(&mut self, object: u64, offset: u64, bytes: &[u8]) -> (Found, u16);
}

/// A STORE must be read before going on: of page `page` of file `index`
/// (its channel is drained, and the work asked again from that page).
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
    /// STOREs of the page up to this count are older than the write.
    until: u16,
}

/// A file mapped shared: its object, and what the service knows of it.
pub struct SharedFile {
    /// The pager's number: the key in every FILL and STORE.
    pub id: u64,
    /// The file's path, followed through a rename.
    pub path: String,
    /// The file's identity (Store::identity) when the object was made, if
    /// the store has one: requests through another name of the same file
    /// find it too, and a path that comes to name another file does not.
    pub identity: Option<u64>,
    /// The service's handle for its pager's work (WRITE alone: it does
    /// not keep the object alive) - what MEMORY_PAGED_ACCESS is asked
    /// through.
    pub object: u64,
    /// Its handle that keeps the object (READ, WRITE), while `held`; the
    /// pager's channel. The service's to use; the tests leave them 0.
    pub strong: u64,
    pub channel: u64,
    /// The service holds the object - some node holds it - and gives it
    /// to new mappings. Once let go, the object lives only as long as a
    /// mapping does; a new mapping gets a new object.
    pub held: bool,
    /// Its pages, from the file's start.
    pub pages: u64,
    /// Pages given at least once, a bit each: only those can be there.
    given: Vec<u64>,
    /// STOREs read so far of each page that had one, wrapping.
    stores: Vec<(u64, u16)>,
    guards: Vec<Guard>,
    /// The open files (nodes) that hold it.
    pub holds: Vec<u64>,
    /// The file is gone, or its name another's: pages are filled with
    /// zeros, and nothing is written back.
    pub detached: bool,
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
            stores: Vec::new(),
            guards: Vec::new(),
            holds: Vec::new(),
            detached: false,
        }
    }

    pub fn is_given(&self, page: u64) -> bool {
        page < self.pages && self.given[(page / 64) as usize] & (1 << (page % 64)) != 0
    }

    pub fn mark_given(&mut self, page: u64) {
        if page < self.pages {
            self.given[(page / 64) as usize] |= 1 << (page % 64);
        }
    }

    /// How many pages were given at least once: what was read of the file.
    pub fn given_count(&self) -> u64 {
        self.given.iter().map(|word| u64::from(word.count_ones())).sum()
    }

    fn given_pages(&self) -> impl Iterator<Item = u64> + '_ {
        (0..self.pages).filter(|&page| self.is_given(page))
    }

    /// STOREs of `page` read so far.
    fn stores_read(&self, page: u64) -> u16 {
        self.stores.iter().find(|&&(p, _)| p == page).map_or(0, |&(_, count)| count)
    }

    fn count_store(&mut self, page: u64) -> u16 {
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

    /// A guard on `start..end` of `page`, for STOREs up to `until`.
    fn guard(&mut self, page: u64, start: usize, end: usize, until: u16) {
        self.guards.push(Guard { page, start, end, until });
    }

    /// The page is there and holds the write: no STORE sent after `sent`
    /// can be older than it - guards waiting for later ones go.
    fn written_in_place(&mut self, page: u64, sent: u16) {
        self.guards.retain(|guard| guard.page != page || !later(guard.until, sent));
    }

    /// How many guards are kept (for the tests and the service's log).
    pub fn guards(&self) -> usize {
        self.guards.len()
    }

    /// Whether the file is still the one this object is of: its path
    /// names the same file. Detached for good if not.
    fn still_there(&mut self, store: &mut impl Store) -> bool {
        if !self.detached {
            let now = store.identity(&self.path);
            let there = match self.identity {
                Some(identity) => now == Some(identity),
                None => store.stat(&self.path).is_ok(),
            };
            if !there {
                self.detached = true;
            }
        }
        !self.detached
    }
}

/// Whether count `a` comes after count `b` (wrapping at 2^16).
fn later(a: u16, b: u16) -> bool {
    a != b && a.wrapping_sub(b) < 0x8000
}

/// The shared files, and the room they may take.
pub struct Shared {
    pub files: Vec<SharedFile>,
    /// The page size.
    pub page: u64,
    next: u64,
}

/// The most files mapped shared at once: each holds a channel and a port
/// binding.
pub const SHARED_MAX: usize = 64;

/// Whether a new object of `size` bytes fits (j79-shared-1): the service's
/// shared objects, `total` bytes so far, may take half of what its limit
/// leaves past `headroom` (the room it keeps for its own work: MAP's
/// MAP_HEADROOM), and one object no more than it has free now. A shared
/// object's pages are counted against the service as they are touched,
/// and are not given back until written to the file under pressure - so
/// this bounds what mapped files may hold of it.
pub fn room_for(size: u64, total: u64, limit: u64, used: u64, headroom: u64) -> bool {
    let half = limit.saturating_sub(headroom) / 2;
    let free = limit.saturating_sub(used).saturating_sub(headroom);
    total.checked_add(size).is_some_and(|all| all <= half) && size <= free
}

/// The bytes a request changed in its file, if it says (`written`): a
/// WRITE's or a WRITE_FROM's, from the request and the file's size before
/// and after. None for any other change - the whole file is looked at.
pub fn changed_range(op: u8, number: u64, data: &[u8], before: u64, after: u64) -> Option<(u64, u64)> {
    use crate::protocol;
    let length = match op {
        protocol::WRITE => data.len() as u64,
        protocol::WRITE_FROM => data.get(8..16).and_then(protocol::number)?,
        _ => return None,
    };
    if number == protocol::APPEND {
        // At the end as it was: what the file grew by.
        return Some((before, after.saturating_sub(before)));
    }
    Some((number, length))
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

    /// The bytes all the objects may hold.
    pub fn total(&self) -> u64 {
        self.files.iter().map(|file| file.pages * self.page).sum()
    }

    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.files.iter().position(|file| file.id == id)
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

    /// Node `node` holds file `index`.
    pub fn hold(&mut self, index: usize, node: u64) {
        let holds = &mut self.files[index].holds;
        if !holds.contains(&node) {
            holds.push(node);
        }
    }

    /// Node `node` closed: the files it held that nobody holds now.
    pub fn released(&mut self, node: u64) -> Vec<usize> {
        let mut free = Vec::new();
        for (i, file) in self.files.iter_mut().enumerate() {
            if let Some(at) = file.holds.iter().position(|&n| n == node) {
                file.holds.swap_remove(at);
                if file.holds.is_empty() {
                    free.push(i);
                }
            }
        }
        free
    }

    /// The pages a FILL of page `first` of file `index` answers, read into
    /// `buffer` (whole pages): that one and up to `ahead - 1` after it,
    /// never given yet and in the file. Returns how many. A detached
    /// file's are zeros. The caller supplies each and marks it given.
    pub fn fill_run(&mut self, store: &mut impl Store, index: usize, first: u64, ahead: u64, buffer: &mut Vec<u8>) -> Result<u64, Status> {
        let page = self.page;
        let file = &mut self.files[index];
        if first >= file.pages {
            return Err(Status::BadRequest);
        }
        let there = file.still_there(store);
        let size = if there { store.size(&file.path)? } else { 0 };
        let mut count = 1;
        while count < ahead && first + count < file.pages && !file.is_given(first + count) && (first + count) * page < size {
            count += 1;
        }
        let length = (count * page) as usize;
        buffer.clear();
        buffer.resize(length, 0);
        let want = size.saturating_sub(first * page).min(length as u64) as usize;
        let mut got = 0;
        while got < want {
            match store.read(&file.path, first * page + got as u64, &mut buffer[got..want])? {
                0 => break,
                n => got += n.min(want - got),
            }
        }
        Ok(count)
    }

    /// A STORE of page `page` of file `index`, its bytes `bytes`: the
    /// bytes within the file written to it where they differ from it -
    /// except where a guard says a write() came after this STORE's bytes.
    /// A mapping never makes the file longer: bytes past its end are
    /// dropped, as on Unix.
    pub fn stored(&mut self, store: &mut impl Store, index: usize, page: u64, bytes: &[u8]) -> Result<(), Status> {
        let page_size = self.page;
        let file = &mut self.files[index];
        if page >= file.pages || bytes.len() as u64 != page_size {
            return Err(Status::BadRequest);
        }
        let number = file.count_store(page);
        let guards: Vec<Guard> = file.guards.iter().copied().filter(|g| g.page == page && !later(number, g.until)).collect();
        // The guards this STORE caught up with go.
        file.guards.retain(|g| g.page != page || later(g.until, number));
        if !file.still_there(store) {
            return Ok(());
        }
        let size = store.size(&file.path)?;
        let within = size.saturating_sub(page * page_size).min(page_size) as usize;
        let mut start = 0;
        // Each run between guards, written where it differs.
        let mut cuts: Vec<(usize, usize)> = guards.iter().map(|g| (g.start, g.end)).collect();
        cuts.sort_unstable();
        for (cut_start, cut_end) in cuts.into_iter().chain(core::iter::once((within, within))) {
            let end = cut_start.min(within);
            if start < end {
                write_differing(store, &file.path, page * page_size + start as u64, &bytes[start..end])?;
            }
            start = start.max(cut_end);
        }
        Ok(())
    }

    /// Every page of file `index` there, from page `from` on, written to
    /// the file where it differs: so that what is served next reads what
    /// the mappings wrote. Pending if a STORE must be read first - the
    /// page moving, or a STORE of it sent and not read yet.
    pub fn write_back(&mut self, store: &mut impl Store, kernel: &mut impl InPlace, index: usize, from: u64) -> Result<(), Pending> {
        let page_size = self.page;
        let file = &mut self.files[index];
        if !file.still_there(store) {
            return Ok(());
        }
        let Ok(size) = store.size(&file.path) else { return Ok(()) };
        let mut bytes = alloc::vec![0u8; page_size as usize];
        let pages: Vec<u64> = file.given_pages().filter(|&p| p >= from && p * page_size < size).collect();
        for page in pages {
            let (found, sent) = kernel.read(file.object, page * page_size, &mut bytes);
            match found {
                Found::Done => {
                    let within = size.saturating_sub(page * page_size).min(page_size) as usize;
                    // A failed write leaves the page as it is: written at
                    // the next look, or by its STORE.
                    let _ = write_differing(store, &file.path, page * page_size, &bytes[..within]);
                }
                Found::NotThere if sent == file.stores_read(page) => {}
                Found::Gone => return Ok(()),
                _ => return Err(Pending { index, page }),
            }
        }
        Ok(())
    }

    /// A request wrote `length` bytes at `offset` of file `index` (or
    /// changed it all: offset 0, length its whole object): those bytes as
    /// the file has them now - zeros past its end - put into its pages
    /// there, from page `from` on. A page not there needs nothing, unless
    /// a STORE of it older than this write is on its way: then a guard. A
    /// page moving: a guard too, and Pending - asked again from that page
    /// once the STOREs that came are read.
    pub fn written(&mut self, store: &mut impl Store, kernel: &mut impl InPlace, index: usize, offset: u64, length: u64, from: u64) -> Result<(), Pending> {
        let page_size = self.page;
        let file = &mut self.files[index];
        if length == 0 || !file.still_there(store) {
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
                part.fill(0);
                let mut got = 0;
                while got < part.len() {
                    match store.read(&file.path, start + got as u64, &mut part[got..]) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => got += n.min(part.len() - got),
                    }
                }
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

    /// After a RENAME of `from` to `to`: a file mapped shared that was at
    /// `from` is followed there - if `to` names the same file now.
    pub fn renamed(&mut self, store: &mut impl Store, from: &str, to: &str) {
        let identity = store.identity(to);
        for file in &mut self.files {
            if !file.detached && file.path == from && (file.identity.is_none() || file.identity == identity) {
                file.path = String::from(to);
            }
        }
    }
}

fn same_file(file: &SharedFile, path: &str, identity: Option<u64>) -> bool {
    match (file.identity, identity) {
        (Some(a), Some(b)) => a == b,
        _ => file.path == path,
    }
}

/// `bytes` written at `offset` of `path` where the file has other bytes:
/// from the first byte that differs to the last - nothing if none does,
/// so a page evicted unchanged costs the disk nothing.
fn write_differing(store: &mut impl Store, path: &str, offset: u64, bytes: &[u8]) -> Result<(), Status> {
    let mut now = alloc::vec![0u8; bytes.len()];
    let mut got = 0;
    while got < now.len() {
        match store.read(path, offset + got as u64, &mut now[got..])? {
            0 => break,
            n => got += n.min(now.len() - got),
        }
    }
    let Some(first) = (0..bytes.len()).find(|&i| bytes[i] != now[i]) else { return Ok(()) };
    let last = (0..bytes.len()).rfind(|&i| bytes[i] != now[i]).unwrap_or(first);
    store.write(path, offset + first as u64, &bytes[first..=last]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ram::RamStore;
    use std::collections::HashMap;

    const PAGE: u64 = 4096;

    /// The kernel's side of one object: its pages there, each page's state
    /// and STORE count, and the STOREs sent and not read yet.
    #[derive(Default)]
    struct Kernel {
        there: HashMap<u64, Vec<u8>>,
        moving: HashMap<u64, u32>,
        sent: HashMap<u64, u16>,
        queue: Vec<(u64, Vec<u8>)>,
    }

    impl Kernel {
        /// Page `page` given by the pager (a FILL answered).
        fn supply(&mut self, page: u64, bytes: &[u8]) {
            self.there.insert(page, bytes.to_vec());
        }
        /// A program writes through its mapping.
        fn store_bytes(&mut self, at: u64, bytes: &[u8]) {
            let page = self.there.get_mut(&(at / PAGE)).expect("touched pages are there");
            let within = (at % PAGE) as usize;
            page[within..within + bytes.len()].copy_from_slice(bytes);
        }
        /// Memory runs low: the page's bytes sent in a STORE, the page dropped.
        fn evict(&mut self, page: u64) {
            let bytes = self.there.remove(&page).expect("there");
            *self.sent.entry(page).or_insert(0) += 1;
            self.queue.push((page, bytes));
        }
    }

    impl InPlace for Kernel {
        fn read(&mut self, _object: u64, offset: u64, out: &mut [u8]) -> (Found, u16) {
            let page = offset / PAGE;
            let sent = self.sent.get(&page).copied().unwrap_or(0);
            if let Some(left) = self.moving.get_mut(&page) {
                if *left > 0 {
                    *left -= 1;
                    return (Found::Moving, sent);
                }
            }
            match self.there.get(&page) {
                Some(bytes) => {
                    let within = (offset % PAGE) as usize;
                    out.copy_from_slice(&bytes[within..within + out.len()]);
                    (Found::Done, sent)
                }
                None => (Found::NotThere, sent),
            }
        }
        fn write(&mut self, _object: u64, offset: u64, data: &[u8]) -> (Found, u16) {
            let page = offset / PAGE;
            let sent = self.sent.get(&page).copied().unwrap_or(0);
            if let Some(left) = self.moving.get_mut(&page) {
                if *left > 0 {
                    *left -= 1;
                    return (Found::Moving, sent);
                }
            }
            match self.there.get_mut(&page) {
                Some(bytes) => {
                    let within = (offset % PAGE) as usize;
                    bytes[within..within + data.len()].copy_from_slice(data);
                    (Found::Done, sent)
                }
                None => (Found::NotThere, sent),
            }
        }
    }

    fn file_of(store: &mut RamStore, path: &str) -> Vec<u8> {
        let size = store.size(path).unwrap() as usize;
        let mut out = vec![0u8; size];
        let mut got = 0;
        while got < size {
            got += store.read(path, got as u64, &mut out[got..]).unwrap();
        }
        out
    }

    /// One file of `pages` pages of `fill`, mapped shared: the service's
    /// view, the kernel's, and the store.
    fn mapped(pages: u64, fill: u8) -> (Shared, Kernel, RamStore) {
        let mut store = RamStore::new();
        store.write("f", 0, &vec![fill; (pages * PAGE) as usize]).unwrap();
        let mut shared = Shared::new(PAGE);
        let id = shared.next_id();
        shared.files.push(SharedFile::new(id, "f", store.identity("f"), 7, pages));
        (shared, Kernel::default(), store)
    }

    /// A touch of page `page`: the service's FILL answered into the kernel.
    fn touch(shared: &mut Shared, kernel: &mut Kernel, store: &mut RamStore, page: u64) {
        let mut buffer = Vec::new();
        let count = shared.fill_run(store, 0, page, 1, &mut buffer).unwrap();
        assert_eq!(count, 1);
        kernel.supply(page, &buffer);
        shared.files[0].mark_given(page);
    }

    /// The service reads every STORE that came, in order.
    fn drain(shared: &mut Shared, kernel: &mut Kernel, store: &mut RamStore) {
        for (page, bytes) in core::mem::take(&mut kernel.queue) {
            shared.stored(store, 0, page, &bytes).unwrap();
        }
    }

    #[test]
    fn a_fill_reads_the_file_and_zeros_past_it_and_reads_ahead_only_new_pages() {
        let mut store = RamStore::new();
        store.write("f", 0, &vec![3u8; (PAGE * 2 + 100) as usize]).unwrap();
        let mut shared = Shared::new(PAGE);
        shared.files.push(SharedFile::new(1, "f", None, 7, 8));
        let mut buffer = Vec::new();
        // Pages 0, 1 and 2 are the file's; past it nothing is read ahead.
        assert_eq!(shared.fill_run(&mut store, 0, 0, 16, &mut buffer), Ok(3));
        assert!(buffer[..(2 * PAGE + 100) as usize].iter().all(|&b| b == 3));
        assert!(buffer[(2 * PAGE + 100) as usize..].iter().all(|&b| b == 0), "zeros past the end");
        shared.files[0].mark_given(1);
        assert_eq!(shared.fill_run(&mut store, 0, 0, 16, &mut buffer), Ok(1), "a page given is not read ahead");
        assert_eq!(shared.fill_run(&mut store, 0, 5, 16, &mut buffer), Ok(1), "past the end: the page alone, zeros");
        assert!(buffer.iter().all(|&b| b == 0));
        assert_eq!(shared.fill_run(&mut store, 0, 8, 16, &mut buffer), Err(Status::BadRequest));
    }

    #[test]
    fn what_a_mapping_wrote_reaches_the_file_before_anything_reads_it() {
        let (mut shared, mut kernel, mut store) = mapped(4, b'.');
        touch(&mut shared, &mut kernel, &mut store, 1);
        kernel.store_bytes(PAGE + 10, b"mapped");
        assert_eq!(&file_of(&mut store, "f")[(PAGE + 10) as usize..][..6], b"......", "not yet");
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0, 0), Ok(()));
        assert_eq!(&file_of(&mut store, "f")[(PAGE + 10) as usize..][..6], b"mapped");
        assert_eq!(file_of(&mut store, "f").len() as u64, 4 * PAGE, "never longer");
    }

    #[test]
    fn a_page_written_back_unchanged_writes_nothing() {
        let (mut shared, mut kernel, mut store) = mapped(2, b'x');
        touch(&mut shared, &mut kernel, &mut store, 0);
        let stamp = store.stamp("f").unwrap();
        shared.write_back(&mut store, &mut kernel, 0, 0).unwrap();
        assert_eq!(store.stamp("f").unwrap(), stamp, "the same bytes: no write");
    }

    #[test]
    fn a_write_reaches_every_page_there_and_only_its_bytes() {
        let (mut shared, mut kernel, mut store) = mapped(3, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0);
        touch(&mut shared, &mut kernel, &mut store, 1);
        // A mapping wrote byte 5; then a write() of 10 bytes across the
        // page boundary.
        kernel.store_bytes(5, b"M");
        shared.write_back(&mut store, &mut kernel, 0, 0).unwrap();
        store.write("f", PAGE - 4, b"0123456789").unwrap();
        // The mapping writes again while the write() is served.
        kernel.store_bytes(5, b"N");
        assert_eq!(shared.written(&mut store, &mut kernel, 0, PAGE - 4, 10, 0), Ok(()));
        assert_eq!(&kernel.there[&0][(PAGE - 4) as usize..], b"0123");
        assert_eq!(&kernel.there[&1][..6], b"456789");
        assert_eq!(kernel.there[&0][5], b'N', "the mapping's byte, written meanwhile, kept");
        assert_eq!(kernel.there[&1][6], b'.');
        assert!(!kernel.there.contains_key(&2), "a page not there is left for its fill");
    }

    #[test]
    fn a_store_writes_its_page_within_the_file_and_a_cut_file_reads_zeros() {
        let (mut shared, mut kernel, mut store) = mapped(2, b'.');
        touch(&mut shared, &mut kernel, &mut store, 1);
        kernel.store_bytes(PAGE + 1, b"evicted");
        kernel.evict(1);
        drain(&mut shared, &mut kernel, &mut store);
        assert_eq!(&file_of(&mut store, "f")[(PAGE + 1) as usize..][..7], b"evicted");
        // Cut to half a page past page 0: page 1's bytes past it are dropped.
        store.truncate("f", PAGE + 4).unwrap();
        touch(&mut shared, &mut kernel, &mut store, 1);
        assert_eq!(&kernel.there[&1][..8], b".evi\0\0\0\0", "zeros past the end");
        kernel.store_bytes(PAGE + 100, b"lost");
        kernel.evict(1);
        drain(&mut shared, &mut kernel, &mut store);
        assert_eq!(store.size("f").unwrap(), PAGE + 4, "a mapping never makes the file longer");
    }

    #[test]
    fn truncate_then_the_whole_file_written_puts_zeros_in_pages_there() {
        let (mut shared, mut kernel, mut store) = mapped(2, b'a');
        touch(&mut shared, &mut kernel, &mut store, 0);
        touch(&mut shared, &mut kernel, &mut store, 1);
        store.truncate("f", 10).unwrap();
        shared.written(&mut store, &mut kernel, 0, 0, 2 * PAGE, 0).unwrap();
        assert!(kernel.there[&0][..10].iter().all(|&b| b == b'a'));
        assert!(kernel.there[&0][10..].iter().all(|&b| b == 0));
        assert!(kernel.there[&1].iter().all(|&b| b == 0));
    }

    #[test]
    fn a_store_older_than_a_write_does_not_undo_it() {
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0);
        kernel.store_bytes(100, b"mine");
        // Evicted - its STORE on its way, not read - and then a write()
        // to the same page, elsewhere in it.
        kernel.evict(0);
        store.write("f", 10, b"write").unwrap();
        shared.written(&mut store, &mut kernel, 0, 10, 5, 0).unwrap();
        assert_eq!(shared.files[0].guards(), 1);
        drain(&mut shared, &mut kernel, &mut store);
        let file = file_of(&mut store, "f");
        assert_eq!(&file[10..15], b"write", "the write kept");
        assert_eq!(&file[100..104], b"mine", "the mapping's bytes from the STORE");
        assert_eq!(shared.files[0].guards(), 0, "caught up");
        // A later STORE (the page filled again, written, evicted) is not
        // guarded: what the mapping wrote over the write's bytes wins.
        touch(&mut shared, &mut kernel, &mut store, 0);
        kernel.store_bytes(10, b"later");
        kernel.evict(0);
        drain(&mut shared, &mut kernel, &mut store);
        assert_eq!(&file_of(&mut store, "f")[10..15], b"later");
    }

    #[test]
    fn a_page_moving_is_asked_again_and_its_store_guarded() {
        let (mut shared, mut kernel, mut store) = mapped(2, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0);
        touch(&mut shared, &mut kernel, &mut store, 1);
        kernel.store_bytes(PAGE + 50, b"old");
        // Page 1 is being evicted while the write is served.
        kernel.moving.insert(1, 1);
        store.write("f", PAGE + 40, b"new bytes").unwrap();
        assert_eq!(shared.written(&mut store, &mut kernel, 0, 40, PAGE - 40, 0), Ok(()), "page 0 only");
        assert_eq!(shared.written(&mut store, &mut kernel, 0, PAGE + 40, 9, 0), Err(Pending { index: 0, page: 1 }));
        // The eviction ends: its STORE sent with the old bytes.
        kernel.evict(1);
        drain(&mut shared, &mut kernel, &mut store);
        assert_eq!(shared.written(&mut store, &mut kernel, 0, PAGE + 40, 9, 1), Ok(()));
        let file = file_of(&mut store, "f");
        assert_eq!(&file[(PAGE + 40) as usize..][..9], b"new bytes");
        assert_eq!(shared.files[0].guards(), 0);
    }

    #[test]
    fn a_page_moving_that_stays_drops_its_guard_once_written_in_place() {
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0);
        kernel.moving.insert(0, 1);
        store.write("f", 0, b"w").unwrap();
        assert!(shared.written(&mut store, &mut kernel, 0, 0, 1, 0).is_err());
        assert_eq!(shared.files[0].guards(), 1);
        // No STORE could be sent: the page stays, and the write goes in.
        assert_eq!(shared.written(&mut store, &mut kernel, 0, 0, 1, 0), Ok(()));
        assert_eq!(kernel.there[&0][0], b'w');
        assert_eq!(shared.files[0].guards(), 0, "no STORE can be older now");
        // So a later STORE of what the mapping writes is written whole.
        kernel.store_bytes(0, b"m");
        kernel.evict(0);
        drain(&mut shared, &mut kernel, &mut store);
        assert_eq!(file_of(&mut store, "f")[0], b'm');
    }

    #[test]
    fn write_back_waits_for_a_store_on_its_way() {
        let (mut shared, mut kernel, mut store) = mapped(2, b'.');
        touch(&mut shared, &mut kernel, &mut store, 1);
        kernel.store_bytes(PAGE, b"gone");
        kernel.evict(1);
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0, 0), Err(Pending { index: 0, page: 1 }));
        drain(&mut shared, &mut kernel, &mut store);
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0, 1), Ok(()));
        assert_eq!(&file_of(&mut store, "f")[PAGE as usize..][..4], b"gone");
        kernel.moving.insert(1, 1);
        touch(&mut shared, &mut kernel, &mut store, 1);
        assert!(shared.write_back(&mut store, &mut kernel, 0, 0).is_err(), "moving: asked again");
    }

    #[test]
    fn an_object_let_go_is_not_given_again() {
        let (mut shared, _kernel, _store) = mapped(1, b'.');
        assert_eq!(shared.find("f", None, PAGE), Some(0));
        shared.files[0].held = false;
        assert_eq!(shared.find("f", None, PAGE), None, "a new mapping gets a new object");
        assert_eq!(shared.of_file("f", None), vec![0], "but it is still kept as the file");
    }

    #[test]
    fn holders_and_finding_and_a_rename_followed() {
        let (mut shared, _kernel, mut store) = mapped(2, b'.');
        let identity = store.identity("f");
        assert_eq!(shared.find("f", identity, 2 * PAGE), Some(0));
        assert_eq!(shared.find("f", identity, 2 * PAGE + 1), None, "longer: another object");
        assert_eq!(shared.find("g", None, PAGE), None);
        shared.hold(0, 5);
        shared.hold(0, 5);
        shared.hold(0, 6);
        assert!(shared.released(5).is_empty());
        assert_eq!(shared.released(6), vec![0]);
        store.rename("f", "g").unwrap();
        shared.renamed(&mut store, "f", "g");
        assert_eq!(shared.files[0].path, "g");
        assert_eq!(shared.of_file("g", store.identity("g")), vec![0]);
    }

    #[test]
    fn a_file_removed_is_detached() {
        let (mut shared, mut kernel, mut store) = mapped(1, b'.');
        touch(&mut shared, &mut kernel, &mut store, 0);
        kernel.store_bytes(0, b"x");
        store.remove("f").unwrap();
        assert_eq!(shared.write_back(&mut store, &mut kernel, 0, 0), Ok(()));
        assert!(shared.files[0].detached);
        assert!(shared.find("f", None, PAGE).is_none());
        // Made again under the same name: not this object's file.
        store.write("f", 0, b"new").unwrap();
        kernel.evict(0);
        drain(&mut shared, &mut kernel, &mut store);
        assert_eq!(file_of(&mut store, "f"), b"new");
    }

    #[test]
    fn the_room_and_the_range_a_request_says() {
        const M: u64 = 1 << 20;
        assert!(room_for(64 * M, 0, 1024 * M, 100 * M, 16 * M));
        assert!(!room_for(64 * M, 480 * M, 1024 * M, 100 * M, 16 * M), "half the limit past the headroom");
        assert!(!room_for(64 * M, 0, 1024 * M, 1000 * M, 16 * M), "not what is free");
        assert!(!room_for(u64::MAX, 1, u64::MAX, 0, 0));
        use crate::protocol;
        assert_eq!(changed_range(protocol::WRITE, 100, b"abc", 0, 103), Some((100, 3)));
        assert_eq!(changed_range(protocol::WRITE, protocol::APPEND, b"abc", 50, 53), Some((50, 3)));
        let mut from = [0u8; 16];
        from[8..].copy_from_slice(&7u64.to_le_bytes());
        assert_eq!(changed_range(protocol::WRITE_FROM, 9, &from, 0, 16), Some((9, 7)));
        assert_eq!(changed_range(protocol::TRUNCATE, 0, b"", 9, 0), None);
    }
}
