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
}

impl<S: Store> Marked<S> {
    /// `inner`, its changes marked in `table` (with its object `handle`):
    /// everything marked now - whatever clients kept was of another store,
    /// or of a service before this one.
    pub fn new(inner: S, table: Option<(Table, u64)>) -> Marked<S> {
        if let Some((table, _)) = table {
            table.mark_all();
        }
        Marked { inner, table: table.map(|(table, _)| table), handle: table.map(|(_, handle)| handle), ahead: None, pinned: Vec::new() }
    }

    pub fn inner(&self) -> &S {
        &self.inner
    }

    /// The store itself, for what only it does. Whatever it changes
    /// through this is marked by nobody: `changed_all` after, if it may
    /// change what paths are answered.
    pub fn inner_mut(&mut self) -> &mut S {
        &mut self.inner
    }

    pub fn into_inner(self) -> S {
        self.inner
    }

    /// Anything may have changed.
    pub fn changed_all(&mut self) {
        if let Some(table) = self.table {
            table.mark_all();
        }
    }

    fn mark(&mut self, path: &str) {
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
    /// what it held - changes already answered.
    fn all_if_failed<T>(&mut self, result: Result<T, Status>) -> Result<T, Status> {
        if result.is_err() {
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
        self.inner.touch(name)
    }
    fn size(&mut self, path: &str) -> Result<u64, Status> {
        self.inner.size(path)
    }
    fn make_directory(&mut self, path: &str) -> Result<(), Status> {
        self.mark(path);
        self.inner.make_directory(path)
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
    fn set_mode(&mut self, path: &str, mode: u16) -> Result<(), Status> {
        self.mark(path);
        self.inner.set_mode(path, mode)
    }
    fn set_owner(&mut self, path: &str, owner: u32, group: u32) -> Result<(), Status> {
        self.mark(path);
        self.inner.set_owner(path, owner, group)
    }
    fn set_times(&mut self, path: &str, accessed: Option<u64>, modified: Option<u64>) -> Result<(), Status> {
        self.mark(path);
        self.inner.set_times(path, accessed, modified)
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
        self.inner.link(from, to)
    }
    fn symlink(&mut self, path: &str, target: &[u8]) -> Result<(), Status> {
        self.mark(path);
        self.inner.symlink(path, target)
    }
    fn make_socket(&mut self, path: &str, mode: u16) -> Result<(), Status> {
        self.mark(path);
        self.inner.make_socket(path, mode)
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
        self.mark(name);
        self.inner.write(name, offset, data)
    }
    fn write_whole(&mut self, name: &str, data: &[u8]) -> Result<u64, Status> {
        self.mark(name);
        self.inner.write_whole(name, data)
    }
    fn truncate(&mut self, name: &str, length: u64) -> Result<(), Status> {
        self.mark(name);
        self.inner.truncate(name, length)
    }
    fn remove(&mut self, name: &str) -> Result<(), Status> {
        self.mark(name);
        self.inner.remove(name)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
        self.mark(from);
        self.mark(to);
        self.inner.rename(from, to)
    }
    fn hold(&mut self) {
        self.inner.hold()
    }
    fn commit_held(&mut self) -> Result<(), Status> {
        let result = self.inner.commit_held();
        self.all_if_failed(result)
    }
    fn sync(&mut self) -> Result<(), Status> {
        let result = self.inner.sync();
        self.all_if_failed(result)
    }
    fn over(&mut self) -> bool {
        self.inner.over()
    }
    fn holds_changes(&self) -> bool {
        self.inner.holds_changes()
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
        self.inner.set_attribute(path, attribute)
    }
    fn remove_attribute(&mut self, path: &str, name: &str) -> Result<(), Status> {
        self.mark(path);
        self.inner.remove_attribute(path, name)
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
        self.inner.make_index(name, kind)
    }
    fn remove_index(&mut self, name: &str) -> Result<(), Status> {
        self.inner.remove_index(name)
    }
    fn space(&mut self) -> Result<crate::protocol::Space, Status> {
        self.inner.space()
    }
    fn scrub_start(&mut self) -> Result<(), Status> {
        self.inner.scrub_start()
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
        self.inner.trim_start()
    }
    fn trim_step(&mut self, budget: u32) -> Result<Option<u64>, Status> {
        self.inner.trim_step(budget)
    }
    fn wipe_start(&mut self) -> Result<(), Status> {
        self.inner.wipe_start()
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
        self.inner.owed_wipe_step(budget)
    }
    fn remove_wiped(&mut self, name: &str) -> Result<u8, Status> {
        self.mark(name);
        self.inner.remove_wiped(name)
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
        self.inner.set_quota(owner, blocks, files)
    }
    fn grow(&mut self, blocks: Option<u32>) -> Result<(u32, u32), Status> {
        self.inner.grow(blocks)
    }
    fn shrink(&mut self, blocks: u32) -> Result<(u32, u32), Status> {
        self.inner.shrink(blocks)
    }
    fn snapshot_take(&mut self, name: &str) -> Result<(), Status> {
        self.mark_all();
        self.inner.snapshot_take(name)
    }
    fn snapshot_list(&mut self) -> Result<alloc::vec::Vec<(String, u64)>, Status> {
        self.inner.snapshot_list()
    }
    fn snapshot_delete(&mut self, name: &str) -> Result<(), Status> {
        self.mark_all();
        self.inner.snapshot_delete(name)
    }
    fn clone_make(&mut self, snapshot: &str, name: &str) -> Result<(), Status> {
        self.mark_all();
        self.inner.clone_make(snapshot, name)
    }
    fn clone_list(&mut self) -> Result<alloc::vec::Vec<(String, u64)>, Status> {
        self.inner.clone_list()
    }
    fn clone_delete(&mut self, name: &str) -> Result<(), Status> {
        self.mark_all();
        self.inner.clone_delete(name)
    }
    fn roll_back(&mut self, name: &str, keep: Option<&str>) -> Result<Option<String>, Status> {
        self.mark_all();
        self.inner.roll_back(name, keep)
    }
    // A user's key given or taken: their files' names readable, or not.
    fn user_key_add(&mut self, user: u16, key: &[u8; 32]) -> Result<(), Status> {
        self.mark_all();
        self.inner.user_key_add(user, key)
    }
    fn user_key_remove(&mut self, user: u16) -> Result<bool, Status> {
        self.mark_all();
        self.inner.user_key_remove(user)
    }
    fn user_key_set(&mut self, path: &str, user: u16) -> Result<bool, Status> {
        self.mark_all();
        self.inner.user_key_set(path, user)
    }
    fn user_key_volume(&mut self) -> Result<[u8; 16], Status> {
        self.inner.user_key_volume()
    }
    fn changes(&self) -> Option<u64> {
        self.handle.filter(|_| self.table.is_some())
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
                self.mark(path);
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
        }
        let (t, _words) = table();
        let mut s = Marked::new(Failing(disk()), Some((t, 1)));
        let tag = t.seq();
        assert!(s.commit_held().is_err());
        assert!(!t.valid("anything", tag), "commit");
        let tag = t.seq();
        assert!(s.sync().is_err());
        assert!(!t.valid("anything", tag), "sync");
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
    /// answers what the store answers then.
    #[test]
    fn a_kept_answer_that_is_valid_is_always_the_answer() {
        const NAMES: [&str; 18] = [
            "a", "b", "a/x", "a/y", "b/x", "a/x/1", "a/x/2", "a/y/1", "b/x/1", "c", "a/l", "a/l/1", "b/x/2", "a/x/1/deep", "c/x", "d", "d/e", "d/e/f",
        ];
        for seed in [1u64, 7, 99, 2026] {
            let (t, _words) = table();
            let mut s = Marked::new(disk(), Some((t, 1)));
            let mut rng = Rng(seed * 0x9E37_79B9_7F4A_7C15 + 1);
            let mut kept: Vec<(String, u64, Result<StatAll, Status>)> = Vec::new();
            let (mut hits, mut checked) = (0u32, 0u32);
            for round in 0..4000 {
                let path = rng.pick(&NAMES);
                let other = rng.pick(&NAMES);
                match rng.next() % 30 {
                    0 => drop(s.make_directory(path)),
                    1 => drop(s.write(path, APPEND, b"")),
                    2 => drop(s.write(path, 0, &vec![1u8; (rng.next() % 9000) as usize])),
                    3 => drop(s.truncate(path, rng.next() % 100)),
                    4 => drop(s.remove(path)),
                    5 => drop(s.rename(path, other)),
                    6 => drop(s.symlink(path, other.as_bytes())),
                    7 => drop(s.set_mode(path, (rng.next() % 0o777) as u16)),
                    8 => drop(s.commit_held()),
                    9 => drop(s.link(path, other)),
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
            assert!(hits > checked / 10, "seed {seed}: the model kept answers often enough to test something ({hits} of {checked})");
        }
    }
}
