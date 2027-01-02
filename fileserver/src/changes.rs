//! What changed where, for clients that keep answers (J115,
//! `j115-rest-1`): a table the file service writes and its clients read,
//! so that a client can answer a STAT it asked before from what it kept,
//! with no message - as long as nothing that answer depends on changed.
//!
//! A lookup on TheTaaJ is a message to the file service and its answer:
//! 12-15 us under KVM, against Linux's 1.5 from its dentry cache. The
//! service's own part is 2-3 us; the rest is the round trip. Only a
//! lookup that sends nothing can come near Linux's.
//!
//! # The table
//!
//! One memory object the service writes and each client maps read-only
//! (the files protocol's CHANGES): `WORDS` 64-bit words.
//! - `seq`: how many changes there have been. Every change takes the next
//!   number.
//! - `all`: the number of the last change that may have changed anything
//!   (a roll back, a clone, a user's key, the store served afresh).
//! - `own[SLOTS]`: per slot, the number of the last change to a path whose
//!   hash falls in it - and to a path's parent, whose own answer (its
//!   times) a change of a name in it changes.
//! - `under[SLOTS]`: per slot, the number of the last change to a path
//!   that may change what is *under* it: the path made, removed, renamed,
//!   or its mode changed - a name below it may then be found, or not, or
//!   be another. Every change of a path marks both.
//!
//! A path is its names joined by "/", without empty names: "a//b/" is
//! "a/b", the root is "". Its slot is a hash of that: two paths in one
//! slot only make a kept answer be asked again, never kept too long.
//!
//! # The rule
//!
//! A client keeps an answer for path P with a *tag*: a `seq` it read
//! before it sent the request (`seq()`), so the answer is of the files
//! as they were at that number or later. The kept answer is still the
//! answer while `valid(P, tag)`: `all`, `own[P]`, and `under[A]` for P
//! and each of its ancestors A (the root "" too) are all at most the
//! tag. Any change since that could make P's answer differ marked one of
//! them with a higher number: P itself, P's name made or taken (P's own),
//! a name in P (P's own, as its parent), or a directory above it made,
//! removed, renamed, changed (its under).
//!
//! The service marks a change *before* it makes it: a client that sees
//! the mark asks again and is answered after the change (the service
//! answers one request at a time); one that does not see it yet answers
//! from before the change, as an answer that came just before would.
//!
//! An answer that came to a request that changed P (an OPEN that made P)
//! is tagged with `seq` read after it only if that is exactly one more
//! than before (`after == before + 1`): then the only change between was
//! the request's own - which the service makes sure of by marking P
//! first (`Store::mark_ahead`) and not again while serving it.
//!
//! Not kept, by the client's rule: a file with more than one name (a
//! change through another name marks that name only), and any answer but
//! Ok and NotFound (a Link is followed by the client, through paths of
//! their own).
//!
//! Not marked: a read. TaajFS can keep when a file was read
//! (`Volume::keep_access_times`), which a STAT answers; fs never turns
//! it on. A store that did would have to mark the path it reads.
//!
//! While a file is mapped shared (`Store::pin_changes`), what its
//! mappings write reaches the store only when a request names it -
//! which a kept answer never sends: its own number is held past every
//! tag meanwhile (pinned), so nothing about it is answered from what was
//! kept, and it is marked afresh once it is not mapped.
//!
//! # The service's side
//!
//! `Marked` wraps the store a file service serves: every method of
//! `Store` that may change what a path is answered marks it first, and
//! every one that may change anything at all marks `all`. Being the
//! store's wrapper, it sees every change whatever asked for it - a
//! request, a ring's, a stream's output, a shared mapping written back,
//! an admin request, a commit that failed and lost what it held. A new
//! `Marked` (a service started, or a store served afresh after an
//! unlock) marks `all`.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::ptr::NonNull;
use core::sync::atomic::fence;
use core::sync::atomic::{AtomicU64, Ordering};

use crate::{Attribute, Kind, ResealStep, StatAll, Status, Store};

/// Slots in each of `own` and `under`: 32768 (512 KiB in all). A change
/// of an unrelated path falls in a kept answer's slot one time in that
/// many, and only makes it be asked again.
pub const SLOTS: usize = 32768;
const HEADER: usize = 4;
/// The table's 64-bit words.
pub const WORDS: usize = HEADER + 2 * SLOTS;
/// The table's bytes: the memory object's least size.
pub const BYTES: usize = WORDS * 8;
/// "TAAJCHG1": the first word, so a client never reads another object as
/// a table.
const MAGIC: u64 = u64::from_le_bytes(*b"TAAJCHG1");
const W_MAGIC: usize = 0;
const W_SEQ: usize = 1;
const W_ALL: usize = 2;
const OWN: usize = HEADER;
const UNDER: usize = HEADER + SLOTS;

/// FNV-1a, 64 bits.
const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const PRIME: u64 = 0x0000_0100_0000_01b3;

fn step(hash: u64, byte: u8) -> u64 {
    (hash ^ u64::from(byte)).wrapping_mul(PRIME)
}

/// A hash's slot: mixed first (murmur3's finaliser), so paths that
/// differ only in their last byte spread.
fn slot(hash: u64) -> usize {
    let mut h = hash;
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
    h ^= h >> 33;
    h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    h ^= h >> 33;
    (h % SLOTS as u64) as usize
}

/// The hash of each prefix of `path` - the root "" first, then each name
/// added - to `each`; returns the whole path's and its parent's.
fn prefixes(path: &str, mut each: impl FnMut(u64)) -> (u64, u64) {
    let mut hash = OFFSET;
    let mut parent = OFFSET;
    each(hash);
    for (n, name) in path.split('/').filter(|name| !name.is_empty()).enumerate() {
        parent = hash;
        if n > 0 {
            hash = step(hash, b'/');
        }
        for &byte in name.as_bytes() {
            hash = step(hash, byte);
        }
        each(hash);
    }
    (hash, parent)
}

/// The same path, however written: their names alike.
pub fn same_path(a: &str, b: &str) -> bool {
    a.split('/').filter(|name| !name.is_empty()).eq(b.split('/').filter(|name| !name.is_empty()))
}

/// A table, in memory mapped by this process: the service's (writable)
/// or a client's (read-only - then only read).
#[derive(Clone, Copy, Debug)]
pub struct Table {
    words: NonNull<AtomicU64>,
}

// SAFETY: every access is an atomic one, to memory that lives as long as
// the table is used (the callers' promise at `fresh`, `adopt`, `reader`).
unsafe impl Send for Table {}
// SAFETY: as above.
unsafe impl Sync for Table {}

impl Table {
    /// A new table in `at`, made empty: every number 0, `seq` 0. With
    /// `zeroed` the memory is known to be zeros already (a new memory
    /// object) and only the first word is written: its pages are not
    /// touched until a change falls in them.
    ///
    /// # Safety
    /// `at` must point to `WORDS` 8-byte-aligned words, writable, that
    /// stay mapped as long as the table is used, and that only tables
    /// touch.
    pub unsafe fn fresh(at: *mut u64, zeroed: bool) -> Option<Table> {
        let table = Table { words: NonNull::new(at.cast::<AtomicU64>())? };
        if !zeroed {
            for n in 1..WORDS {
                table.word(n).store(0, Ordering::Relaxed);
            }
        }
        table.word(W_MAGIC).store(MAGIC, Ordering::Release);
        Some(table)
    }

    /// The table already in `at` (a service started again takes back the
    /// one its clients map), if it is one. Its numbers go on from where
    /// they are.
    ///
    /// # Safety
    /// As `fresh`.
    pub unsafe fn adopt(at: *mut u64) -> Option<Table> {
        let table = Table { words: NonNull::new(at.cast::<AtomicU64>())? };
        (table.word(W_MAGIC).load(Ordering::Acquire) == MAGIC).then_some(table)
    }

    /// A client's view of the table at `at`, `bytes` long, if it is one.
    ///
    /// # Safety
    /// `at` must point to `bytes` readable bytes, 8-byte aligned, mapped
    /// as long as the table is used.
    pub unsafe fn reader(at: *const u8, bytes: usize) -> Option<Table> {
        if bytes < BYTES || (at as usize) % 8 != 0 {
            return None;
        }
        let table = Table { words: NonNull::new(at.cast_mut().cast::<AtomicU64>())? };
        (table.word(W_MAGIC).load(Ordering::Acquire) == MAGIC).then_some(table)
    }

    fn word(&self, n: usize) -> &AtomicU64 {
        debug_assert!(n < WORDS);
        // SAFETY: inside the `WORDS` the constructors were promised.
        unsafe { &*self.words.as_ptr().add(n) }
    }

    /// How many changes there have been: a kept answer's tag.
    /// `all`: the number of the last change that may have changed
    /// anything.
    pub fn all(&self) -> u64 {
        self.word(W_ALL).load(Ordering::Acquire)
    }

    pub fn seq(&self) -> u64 {
        self.word(W_SEQ).load(Ordering::Acquire)
    }

    /// The next number, taken: `seq` moved to it. (One service writes a
    /// table at a time; taken with one atomic step all the same, so that
    /// two never mark with the same number.)
    fn next(&self) -> u64 {
        self.word(W_SEQ).fetch_add(1, Ordering::AcqRel).wrapping_add(1)
    }

    /// A change of `path` is about to be made: its own, its parent's own
    /// and its under marked with the next number. Returns the number.
    ///
    /// `seq` moves first: a client that reads it then asks, and is
    /// answered after the change (one request at a time); one whose
    /// answer was kept before sees the marks before the change is made
    /// - the fence orders them before every store of the change, a
    /// shared page's bytes among them.
    pub fn mark(&self, path: &str) -> u64 {
        let number = self.next();
        let (own, parent) = prefixes(path, |_| {});
        self.word(OWN + slot(own)).store(number, Ordering::Release);
        self.word(OWN + slot(parent)).store(number, Ordering::Release);
        self.word(UNDER + slot(own)).store(number, Ordering::Release);
        fence(Ordering::SeqCst);
        number
    }

    /// Anything may change: `all` to the next number.
    pub fn mark_all(&self) -> u64 {
        let number = self.next();
        self.word(W_ALL).store(number, Ordering::Release);
        fence(Ordering::SeqCst);
        number
    }

    /// Nothing kept for `path` is the answer until it is marked (a file
    /// mapped shared: `Store::pin_changes`): its own number past every
    /// tag there can be.
    pub fn pin(&self, path: &str) {
        let (own, _) = prefixes(path, |_| {});
        self.word(OWN + slot(own)).store(u64::MAX, Ordering::Release);
        fence(Ordering::SeqCst);
    }

    /// Whether an answer for `path` tagged `tag` is still the answer (the
    /// rule above).
    pub fn valid(&self, path: &str, tag: u64) -> bool {
        // What this thread read before (a shared page's bytes) is read
        // before the marks: a change seen there is seen here.
        fence(Ordering::Acquire);
        if self.word(W_ALL).load(Ordering::Acquire) > tag {
            return false;
        }
        let mut fresh = true;
        let (own, _) = prefixes(path, |hash| {
            fresh = fresh && self.word(UNDER + slot(hash)).load(Ordering::Acquire) <= tag;
        });
        fresh && self.word(OWN + slot(own)).load(Ordering::Acquire) <= tag
    }
}

/// How many answers a client keeps (`Answers`), in sets of `WAYS` by hash.
pub const ANSWERS: usize = 4096;

/// How many answers one set of `Answers` holds (fs-meta-1): a path whose
/// hash meets another's takes the place of the oldest of its set, not of
/// the one answer it met - a directory's worth of files fits.
pub const WAYS: usize = 4;

/// The answers a client keeps to its STATs (the client's side, above):
/// at most `ANSWERS`, in the set of the hash of the path and the STAT's
/// number; a new one takes the place of its own older answer, or an empty
/// one, or the set's oldest (the least tag). Kept: Ok for a directory or
/// a file with one name, and NotFound. Never anything else.
pub struct Answers {
    /// Each answer boxed (fs-meta-1): an empty slot costs a word, so the
    /// table can hold a directory's worth of files - two slots each, a
    /// STAT and a STAT_FOLLOW - for 32 KiB.
    slots: Vec<Option<Box<Answer>>>,
}

struct Answer {
    path: String,
    number: u64,
    tag: u64,
    status: Status,
    payload: Vec<u8>,
}

impl Default for Answers {
    fn default() -> Answers {
        Answers::new()
    }
}

impl Answers {
    pub const fn new() -> Answers {
        Answers { slots: Vec::new() }
    }

    /// The first slot of the set of `path` and `number`'s answer.
    fn set(path: &str, number: u64) -> usize {
        let mut hash = OFFSET ^ number;
        for &byte in path.as_bytes() {
            hash = step(hash, byte);
        }
        (hash % (ANSWERS / WAYS) as u64) as usize * WAYS
    }

    /// The slot that holds `path` and `number`'s answer, if one does.
    fn find(&self, path: &str, number: u64) -> Option<usize> {
        let set = Answers::set(path, number);
        (set..set + WAYS).find(|&at| self.slots.get(at).and_then(|kept| kept.as_ref()).is_some_and(|kept| kept.number == number && kept.path == path))
    }

    /// The answer kept to STAT `number` of `path` (its status and
    /// payload), if `table` says it is still the answer.
    pub fn answer(&self, table: Table, path: &str, number: u64) -> Option<(Status, &[u8])> {
        let kept = self.slots[self.find(path, number)?].as_ref()?;
        table.valid(path, kept.tag).then_some((kept.status, kept.payload.as_slice()))
    }

    /// The answer `status` with `payload` to STAT `number` of `path`,
    /// asked with `tag`: kept if it is one to keep; else whatever was kept
    /// in its slot for that same path and number let go (it is older).
    pub fn keep(&mut self, path: &str, number: u64, tag: u64, status: Status, payload: &[u8]) {
        let keeps = match status {
            Status::Ok if payload.len() < crate::protocol::STAT_SIZE_META => false,
            Status::Ok => match crate::protocol::stat(payload) {
                Some((Kind::Directory, _)) => true,
                Some(_) => crate::protocol::meta(payload).links <= 1,
                None => false,
            },
            Status::NotFound => true,
            _ => false,
        };
        let own = self.find(path, number);
        if !keeps {
            if let Some(own) = own {
                self.slots[own] = None;
            }
            return;
        }
        // Its own older answer: changed in place, nothing allocated (a
        // writer keeps one at every write).
        if let Some(kept) = own.and_then(|own| self.slots[own].as_mut()) {
            kept.tag = tag;
            kept.status = status;
            kept.payload.clear();
            if status == Status::Ok {
                kept.payload.extend_from_slice(payload);
            }
            return;
        }
        if self.slots.is_empty() {
            self.slots.resize_with(ANSWERS, || None);
        }
        let set = Answers::set(path, number);
        let slot = (set..set + WAYS)
            .find(|&at| self.slots[at].is_none())
            .unwrap_or_else(|| (set..set + WAYS).min_by_key(|&at| self.slots[at].as_ref().map_or(0, |kept| kept.tag)).unwrap_or(set));
        let payload = if status == Status::Ok { payload.to_vec() } else { Vec::new() };
        self.slots[slot] = Some(Box::new(Answer { path: String::from(path), number, tag, status, payload }));
    }
}

/// The tag of a WRITE's answer (fs-meta-1: the file's STAT after the
/// write), read `before` it was sent and `after` it came, by a writer
/// whose answer for the file was still valid at `before`: `after` if it is
/// exactly one more - the service's mark of that write alone (a write
/// marks its file once, before it is made) - and else none.
pub fn write_tag(before: u64, after: u64) -> Option<u64> {
    (after == before.wrapping_add(1)).then_some(after)
}

/// The tag of an OPEN's answer, read `before` it was sent and `after` it
/// came: `before` for one that changes nothing; for one that may make or
/// empty its file (`changes`: CREATE or TRUNCATE), `after` - if it is
/// exactly one more, the service's mark of that open alone
/// (`Store::mark_ahead`) - and else none: another change came between.
pub fn open_tag(before: u64, after: u64, changes: bool) -> Option<u64> {
    if !changes {
        Some(before)
    } else {
        (after == before.wrapping_add(1)).then_some(after)
    }
}

/// Whether reads of a file opened as `kind` with `links` names may be
/// answered from its OPEN's answer and the service's shared object of it
/// while `valid(path, tag)` holds (fs-pages-2, the client's
/// `files::File::read_shared`): a plain file with one name - a change
/// through another name marks only that name.
pub fn shares_reads(kind: crate::protocol::Kind, links: u32) -> bool {
    kind == crate::protocol::Kind::File && links <= 1
}

/// The read (counted from 1) from which a descriptor's reads come from
/// the file's shared object (fs-pages-2): one read is answered by the
/// service as before - a file read once costs no MAP.
pub const SHARE_AFTER_READS: u32 = 2;

/// Whether the descriptor's `reads`-th read asks for the shared object.
pub fn maps_at(reads: u32) -> bool {
    reads >= SHARE_AFTER_READS
}

/// How many bytes a read of `wanted` at `offset` gets from a file of
/// `size` bytes: 0 at or past its end.
pub fn share_span(size: u64, offset: u64, wanted: usize) -> usize {
    usize::try_from(size.saturating_sub(offset).min(wanted as u64)).unwrap_or(wanted)
}

// # Closed files kept open (fs-cache-1)
//
// A small file read whole - opened only to read, on a private root, its
// bytes carried by its OPEN's answer (fs-meta-1, open::FIRST) - needs no
// message to be read. Closing it, though, closed its channel, which woke
// the service's CPU (7 us of the program's time), and opening it again
// was a round trip (26 us). So the client keeps such a file's channel
// open when the program closes it - *parks* it - and an open of the same
// path asked the same way takes it back, with no message, while this
// table says nothing about the path changed since the file's OPEN was
// answered (`valid(path, tag)`, the tag its answer was kept with). That
// is the rule a kept STAT answer is used by (above), with the same
// meaning: an OPEN asked now would be answered exactly so. The file's
// own STAT (its kind, size, mode, owner and names), its bytes, and every
// directory above it (made, removed, renamed, its mode changed: their
// under) are what the table watches; a change to any of them, a roll
// back, a user's key, a service started again (`all`) - each makes the
// parked file stale, and it is closed instead. What the file allows was
// fixed by its OPEN: only an open asking the same - to read, nothing
// else - may take it (`reopens_as`), and only through the same private
// root, so the same channel to the service and the same user.
//
// A parked channel is a node the service holds open: a removed file's
// blocks, its place in the open files' table, a wipe of it refused Busy.
// So none is kept for long: the client closes every parked channel
// before the program next waits for anything (any of its threads: a
// request's answer, a message, a lock, a sleep) - the close then shares
// the wake that wait's request makes, if it makes one, and a program at
// rest holds none. At most PARKED_MAX at once; the oldest goes first.

/// The most closed files a client keeps open at once (`Parked`).
pub const PARKED_MAX: usize = 4;

/// Whether an open asked with `flags` (the OPEN's number) may be answered
/// by a parked file, and a file opened so be parked: an open to read and
/// nothing else. NOFOLLOW aside - an open that was answered at a path met
/// no symbolic link as its last name, and while nothing changed there it
/// still meets none - and the flags that say only how it is answered
/// (HERE, FIRST).
pub fn reopens_as(flags: u64) -> bool {
    use crate::protocol::open;
    flags & !(open::HERE | open::FIRST | open::NOFOLLOW) == open::READ
}

/// Whether a file closed by the program may be parked (`Parked`): opened
/// with `flags` as `reopens_as` says, a plain file with one name
/// (`shares_reads`: a change through another name marks that name only),
/// and its bytes all carried by its OPEN's answer (`whole`) - its reads
/// need no message, and a removed one keeps at most FIRST_MAX bytes from
/// being freed until the client lets it go.
pub fn parks(flags: u64, kind: Kind, links: u32, whole: bool) -> bool {
    reopens_as(flags) && whole && shares_reads(kind, links)
}

/// What `Parked::take` found for an open.
#[derive(Debug, PartialEq, Eq)]
pub enum Taken<T> {
    /// A parked file of the path, nothing about it changed since its tag:
    /// the open's answer.
    Fresh(T),
    /// A parked file of the path that is stale: to close (the open is
    /// asked of the service).
    Stale(T),
    /// None of the path.
    Nothing,
}

struct ParkedSlot<T> {
    path: String,
    tag: u64,
    /// When it was parked: the least goes first.
    age: u64,
    item: T,
}

/// The files a client has parked (above), at most PARKED_MAX: each with
/// the path its OPEN was answered at and that answer's tag. Whose they
/// are - which private root - is the item's to say (`take`'s `mine`).
pub struct Parked<T> {
    slots: [Option<ParkedSlot<T>>; PARKED_MAX],
    ages: u64,
}

impl<T> Default for Parked<T> {
    fn default() -> Parked<T> {
        Parked::new()
    }
}

impl<T> Parked<T> {
    pub const fn new() -> Parked<T> {
        Parked { slots: [const { None }; PARKED_MAX], ages: 0 }
    }

    /// How many are parked.
    pub fn len(&self) -> usize {
        self.slots.iter().flatten().count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `item`, the file of `path` answered at `tag`, parked; returns the
    /// one it took the place of (the oldest, all being taken), to close.
    pub fn park(&mut self, path: String, tag: u64, item: T) -> Option<T> {
        self.ages = self.ages.wrapping_add(1);
        let slot = ParkedSlot { path, tag, age: self.ages, item };
        let at = match self.slots.iter().position(Option::is_none) {
            Some(free) => free,
            None => (0..PARKED_MAX).min_by_key(|&at| self.slots[at].as_ref().map_or(0, |slot| slot.age)).unwrap_or(0),
        };
        self.slots[at].replace(slot).map(|old| old.item)
    }

    /// For an open of `path` asked with `flags`: a parked file of the path
    /// that `mine` says is this client's, taken out - Fresh if the open
    /// may be answered by it (`reopens_as`, and `table` says nothing about
    /// the path changed since its tag), Stale if not. The newest first.
    pub fn take(&mut self, table: Table, path: &str, flags: u64, mine: impl Fn(&T) -> bool) -> Taken<T> {
        if !reopens_as(flags) {
            return Taken::Nothing;
        }
        let found = (0..PARKED_MAX)
            .filter(|&at| self.slots[at].as_ref().is_some_and(|slot| same_path(&slot.path, path) && mine(&slot.item)))
            .max_by_key(|&at| self.slots[at].as_ref().map_or(0, |slot| slot.age));
        let Some(slot) = found.and_then(|at| self.slots[at].take()) else { return Taken::Nothing };
        if table.valid(&slot.path, slot.tag) {
            Taken::Fresh(slot.item)
        } else {
            Taken::Stale(slot.item)
        }
    }

    /// Every parked file, each as it is (`each`), nothing taken out and
    /// nothing allocated or freed: for a client about to wait, which
    /// closes their channels in place (and may be inside its allocator).
    pub fn each(&mut self, mut each: impl FnMut(&mut T)) {
        for slot in self.slots.iter_mut().flatten() {
            each(&mut slot.item);
        }
    }

    /// One parked file that `keep` does not keep, taken out.
    pub fn take_unless(&mut self, keep: impl Fn(&T) -> bool) -> Option<T> {
        let at = (0..PARKED_MAX).find(|&at| self.slots[at].as_ref().is_some_and(|slot| !keep(&slot.item)))?;
        self.slots[at].take().map(|slot| slot.item)
    }
}

/// A store whose changes are marked in a table before they are made (the
/// service's side, above). Without a table it is the store as it is.
pub struct Marked<S> {
    inner: S,
    table: Option<Table>,
    /// The table's memory object, for CHANGES to hand out read-only.
    handle: Option<u64>,
    /// `mark_ahead`'s path: marked already, not marked again until it is
    /// let go.
    ahead: Option<String>,
    /// `pin_changes`: the paths whose own numbers are held past every
    /// tag - pinned again after every mark, which may have written over
    /// their slot (another path's hash in it, or theirs).
    pinned: Vec<String>,
    /// The intent log (fs-meta-1, `intent`): each change logged after it
    /// is made, or the window spoiled.
    log: Option<crate::intent::Log>,
    /// The change being made is one the log takes (`intent::Op`): its
    /// mark only says the log is dirty, not spoiled.
    logging: bool,
}

impl<S: Store> Marked<S> {
    /// `inner`, its changes marked in `table` (with its object `handle`):
    /// everything marked now - whatever clients kept was of another store,
    /// or of a service before this one.
    pub fn new(inner: S, table: Option<(Table, u64)>) -> Marked<S> {
        if let Some((table, _)) = table {
            table.mark_all();
        }
        Marked { inner, table: table.map(|(table, _)| table), handle: table.map(|(_, handle)| handle), ahead: None, pinned: Vec::new(), log: None, logging: false }
    }

    /// The intent log changes are logged in from now on (fs-meta-1): only
    /// for a store with commit numbers (TaajFS's).
    pub fn set_log(&mut self, log: Option<crate::intent::Log>) {
        self.log = log.filter(|_| self.inner.committed_generation().is_some());
    }

    /// The disk's commit number now, for the log.
    fn generation(&self) -> u64 {
        self.inner.committed_generation().unwrap_or(0)
    }

    /// The change `op` made: logged.
    fn logged(&mut self, op: crate::intent::Op, path: &str, number: u64, data: &[u8]) {
        let generation = self.generation();
        if let Some(log) = self.log.as_mut() {
            log.append(op, generation, path, number, data);
        }
    }

    /// A change the log does not take: nothing published until the next
    /// commit.
    fn spoil(&mut self) {
        let generation = self.generation();
        if let Some(log) = self.log.as_mut() {
            log.spoil(generation);
        }
    }

    pub fn inner(&self) -> &S {
        &self.inner
    }

    /// The store itself, for what only it does. Whatever it changes
    /// through this is marked by nobody: `changed_all` after, if it may
    /// change what paths are answered.
    pub fn inner_mut(&mut self) -> &mut S {
        self.spoil();
        &mut self.inner
    }

    pub fn into_inner(self) -> S {
        self.inner
    }

    /// Anything may have changed.
    pub fn changed_all(&mut self) {
        self.spoil();
        if let Some(table) = self.table {
            table.mark_all();
        }
    }

    fn mark(&mut self, path: &str) {
        // Before the change: the log said dirty (one it takes) or spoiled.
        if self.logging {
            let generation = self.generation();
            if let Some(log) = self.log.as_mut() {
                log.dirty(generation);
            }
        } else {
            self.spoil();
        }
        let Some(table) = self.table else { return };
        if self.ahead.as_deref().is_some_and(|ahead| same_path(ahead, path)) {
            return;
        }
        table.mark(path);
        for pinned in &self.pinned {
            table.pin(pinned);
        }
    }

    fn mark_all(&mut self) {
        self.changed_all();
    }

    /// `result`, with `all` marked if it failed: a commit that fails loses
    /// what it held - changes already answered. Every changing method's
    /// result goes through it, not only the commit's: TaajFS commits
    /// what is held first inside many of them (`commit_held_first`: a
    /// quota set, a trim or wipe started, the volume grown or shrunk, a
    /// socket made, a wiped file removed, the superblock written), and a
    /// failure there drops changes made to any path. Only with changes
    /// held before it (`holds_changes`, asked before the call): without,
    /// there is nothing a failure could drop but its own change, of the
    /// path it marked. (So a failure for an ordinary reason - a name not
    /// there - while changes are held marks all too: never wrong.)
    fn all_if_failed<T>(&mut self, held: bool, result: Result<T, Status>) -> Result<T, Status> {
        if held && result.is_err() {
            self.mark_all();
        }
        result
    }
}

impl<S: Store> Store for Marked<S> {
    fn list(&mut self, directory: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
        self.inner.list(directory, from, each)
    }
    fn list_identified(&mut self, directory: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64, u64) -> bool) -> Result<(), Status> {
        self.inner.list_identified(directory, from, each)
    }
    fn stat(&mut self, path: &str) -> Result<(Kind, u64), Status> {
        self.inner.stat(path)
    }
    fn read_only(&self) -> bool {
        self.inner.read_only()
    }
    fn exact_names(&self) -> bool {
        self.inner.exact_names()
    }
    fn stamp(&mut self, path: &str) -> Result<u64, Status> {
        self.inner.stamp(path)
    }
    fn time(&mut self, path: &str) -> Result<u64, Status> {
        self.inner.time(path)
    }
    fn touch(&mut self, name: &str) -> Result<(), Status> {
        self.mark(name);
        let held = self.inner.holds_changes();
        let result = self.inner.touch(name);
        self.all_if_failed(held, result)
    }
    fn size(&mut self, path: &str) -> Result<u64, Status> {
        self.inner.size(path)
    }
    fn make_directory(&mut self, path: &str) -> Result<(), Status> {
        self.mark(path);
        let held = self.inner.holds_changes();
        let result = self.inner.make_directory(path);
        self.all_if_failed(held, result)
    }
    fn identity(&mut self, path: &str) -> Option<u64> {
        self.inner.identity(path)
    }
    fn metadata(&mut self, path: &str) -> Result<crate::protocol::FileMeta, Status> {
        self.inner.metadata(path)
    }
    fn stat_all(&mut self, path: &str, follow: bool) -> Result<StatAll, Status> {
        self.inner.stat_all(path, follow)
    }
    // A read: nothing marked, as `read` and `stat_all` mark nothing.
    fn stat_first(&mut self, path: &str, out: &mut [u8]) -> Result<(StatAll, Option<usize>), Status> {
        self.inner.stat_first(path, out)
    }
    fn set_mode(&mut self, path: &str, mode: u16) -> Result<(), Status> {
        self.mark(path);
        let held = self.inner.holds_changes();
        let result = self.inner.set_mode(path, mode);
        self.all_if_failed(held, result)
    }
    fn set_owner(&mut self, path: &str, owner: u32, group: u32) -> Result<(), Status> {
        self.mark(path);
        let held = self.inner.holds_changes();
        let result = self.inner.set_owner(path, owner, group);
        self.all_if_failed(held, result)
    }
    fn set_times(&mut self, path: &str, accessed: Option<u64>, modified: Option<u64>) -> Result<(), Status> {
        self.mark(path);
        let held = self.inner.holds_changes();
        let result = self.inner.set_times(path, accessed, modified);
        self.all_if_failed(held, result)
    }
    fn shares_maps(&self) -> bool {
        self.inner.shares_maps()
    }
    fn holds_files(&self) -> bool {
        self.inner.holds_files()
    }
    fn hold_file(&mut self, path: &str) -> Result<(u64, u64), Status> {
        self.inner.hold_file(path)
    }
    fn read_held(&mut self, id: u64, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        self.inner.read_held(id, offset, out)
    }
    fn release_hold(&mut self, id: u64) {
        self.inner.release_hold(id)
    }
    fn held_version(&self, id: u64) -> Option<alloc::vec::Vec<u8>> {
        self.inner.held_version(id)
    }
    fn hold_again(&mut self, path: &str, version: &[u8]) -> Result<(u64, u64), Status> {
        self.inner.hold_again(path, version)
    }
    fn link(&mut self, from: &str, to: &str) -> Result<(), Status> {
        self.mark(from);
        self.mark(to);
        let held = self.inner.holds_changes();
        let result = self.inner.link(from, to);
        self.all_if_failed(held, result)
    }
    fn symlink(&mut self, path: &str, target: &[u8]) -> Result<(), Status> {
        self.mark(path);
        let held = self.inner.holds_changes();
        let result = self.inner.symlink(path, target);
        self.all_if_failed(held, result)
    }
    fn make_socket(&mut self, path: &str, mode: u16) -> Result<(), Status> {
        self.mark(path);
        let held = self.inner.holds_changes();
        let result = self.inner.make_socket(path, mode);
        self.all_if_failed(held, result)
    }
    fn socket_identity(&mut self, path: &str) -> Result<u64, Status> {
        self.inner.socket_identity(path)
    }
    fn read_link(&mut self, path: &str) -> Result<alloc::vec::Vec<u8>, Status> {
        self.inner.read_link(path)
    }
    fn find_link(&mut self, path: &str, last: bool) -> Option<(usize, alloc::vec::Vec<u8>)> {
        self.inner.find_link(path, last)
    }
    fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        self.inner.read(name, offset, out)
    }
    fn write(&mut self, name: &str, offset: u64, data: &[u8]) -> Result<u64, Status> {
        self.logging = true;
        self.mark(name);
        self.logging = false;
        let held = self.inner.holds_changes();
        let result = self.inner.write(name, offset, data);
        if result.is_ok() {
            self.logged(crate::intent::Op::Write, name, offset, data);
        } else {
            // A change that failed may have left part of itself: not one
            // the log can make again.
            self.spoil();
        }
        self.all_if_failed(held, result)
    }
    fn write_whole(&mut self, name: &str, data: &[u8]) -> Result<u64, Status> {
        self.logging = true;
        self.mark(name);
        self.logging = false;
        let held = self.inner.holds_changes();
        let result = self.inner.write_whole(name, data);
        if result.is_ok() {
            self.logged(crate::intent::Op::WriteWhole, name, 0, data);
        } else {
            // A change that failed may have left part of itself: not one
            // the log can make again.
            self.spoil();
        }
        self.all_if_failed(held, result)
    }
    fn truncate(&mut self, name: &str, length: u64) -> Result<(), Status> {
        self.logging = true;
        self.mark(name);
        self.logging = false;
        let held = self.inner.holds_changes();
        let result = self.inner.truncate(name, length);
        if result.is_ok() {
            self.logged(crate::intent::Op::Truncate, name, length, &[]);
        } else {
            // A change that failed may have left part of itself: not one
            // the log can make again.
            self.spoil();
        }
        self.all_if_failed(held, result)
    }
    fn remove(&mut self, name: &str) -> Result<(), Status> {
        self.logging = true;
        self.mark(name);
        self.logging = false;
        let held = self.inner.holds_changes();
        let result = self.inner.remove(name);
        if result.is_ok() {
            self.logged(crate::intent::Op::Remove, name, 0, &[]);
        } else {
            // A change that failed may have left part of itself: not one
            // the log can make again.
            self.spoil();
        }
        self.all_if_failed(held, result)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
        self.mark(from);
        self.mark(to);
        let held = self.inner.holds_changes();
        let result = self.inner.rename(from, to);
        self.all_if_failed(held, result)
    }
    fn hold(&mut self) {
        self.inner.hold()
    }
    fn commit_held(&mut self) -> Result<(), Status> {
        let result = self.inner.commit_held();
        self.all_if_failed(true, result)
    }
    fn sync(&mut self) -> Result<(), Status> {
        let result = self.inner.sync();
        self.all_if_failed(true, result)
    }
    fn over(&mut self) -> bool {
        self.inner.over()
    }
    fn holds_changes(&self) -> bool {
        self.inner.holds_changes()
    }
    fn streams(&self) -> bool {
        self.inner.streams()
    }
    fn defers_writes(&self) -> bool {
        self.inner.defers_writes()
    }
    fn held_bytes(&self) -> u64 {
        self.inner.held_bytes()
    }
    fn free_for_writes(&self) -> u64 {
        self.inner.free_for_writes()
    }
    fn committed_generation(&self) -> Option<u64> {
        self.inner.committed_generation()
    }
    fn intents(&mut self) -> Option<&mut crate::intent::Log> {
        self.log.as_mut()
    }
    fn set_intents(&mut self, log: Option<crate::intent::Log>) {
        self.set_log(log);
    }
    fn cache_counts(&self) -> Option<(u64, u64)> {
        self.inner.cache_counts()
    }
    fn cache_bytes(&self) -> u64 {
        self.inner.cache_bytes()
    }
    fn cache_limit(&mut self, bytes: Option<u64>) -> u64 {
        self.inner.cache_limit(bytes)
    }
    fn cache_drop(&mut self) -> u64 {
        self.inner.cache_drop()
    }
    fn attributes(&mut self, path: &str) -> Result<alloc::vec::Vec<Attribute>, Status> {
        self.inner.attributes(path)
    }
    fn set_attribute(&mut self, path: &str, attribute: Attribute) -> Result<(), Status> {
        self.mark(path);
        let held = self.inner.holds_changes();
        let result = self.inner.set_attribute(path, attribute);
        self.all_if_failed(held, result)
    }
    fn remove_attribute(&mut self, path: &str, name: &str) -> Result<(), Status> {
        self.mark(path);
        let held = self.inner.holds_changes();
        let result = self.inner.remove_attribute(path, name);
        self.all_if_failed(held, result)
    }
    fn query(&mut self, path: &str, text: &str) -> Result<alloc::vec::Vec<String>, Status> {
        self.inner.query(path, text)
    }
    fn query_file(&mut self, dir: &str, path: &str, text: &str) -> Result<Option<alloc::vec::Vec<(String, bool)>>, Status> {
        self.inner.query_file(dir, path, text)
    }
    fn other_names(&mut self, path: &str) -> Result<alloc::vec::Vec<String>, Status> {
        self.inner.other_names(path)
    }
    fn indexes(&mut self) -> Result<alloc::vec::Vec<(String, u32)>, Status> {
        self.inner.indexes()
    }
    fn make_index(&mut self, name: &str, kind: u32) -> Result<(), Status> {
        let held = self.inner.holds_changes();
        let result = self.inner.make_index(name, kind);
        self.all_if_failed(held, result)
    }
    fn remove_index(&mut self, name: &str) -> Result<(), Status> {
        let held = self.inner.holds_changes();
        let result = self.inner.remove_index(name);
        self.all_if_failed(held, result)
    }
    fn space(&mut self) -> Result<crate::protocol::Space, Status> {
        self.inner.space()
    }
    fn scrub_start(&mut self) -> Result<(), Status> {
        let held = self.inner.holds_changes();
        let result = self.inner.scrub_start();
        self.all_if_failed(held, result)
    }
    // A scrub mends blocks from their copies: the same bytes, nothing a
    // path is answered changes.
    fn scrub_step(&mut self, budget: usize) -> Result<Option<[u64; 4]>, Status> {
        self.inner.scrub_step(budget)
    }
    fn mended_on_reads(&self) -> u64 {
        self.inner.mended_on_reads()
    }
    fn trim_start(&mut self) -> Result<(), Status> {
        let held = self.inner.holds_changes();
        let result = self.inner.trim_start();
        self.all_if_failed(held, result)
    }
    fn trim_step(&mut self, budget: u32) -> Result<Option<u64>, Status> {
        self.inner.trim_step(budget)
    }
    fn wipe_start(&mut self) -> Result<(), Status> {
        let held = self.inner.holds_changes();
        let result = self.inner.wipe_start();
        self.all_if_failed(held, result)
    }
    fn discards_waiting(&self) -> bool {
        self.inner.discards_waiting()
    }
    fn discard_step(&mut self, runs: usize) -> u32 {
        self.inner.discard_step(runs)
    }
    fn owed_wipe(&self) -> bool {
        self.inner.owed_wipe()
    }
    fn owed_wipe_step(&mut self, budget: u32) -> Option<Result<u32, Status>> {
        let step = self.inner.owed_wipe_step(budget);
        if matches!(step, Some(Err(_))) {
            self.mark_all();
        }
        step
    }
    fn remove_wiped(&mut self, name: &str) -> Result<u8, Status> {
        self.mark(name);
        let held = self.inner.holds_changes();
        let result = self.inner.remove_wiped(name);
        self.all_if_failed(held, result)
    }
    fn reseal_owed(&self) -> bool {
        self.inner.reseal_owed()
    }
    // Files sealed again under a new key: their bytes as they were, but
    // marked all the same - a step may rewrite any file.
    fn reseal_step(&mut self) -> Option<ResealStep> {
        let step = self.inner.reseal_step();
        if step.is_some() {
            self.mark_all();
        }
        step
    }
    fn quotas(&mut self, owner: Option<u32>) -> Result<alloc::vec::Vec<(u32, [u64; 4])>, Status> {
        self.inner.quotas(owner)
    }
    fn set_quota(&mut self, owner: u32, blocks: u64, files: u64) -> Result<(), Status> {
        let held = self.inner.holds_changes();
        let result = self.inner.set_quota(owner, blocks, files);
        self.all_if_failed(held, result)
    }
    fn grow(&mut self, blocks: Option<u32>) -> Result<(u32, u32), Status> {
        let held = self.inner.holds_changes();
        let result = self.inner.grow(blocks);
        self.all_if_failed(held, result)
    }
    fn shrink(&mut self, blocks: u32) -> Result<(u32, u32), Status> {
        let held = self.inner.holds_changes();
        let result = self.inner.shrink(blocks);
        self.all_if_failed(held, result)
    }
    fn snapshot_take(&mut self, name: &str) -> Result<(), Status> {
        self.mark_all();
        let held = self.inner.holds_changes();
        let result = self.inner.snapshot_take(name);
        self.all_if_failed(held, result)
    }
    fn snapshot_list(&mut self) -> Result<alloc::vec::Vec<(String, u64)>, Status> {
        self.inner.snapshot_list()
    }
    fn snapshot_delete(&mut self, name: &str) -> Result<(), Status> {
        self.mark_all();
        let held = self.inner.holds_changes();
        let result = self.inner.snapshot_delete(name);
        self.all_if_failed(held, result)
    }
    fn clone_make(&mut self, snapshot: &str, name: &str) -> Result<(), Status> {
        self.mark_all();
        let held = self.inner.holds_changes();
        let result = self.inner.clone_make(snapshot, name);
        self.all_if_failed(held, result)
    }
    fn clone_list(&mut self) -> Result<alloc::vec::Vec<(String, u64)>, Status> {
        self.inner.clone_list()
    }
    fn clone_delete(&mut self, name: &str) -> Result<(), Status> {
        self.mark_all();
        let held = self.inner.holds_changes();
        let result = self.inner.clone_delete(name);
        self.all_if_failed(held, result)
    }
    fn roll_back(&mut self, name: &str, keep: Option<&str>) -> Result<Option<String>, Status> {
        self.mark_all();
        let held = self.inner.holds_changes();
        let result = self.inner.roll_back(name, keep);
        self.all_if_failed(held, result)
    }
    // A user's key given or taken: their files' names readable, or not.
    fn user_key_add(&mut self, user: u16, key: &[u8; 32]) -> Result<(), Status> {
        self.mark_all();
        let held = self.inner.holds_changes();
        let result = self.inner.user_key_add(user, key);
        self.all_if_failed(held, result)
    }
    fn user_key_remove(&mut self, user: u16) -> Result<bool, Status> {
        self.mark_all();
        let held = self.inner.holds_changes();
        let result = self.inner.user_key_remove(user);
        self.all_if_failed(held, result)
    }
    fn user_key_set(&mut self, path: &str, user: u16) -> Result<bool, Status> {
        self.mark_all();
        let held = self.inner.holds_changes();
        let result = self.inner.user_key_set(path, user);
        self.all_if_failed(held, result)
    }
    fn user_key_volume(&mut self) -> Result<[u8; 16], Status> {
        self.inner.user_key_volume()
    }
    fn changes(&self) -> Option<u64> {
        self.handle.filter(|_| self.table.is_some())
    }
    fn all_changed_at(&self) -> u64 {
        self.table.map_or(0, |table| table.all())
    }
    fn pin_changes(&mut self, paths: &[&str]) {
        let Some(table) = self.table else { return };
        if self.pinned.len() == paths.len() && self.pinned.iter().zip(paths).all(|(pinned, path)| pinned == path) {
            return;
        }
        // Those let go marked afresh (their mappings' last writes are in
        // the store by now: written back before the object went).
        let old = core::mem::take(&mut self.pinned);
        self.pinned = paths.iter().map(|path| String::from(*path)).collect();
        for gone in old.iter().filter(|gone| !paths.iter().any(|path| same_path(path, gone))) {
            table.mark(gone);
        }
        for pinned in &self.pinned {
            table.pin(pinned);
        }
    }

    fn mark_ahead(&mut self, path: Option<&str>) {
        match (path, self.table) {
            (Some(path), Some(_)) => {
                self.ahead = None;
                // The open's change itself is logged (a write or truncate).
                self.logging = true;
                self.mark(path);
                self.logging = false;
                self.ahead = Some(String::from(path));
            }
            _ => self.ahead = None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::APPEND;
    use crate::DiskStore;
    use alloc::boxed::Box;
    use alloc::format;
    use alloc::vec;
    use alloc::vec::Vec;
    use taajfs::cache::Cache;
    use taajfs::device::MemDevice;

    /// A table in memory of its own (the memory kept with it).
    fn table() -> (Table, Box<[u64]>) {
        let mut words = vec![0u64; WORDS].into_boxed_slice();
        // SAFETY: WORDS aligned words, kept beside the table.
        let table = unsafe { Table::fresh(words.as_mut_ptr(), false) }.expect("not null");
        (table, words)
    }

    fn disk() -> DiskStore<Cache<MemDevice>> {
        let mut device = MemDevice::new(4096);
        taajfs::volume::format(&mut device, 4096).expect("format");
        DiskStore::mount(Cache::new(device, 512)).expect("mount")
    }

    /// Every request the marks pass on reaches the store as it was asked,
    /// and its answer comes back unchanged (write-batch-1: the three it
    /// added - whether writes are held, how much, the room for them - and
    /// the rest of the store with them): the same calls on a bare store
    /// and on a marked one, on two volumes made alike, answer alike.
    #[test]
    fn the_marks_pass_every_request_and_answer_on_unchanged() {
        let mut bare = disk();
        let mut marked = Marked::new(disk(), None);
        macro_rules! alike {
            ($($call:tt)*) => {{
                let (a, b) = (format!("{:?}", bare.$($call)*), format!("{:?}", marked.$($call)*));
                assert_eq!(a, b, "{}", stringify!($($call)*));
            }};
        }
        alike!(defers_writes());
        alike!(held_bytes());
        alike!(free_for_writes());
        alike!(committed_generation());
        alike!(hold());
        alike!(write_whole("f", b"hello"));
        alike!(held_bytes());
        alike!(holds_changes());
        alike!(make_directory("d"));
        alike!(touch("d/t"));
        alike!(write("f", APPEND, b" world"));
        alike!(truncate("f", 8));
        alike!(size("f"));
        alike!(stat("f"));
        alike!(stamp("f"));
        alike!(time("f"));
        alike!(identity("f").is_some());
        alike!(metadata("f"));
        alike!(stat_all("f", true));
        alike!(set_mode("f", 0o600));
        alike!(set_owner("f", 7, 7));
        alike!(set_times("f", Some(5), Some(6)));
        alike!(link("f", "g"));
        alike!(symlink("s", b"f"));
        alike!(read_link("s"));
        alike!(find_link("s", true));
        alike!(make_socket("sock", 0o600));
        alike!(socket_identity("sock").is_ok());
        alike!(other_names("f"));
        alike!(set_attribute("f", Attribute { name: String::from("user.k"), kind: 1, value: b"v".to_vec() }));
        alike!(attributes("f"));
        alike!(remove_attribute("f", "user.k"));
        alike!(make_index("user.k", 1));
        alike!(indexes());
        alike!(query("", "user.k == \"v\""));
        alike!(query_file("", "f", "user.k == \"v\""));
        alike!(remove_index("user.k"));
        alike!(rename("g", "h"));
        alike!(remove("h"));
        alike!(commit_held());
        alike!(sync());
        alike!(committed_generation());
        alike!(read_only());
        alike!(exact_names());
        alike!(shares_maps());
        alike!(holds_files());
        alike!(space());
        alike!(over());
        alike!(cache_counts().is_some());
        alike!(cache_limit(None) > 0);
        alike!(scrub_start());
        alike!(scrub_step(1 << 20));
        alike!(mended_on_reads());
        alike!(trim_start());
        alike!(trim_step(1 << 20).is_ok());
        alike!(discards_waiting());
        alike!(owed_wipe());
        alike!(reseal_owed());
        alike!(quotas(None));
        alike!(set_quota(7, 100, 10));
        alike!(quotas(Some(7)));
        alike!(snapshot_take("snap"));
        alike!(snapshot_list().map(|list| list.len()));
        alike!(clone_make("snap", "c"));
        alike!(clone_list().map(|list| list.len()));
        alike!(clone_delete("c"));
        alike!(snapshot_delete("snap"));
        let (mut a, mut b) = ([0u8; 16], [0u8; 16]);
        assert_eq!(bare.read("f", 0, &mut a), marked.read("f", 0, &mut b));
        assert_eq!(a, b);
        let (mut a, mut b) = (Vec::new(), Vec::new());
        bare.list("", 0, &mut |name, kind, size| { a.push(format!("{name} {kind:?} {size}")); true }).unwrap();
        marked.list("", 0, &mut |name, kind, size| { b.push(format!("{name} {kind:?} {size}")); true }).unwrap();
        assert_eq!(a, b);
        let (mut a, mut b) = (Vec::new(), Vec::new());
        bare.list_identified("", 0, &mut |name, _, _, _| { a.push(String::from(name)); true }).unwrap();
        marked.list_identified("", 0, &mut |name, _, _, _| { b.push(String::from(name)); true }).unwrap();
        assert_eq!(a, b);
        let (held_a, held_b) = (bare.hold_file("f"), marked.hold_file("f"));
        assert_eq!(held_a.map(|(_, size)| size), held_b.map(|(_, size)| size));
        if let (Ok((ia, _)), Ok((ib, _))) = (held_a, held_b) {
            let (mut a, mut b) = ([0u8; 8], [0u8; 8]);
            assert_eq!(bare.read_held(ia, 0, &mut a), marked.read_held(ib, 0, &mut b));
            assert_eq!(a, b);
            let (va, vb) = (bare.held_version(ia), marked.held_version(ib));
            assert_eq!(va.is_some(), vb.is_some());
            if let (Some(va), Some(vb)) = (va, vb) {
                assert_eq!(bare.hold_again("f", &va).map(|(_, size)| size), marked.hold_again("f", &vb).map(|(_, size)| size));
            }
            bare.release_hold(ia);
            marked.release_hold(ib);
        }
    }

    #[test]
    fn a_change_of_a_path_reaches_it_its_parent_and_what_is_under_it_only() {
        let (t, _words) = table();
        let tag = t.seq();
        for path in ["", "a", "a/b", "a/b/c", "a/b/c/d", "a/x", "q"] {
            assert!(t.valid(path, tag), "{path} before any change");
        }
        t.mark("a/b/c");
        assert!(!t.valid("a/b/c", tag), "itself");
        assert!(!t.valid("a/b/c/d", tag), "under it");
        assert!(!t.valid("a/b", tag), "its parent's own answer (its times)");
        assert!(t.valid("a", tag), "its grandparent");
        assert!(t.valid("", tag), "the root");
        assert!(t.valid("a/x", tag), "a cousin");
        assert!(t.valid("a/b/y", tag), "a sibling");
        assert!(t.valid("q", tag));
        let later = t.seq();
        assert_eq!(later, tag + 1, "one number a change");
        assert!(t.valid("a/b/c", later), "asked again after it: kept again");
    }

    #[test]
    fn a_path_is_its_names_however_written() {
        assert!(same_path("a//b/", "a/b"));
        assert!(same_path("/a/b", "a/b"));
        assert!(same_path("", "/"));
        assert!(!same_path("a/b", "a/bc"));
        assert!(!same_path("ab", "a/b"));
        let (t, _words) = table();
        let tag = t.seq();
        t.mark("/a//b/");
        assert!(!t.valid("a/b", tag));
        assert!(!t.valid("a/b/c", tag));
    }

    #[test]
    fn a_change_of_the_root_reaches_everything() {
        let (t, _words) = table();
        let tag = t.seq();
        t.mark("");
        for path in ["", "a", "a/b", "z/y/x"] {
            assert!(!t.valid(path, tag), "{path}");
        }
    }

    #[test]
    fn all_marked_reaches_everything() {
        let (t, _words) = table();
        let tag = t.seq();
        t.mark_all();
        for path in ["", "a", "a/b", "z/y/x"] {
            assert!(!t.valid(path, tag), "{path}");
            assert!(t.valid(path, t.seq()), "{path} again after");
        }
    }

    #[test]
    fn a_reader_takes_only_a_table() {
        let (t, words) = table();
        t.mark("x");
        let bytes = words.as_ptr().cast::<u8>();
        // SAFETY: the table's memory, BYTES long, kept.
        let read = unsafe { Table::reader(bytes, BYTES) }.expect("a table");
        assert_eq!(read.seq(), t.seq());
        // SAFETY: as above (shorter: refused before reading).
        assert!(unsafe { Table::reader(bytes, BYTES - 8) }.is_none(), "too short");
        let mut other = vec![0u64; WORDS];
        // SAFETY: WORDS words, kept.
        assert!(unsafe { Table::reader(other.as_mut_ptr().cast::<u8>(), BYTES) }.is_none(), "no magic");
        // SAFETY: as above.
        assert!(unsafe { Table::adopt(other.as_mut_ptr()) }.is_none(), "nothing to adopt");
        let mut again = words.clone();
        // SAFETY: as above.
        let adopted = unsafe { Table::adopt(again.as_mut_ptr()) }.expect("adopted");
        assert_eq!(adopted.seq(), t.seq(), "numbers go on where they were");
    }

    #[test]
    fn a_new_marked_store_marks_everything() {
        let (t, _words) = table();
        let tag = t.seq();
        let _store = Marked::new(disk(), Some((t, 7)));
        assert!(!t.valid("a", tag));
        let store = Marked::new(disk(), None);
        assert_eq!(store.changes(), None, "no table, none handed out");
        let store = Marked::new(disk(), Some((t, 7)));
        assert_eq!(store.changes(), Some(7));
    }

    #[test]
    fn every_change_through_the_store_is_marked_before_it_is_seen() {
        let (t, _words) = table();
        let mut s = Marked::new(disk(), Some((t, 1)));
        s.make_directory("d").unwrap();
        s.write("d/f", APPEND, b"one").unwrap();
        s.commit_held().unwrap();
        type Change = fn(&mut Marked<DiskStore<Cache<MemDevice>>>) -> Result<(), Status>;
        let changes: [(&str, Change); 9] = [
            ("write", |s| s.write("d/f", 0, b"two!").map(|_| ())),
            ("truncate", |s| s.truncate("d/f", 1)),
            ("touch", |s| s.touch("d/f")),
            ("chmod", |s| s.set_mode("d/f", 0o600)),
            ("chown", |s| s.set_owner("d/f", 5, 6)),
            ("utimes", |s| s.set_times("d/f", Some(1), Some(2))),
            ("write whole", |s| s.write_whole("d/f", b"whole").map(|_| ())),
            ("rename away", |s| s.rename("d/f", "d/g")),
            ("remove", |s| s.remove("d/f")),
        ];
        for (what, change) in changes {
            let _ = s.write("d/f", APPEND, b"");
            let tag = t.seq();
            change(&mut s).unwrap_or_else(|e| panic!("{what}: {e:?}"));
            assert!(!t.valid("d/f", tag), "{what}: the file's kept answer");
            assert!(!t.valid("d", tag), "{what}: its directory's");
            assert!(t.valid("e", tag), "{what}: another name's stays");
        }
        let tag = t.seq();
        s.rename("d", "e").unwrap();
        assert!(!t.valid("d/g", tag) && !t.valid("e/g", tag), "a directory renamed: both sides, and under them");
        let tag = t.seq();
        s.symlink("ln", b"e").unwrap();
        assert!(!t.valid("ln", tag) && !t.valid("ln/g", tag), "a link made: what is under its name is another now");
    }

    #[test]
    fn a_failed_commit_marks_everything() {
        // A store whose commit fails: the changes it held are lost, and
        // answers to them kept by clients with them.
        struct Failing(DiskStore<Cache<MemDevice>>);
        impl Store for Failing {
            fn list(&mut self, d: &str, f: usize, e: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
                self.0.list(d, f, e)
            }
            fn stat(&mut self, p: &str) -> Result<(Kind, u64), Status> {
                self.0.stat(p)
            }
            fn stamp(&mut self, p: &str) -> Result<u64, Status> {
                self.0.stamp(p)
            }
            fn touch(&mut self, n: &str) -> Result<(), Status> {
                self.0.touch(n)
            }
            fn make_directory(&mut self, p: &str) -> Result<(), Status> {
                self.0.make_directory(p)
            }
            fn read(&mut self, n: &str, o: u64, out: &mut [u8]) -> Result<usize, Status> {
                self.0.read(n, o, out)
            }
            fn write(&mut self, n: &str, o: u64, d: &[u8]) -> Result<u64, Status> {
                self.0.write(n, o, d)
            }
            fn truncate(&mut self, n: &str, l: u64) -> Result<(), Status> {
                self.0.truncate(n, l)
            }
            fn remove(&mut self, n: &str) -> Result<(), Status> {
                self.0.remove(n)
            }
            fn rename(&mut self, f: &str, t: &str) -> Result<(), Status> {
                self.0.rename(f, t)
            }
            fn commit_held(&mut self) -> Result<(), Status> {
                Err(Status::Full)
            }
            fn sync(&mut self) -> Result<(), Status> {
                Err(Status::Full)
            }
            // TaajFS commits what is held first inside these (its
            // `commit_held_first`): failing there, they lose it too.
            fn set_quota(&mut self, _owner: u32, _blocks: u64, _files: u64) -> Result<(), Status> {
                Err(Status::Full)
            }
            fn make_socket(&mut self, _path: &str, _mode: u16) -> Result<(), Status> {
                Err(Status::Full)
            }
            fn trim_start(&mut self) -> Result<(), Status> {
                Err(Status::Full)
            }
            fn grow(&mut self, _blocks: Option<u32>) -> Result<(u32, u32), Status> {
                Err(Status::Full)
            }
            fn remove_wiped(&mut self, _name: &str) -> Result<u8, Status> {
                Err(Status::Full)
            }
            fn owed_wipe_step(&mut self, _budget: u32) -> Option<Result<u32, Status>> {
                Some(Err(Status::Full))
            }
        }
        let (t, _words) = table();
        let mut s = Marked::new(Failing(disk()), Some((t, 1)));
        let tag = t.seq();
        assert!(s.commit_held().is_err());
        assert!(!t.valid("anything", tag), "commit");
        let tag = t.seq();
        assert!(s.sync().is_err());
        assert!(!t.valid("anything", tag), "sync");
        type Change = fn(&mut Marked<Failing>) -> bool;
        let others: [(&str, Change); 5] = [
            ("a quota set", |s| s.set_quota(1, 2, 3).is_err()),
            ("a socket made", |s| s.make_socket("d/sock", 0o600).is_err()),
            ("a trim started", |s| s.trim_start().is_err()),
            ("the volume grown", |s| s.grow(None).is_err()),
            ("a wiped file removed", |s| s.remove_wiped("d/w").is_err()),
        ];
        for (what, change) in others {
            let tag = t.seq();
            assert!(change(&mut s), "{what}");
            assert!(!t.valid("other/path", tag), "{what} failed: held changes to any path lost");
        }
        let tag = t.seq();
        assert!(matches!(s.owed_wipe_step(1), Some(Err(_))));
        assert!(!t.valid("other/path", tag), "an owed wipe's step failed");
    }

    #[test]
    fn a_change_marked_ahead_is_one_number_and_marked_again_after() {
        let (t, _words) = table();
        let mut s = Marked::new(disk(), Some((t, 1)));
        s.make_directory("d").unwrap();
        let before = t.seq();
        s.mark_ahead(Some("d/new"));
        s.write("d/new", APPEND, &[]).unwrap();
        s.truncate("//d/new", 0).unwrap();
        s.mark_ahead(None);
        let after = t.seq();
        assert_eq!(after, before + 1, "the OPEN's one change");
        assert!(t.valid("d/new", after), "kept with its own number: the answer after the change");
        assert!(!t.valid("d/new", before));
        // Another path changed while one is marked ahead: a number of its own.
        s.mark_ahead(Some("d/a"));
        s.write("d/other", APPEND, &[]).unwrap();
        s.mark_ahead(None);
        assert_eq!(t.seq(), after + 2, "not the client's alone: it keeps nothing");
        // Let go: the next change of it is marked.
        let tag = t.seq();
        s.write("d/new", 0, b"x").unwrap();
        assert!(!t.valid("d/new", tag));
    }

    #[test]
    fn while_a_file_is_mapped_shared_nothing_kept_of_it_is_the_answer() {
        let (t, _words) = table();
        let mut s = Marked::new(disk(), Some((t, 1)));
        s.make_directory("d").unwrap();
        let tag = t.seq();
        assert!(t.valid("d/f", tag));
        s.pin_changes(&["d/f"]);
        assert!(!t.valid("d/f", tag));
        assert!(!t.valid("d/f", t.seq()), "not even one asked now: the mappings may write it unseen");
        assert!(t.valid("d/g", t.seq()) && t.valid("d", t.seq()), "only it");
        // Marks of it, of others in its slot or anywhere: still pinned.
        s.write("d/f", APPEND, b"").unwrap();
        assert!(!t.valid("d/f", t.seq()), "marked: still pinned");
        s.mark_ahead(Some("d/f"));
        s.mark_ahead(None);
        assert!(!t.valid("d/f", t.seq()), "marked ahead: still pinned");
        for n in 0..2000 {
            s.write(&format!("d/x{n}"), APPEND, b"").unwrap();
        }
        assert!(!t.valid("d/f", t.seq()), "after many others' marks: still pinned");
        // Renamed while mapped: the service pins the new path.
        s.rename("d/f", "d/h").unwrap();
        s.pin_changes(&["d/h"]);
        assert!(!t.valid("d/h", t.seq()));
        let before = t.seq();
        s.pin_changes(&[]);
        let after = t.seq();
        assert!(!t.valid("d/h", before), "kept while pinned: never again");
        assert!(t.valid("d/h", after), "asked after: kept again");
    }

    /// A STAT payload: `kind`, `links` names.
    fn stat_payload(kind: Kind, links: u32) -> Vec<u8> {
        let mut out = vec![0u8; crate::protocol::STAT_SIZE];
        out[8] = kind as u8;
        let meta = crate::protocol::FileMeta { owner: 0, group: 0, mode: 0o644, changed: 0, accessed: 0, links };
        meta.write(&mut out[25..crate::protocol::STAT_SIZE_META]);
        out
    }

    #[test]
    fn a_client_keeps_what_it_may_and_answers_only_while_valid() {
        let (t, _words) = table();
        let mut kept = Answers::new();
        assert!(kept.answer(t, "a", 0).is_none(), "nothing kept yet");
        let tag = t.seq();
        let file = stat_payload(Kind::File, 1);
        kept.keep("d/a", 0, tag, Status::Ok, &file);
        assert_eq!(kept.answer(t, "d/a", 0), Some((Status::Ok, file.as_slice())));
        assert!(kept.answer(t, "d/a", 1).is_none(), "another STAT's number: another answer");
        assert!(kept.answer(t, "d/b", 0).is_none(), "another path");
        t.mark("d/a");
        assert!(kept.answer(t, "d/a", 0).is_none(), "changed since");
        // NotFound kept, with no payload.
        let tag = t.seq();
        kept.keep("d/gone", 0, tag, Status::NotFound, &file);
        assert_eq!(kept.answer(t, "d/gone", 0), Some((Status::NotFound, &[][..])));
        // A directory kept whatever its links; a file with two names not.
        kept.keep("d", 0, tag, Status::Ok, &stat_payload(Kind::Directory, 5));
        assert!(kept.answer(t, "d", 0).is_some());
        kept.keep("d/two", 0, tag, Status::Ok, &stat_payload(Kind::File, 2));
        assert!(kept.answer(t, "d/two", 0).is_none(), "a change through its other name marks that name only");
        // Link, and any other refusal, never kept; and one asked again
        // that is not to keep lets the older answer go.
        kept.keep("d/l", 1, tag, Status::Link, b"target");
        assert!(kept.answer(t, "d/l", 1).is_none());
        kept.keep("d/c", 0, tag, Status::Ok, &file);
        kept.keep("d/c", 0, tag, Status::Ok, &stat_payload(Kind::File, 2));
        assert!(kept.answer(t, "d/c", 0).is_none(), "the later answer said two names: the older one let go");
        kept.keep("d/e", 0, tag, Status::Ok, &file);
        kept.keep("d/e", 0, tag, Status::DiskError, &[]);
        assert!(kept.answer(t, "d/e", 0).is_none(), "a later refusal lets it go");
        kept.keep("d/bad", 0, tag, Status::Ok, &[1, 2]);
        assert!(kept.answer(t, "d/bad", 0).is_none(), "a payload that is no STAT's");
    }

    #[test]
    fn a_client_keeps_at_most_its_slots() {
        let (t, _words) = table();
        let mut kept = Answers::new();
        let tag = t.seq();
        let file = stat_payload(Kind::File, 1);
        for n in 0..ANSWERS * 4 {
            kept.keep(&format!("f{n}"), 0, tag, Status::Ok, &file);
        }
        let answered = (0..ANSWERS * 4).filter(|n| kept.answer(t, &format!("f{n}"), 0).is_some()).count();
        assert!(answered <= ANSWERS && answered > ANSWERS / 2, "{answered}");
    }

    /// fs-meta-1: a directory's worth of files - both numbers each - is
    /// kept nearly whole (sets of `WAYS`, not one answer a slot), and a
    /// full set lets go of its oldest answer, not a newer one.
    #[test]
    fn a_full_set_lets_go_of_its_oldest_answer() {
        let (t, _words) = table();
        let mut kept = Answers::new();
        let file = stat_payload(Kind::File, 1);
        for n in 0..500 {
            for number in [0, crate::protocol::STAT_FOLLOW] {
                kept.keep(&format!("tb-small/f{n:04}"), number, t.seq(), Status::Ok, &file);
            }
        }
        let answered = (0..500).filter(|n| kept.answer(t, &format!("tb-small/f{n:04}"), crate::protocol::STAT_FOLLOW).is_some()).count();
        assert!(answered >= 495, "{answered} of 500");
        // Five answers in one set: the first (the least tag) goes.
        let mut kept = Answers::new();
        let set = Answers::set("p0", 0);
        let mut same = (0..).map(|n| format!("p{n}")).filter(|path| Answers::set(path, 0) == set);
        let paths: Vec<String> = (0..WAYS + 1).map(|_| same.next().expect("paths")).collect();
        for (tag, path) in paths.iter().enumerate() {
            kept.keep(path, 0, tag as u64 + 1, Status::Ok, &file);
        }
        assert!(kept.answer(t, &paths[0], 0).is_none(), "the oldest went");
        assert!(paths[1..].iter().all(|path| kept.answer(t, path, 0).is_some()), "the newer stay");
        // Kept again: its own place, nothing else lost.
        kept.keep(&paths[1], 0, 9, Status::Ok, &file);
        assert!(paths[1..].iter().all(|path| kept.answer(t, path, 0).is_some()));
        // One not to keep lets go of its own only.
        kept.keep(&paths[2], 0, 10, Status::Ok, &[]);
        assert!(kept.answer(t, &paths[2], 0).is_none() && kept.answer(t, &paths[3], 0).is_some());
    }

    #[test]
    fn an_open_is_tagged_as_its_changes_allow() {
        assert_eq!(open_tag(7, 9, false), Some(7), "an open that changes nothing: the count before it");
        assert_eq!(open_tag(7, 8, true), Some(8), "one change between, its own (marked ahead): the count after");
        assert_eq!(open_tag(7, 9, true), None, "another change came between: nothing kept");
        assert_eq!(open_tag(7, 7, true), None, "none: not the service that marks ahead");
        assert_eq!(open_tag(u64::MAX, 0, true), Some(0), "the count wrapping");
    }

    /// A small xorshift, so the model test runs the same way each time.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn pick<'a>(&mut self, of: &[&'a str]) -> &'a str {
            of[(self.next() % of.len() as u64) as usize]
        }
    }

    /// The property itself, against the real store: a client that keeps
    /// every answer it gets, tagged as the rule says, and answers from
    /// what it kept whenever `valid` says it may - over thousands of
    /// random changes (made, written, emptied, removed, renamed - files
    /// and directories, symbolic and hard links made, modes changed) - always
    /// answers what the store answers then. The answers of its writes are
    /// kept too, as `write_tag` says (fs-meta-1).
    #[test]
    fn a_kept_answer_that_is_valid_is_always_the_answer() {
        const NAMES: [&str; 18] = [
            "a", "b", "a/x", "a/y", "b/x", "a/x/1", "a/x/2", "a/y/1", "b/x/1", "c", "a/l", "a/l/1", "b/x/2", "a/x/1/deep", "c/x", "d", "d/e", "d/e/f",
        ];
        for seed in [1u64, 7, 99, 2026] {
            let (t, _words) = table();
            let mut s = Marked::new(disk(), Some((t, 1)));
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(1));
            let mut kept: Vec<(String, u64, Result<StatAll, Status>)> = Vec::new();
            let (mut hits, mut checked, mut writes_kept) = (0u32, 0u32, 0u32);
            for round in 0..4000 {
                let path = rng.pick(&NAMES);
                let other = rng.pick(&NAMES);
                match rng.next() % 34 {
                    0 => drop(s.make_directory(path)),
                    // A write, and its answer - the STAT after it, as the
                    // service answers WRITE - kept as a writer keeps it
                    // (fs-meta-1, `write_tag`).
                    1 | 2 => {
                        let before = t.seq();
                        let data = if rng.next() % 2 == 0 { Vec::new() } else { vec![1u8; (rng.next() % 9000) as usize] };
                        let written = s.write(path, if data.is_empty() { APPEND } else { 0 }, &data);
                        // The answer, made before the next request.
                        let answer = s.stat_all(path, false);
                        // Another client's change, sometimes, between the
                        // answer and the writer's reading of the count.
                        if rng.next() % 4 == 0 {
                            let _ = s.truncate(path, rng.next() % 100);
                        }
                        let after = t.seq();
                        if let (Ok(size), Some(tag)) = (written, write_tag(before, after)) {
                            if let Ok(all) = answer {
                                if all.size == size && (all.meta.links <= 1 || all.kind == Kind::Directory) {
                                    kept.retain(|(p, _, _)| p != path);
                                    kept.push((String::from(path), tag, Ok(all)));
                                    writes_kept += 1;
                                }
                            }
                        }
                    }
                    3 => drop(s.truncate(path, rng.next() % 100)),
                    4 => drop(s.remove(path)),
                    5 => drop(s.rename(path, other)),
                    6 => drop(s.symlink(path, other.as_bytes())),
                    7 => drop(s.set_mode(path, (rng.next() % 0o777) as u16)),
                    // Changes held for one commit (J71), then committed.
                    8 if rng.next() % 2 == 0 => s.hold(),
                    8 => drop(s.commit_held()),
                    9 => drop(s.link(path, other)),
                    10 => drop(s.set_owner(path, (rng.next() % 3) as u32, (rng.next() % 3) as u32)),
                    11 => drop(s.set_attribute(path, crate::Attribute::new("user.tag", 0, &[rng.next() as u8]))),
                    12 => drop(s.remove_attribute(path, "user.tag")),
                    13 => drop(if rng.next() % 2 == 0 { s.snapshot_take("snap") } else { s.snapshot_delete("snap") }),
                    _ => {
                        // A lookup: from what was kept if valid, else asked.
                        let now = s.stat_all(path, false);
                        checked += 1;
                        if let Some((_, tag, answer)) = kept.iter().find(|(p, _, _)| p == path) {
                            if t.valid(path, *tag) {
                                hits += 1;
                                assert_eq!(*answer, now, "seed {seed}, round {round}: kept answer for {path} is stale");
                            }
                        }
                        let tag = t.seq();
                        let answer = s.stat_all(path, false);
                        kept.retain(|(p, _, _)| p != path);
                        // Kept as the client keeps: Ok with one name, NotFound.
                        let keeps = match answer {
                            Ok(all) => all.meta.links <= 1 || all.kind == Kind::Directory,
                            Err(status) => status == Status::NotFound,
                        };
                        if keeps {
                            kept.push((String::from(path), tag, answer));
                        }
                    }
                }
            }
            assert!(hits > checked / 20, "seed {seed}: the model kept answers often enough to test something ({hits} of {checked})");
            assert!(writes_kept > 10, "seed {seed}: writes' answers kept ({writes_kept})");
        }
    }

    /// A store that only says what was asked of it: each call's name in
    /// `log`, every answer `fail` if set (else a made-up one), and
    /// `held` as whether it holds changes. For what `Marked` marks around
    /// each method - whatever the store underneath does.
    /// With `table`, each call's `seq` at the moment it reached the
    /// store goes in `seen`: what was marked before it.
    struct Probe {
        log: core::cell::RefCell<Vec<&'static str>>,
        held: bool,
        fail: Option<Status>,
        table: Option<Table>,
        seen: core::cell::RefCell<Vec<u64>>,
    }

    impl Probe {
        fn new(held: bool, fail: Option<Status>) -> Probe {
            Probe { log: core::cell::RefCell::new(Vec::new()), held, fail, table: None, seen: core::cell::RefCell::new(Vec::new()) }
        }
        fn go(&self, name: &'static str) -> Result<(), Status> {
            self.log.borrow_mut().push(name);
            if let Some(table) = self.table {
                self.seen.borrow_mut().push(table.seq());
            }
            self.fail.map_or(Ok(()), Err)
        }
        fn some(&self, name: &'static str) -> bool {
            self.go(name).is_ok()
        }
    }

    const META: crate::protocol::FileMeta = crate::protocol::FileMeta::default_for(Kind::File);

    impl Store for Probe {
        fn list(&mut self, _: &str, _: usize, _: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
            self.go("list")
        }
        fn list_identified(&mut self, _: &str, _: usize, _: &mut dyn FnMut(&str, Kind, u64, u64) -> bool) -> Result<(), Status> {
            self.go("list_identified")
        }
        fn stat(&mut self, _: &str) -> Result<(Kind, u64), Status> {
            self.go("stat").map(|_| (Kind::File, 3))
        }
        fn read_only(&self) -> bool {
            self.some("read_only")
        }
        fn exact_names(&self) -> bool {
            self.some("exact_names")
        }
        fn stamp(&mut self, _: &str) -> Result<u64, Status> {
            self.go("stamp").map(|_| 11)
        }
        fn time(&mut self, _: &str) -> Result<u64, Status> {
            self.go("time").map(|_| 12)
        }
        fn touch(&mut self, _: &str) -> Result<(), Status> {
            self.go("touch")
        }
        fn size(&mut self, _: &str) -> Result<u64, Status> {
            self.go("size").map(|_| 13)
        }
        fn make_directory(&mut self, _: &str) -> Result<(), Status> {
            self.go("make_directory")
        }
        fn identity(&mut self, _: &str) -> Option<u64> {
            self.go("identity").ok().map(|_| 14)
        }
        fn metadata(&mut self, _: &str) -> Result<crate::protocol::FileMeta, Status> {
            self.go("metadata").map(|_| META)
        }
        fn stat_all(&mut self, _: &str, _: bool) -> Result<StatAll, Status> {
            self.go("stat_all").map(|_| StatAll { kind: Kind::File, size: 1, stamp: 2, time: 3, meta: META, file: 4 })
        }
        fn set_mode(&mut self, _: &str, _: u16) -> Result<(), Status> {
            self.go("set_mode")
        }
        fn set_owner(&mut self, _: &str, _: u32, _: u32) -> Result<(), Status> {
            self.go("set_owner")
        }
        fn set_times(&mut self, _: &str, _: Option<u64>, _: Option<u64>) -> Result<(), Status> {
            self.go("set_times")
        }
        fn shares_maps(&self) -> bool {
            self.some("shares_maps")
        }
        fn holds_files(&self) -> bool {
            self.some("holds_files")
        }
        fn hold_file(&mut self, _: &str) -> Result<(u64, u64), Status> {
            self.go("hold_file").map(|_| (15, 16))
        }
        fn read_held(&mut self, _: u64, _: u64, _: &mut [u8]) -> Result<usize, Status> {
            self.go("read_held").map(|_| 17)
        }
        fn release_hold(&mut self, _: u64) {
            let _ = self.go("release_hold");
        }
        fn held_version(&self, _: u64) -> Option<Vec<u8>> {
            self.go("held_version").ok().map(|_| vec![18])
        }
        fn hold_again(&mut self, _: &str, _: &[u8]) -> Result<(u64, u64), Status> {
            self.go("hold_again").map(|_| (19, 20))
        }
        fn link(&mut self, _: &str, _: &str) -> Result<(), Status> {
            self.go("link")
        }
        fn symlink(&mut self, _: &str, _: &[u8]) -> Result<(), Status> {
            self.go("symlink")
        }
        fn make_socket(&mut self, _: &str, _: u16) -> Result<(), Status> {
            self.go("make_socket")
        }
        fn socket_identity(&mut self, _: &str) -> Result<u64, Status> {
            self.go("socket_identity").map(|_| 21)
        }
        fn read_link(&mut self, _: &str) -> Result<Vec<u8>, Status> {
            self.go("read_link").map(|_| vec![22])
        }
        fn find_link(&mut self, _: &str, _: bool) -> Option<(usize, Vec<u8>)> {
            self.go("find_link").ok().map(|_| (23, vec![24]))
        }
        fn read(&mut self, _: &str, _: u64, _: &mut [u8]) -> Result<usize, Status> {
            self.go("read").map(|_| 25)
        }
        fn write(&mut self, _: &str, _: u64, _: &[u8]) -> Result<u64, Status> {
            self.go("write").map(|_| 26)
        }
        fn write_whole(&mut self, _: &str, _: &[u8]) -> Result<u64, Status> {
            self.go("write_whole").map(|_| 27)
        }
        fn truncate(&mut self, _: &str, _: u64) -> Result<(), Status> {
            self.go("truncate")
        }
        fn remove(&mut self, _: &str) -> Result<(), Status> {
            self.go("remove")
        }
        fn rename(&mut self, _: &str, _: &str) -> Result<(), Status> {
            self.go("rename")
        }
        fn hold(&mut self) {
            let _ = self.go("hold");
        }
        fn commit_held(&mut self) -> Result<(), Status> {
            self.go("commit_held")
        }
        fn sync(&mut self) -> Result<(), Status> {
            self.go("sync")
        }
        fn over(&mut self) -> bool {
            self.some("over")
        }
        fn holds_changes(&self) -> bool {
            self.held
        }
        fn cache_counts(&self) -> Option<(u64, u64)> {
            self.go("cache_counts").ok().map(|_| (28, 29))
        }
        fn cache_bytes(&self) -> u64 {
            self.go("cache_bytes").map_or(0, |_| 30)
        }
        fn cache_limit(&mut self, _: Option<u64>) -> u64 {
            self.go("cache_limit").map_or(0, |_| 31)
        }
        fn cache_drop(&mut self) -> u64 {
            self.go("cache_drop").map_or(0, |_| 32)
        }
        fn attributes(&mut self, _: &str) -> Result<Vec<Attribute>, Status> {
            self.go("attributes").map(|_| Vec::new())
        }
        fn set_attribute(&mut self, _: &str, _: Attribute) -> Result<(), Status> {
            self.go("set_attribute")
        }
        fn remove_attribute(&mut self, _: &str, _: &str) -> Result<(), Status> {
            self.go("remove_attribute")
        }
        fn query(&mut self, _: &str, _: &str) -> Result<Vec<String>, Status> {
            self.go("query").map(|_| vec![String::from("q")])
        }
        fn query_file(&mut self, _: &str, _: &str, _: &str) -> Result<Option<Vec<(String, bool)>>, Status> {
            self.go("query_file").map(|_| Some(Vec::new()))
        }
        fn other_names(&mut self, _: &str) -> Result<Vec<String>, Status> {
            self.go("other_names").map(|_| Vec::new())
        }
        fn indexes(&mut self) -> Result<Vec<(String, u32)>, Status> {
            self.go("indexes").map(|_| Vec::new())
        }
        fn make_index(&mut self, _: &str, _: u32) -> Result<(), Status> {
            self.go("make_index")
        }
        fn remove_index(&mut self, _: &str) -> Result<(), Status> {
            self.go("remove_index")
        }
        fn space(&mut self) -> Result<crate::protocol::Space, Status> {
            self.go("space").map(|_| crate::protocol::Space::default())
        }
        fn scrub_start(&mut self) -> Result<(), Status> {
            self.go("scrub_start")
        }
        fn scrub_step(&mut self, _: usize) -> Result<Option<[u64; 4]>, Status> {
            self.go("scrub_step").map(|_| Some([1, 2, 3, 4]))
        }
        fn mended_on_reads(&self) -> u64 {
            self.go("mended_on_reads").map_or(0, |_| 33)
        }
        fn trim_start(&mut self) -> Result<(), Status> {
            self.go("trim_start")
        }
        fn trim_step(&mut self, _: u32) -> Result<Option<u64>, Status> {
            self.go("trim_step").map(|_| Some(34))
        }
        fn wipe_start(&mut self) -> Result<(), Status> {
            self.go("wipe_start")
        }
        fn discards_waiting(&self) -> bool {
            self.some("discards_waiting")
        }
        fn discard_step(&mut self, _: usize) -> u32 {
            self.go("discard_step").map_or(0, |_| 35)
        }
        fn owed_wipe(&self) -> bool {
            self.some("owed_wipe")
        }
        fn owed_wipe_step(&mut self, _: u32) -> Option<Result<u32, Status>> {
            Some(self.go("owed_wipe_step").map(|_| 36))
        }
        fn remove_wiped(&mut self, _: &str) -> Result<u8, Status> {
            self.go("remove_wiped").map(|_| 37)
        }
        fn reseal_owed(&self) -> bool {
            self.some("reseal_owed")
        }
        fn reseal_step(&mut self) -> Option<ResealStep> {
            self.go("reseal_step").ok().map(|_| ResealStep::Done { user: 1, files: 2, others: 3 })
        }
        fn quotas(&mut self, _: Option<u32>) -> Result<Vec<(u32, [u64; 4])>, Status> {
            self.go("quotas").map(|_| Vec::new())
        }
        fn set_quota(&mut self, _: u32, _: u64, _: u64) -> Result<(), Status> {
            self.go("set_quota")
        }
        fn grow(&mut self, _: Option<u32>) -> Result<(u32, u32), Status> {
            self.go("grow").map(|_| (38, 39))
        }
        fn shrink(&mut self, _: u32) -> Result<(u32, u32), Status> {
            self.go("shrink").map(|_| (40, 41))
        }
        fn snapshot_take(&mut self, _: &str) -> Result<(), Status> {
            self.go("snapshot_take")
        }
        fn snapshot_list(&mut self) -> Result<Vec<(String, u64)>, Status> {
            self.go("snapshot_list").map(|_| Vec::new())
        }
        fn snapshot_delete(&mut self, _: &str) -> Result<(), Status> {
            self.go("snapshot_delete")
        }
        fn clone_make(&mut self, _: &str, _: &str) -> Result<(), Status> {
            self.go("clone_make")
        }
        fn clone_list(&mut self) -> Result<Vec<(String, u64)>, Status> {
            self.go("clone_list").map(|_| Vec::new())
        }
        fn clone_delete(&mut self, _: &str) -> Result<(), Status> {
            self.go("clone_delete")
        }
        fn roll_back(&mut self, _: &str, _: Option<&str>) -> Result<Option<String>, Status> {
            self.go("roll_back").map(|_| None)
        }
        fn user_key_add(&mut self, _: u16, _: &[u8; 32]) -> Result<(), Status> {
            self.go("user_key_add")
        }
        fn user_key_remove(&mut self, _: u16) -> Result<bool, Status> {
            self.go("user_key_remove").map(|_| true)
        }
        fn user_key_set(&mut self, _: &str, _: u16) -> Result<bool, Status> {
            self.go("user_key_set").map(|_| true)
        }
        fn user_key_volume(&mut self) -> Result<[u8; 16], Status> {
            self.go("user_key_volume").map(|_| [42; 16])
        }
        fn changes(&self) -> Option<u64> {
            Some(99)
        }
    }

    /// What `Marked` marks around a method.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Marks {
        /// Nothing: it changes nothing a path is answered.
        Nothing,
        /// These paths, before the call; `all` only if it failed while
        /// changes were held (they may be lost).
        Paths(&'static [&'static str]),
        /// Nothing, but `all` if it failed while changes were held: a
        /// commit of what is held first inside it.
        AllIfHeldFailed,
        /// `all`, before the call, whatever comes of it.
        All,
        /// `all` if it failed, held or not: a commit.
        AllIfFailed,
    }

    type Call = fn(&mut Marked<Probe>) -> Result<(), Status>;

    fn opt<T>(answer: Option<T>) -> Result<(), Status> {
        answer.map(|_| ()).ok_or(Status::DiskError)
    }

    const CALLS: &[(&str, Marks, Call)] = &[
        ("list", Marks::Nothing, |s| s.list("d", 0, &mut |_, _, _| true)),
        ("list_identified", Marks::Nothing, |s| s.list_identified("d", 0, &mut |_, _, _, _| true)),
        ("stat", Marks::Nothing, |s| s.stat("d/p").map(|answer| assert_eq!(answer, (Kind::File, 3)))),
        ("stamp", Marks::Nothing, |s| s.stamp("d/p").map(|n| assert_eq!(n, 11))),
        ("time", Marks::Nothing, |s| s.time("d/p").map(|n| assert_eq!(n, 12))),
        ("size", Marks::Nothing, |s| s.size("d/p").map(|n| assert_eq!(n, 13))),
        ("identity", Marks::Nothing, |s| opt(s.identity("d/p").inspect(|n| assert_eq!(*n, 14)))),
        ("metadata", Marks::Nothing, |s| s.metadata("d/p").map(|meta| assert_eq!(meta, META))),
        ("stat_all", Marks::Nothing, |s| s.stat_all("d/p", true).map(|all| assert_eq!((all.size, all.file), (1, 4)))),
        ("hold_file", Marks::Nothing, |s| s.hold_file("d/p").map(|held| assert_eq!(held, (15, 16)))),
        ("read_held", Marks::Nothing, |s| s.read_held(1, 0, &mut [0; 4]).map(|n| assert_eq!(n, 17))),
        ("hold_again", Marks::Nothing, |s| s.hold_again("d/p", b"v").map(|held| assert_eq!(held, (19, 20)))),
        ("socket_identity", Marks::Nothing, |s| s.socket_identity("d/p").map(|n| assert_eq!(n, 21))),
        ("read_link", Marks::Nothing, |s| s.read_link("d/p").map(|target| assert_eq!(target, [22]))),
        ("find_link", Marks::Nothing, |s| opt(s.find_link("d/p", true).inspect(|found| assert_eq!(found.0, 23)))),
        ("read", Marks::Nothing, |s| s.read("d/p", 0, &mut [0; 4]).map(|n| assert_eq!(n, 25))),
        ("attributes", Marks::Nothing, |s| s.attributes("d/p").map(drop)),
        ("query", Marks::Nothing, |s| s.query("d", "x").map(|found| assert_eq!(found, ["q"]))),
        ("query_file", Marks::Nothing, |s| s.query_file("d", "d/p", "x").map(drop)),
        ("other_names", Marks::Nothing, |s| s.other_names("d/p").map(drop)),
        ("indexes", Marks::Nothing, |s| s.indexes().map(drop)),
        ("space", Marks::Nothing, |s| s.space().map(drop)),
        ("scrub_step", Marks::Nothing, |s| s.scrub_step(1).map(|step| assert_eq!(step, Some([1, 2, 3, 4])))),
        ("trim_step", Marks::Nothing, |s| s.trim_step(1).map(|step| assert_eq!(step, Some(34)))),
        ("quotas", Marks::Nothing, |s| s.quotas(None).map(drop)),
        ("snapshot_list", Marks::Nothing, |s| s.snapshot_list().map(drop)),
        ("clone_list", Marks::Nothing, |s| s.clone_list().map(drop)),
        ("user_key_volume", Marks::Nothing, |s| s.user_key_volume().map(|key| assert_eq!(key, [42; 16]))),
        ("touch", Marks::Paths(&["d/p"]), |s| s.touch("d/p")),
        ("make_directory", Marks::Paths(&["d/p"]), |s| s.make_directory("d/p")),
        ("set_mode", Marks::Paths(&["d/p"]), |s| s.set_mode("d/p", 0o600)),
        ("set_owner", Marks::Paths(&["d/p"]), |s| s.set_owner("d/p", 1, 2)),
        ("set_times", Marks::Paths(&["d/p"]), |s| s.set_times("d/p", Some(1), None)),
        ("link", Marks::Paths(&["d/p", "e/q"]), |s| s.link("d/p", "e/q")),
        ("symlink", Marks::Paths(&["d/p"]), |s| s.symlink("d/p", b"e")),
        ("make_socket", Marks::Paths(&["d/p"]), |s| s.make_socket("d/p", 0o600)),
        ("write", Marks::Paths(&["d/p"]), |s| s.write("d/p", 0, b"x").map(|n| assert_eq!(n, 26))),
        ("write_whole", Marks::Paths(&["d/p"]), |s| s.write_whole("d/p", b"x").map(|n| assert_eq!(n, 27))),
        ("truncate", Marks::Paths(&["d/p"]), |s| s.truncate("d/p", 0)),
        ("remove", Marks::Paths(&["d/p"]), |s| s.remove("d/p")),
        ("rename", Marks::Paths(&["d/p", "e/q"]), |s| s.rename("d/p", "e/q")),
        ("set_attribute", Marks::Paths(&["d/p"]), |s| s.set_attribute("d/p", Attribute::new("user.a", 0, b"v"))),
        ("remove_attribute", Marks::Paths(&["d/p"]), |s| s.remove_attribute("d/p", "user.a")),
        ("remove_wiped", Marks::Paths(&["d/p"]), |s| s.remove_wiped("d/p").map(|n| assert_eq!(n, 37))),
        ("make_index", Marks::AllIfHeldFailed, |s| s.make_index("user.a", 1)),
        ("remove_index", Marks::AllIfHeldFailed, |s| s.remove_index("user.a")),
        ("scrub_start", Marks::AllIfHeldFailed, |s| s.scrub_start()),
        ("trim_start", Marks::AllIfHeldFailed, |s| s.trim_start()),
        ("wipe_start", Marks::AllIfHeldFailed, |s| s.wipe_start()),
        ("set_quota", Marks::AllIfHeldFailed, |s| s.set_quota(1, 2, 3)),
        ("grow", Marks::AllIfHeldFailed, |s| s.grow(Some(4)).map(|sizes| assert_eq!(sizes, (38, 39)))),
        ("shrink", Marks::AllIfHeldFailed, |s| s.shrink(4).map(|sizes| assert_eq!(sizes, (40, 41)))),
        ("snapshot_take", Marks::All, |s| s.snapshot_take("s")),
        ("snapshot_delete", Marks::All, |s| s.snapshot_delete("s")),
        ("clone_make", Marks::All, |s| s.clone_make("s", "c")),
        ("clone_delete", Marks::All, |s| s.clone_delete("c")),
        ("roll_back", Marks::All, |s| s.roll_back("s", Some("k")).map(drop)),
        ("user_key_add", Marks::All, |s| s.user_key_add(1, &[0; 32])),
        ("user_key_remove", Marks::All, |s| s.user_key_remove(1).map(|had| assert!(had))),
        ("user_key_set", Marks::All, |s| s.user_key_set("d/p", 1).map(|had| assert!(had))),
        ("commit_held", Marks::AllIfFailed, |s| s.commit_held()),
        ("sync", Marks::AllIfFailed, |s| s.sync()),
    ];

    #[test]
    fn each_method_marks_what_it_may_change_and_nothing_else() {
        // A path in no slot the calls mark: invalid only through `all`.
        const ELSEWHERE: &str = "elsewhere/x";
        for (what, marks, call) in CALLS {
            for held in [false, true] {
                for fail in [None, Some(Status::DiskError)] {
                    let (t, _words) = table();
                    let mut s = Marked::new(Probe { table: Some(t), ..Probe::new(held, fail) }, Some((t, 1)));
                    let tag = t.seq();
                    let result = call(&mut s);
                    let case = format!("{what}, held {held}, fail {fail:?}");
                    assert_eq!(result, fail.map_or(Ok(()), Err), "{case}: the store's answer, as it was");
                    assert_eq!(*s.inner().log.borrow(), [*what], "{case}: the store asked once");
                    let failed_held = held && fail.is_some();
                    let all = !t.valid(ELSEWHERE, tag);
                    let numbers = t.seq() - tag;
                    // What the store saw: every mark that goes before the call.
                    let before = match marks {
                        Marks::Paths(paths) => paths.len() as u64,
                        Marks::All => 1,
                        _ => 0,
                    };
                    assert_eq!(*s.inner().seen.borrow(), [tag + before], "{case}: marked before the store was asked");
                    match marks {
                        Marks::Nothing => assert_eq!(numbers, 0, "{case}: nothing marked"),
                        Marks::Paths(paths) => {
                            for path in *paths {
                                assert!(!t.valid(path, tag), "{case}: {path} marked");
                            }
                            assert_eq!(all, failed_held, "{case}: all");
                            assert_eq!(numbers, paths.len() as u64 + u64::from(failed_held), "{case}: numbers taken");
                        }
                        Marks::AllIfHeldFailed => {
                            assert_eq!(all, failed_held, "{case}: all");
                            assert_eq!(numbers, u64::from(failed_held), "{case}: numbers taken");
                        }
                        Marks::All => {
                            assert!(all, "{case}: all");
                            assert_eq!(numbers, 1 + u64::from(failed_held), "{case}: numbers taken");
                        }
                        Marks::AllIfFailed => {
                            assert_eq!(all, fail.is_some(), "{case}: all");
                            assert_eq!(numbers, u64::from(fail.is_some()), "{case}: numbers taken");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn what_only_asks_passes_through_unmarked() {
        let (t, _words) = table();
        let mut s = Marked::new(Probe::new(true, None), Some((t, 1)));
        let tag = t.seq();
        assert!(s.read_only() && s.exact_names() && s.shares_maps() && s.holds_files());
        assert!(s.over() && s.discards_waiting() && s.owed_wipe() && s.reseal_owed());
        assert!(s.holds_changes(), "the store's own");
        assert_eq!(s.held_version(1), Some(vec![18]));
        s.release_hold(1);
        s.hold();
        assert_eq!(s.cache_counts(), Some((28, 29)));
        assert_eq!(s.cache_bytes(), 30);
        assert_eq!(s.cache_limit(Some(1)), 31);
        assert_eq!(s.cache_drop(), 32);
        assert_eq!(s.mended_on_reads(), 33);
        assert_eq!(s.discard_step(1), 35);
        assert_eq!(t.seq(), tag, "none of them marks");
        assert_eq!(
            *s.inner().log.borrow(),
            [
                "read_only", "exact_names", "shares_maps", "holds_files", "over", "discards_waiting", "owed_wipe", "reseal_owed", "held_version",
                "release_hold", "hold", "cache_counts", "cache_bytes", "cache_limit", "cache_drop", "mended_on_reads", "discard_step",
            ]
        );
        // The table's object is Marked's, not the store's.
        assert_eq!(s.changes(), Some(1));
        s.inner_mut().held = false;
        assert!(!s.into_inner().held);
    }

    #[test]
    fn an_owed_wipe_or_a_reseal_marks_all_only_when_it_may_have_changed_files() {
        let (t, _words) = table();
        let mut s = Marked::new(Probe::new(false, None), Some((t, 1)));
        let tag = t.seq();
        assert_eq!(s.owed_wipe_step(1), Some(Ok(36)));
        assert_eq!(t.seq(), tag, "a wipe step that went: the same bytes answered");
        assert_eq!(s.reseal_step(), Some(ResealStep::Done { user: 1, files: 2, others: 3 }));
        assert!(!t.valid("any", tag), "a reseal step: any file may be rewritten");
        let mut s = Marked::new(Probe::new(false, Some(Status::Full)), Some((t, 1)));
        let tag = t.seq();
        assert_eq!(s.reseal_step(), None);
        assert_eq!(t.seq(), tag, "no reseal step: nothing");
        assert_eq!(s.owed_wipe_step(1), Some(Err(Status::Full)));
        assert!(!t.valid("any", tag), "a wipe step that failed, nothing held");
        for held in [false, true] {
            let mut s = Marked::new(Probe::new(held, Some(Status::Full)), Some((t, 1)));
            let tag = t.seq();
            assert_eq!(s.owed_wipe_step(1), Some(Err(Status::Full)));
            assert_eq!(t.seq(), tag + 1, "held {held}: a failed wipe step marks all, once");
            assert!(!t.valid("any", tag), "held {held}");
            let mut s = Marked::new(Probe::new(held, None), Some((t, 1)));
            let tag = t.seq();
            assert_eq!(s.owed_wipe_step(1), Some(Ok(36)));
            assert_eq!(t.seq(), tag, "held {held}: a wipe step that went marks nothing");
        }
    }

    #[test]
    fn without_a_table_every_method_is_the_stores_alone() {
        for (what, _, call) in CALLS {
            let mut s = Marked::new(Probe::new(true, Some(Status::DiskError)), None);
            assert_eq!(call(&mut s), Err(Status::DiskError), "{what}");
            assert_eq!(*s.inner().log.borrow(), [*what]);
        }
        let mut s = Marked::new(Probe::new(true, None), None);
        s.changed_all();
        s.mark_ahead(Some("d/p"));
        s.pin_changes(&["d/p"]);
        assert_eq!(s.owed_wipe_step(1), Some(Ok(36)));
        assert!(s.reseal_step().is_some());
        assert_eq!(s.changes(), None, "no table: none handed out, whatever the store says");
        // And the store's own default: none.
        assert_eq!(disk().changes(), None);
    }

    #[test]
    fn a_refusal_with_nothing_held_marks_only_its_path() {
        let (t, _words) = table();
        let mut s = Marked::new(disk(), Some((t, 1)));
        s.make_directory("d").unwrap();
        s.commit_held().unwrap();
        let tag = t.seq();
        assert_eq!(s.remove("d/missing"), Err(Status::NotFound));
        assert!(!t.valid("d/missing", tag), "marked before it was tried");
        assert!(t.valid("other", tag), "nothing held: nothing else lost");
        // With a change held, any refusal marks all: it may have dropped it.
        s.hold();
        s.write("d/f", APPEND, b"held").unwrap();
        assert!(s.holds_changes());
        let tag = t.seq();
        assert_eq!(s.remove("d/missing"), Err(Status::NotFound));
        assert!(!t.valid("other", tag), "a change held: all marked");
        s.commit_held().unwrap();
    }

    #[test]
    fn changed_all_reaches_every_path() {
        let (t, _words) = table();
        let mut s = Marked::new(disk(), Some((t, 1)));
        let tag = t.seq();
        s.inner_mut().make_directory("quiet").unwrap();
        assert!(t.valid("quiet", tag), "a change through the store itself: nobody marks it");
        s.changed_all();
        assert!(!t.valid("quiet", tag) && !t.valid("", tag), "until changed_all");
        assert_eq!(t.seq(), tag + 1);
    }

    #[test]
    fn pinning_the_same_paths_again_takes_no_number_and_a_changed_set_marks_what_left() {
        let (t, _words) = table();
        let mut s = Marked::new(Probe::new(false, None), Some((t, 1)));
        s.pin_changes(&["a", "b"]);
        let tag = t.seq();
        s.pin_changes(&["a", "b"]);
        assert_eq!(t.seq(), tag, "the same set: nothing to do");
        assert!(!t.valid("a", u64::MAX - 1) && !t.valid("b", u64::MAX - 1), "both held past any tag");
        // "b" let go, "c" taken, "a" stays: only "b" marked afresh.
        s.pin_changes(&["a", "c"]);
        assert_eq!(t.seq(), tag + 1, "one mark: the path let go");
        assert!(t.valid("b", t.seq()), "b answered again");
        assert!(!t.valid("b", tag), "but not from before");
        assert!(!t.valid("a", t.seq()) && !t.valid("c", t.seq()), "a and c pinned");
        // Another spelling of a pinned path is that path: not let go.
        let tag = t.seq();
        s.pin_changes(&["/a/", "c"]);
        assert_eq!(t.seq(), tag, "a written another way is still pinned: nothing marked");
        assert!(!t.valid("a", t.seq()));
    }

    #[test]
    fn marking_ahead_moves_to_the_latest_path() {
        let (t, _words) = table();
        let mut s = Marked::new(Probe::new(false, None), Some((t, 1)));
        s.mark_ahead(Some("a"));
        s.mark_ahead(Some("b"));
        let tag = t.seq();
        s.touch("b").unwrap();
        assert_eq!(t.seq(), tag, "b is marked ahead");
        s.touch("a").unwrap();
        assert_eq!(t.seq(), tag + 1, "a no longer is");
        s.mark_ahead(None);
        s.touch("b").unwrap();
        assert_eq!(t.seq(), tag + 2, "let go");
    }

    #[test]
    fn a_fresh_table_on_known_zeros_writes_only_its_magic_and_refuses_null() {
        let mut words = vec![0u64; WORDS].into_boxed_slice();
        // SAFETY: WORDS aligned words, zeros, kept.
        let t = unsafe { Table::fresh(words.as_mut_ptr(), true) }.expect("a table");
        assert_eq!(t.seq(), 0);
        assert_eq!(words[0], MAGIC);
        assert!(words[1..].iter().all(|&w| w == 0));
        // Over an old table, not zeroed: every number back to 0.
        let (old, mut old_words) = table();
        old.mark("x");
        old.mark_all();
        // SAFETY: as above.
        let t = unsafe { Table::fresh(old_words.as_mut_ptr(), false) }.expect("a table");
        assert_eq!(t.seq(), 0);
        assert!(old_words[1..].iter().all(|&w| w == 0), "all numbers 0 again");
        assert!(t.valid("x", 0));
        // SAFETY: null is refused before it is used.
        assert!(unsafe { Table::fresh(core::ptr::null_mut(), true) }.is_none());
        // SAFETY: as above.
        assert!(unsafe { Table::adopt(core::ptr::null_mut()) }.is_none());
        // SAFETY: as above.
        assert!(unsafe { Table::reader(core::ptr::null(), BYTES) }.is_none());
        // SAFETY: refused for its alignment before it is read.
        assert!(unsafe { Table::reader(words.as_ptr().cast::<u8>().add(4), BYTES) }.is_none(), "not 8-byte aligned");
    }

    #[test]
    fn a_pin_holds_only_its_own_answer_and_a_mark_takes_it_back() {
        let (t, _words) = table();
        t.pin("a/b");
        let now = t.seq();
        assert_eq!(now, 0, "a pin takes no number");
        assert!(!t.valid("a/b", now));
        assert!(t.valid("a/b/c", now), "under it: its under is not pinned");
        assert!(t.valid("a", now), "its parent");
        let number = t.mark("a/b");
        assert_eq!(number, t.seq());
        assert!(t.valid("a/b", number), "marked: an answer asked now is kept again");
        assert_eq!(t.mark_all(), number + 1, "numbers go on");
    }

    #[test]
    fn each_prefix_is_hashed_root_first() {
        let mut seen = Vec::new();
        let (own, parent) = prefixes("/a//b/c/", |hash| seen.push(hash));
        assert_eq!(seen.len(), 4, "the root, a, a/b, a/b/c");
        assert_eq!(seen[0], OFFSET, "the root's");
        assert_eq!((own, parent), (seen[3], seen[2]));
        let (root, root_parent) = prefixes("", |_| {});
        assert_eq!((root, root_parent), (OFFSET, OFFSET), "the root is its own parent");
        let (a, a_parent) = prefixes("a", |_| {});
        assert_eq!((a, a_parent), (seen[1], OFFSET));
        assert_ne!(prefixes("ab", |_| {}).0, prefixes("a/b", |_| {}).0, "the separator counts");
        assert!(slot(own) < SLOTS);
        assert_ne!(slot(prefixes("a1", |_| {}).0), slot(prefixes("a2", |_| {}).0), "a last byte apart: other slots");
    }

    #[test]
    fn a_client_keeps_nothing_until_asked_and_keeps_payloads_only_for_ok() {
        let (t, _words) = table();
        let mut kept = Answers::default();
        // A refusal before anything was kept: nothing to let go, no slots made.
        kept.keep("x", 0, 0, Status::DiskError, &[]);
        assert!(kept.slots.is_empty(), "no table of slots for nothing");
        assert!(kept.answer(t, "x", 0).is_none());
        // A refusal for another path in the same set leaves the kept one.
        // (fs-meta-1 made the answers sets of WAYS, not one a slot;
        // stack-batch-2 moved this test of changes-cover-1's to them.)
        let file = stat_payload(Kind::File, 1);
        kept.keep("p", 3, 0, Status::Ok, &file);
        let set = Answers::set("p", 3);
        // Other paths, asked by the same STAT number, in the same set (its
        // WAYS: fs-big-1's sets, where main's test had one slot).
        let number = 3;
        let others: Vec<String> = (0..).map(|n| format!("q{n}")).filter(|path| Answers::set(path, number) == set).take(WAYS).collect();
        kept.keep(&others[0], number, 0, Status::DiskError, &[]);
        assert!(kept.answer(t, "p", 3).is_some(), "another's refusal: what is kept stays");
        // A newer answer for another path in the set is kept beside it
        // while the set has room (look-1's half of the test, mak-hand-1
        // kept both: stack-batch-2's and speed-read-1's).
        kept.keep(&others[0], number, 0, Status::NotFound, &[]);
        assert!(kept.answer(t, "p", 3).is_some());
        assert_eq!(kept.answer(t, &others[0], number), Some((Status::NotFound, &[][..])));
        // Newer answers for other paths, the set full: the oldest gives way.
        for (at, other) in others.iter().enumerate() {
            kept.keep(other, number, 1 + at as u64, Status::NotFound, &[]);
        }
        assert!(kept.answer(t, "p", 3).is_none());
        assert_eq!(kept.answer(t, &others[WAYS - 1], number), Some((Status::NotFound, &[][..])));
        // A file with no name (unlinked, still open) is kept: nothing else can change it.
        kept.keep("z", 0, 0, Status::Ok, &stat_payload(Kind::File, 0));
        assert!(kept.answer(t, "z", 0).is_some());
        // A version 2 answer, with metadata but not the file's number: kept.
        let short = &file[..crate::protocol::STAT_SIZE_META];
        kept.keep("v2", 0, 0, Status::Ok, short);
        assert_eq!(kept.answer(t, "v2", 0), Some((Status::Ok, short)));
        // A byte short of metadata: never.
        kept.keep("v1", 0, 0, Status::Ok, &file[..crate::protocol::STAT_SIZE_META - 1]);
        assert!(kept.answer(t, "v1", 0).is_none());
    }

    /// fs-pages-2: which opened files' reads are answered from the
    /// object, from which read on, and how much a read gets.
    #[test]
    fn reads_shared_rules_fs_pages_2() {
        use crate::protocol::Kind;
        assert!(shares_reads(Kind::File, 1));
        assert!(shares_reads(Kind::File, 0), "a file removed while open: one name or none");
        assert!(!shares_reads(Kind::File, 2), "a second name: its changes mark that name only");
        assert!(!shares_reads(Kind::Directory, 1));
        assert!(!maps_at(0));
        assert!(!maps_at(1), "one read costs no MAP");
        assert!(maps_at(2));
        assert!(maps_at(u32::MAX));
        assert_eq!(share_span(10, 0, 4), 4);
        assert_eq!(share_span(10, 8, 4), 2, "short at the end");
        assert_eq!(share_span(10, 10, 4), 0, "the end");
        assert_eq!(share_span(10, 11, 4), 0, "past it");
        assert_eq!(share_span(0, 0, 4), 0);
        assert_eq!(share_span(u64::MAX, 0, usize::MAX), usize::MAX);
    }

    /// fs-meta-1, the intent log's crash model: a TaajFS store whose held
    /// windows are answered early only when the log published them (as the
    /// request loop does), committed otherwise or at random deadlines; and
    /// at random moments the service dies alone - what it held gone, the
    /// disk at its last commit, the log in memory that outlives it. The
    /// next service replays what the log left for that commit: every file
    /// is then exactly as the last answers said - never a change that was
    /// not answered (one appended and not published), never one lost. A
    /// window with a change the log does not take (a rename) is committed
    /// before its answer. A power cut, which takes the log too, leaves the
    /// last commit.
    #[test]
    fn a_service_that_dies_alone_loses_nothing_it_answered() {
        extern crate std;
        use crate::intent::{left, replay, Log, Memory};
        use std::collections::BTreeMap;
        use std::sync::{Arc, Mutex};
        use taajfs::{format_volume, MemDevice};

        struct Outlives(Arc<Mutex<Vec<u8>>>);
        impl Memory for Outlives {
            fn write(&mut self, offset: u64, bytes: &[u8]) -> bool {
                self.0.lock().unwrap().write(offset, bytes)
            }
            fn read(&self, offset: u64, out: &mut [u8]) -> bool {
                Memory::read(&*self.0.lock().unwrap(), offset, out)
            }
            fn size(&self) -> u64 {
                self.0.lock().unwrap().len() as u64
            }
        }
        const NAMES: [&str; 5] = ["a", "b", "d/x", "d/y", "d/z"];
        type Files = BTreeMap<&'static str, Vec<u8>>;
        fn seen(store: &mut impl Store) -> Files {
            let mut files = Files::new();
            for name in NAMES {
                if let Ok((Kind::File, size)) = store.stat(name) {
                    let mut bytes = vec![0u8; size as usize];
                    let n = store.read(name, 0, &mut bytes).unwrap();
                    bytes.truncate(n);
                    files.insert(name, bytes);
                }
            }
            files
        }
        let mut replays = 0;
        for seed in [3u64, 17, 2026, 77] {
            // One with a log too small for most windows: those not
            // published, committed before their answers.
            let memory = Arc::new(Mutex::new(vec![0u8; if seed == 77 { 2 << 10 } else { 256 << 10 }]));
            let mut device = MemDevice::new(1024);
            format_volume(&mut device, 1024).unwrap();
            let mut disk = DiskStore::mount(device).unwrap();
            disk.make_directory("d").unwrap();
            let mut s = Marked::new(disk, None);
            let generation = s.committed_generation().unwrap();
            s.set_log(Some(Log::new(Box::new(Outlives(memory.clone())), generation)));
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            // What the last answers said, and what the disk's last commit holds.
            let mut answered = seen(&mut s);
            let mut committed = answered.clone();
            // Changes made since the last answer (a group of up to a few).
            let mut pending = false;
            // A REMOVE held since the last commit; and changes answered
            // with the log unpublished (a window it could not hold, no
            // REMOVE in it: answered as before the log, owed if lost).
            let (mut removed, mut unsafe_answers) = (false, false);
            let commit = |s: &mut Marked<DiskStore<MemDevice>>| {
                s.commit_held().unwrap();
                let generation = s.committed_generation().unwrap();
                s.intents().unwrap().begin(generation);
            };
            s.hold();
            for round in 0..1500 {
                let path = rng.pick(&NAMES);
                let other = rng.pick(&NAMES);
                let data = vec![(round % 251) as u8; (rng.next() % 700) as usize];
                match rng.next() % 10 {
                    0 => drop(s.write(path, APPEND, &data)),
                    1 => drop(s.write(path, rng.next() % 300, &data)),
                    2 => drop(s.write_whole(path, &data)),
                    3 => drop(s.truncate(path, rng.next() % 500)),
                    // The directory too, once empty: a REMOVE logged.
                    4 => {
                        let _ = s.remove(if round % 7 == 0 { "d" } else { path });
                        removed = true;
                    }
                    // Changes the log does not take: the window spoiled.
                    5 if round % 4 == 0 => drop(s.make_directory("d")),
                    5 => drop(s.rename(path, other)),
                    6 if round % 2 == 0 => drop(s.write(path, 0, b"")),
                    // A change appended and never answered, then the crash.
                    6 => {
                        let _ = s.write(path, APPEND, b"never answered");
                        let device = s.into_inner().into_device();
                        let mut disk = DiskStore::mount(device).unwrap();
                        assert_eq!(seen(&mut disk), committed, "seed {seed} round {round}: the disk at its last commit");
                        let found = left(&Outlives(memory.clone()), disk.committed_generation().unwrap()).expect("a log");
                        assert!(found.dirty, "seed {seed} round {round}: an unpublished change: dirty");
                        replay(&mut disk, &found.records).unwrap();
                        disk.commit_held().unwrap();
                        replays += 1;
                        if unsafe_answers {
                            // Owed (dirty), as before the log.
                            answered = seen(&mut disk);
                        }
                        assert_eq!(seen(&mut disk), answered, "seed {seed} round {round}: replayed, as answered");
                        s = Marked::new(disk, None);
                        let generation = s.committed_generation().unwrap();
            s.set_log(Some(Log::new(Box::new(Outlives(memory.clone())), generation)));
                        committed = answered.clone();
                        s.hold();
                        pending = false;
                        (removed, unsafe_answers) = (false, false);
                        continue;
                    }
                    // A deadline's commit: what it put on the disk is there
                    // whether answered yet or not.
                    7 => {
                        commit(&mut s);
                        committed = seen(&mut s);
                        answered = committed.clone();
                        pending = false;
                        (removed, unsafe_answers) = (false, false);
                        s.hold();
                        continue;
                    }
                    // The service dies alone.
                    8 => {
                        let now = seen(&mut s);
                        let device = s.into_inner().into_device();
                        let mut disk = DiskStore::mount(device).unwrap();
                        assert_eq!(seen(&mut disk), committed, "seed {seed} round {round}: the disk at its last commit");
                        let found = left(&Outlives(memory.clone()), disk.committed_generation().unwrap()).expect("a log");
                        // Dirty if a change was not answered (one that
                        // changed nothing may say either); else clean.
                        assert!(found.dirty || now == answered, "seed {seed} round {round}: a change not answered: dirty");
                        assert!(pending || unsafe_answers || !found.dirty, "seed {seed} round {round}: all answered: clean");
                        assert!(!unsafe_answers || found.dirty, "seed {seed} round {round}: answered unpublished: dirty, owed");
                        replay(&mut disk, &found.records).unwrap();
                        disk.commit_held().unwrap();
                        replays += 1;
                        if unsafe_answers {
                            answered = seen(&mut disk);
                        }
                        assert_eq!(seen(&mut disk), answered, "seed {seed} round {round}: replayed, as answered");
                        s = Marked::new(disk, None);
                        let generation = s.committed_generation().unwrap();
            s.set_log(Some(Log::new(Box::new(Outlives(memory.clone())), generation)));
                        committed = answered.clone();
                        pending = false;
                        (removed, unsafe_answers) = (false, false);
                        s.hold();
                        continue;
                    }
                    // A power cut: the log goes too.
                    _ => {
                        let device = s.into_inner().into_device();
                        let mut disk = DiskStore::mount(device).unwrap();
                        assert_eq!(seen(&mut disk), committed, "seed {seed} round {round}: a power cut leaves the last commit");
                        memory.lock().unwrap().fill(0);
                        answered = committed.clone();
                        pending = false;
                        (removed, unsafe_answers) = (false, false);
                        s = Marked::new(disk, None);
                        let generation = s.committed_generation().unwrap();
            s.set_log(Some(Log::new(Box::new(Outlives(memory.clone())), generation)));
                        s.hold();
                        continue;
                    }
                }
                pending = true;
                // The group's answer, after one to three changes: early if
                // the log published it, else after its commit.
                if rng.next() % 3 == 0 {
                    continue;
                }
                pending = false;
                let published = s.intents().unwrap().publish();
                if !published && (removed || rng.next() % 2 == 0) {
                    (removed, unsafe_answers) = (false, false);
                    commit(&mut s);
                    committed = seen(&mut s);
                    s.hold();
                } else if !published {
                    unsafe_answers = true;
                }
                answered = seen(&mut s);
            }
        }
        assert!(replays > 100, "{replays}");
    }

    /// fs-meta-1: an answer kept again for its path takes its own place
    /// in place - the new tag, status and payload, nothing of the old.
    #[test]
    fn an_answer_kept_again_is_the_new_one_whole() {
        let (t, _words) = table();
        let mut kept = Answers::new();
        let mut one = stat_payload(Kind::File, 1);
        let old = t.seq();
        kept.keep("p", 0, old, Status::Ok, &one);
        t.mark("p");
        one[0] = 9;
        one.push(0);
        let new = t.seq();
        kept.keep("p", 0, new, Status::Ok, &one);
        assert_eq!(kept.answer(t, "p", 0), Some((Status::Ok, one.as_slice())), "the new tag (the old is marked past), the new payload whole");
        kept.keep("p", 0, new, Status::NotFound, &[]);
        assert_eq!(kept.answer(t, "p", 0), Some((Status::NotFound, &[][..])), "NotFound keeps no payload");
        // A path's two numbers (0 and STAT_FOLLOW) are never in one set:
        // the hash starts from the number, and FNV keeps the low bit's
        // difference through every step.
        assert_ne!(Answers::set("p", 0), Answers::set("p", crate::protocol::STAT_FOLLOW));
    }

    /// fs-meta-1, the writer's other rule (`files::Opened::write`): a
    /// file opened at a path that was renamed away, and another file made
    /// there, is no longer named by it - the path's mark is past the
    /// writer's last tag, so its writes' answers are not kept for it.
    #[test]
    fn a_renamed_files_writes_are_not_kept_for_its_old_path() {
        let (t, _words) = table();
        let mut s = Marked::new(disk(), Some((t, 1)));
        s.write("p", 0, b"f").unwrap();
        let written = t.seq();
        assert!(t.valid("p", written), "named until something changes it");
        s.rename("p", "q").unwrap();
        s.write("p", 0, b"g").unwrap();
        assert!(!t.valid("p", written), "renamed away: not named, nothing kept");
    }

    /// fs-meta-1: a write's answer is kept only when the table moved by
    /// its own mark alone.
    #[test]
    fn write_tags_fs_meta_1() {
        assert_eq!(write_tag(7, 8), Some(8));
        assert_eq!(write_tag(7, 7), None, "no mark: not a write that was made");
        assert_eq!(write_tag(7, 9), None, "another change came between");
        assert_eq!(write_tag(u64::MAX, 0), Some(0), "wrapping");
    }

    /// fs-cache-1: which opens a parked file may answer, and which closed
    /// files may be parked.
    #[test]
    fn only_a_small_file_read_whole_opened_to_read_is_parked_and_taken_back() {
        use crate::protocol::{open, Kind};
        assert!(reopens_as(open::READ));
        assert!(reopens_as(open::READ | open::HERE | open::FIRST), "how it is answered: no right");
        assert!(reopens_as(open::READ | open::NOFOLLOW), "a path answered with no link at its end");
        assert!(!reopens_as(0), "nothing asked: another right than the parked file's");
        assert!(!reopens_as(open::HERE | open::FIRST));
        for more in [open::WRITE, open::CREATE, open::EXCLUSIVE, open::TRUNCATE, open::DIRECTORY, open::VIEW, open::TWIN, open::SOCKETS, 1 << 20] {
            assert!(!reopens_as(open::READ | more), "{more:#x}: another right, or a change");
        }
        let read = open::READ | open::HERE | open::FIRST;
        assert!(parks(read, Kind::File, 1, true));
        assert!(parks(read, Kind::File, 0, true), "removed while open: no name to change it through");
        assert!(!parks(read, Kind::File, 1, false), "its bytes not all carried: reads would ask");
        assert!(!parks(read, Kind::File, 2, true), "a change through its other name marks that name only");
        assert!(!parks(read, Kind::Directory, 1, true));
        assert!(!parks(read, Kind::Symlink, 1, true));
        assert!(!parks(read | open::WRITE, Kind::File, 1, true));
    }

    /// fs-cache-1: the list of parked files - at most PARKED_MAX, the
    /// oldest going first; taken back only by its owner, for its path
    /// however written, fresh while nothing marked it since its tag, the
    /// newest first; stale ones found and taken out to close.
    #[test]
    fn parked_files_are_taken_back_fresh_by_their_owner_or_found_stale() {
        use crate::protocol::open;
        let (t, _words) = table();
        let read = open::READ | open::HERE;
        let mut parked: Parked<(u8, u32)> = Parked::new();
        assert!(parked.is_empty());
        assert_eq!(parked.take(t, "a", read, |_| true), Taken::Nothing);
        let tag = t.seq();
        for n in 0..PARKED_MAX as u32 {
            assert_eq!(parked.park(format!("f{n}"), tag, (0, n)), None, "room for {n}");
        }
        assert_eq!(parked.len(), PARKED_MAX);
        assert_eq!(parked.park(String::from("g"), tag, (0, 100)), Some((0, 0)), "full: the oldest goes");
        assert_eq!(parked.take(t, "f0", read, |_| true), Taken::Nothing, "gone with its place");
        assert_eq!(parked.take(t, "/f1/", read, |_| true), Taken::Fresh((0, 1)), "its path however written");
        assert_eq!(parked.take(t, "f1", read, |_| true), Taken::Nothing, "taken back once");
        assert_eq!(parked.take(t, "f2", open::READ | open::WRITE, |_| true), Taken::Nothing, "asked for more");
        assert_eq!(parked.take(t, "f2", read, |&(owner, _)| owner == 1), Taken::Nothing, "another owner's");
        // A change of the path, of a directory above, of everything.
        t.mark("f2");
        assert_eq!(parked.take(t, "f2", read, |_| true), Taken::Stale((0, 2)));
        let mut parked: Parked<(u8, u32)> = Parked::new();
        let tag = t.seq();
        parked.park(String::from("d/x"), tag, (0, 1));
        parked.park(String::from("d/y"), tag, (0, 2));
        parked.park(String::from("e/z"), tag, (0, 3));
        t.mark("d");
        assert_eq!(parked.take(t, "d/x", read, |_| true), Taken::Stale((0, 1)), "its directory changed");
        assert_eq!(parked.take(t, "d/y", read, |_| true), Taken::Stale((0, 2)));
        assert_eq!(parked.take(t, "e/z", read, |_| true), Taken::Fresh((0, 3)), "another directory's");
        let tag = t.seq();
        parked.park(String::from("e/z"), tag, (0, 4));
        t.mark_all();
        assert_eq!(parked.take(t, "e/z", read, |_| true), Taken::Stale((0, 4)), "everything changed");
        // Two of one path: the newest first; an owner's only.
        let tag = t.seq();
        parked.park(String::from("p"), tag, (1, 1));
        parked.park(String::from("p"), tag, (2, 2));
        parked.park(String::from("p"), tag, (1, 3));
        assert_eq!(parked.take(t, "p", read, |&(owner, _)| owner == 1), Taken::Fresh((1, 3)));
        assert_eq!(parked.take(t, "p", read, |&(owner, _)| owner == 1), Taken::Fresh((1, 1)));
        assert_eq!(parked.take(t, "p", read, |&(owner, _)| owner == 1), Taken::Nothing);
        // Changed in place, taken out unless kept.
        parked.each(|item| item.1 = 0);
        assert_eq!(parked.take_unless(|&(_, n)| n != 0), Some((2, 0)));
        assert_eq!(parked.take_unless(|_| false), None);
        assert!(parked.is_empty());
    }

    /// fs-cache-1, the property: a client that parks every small file it
    /// opens to read and closes, and takes it back for an open of the same
    /// path whenever `Parked::take` says Fresh - while another client
    /// changes files at random (writes, empties, removes, renames - of the
    /// files and of the directories above them - makes links, symbolic
    /// links and directories, changes modes, owners and attributes,
    /// commits, maps files shared) - is always answered exactly what an
    /// OPEN asked then would answer: the same STAT (kind, size, owner,
    /// mode, names, file), the same bytes, and every directory above it
    /// still there with the same owner and mode. So it never reads stale
    /// bytes or metadata, nor keeps access a change would take away. A
    /// second client's parked files are never taken by the first. And
    /// a wait lets every parked file go.
    #[test]
    fn a_parked_file_taken_back_is_always_what_an_open_would_answer() {
        use crate::protocol::{open, Kind};
        #[derive(Debug)]
        struct Item {
            owner: u8,
            path: String,
            all: StatAll,
            bytes: Vec<u8>,
            above: Vec<(String, Kind, u32, u32, u32)>,
            /// The tag of the OPEN that made it: kept while it is parked
            /// and taken back, as the client's `Opened` keeps it.
            tag_of_open: u64,
        }
        fn above(s: &mut impl Store, path: &str) -> Option<Vec<(String, Kind, u32, u32, u32)>> {
            let names: Vec<&str> = path.split('/').collect();
            let mut out = Vec::new();
            for n in 1..names.len() {
                let dir = names[..n].join("/");
                let all = s.stat_all(&dir, false).ok()?;
                out.push((dir, all.kind, all.meta.owner, all.meta.group, all.meta.mode));
            }
            Some(out)
        }
        /// An OPEN to read with FIRST, as the service answers it: the
        /// STAT and, for a file of 1 to FIRST_MAX bytes, its bytes.
        fn opened(s: &mut impl Store, owner: u8, path: &str) -> Option<Item> {
            let mut out = vec![0u8; crate::protocol::open::FIRST_MAX as usize];
            let (all, first) = s.stat_first(path, &mut out).ok()?;
            let whole = first.is_some_and(|n| n as u64 == all.size && n > 0);
            if !parks(open::READ | open::HERE | open::FIRST, all.kind, all.meta.links, whole) {
                return None;
            }
            out.truncate(first.unwrap_or(0));
            Some(Item { owner, path: String::from(path), all, bytes: out, above: above(s, path)?, tag_of_open: 0 })
        }
        const NAMES: [&str; 12] = ["a", "b", "c", "d/x", "d/y", "d/e/z", "d/e", "d", "f/x", "f", "d/e/w", "b/x"];
        let read = open::READ | open::HERE;
        for seed in [3u64, 11, 404, 2030] {
            let (t, _words) = table();
            let mut s = Marked::new(disk(), Some((t, 1)));
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(1));
            let mut parked: Parked<Item> = Parked::new();
            let (mut taken, mut stale, mut opens) = (0u32, 0u32, 0u32);
            let _ = s.make_directory("d");
            let _ = s.make_directory("d/e");
            for round in 0..12000 {
                let path = rng.pick(&NAMES);
                let other = rng.pick(&NAMES);
                let owner = (rng.next() % 2) as u8;
                match rng.next() % 64 {
                    0 => drop(s.make_directory(path)),
                    1 | 2 => {
                        let data = vec![(rng.next() % 251) as u8; (rng.next() % 5000) as usize];
                        let _ = s.write(path, 0, &data);
                    }
                    3 => drop(s.write_whole(path, &[rng.next() as u8; 7])),
                    4 => drop(s.truncate(path, rng.next() % 50)),
                    5 => drop(s.remove(path)),
                    6 => drop(s.rename(path, other)),
                    7 => drop(s.symlink(path, other.as_bytes())),
                    8 => drop(s.set_mode(path, (rng.next() % 0o777) as u16)),
                    9 => drop(s.set_owner(path, (rng.next() % 3) as u32, (rng.next() % 3) as u32)),
                    10 => drop(s.link(path, other)),
                    11 => drop(s.set_attribute(path, crate::Attribute::new("user.tag", 0, &[rng.next() as u8]))),
                    12 if rng.next() % 2 == 0 => s.hold(),
                    12 => drop(s.commit_held()),
                    // A file mapped shared, and let go.
                    13 => s.pin_changes(&[path]),
                    14 => s.pin_changes(&[]),
                    15 => drop(s.set_times(path, Some(rng.next() % 1000), Some(rng.next() % 1000))),
                    // The client waits: every parked file let go.
                    16 => while parked.take_unless(|_| false).is_some() {},
                    _ => {
                        // The client opens `path` to read, and closes it.
                        opens += 1;
                        let item = match parked.take(t, path, read, |item| item.owner == owner) {
                            Taken::Fresh(item) => {
                                taken += 1;
                                let now = opened(&mut s, owner, path);
                                let now = now.as_ref().expect("a fresh parked file: an open now finds a file to park too");
                                assert_eq!(item.all, now.all, "seed {seed}, round {round}: {path}'s STAT is stale");
                                assert_eq!(item.bytes, now.bytes, "seed {seed}, round {round}: {path}'s bytes are stale");
                                assert_eq!(item.above, now.above, "seed {seed}, round {round}: a directory above {path} changed");
                                assert_eq!(item.owner, owner, "another client's");
                                Some(item)
                            }
                            Taken::Stale(_) => {
                                stale += 1;
                                None
                            }
                            Taken::Nothing => None,
                        };
                        let (item, tag) = match item {
                            // Its tag stays its OPEN's.
                            Some(item) => {
                                let tag = item.tag_of_open;
                                (Some(item), tag)
                            }
                            None => {
                                let tag = t.seq();
                                (opened(&mut s, owner, path).map(|item| Item { tag_of_open: tag, ..item }), tag)
                            }
                        };
                        // Closed: parked if nothing changed since its tag
                        // (`files::park` looks first).
                        if let Some(item) = item.filter(|_| t.valid(path, tag)) {
                            let path = item.path.clone();
                            drop(parked.park(path, tag, item));
                        }
                    }
                }
            }
            assert!(taken > opens / 30 && taken > 300, "seed {seed}: parked files taken back often enough to test something ({taken} of {opens})");
            assert!(stale > 20, "seed {seed}: parked files found stale ({stale})");
        }
    }

}
