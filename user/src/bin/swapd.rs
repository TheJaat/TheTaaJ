//! swapd - the swap service (E5).
//!
//! A program asks for swap on "swap" with a heap session (K208): swapd
//! makes a pager channel for it, and the program makes each piece of its
//! swap itself - a paged object (K88) asking on that channel - so its
//! pages are counted against the program, not swapd (K289). Its heap is
//! made so by default (swap-default-1), and `taaj::swap::Swap` is a
//! session of one piece. The program maps each piece writable and uses it
//! as any memory. When the machine runs short, the kernel sends each page
//! it takes to swapd first (`pager::STORE`), and swapd writes it into its
//! file, /var/swap, at the page's place; when the page is touched again
//! the kernel asks for it (`pager::FILL`), and swapd reads it back. A page
//! never stored is zero-filled by the kernel, not asked for (ZERO). A
//! page its program discards (MEMORY_DISCARD) is zero again, never asked
//! for: the kernel says so (`pager::FORGET`, K291), and swapd drops its
//! copy - not written if it still waits, never read again.
//!
//! Each piece has a stretch of the file of its own, its size, given when
//! it is registered and given back when its session ends (its program
//! closes the session, or ends): a later piece may then use it. The file
//! never grows past FILE_MAX, nor past the volume it is on: no file there
//! may be bigger than the volume, and a page written past it would be
//! refused (swapd-keep-1).
//!
//! A session's pager channel is read in turns of SESSION_TURN messages:
//! the kernel's messages for one page come in order on it (a STORE before
//! the FILL that follows it), and no session keeps the others waiting.
//!
//! Each process has a budget of the file (K290, swap-limits-1): a share
//! of it, and a cap (`swap.program-share`, `swap.program-max` in
//! /etc/settings, read at swapd's start). "Program" in what swapd says
//! means a process: its memory account, which an exec keeps and a child
//! started does not share (the kernel gives each new process an account
//! of its own). Its pieces in every session it opens count against it
//! together - the kernel says which pieces one account made
//! (MEMORY_SAME_ACCOUNT), so a second session is no way past it. A
//! process that starts children is: each child has a budget of its own
//! (left open, TheJat-WSL's review, mail 492 - closing it needs a group
//! the launcher chooses, shared by the children it starts, which the
//! kernel does not have). A piece over the budget is answered FULL: the
//! process's heap takes reserved memory, as at any FULL, and meets the
//! kernel's limits there.
//!
//! A disk that refuses pages for good (full, broken, read-only) makes
//! swap full (K288): the pages waiting are given back to the memory they
//! came from, no new piece is taken, and swap is taken again once a
//! write succeeds or the volume has room (`swapkeep::disk`). Pages that
//! neither the disk nor their programs take (no memory for them) are
//! kept in swapd's memory up to a cap, `swapkeep::kept`'s 1 MiB: past
//! it no pager channel is read until half are gone, and the kernel,
//! finding the channels full, sends no more (mail 492). That memory is
//! taken at swapd's start, and the pages kept, written, dropped or
//! given back take no more (`swapkeep::pending`, swap-margin-1): before,
//! swapd grew by twice what it kept while the file service it writes
//! through restarted, and waited for memory itself. (A give-back's own
//! lists, a few KiB, are still made and freed each time.)
//!
//! Every page is encrypted before it is written (K183): ChaCha20-Poly1305,
//! through `crypto::Chosen` (the Era's rule for real secrets, K180), with a
//! key made at boot and never stored - what a program had in memory is
//! not on the disk for whoever takes it after. Each page is sealed with
//! a nonce that is never used twice (a count of pages sealed) and its
//! place in the file; the nonce and the tag stay here, in swapd's memory,
//! so a page in the file cannot be changed, moved or put back as it was
//! without the check failing when it is read.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;

use crypto::{Chosen, Suite};
use protocols::swap;
use swapkeep::pending::Waiting;
use taaj::files::{open, File, FileError, Files, ReadWindow, Status};
use taaj::{println, Handle};

taaj::program!(main);

/// The file the pages are kept in.
const FILE: &str = "var/swap";
/// The most the file may hold: 1 GiB.
const FILE_MAX: u64 = 1 << 30;
/// What a request is answered.
const OK: u8 = 0;
const FULL: u8 = 1;
const REFUSED: u8 = 2;

/// Bytes of pages kept at most before they are written: 256 KiB (64
/// pages of 4 KiB, 16 of 16 KiB, 4 of 64 KiB). It was 64 pages, which
/// with 64 KiB pages held 4 MiB here - memory swapd took while memory
/// was short (k161-pagesize-2). `batch` says it in pages.
const BATCH_BYTES: u64 = 256 << 10;

/// BATCH_BYTES in pages of `page_size`, at least one.
fn batch(page_size: u64) -> usize {
    (BATCH_BYTES / page_size).max(1) as usize
}

/// How long one turn of swapd's loop writes to the file service before
/// it reads its channels again (`Keeper::write`, `Waiting::write`,
/// swap-margin-1): half a second, one write at least. A working disk
/// writes everything waiting well within it; a file service slow after
/// its restart (MaK's L2: 4 s a write, in the test build that showed it)
/// writes once a turn, and the kernel sees pages taken in between.
const TURN_TICKS: u64 = abi::TICKS_PER_SECOND / 2;

/// While pages wait because the file service would not take them, how
/// often swapd tries again (swapd-safe-1): each second, never waiting in
/// between - FILLs are answered meanwhile, the waiting ones from memory.
/// Not each tick: a full volume refuses at once, and asking a hundred
/// times a second only loads the file service.
const RETRY_TICKS: u64 = abi::TICKS_PER_SECOND;

/// The free room on the disk that ends a refusal of new swap when no
/// page waits to show it by a write (K288): 1 MiB, a little more than
/// four batches.
const ROOM_AGAIN: u64 = swapkeep::disk::ROOM_AGAIN;

/// The settings swapd reads at its start (K290): the share of the file
/// one program may keep, in percent, and the most, in MiB. Read from the
/// file, not asked of settingsd: swapd starts early, and a heap of
/// settingsd's may be in swap - asking it would wait on itself.
const SETTINGS: &str = "etc/settings";
const SETTING_SHARE: &str = "swap.program-share";
const SETTING_CAP: &str = "swap.program-max";

/// How long a read the file service may yet answer (it is restarting, or
/// busy) is tried again before the page is given up (swapd-safe-1):
/// 30 s, as long as init takes to start a file service again.
const READ_PATIENCE_TICKS: u64 = 30 * abi::TICKS_PER_SECOND;

/// The key the pages are sealed with (K183): made at boot, never
/// stored, wiped when swapd ends.
struct Sealer {
    key: [u8; 32],
    /// Pages sealed: each one's nonce, never used twice with this key.
    sealed: u64,
}

impl Sealer {
    fn new() -> Option<Sealer> {
        let mut key = [0u8; 32];
        taaj::random(&mut key).ok()?;
        Some(Sealer { key, sealed: 0 })
    }

    /// Encrypts `page`, to be written at `at` in the file: the seal to
    /// open it with.
    fn seal(&mut self, at: u64, page: &mut [u8]) -> Seal {
        let nonce = self.sealed;
        self.sealed += 1;
        let tag = Chosen::chacha20poly1305_seal(&self.key, &nonce_bytes(nonce), &at.to_le_bytes(), page);
        Seal { nonce, tag }
    }

    /// Decrypts `page`, read from `at`: false - and `page` not to be
    /// used - if it is not what was sealed there.
    fn open(&self, at: u64, page: &mut [u8], seal: &Seal) -> bool {
        Chosen::chacha20poly1305_open(&self.key, &nonce_bytes(seal.nonce), &at.to_le_bytes(), page, &seal.tag).is_ok()
    }
}

impl Drop for Sealer {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.key);
    }
}

/// A count as ChaCha20-Poly1305's 12-byte nonce.
fn nonce_bytes(n: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[..8].copy_from_slice(&n.to_le_bytes());
    nonce
}

/// What opens a page stored in the file.
#[derive(Clone, Copy, Default)]
struct Seal {
    nonce: u64,
    tag: [u8; 16],
}

/// A heap session's piece registered (K208) - since k289-1 the only
/// kind: the objects swapd made itself for LiveMemory, each with a life
/// channel and a key on a pager channel of swapd's own, are gone (K289).
struct Object {
    memory: Handle,
    /// Where its stretch of the file starts, and how many pages.
    at: u64,
    pages: u64,
    /// The pages stored in the file, a bit each.
    stored: Vec<u64>,
    /// Each stored page's seal (K183).
    seals: Vec<Seal>,
    /// Its STOREs read and its pages given back (K288).
    counts: swapkeep::Counts,
    /// The program whose budget it counts against (K290): its place in
    /// `Budgets`.
    owner: usize,
}

impl Object {
    /// Notes whether page `n` is in the file.
    fn mark(&mut self, n: u64, stored: bool) {
        let (word, bit) = ((n / 64) as usize, 1u64 << (n % 64));
        if stored {
            self.stored[word] |= bit;
        } else {
            self.stored[word] &= !bit;
        }
    }

    fn is_stored(&self, n: u64) -> bool {
        self.stored[(n / 64) as usize] & (1 << (n % 64)) != 0
    }
}

/// Whether the file service may yet answer: it could not be reached
/// (stopped, restarting, not answering) or said it is busy. A full
/// volume, a disk error, a file gone or read-only will not pass by
/// themselves within a read's wait (swapd-safe-1).
fn may_pass(error: FileError) -> bool {
    matches!(error, FileError::Unreachable(_) | FileError::Refused(Status::Busy))
}

/// Answers a FILL: the page from the file if it was kept there, else
/// zeros (a page never stored - asked only by a kernel without ZERO). `waiting`: its bytes, sealed, if they are still waiting to be
/// written - given from memory, never read before the write (swapd-safe-1:
/// FILLs waited for a write the file service refused, and every swapped
/// program with them). A read that fails is tried again each tick while
/// the file service may yet answer (swapd-keep-1), for READ_PATIENCE_TICKS
/// at most; then, or at once for a lasting error, the page is not given:
/// the one program that touches it is ended, said why (`lose`, K294),
/// where zeros would be its memory changed without a word - and swapd goes on serving
/// every other (a review of the M5 stack: one bad block stopped swapd).
///
/// `more` pages after it are read with it, in one READ_INTO_AT into
/// `ahead`'s buffer, if `ahead` is given (swap-readahead-1): returns how
/// many of them came - their bytes after the page's in the buffer, for
/// `give_ahead` - once the page itself was given. 0 if none: a read
/// ahead that fails is passed over, and the page read as before.
#[allow(clippy::too_many_arguments)]
fn fill(files: &Files, sealer: &Sealer, object: &Object, offset: u64, page: &mut [u8], waiting: Option<&[u8]>, more: u64, ahead: Option<&mut Ahead>) -> u64 {
    page.fill(0);
    let mut read_ahead = 0;
    let n = offset / page.len() as u64;
    if let Some(bytes) = waiting.filter(|_| object.is_stored(n)) {
        page.copy_from_slice(bytes);
        if !sealer.open(object.at + offset, page, &object.seals[n as usize]) {
            // Lost, said (K294) - not zeros, as for one read back from
            // the file (the review of k294-1: this path still gave zeros).
            lose(object, offset, "is not as it was kept, waiting to be written (its check failed)");
            return 0;
        }
    } else if object.is_stored(n) {
        let mut at = 0;
        // From before the read ahead: a file service that hangs costs a
        // FILL READ_PATIENCE_TICKS in all, read ahead or not.
        let since = taaj::ticks();
        if let Some(ahead) = ahead {
            let size = page.len();
            let want = (1 + more as usize) * size;
            match files.read_from_with(FILE, object.at + offset, &mut ahead.buffer[..want], &mut ahead.window) {
                Ok(got) if got >= size => {
                    ahead.worked = true;
                    page.copy_from_slice(&ahead.buffer[..size]);
                    at = size;
                    read_ahead = (got / size - 1) as u64;
                }
                // Short, or not read: the page alone, as before.
                Ok(_) => {}
                // Refused by a service that does not know READ_INTO_AT: on
                // the first try only - after one has worked, a refusal
                // is a passing one (its memory short) and the next FILL
                // tries again (the review of swap-readahead-1).
                Err(FileError::Refused(Status::BadRequest | Status::NotSupported)) if !ahead.worked => {
                    println!("[swapd] the file service reads no more than a message at a time: no page read ahead");
                    ahead.on = false;
                }
                Err(_) => {}
            }
        }
        let mut said = false;
        while at < page.len() {
            let mut got = 0;
            let read = files.read_from(FILE, object.at + offset + at as u64, |piece| {
                let room = (page.len() - at).min(piece.len());
                page[at..at + room].copy_from_slice(&piece[..room]);
                got = room;
            });
            match read {
                Ok(_) if got > 0 => at += got,
                // Not there (the file shorter): no read again will find
                // it. Lost, and said (K294) - not zeros: the program's
                // memory is never changed without a word.
                Ok(_) => {
                    lose(object, offset, "is not there");
                    return 0;
                }
                Err(error) if may_pass(error) && taaj::ticks().saturating_sub(since) < READ_PATIENCE_TICKS => {
                    if !said {
                        println!("[swapd] a page could not be read back yet: {} - tried again each tick", error.describe());
                        said = true;
                    }
                    taaj::sleep(1);
                }
                Err(error) => {
                    lose(object, offset, &alloc::format!("cannot be read ({})", error.describe()));
                    return 0;
                }
            }
        }
        if at == page.len() && !sealer.open(object.at + offset, page, &object.seals[n as usize]) {
            // Changed in the file since it was written: not given as it
            // is. The program's page is lost, as a page a disk cannot
            // read is, and said so - its toucher ended (K294), where
            // before it was given zeros and ran on with them.
            lose(object, offset, "is not as it was written (its check failed)");
            return 0;
        }
    }
    // Once. Refused for want of memory (the program's limit, or no
    // frame), the kernel tells the toucher itself: over its limit it is
    // ended, and for want of a frame it asks again in a moment
    // (supply-limit-1). Trying again here only kept every other program
    // waiting, 49 ticks a page - and a program could send its session's
    // pager channel FILLs for its own pieces, at its own limit, to make
    // swapd do so (a review of supply-limit-1).
    match taaj::memory_supply(object.memory, offset, page) {
        // Given: its neighbours read with it are given next.
        Ok(()) => read_ahead,
        // PeerClosed: the object has gone - its program ended, and with
        // it every mapping (swap-restart-1: swapd's handle no longer
        // keeps it). Nobody waits for the page; the session ends next.
        // Memory short or the program at its limit: no guesses either.
        Err(taaj::Error::OutOfMemory | taaj::Error::PeerClosed) => 0,
        Err(error) => {
            println!("[swapd] a page not given: {error:?}");
            0
        }
    }
}

/// The `read` pages after page `n` that `fill` read with it
/// (swap-readahead-1), given back to their object from `ahead`'s buffer
/// as pages read ahead: each taken only if swapd has read the latest
/// STORE of it (its count is the kernel's) and it is not there, and only
/// into a spare frame - the first the kernel will not take now ends it.
/// A page taken is its object's again: swapd's copy is dropped, as for a
/// page given back (K288), and a FILL of it already sent is passed over.
/// One whose check fails is left: a FILL of it says it lost (K294).
fn give_ahead(sealer: &Sealer, object: &mut Object, n: u64, read: u64, ahead: &mut Ahead, page: &mut [u8]) {
    let size = page.len();
    let mut taken = 0;
    for m in n + 1..=n + read {
        let from = (m - n) as usize * size;
        page.copy_from_slice(&ahead.buffer[from..from + size]);
        let offset = m * size as u64;
        if !sealer.open(object.at + offset, page, &object.seals[m as usize]) {
            break;
        }
        let answer = taaj::memory_give_back_ahead(object.memory, offset, page, object.counts.stores(m));
        crypto::ct::wipe(page);
        match answer {
            Ok(taaj::Ahead::Taken) => {
                object.mark(m, false);
                object.counts.given_back(m);
                taken += 1;
            }
            Ok(taaj::Ahead::Stale) => {}
            // A kernel before swap-readahead-1.
            Err(taaj::Error::InvalidArgument) => {
                println!("[swapd] the kernel takes no page read ahead: none read ahead from now on");
                ahead.on = false;
                break;
            }
            // Memory short, the program at its limit, or gone.
            Ok(taaj::Ahead::NotNow) | Err(_) => break,
        }
    }
    crypto::ct::wipe(page);
    let before = ahead.taken;
    ahead.taken += taken;
    if before.leading_zeros() != ahead.taken.leading_zeros() {
        println!("[swapd] {} pages read ahead and taken so far", ahead.taken);
    }
}

/// A page kept in the file that cannot be had: the kernel told (K294),
/// and the program touching it ended with "a page of its memory was
/// lost". A kernel older than K294 refuses the answer: the toucher then
/// waits until it is ended, as before. Said either way.
fn lose(object: &Object, offset: u64, why: &str) {
    match taaj::memory_lose(object.memory, offset) {
        Ok(()) => println!("[swapd] a page kept in /{FILE} {why}: lost - the program touching it is ended"),
        // Its object gone with its program (swap-restart-1): nobody
        // touches the page any more.
        Err(taaj::Error::PeerClosed) => {}
        Err(_) => println!("[swapd] a page kept in /{FILE} {why}: not given - the program touching it waits until it is ended"),
    }
}

/// The file's stretches, given and given back.
struct FileSpace {
    /// Stretches given back: (start, bytes), in order, none touching
    /// another or `end`.
    free: Vec<(u64, u64)>,
    /// Where nothing has been given yet.
    end: u64,
    /// The most the file may hold: FILE_MAX, or the volume's size if
    /// that is less (swapd-keep-1).
    limit: u64,
}

impl FileSpace {
    /// A stretch of `bytes`: a free one that is big enough, or more of
    /// the file. None if the file would grow past `limit`.
    fn take(&mut self, bytes: u64) -> Option<u64> {
        if let Some(i) = self.free.iter().position(|&(_, size)| size >= bytes) {
            let (start, size) = self.free[i];
            if size == bytes {
                self.free.remove(i);
            } else {
                self.free[i] = (start + bytes, size - bytes);
            }
            return Some(start);
        }
        let start = self.end;
        if bytes > self.limit.saturating_sub(start) {
            return None;
        }
        self.end += bytes;
        Some(start)
    }

    /// A stretch given back, joined to the free ones it touches - and to
    /// the file's untouched end, if it reaches it. Kept apart, a
    /// program's pieces and its object came back as several stretches,
    /// none big enough for the next program's object, which then went
    /// past the volume's end (swapd-keep-1: swap-test's second
    /// swapcheck, with every service's heap in swap).
    fn give_back(&mut self, start: u64, bytes: u64) {
        let at = self.free.partition_point(|&(free, _)| free < start);
        self.free.insert(at, (start, bytes));
        // With the one after it, then with the one before.
        if at + 1 < self.free.len() && self.free[at].0 + self.free[at].1 == self.free[at + 1].0 {
            self.free[at].1 += self.free[at + 1].1;
            self.free.remove(at + 1);
        }
        let mut at = at;
        if at > 0 && self.free[at - 1].0 + self.free[at - 1].1 == self.free[at].0 {
            self.free[at - 1].1 += self.free[at].1;
            self.free.remove(at);
            at -= 1;
        }
        if self.free[at].0 + self.free[at].1 == self.end {
            self.end = self.free[at].0;
            self.free.remove(at);
        }
    }
}

/// The most heap sessions at once (K208): two of swapd's handles each,
/// whose table takes 1024 (swapd-port-1: no longer the 256 that
/// `object_wait` takes - swapd waits on a port). With the rest: a few of
/// its own, one for each piece (256), and 2 x 256 for the sessions -
/// 776, and room for a request's handles (k289-1: LiveMemory's 128, two
/// for each of its 64 objects, gone). The port's keys: 1 + 512 of its
/// 4096.
const SESSIONS_MAX: usize = 256;
/// The most pieces one session may have, and all sessions together:
/// each is a handle of swapd's, whose table takes 1024 (k208-1 review,
/// 2: a session of one-page pieces filled it, and swapd ended).
const PIECES_MAX: usize = 64;
const PIECES_TOTAL_MAX: usize = 256;
/// The smallest piece: the heap's own smallest growth.
const PIECE_MIN: u64 = 1 << 20;
// The most of the file one session could keep, half of it, was the only
// limit until swap-limits-1: a program with two sessions kept all of it
// (K290). The budget is now each program's, whatever its sessions
// (`swapkeep::budget`).
/// Messages read from one session's pager channel before the others
/// have their turn: a program holds that channel's sending end, and
/// could keep swapd reading it for ever.
const SESSION_TURN: usize = 64;

/// A program's heap (K208): the pieces it made itself, swap objects
/// asking on a pager channel of the session's own.
struct Session {
    /// swapd's end of the session: Piece requests come on it, and its
    /// closing (the program ended) gives every piece back.
    channel: Handle,
    /// The receiving end of the session's pager channel.
    pager: Handle,
    /// Each piece: its key (the program's choice) and where it is in
    /// `objects`.
    pieces: Vec<(u64, usize)>,
    /// Its pager channel set aside, not watched, while swapd keeps too
    /// many pages to read more (`swapkeep::kept`, mail 492): watched
    /// again when reading starts again.
    parked: bool,
}

impl Session {
    fn object(&self, key: u64) -> Option<usize> {
        self.pieces.iter().find(|&&(k, _)| k == key).map(|&(_, object)| object)
    }
}

/// Where an object goes in `objects`: the first free place.
fn place(objects: &mut Vec<Option<Object>>, object: Object) -> usize {
    match objects.iter().position(Option::is_none) {
        Some(at) => {
            objects[at] = Some(object);
            at
        }
        None => {
            objects.push(Some(object));
            objects.len() - 1
        }
    }
}

/// An object given back: its handle closed, its stretch of the file free
/// for the next. Its pages still waiting are dropped first
/// (`Keeper::drop_waiting`), so that the stretch is not reused under them.
fn forget(objects: &mut [Option<Object>], space: &mut Space, keeper: &mut Keeper, at: usize, page_size: u64) {
    if let Some(object) = objects.get(at).and_then(Option::as_ref) {
        keeper.drop_waiting(object.at, object.pages * page_size);
    }
    forget_unstored(objects, space, at, page_size);
}

/// The file's stretches and every program's budget of them (K290): what
/// a piece takes from both, and gives back to both.
struct Space {
    file: FileSpace,
    budgets: swapkeep::budget::Budgets,
}

/// `forget` for an object none of whose pages was ever stored - given
/// back as it was made - so none can be waiting.
fn forget_unstored(objects: &mut [Option<Object>], space: &mut Space, at: usize, page_size: u64) {
    if let Some(object) = objects.get_mut(at).and_then(Option::take) {
        if object.memory != 0 {
            let _ = taaj::close(object.memory);
        }
        space.file.give_back(object.at, object.pages * page_size);
        space.budgets.release(object.owner, object.pages * page_size);
    }
}

/// The swap pages' bookkeeping, shared by the pager channels.
struct Keeper {
    files: Files,
    sealer: Sealer,
    page_size: u64,
    page: Vec<u8>,
    message: Vec<u8>,
    /// The pages kept, not written yet, and their bytes: in memory taken
    /// at the start, as much as `kept` lets wait (swap-margin-1).
    pending: Waiting,
    /// Whether writes fail (the pages wait in `pending`, tried again
    /// each RETRY_TICKS, swapd-safe-1) and whether swap is full - the
    /// disk refused for good: what waits is given back, and no new
    /// piece taken (K288). `swapkeep::disk`, for the host tests.
    disk: swapkeep::disk::Disk,
    /// Pages the kernel would not take back yet have been said.
    said_kept: bool,
    /// Copies dropped for the kernel's FORGETs (K291), all told: said at
    /// each power of two.
    forgotten: u64,
    /// Pages given back since swap became full, said once when it ends
    /// - each turn's own line was 46 000 lines in a boot (swaplimit64-
    /// test's first) - and whether the first give-back has been said.
    given_back: u64,
    said_given: bool,
    /// The last give-back left pages for want of memory: more are not
    /// given back after each STORE batch, only at the second's try.
    short: bool,
    /// Whether pager channels are read: not past `swapkeep::kept`'s cap
    /// of pages kept in swapd's memory (mail 492).
    kept: swapkeep::kept::Kept,
    /// When the STOREs kept are written: page-ins first
    /// (`swapkeep::order`, reclaim-recency-1).
    order: swapkeep::order::Order,
    /// Until when this turn of `main`'s loop may write (TURN_TICKS from
    /// its start), and whether it has: one write a turn always
    /// (swap-margin-1).
    turn_until: u64,
    wrote_this_turn: bool,
    /// A write took pages since `unpark` last looked: reading may start
    /// again under the cap (`Kept::room`) - not for a give-back or a
    /// drop, which stay at half (mail 492).
    took: bool,
    /// The file, open, that every round of writes and its sync go
    /// through (swap-restart-1, `Waiting::write_through`): a file service
    /// started again keeps it and owes it an error for the writes the
    /// last one answered and never committed, or closes it - by path the
    /// later writes and the sync reached the next service and passed.
    /// Opened at the start; let go when the file service is found gone,
    /// and opened again at the next round. None until then.
    swap: Option<File>,
    /// Read-ahead (swap-readahead-1): a FILL's page and up to
    /// `swapkeep::AHEAD_MOST` after it, read in one READ_INTO_AT through
    /// `window` into `ahead`.
    ahead: Ahead,
}

/// The window read-ahead reads through, made now - at the start, as
/// swapd's other memory is (swap-margin-1) - not at a FILL, when memory
/// is short (the review of swap-readahead-1).
fn ahead_window(page_size: u64) -> ReadWindow {
    let mut window = ReadWindow::new();
    let _ = window.reserve(((1 + swapkeep::AHEAD_MOST) * page_size) as usize);
    window
}

/// swapd's read-ahead (swap-readahead-1).
struct Ahead {
    /// Off once the kernel (before swap-readahead-1) or the file service
    /// (no READ_INTO_AT) said it does not know it.
    on: bool,
    /// Whether a read ahead has come back yet: the file service knows
    /// READ_INTO_AT.
    worked: bool,
    buffer: Vec<u8>,
    window: ReadWindow,
    /// Pages read ahead and taken, all told: said at each power of two
    /// passed.
    taken: u64,
}

impl Keeper {
    /// Everything waiting on `pager`, in order: STOREs gathered - written
    /// once every ready channel is read (`round_done`), or sooner if too
    /// many wait (`swapkeep::order`) - and a FILL answered as it is read. `object` says which object a message's key
    /// is (its place in `objects`). False if `pager` cannot be read.
    fn serve(&mut self, pager: Handle, objects: &mut [Option<Object>], turn: usize, object: impl Fn(u64) -> Option<usize>) -> bool {
        let page_size = self.page_size;
        for _ in 0..turn {
            // Too many pages kept to take another (mail 492): this
            // channel is set aside by `main`, and fills; the kernel then
            // sends it no STORE.
            let (read, say) = self.kept.reads(self.pending.len());
            if say {
                println!(
                    "[swapd] {} pages kept in swapd's memory, which neither the disk nor their programs take now: no pager channel read until half are gone (the kernel sends no more meanwhile)",
                    self.pending.len()
                );
            }
            if !read {
                break;
            }
            let Ok((n, _)) = taaj::receive(pager, &mut self.message, &mut []) else { return false };
            if let Some((kind, key, offset)) = abi::pager::decode(&self.message[..n]) {
                // A page's place, whole and inside its object: a session's
                // pager channel is written by its program too, and an
                // offset off a page's start would reach into the next
                // stretch of the file - another program's (k208-1 review, 4).
                let inside = |object: &&mut Object| offset % page_size == 0 && offset.checked_add(page_size).is_some_and(|end| end <= object.pages * page_size);
                if offset % page_size != 0 {
                    println!("[swapd] refused: a pager message for an offset off a page's start ({offset:#x})");
                }
                let at_object = object(key);
                match kind {
                    abi::pager::STORE if n == abi::pager::HEADER + page_size as usize => {
                        if let Some(index) = at_object {
                            if let Some(object) = objects.get_mut(index).and_then(Option::as_mut).filter(inside) {
                                let at = object.at + offset;
                                let bytes = &mut self.message[abi::pager::HEADER..n];
                                object.seals[(offset / page_size) as usize] = self.sealer.seal(at, bytes);
                                self.pending.push(at, bytes);
                                object.mark(offset / page_size, true);
                                object.counts.stored(offset / page_size);
                            }
                        }
                        // Not while writes fail: then only `main`'s timer
                        // tries again (swapd-safe-1). Kept otherwise until
                        // every ready channel is read, so that a FILL read
                        // after them waits for no write (`swapkeep::order`) -
                        // unless too many wait.
                        if self.order.stored(self.pending.len()) && self.disk.writes_now() {
                            self.write(objects);
                        }
                    }
                    // Pages discarded by their program (K291): their
                    // copies dropped - each only if no STORE of it came
                    // since the discard (`swapkeep::Counts::forget_wanted`).
                    // An offset off a page's start, or pages past the
                    // object's end, are passed over: the program can send
                    // this too, and reach only its own pieces' pages.
                    abi::pager::FORGET => {
                        let mut places = Vec::new();
                        let object = at_object.and_then(|index| objects.get_mut(index)).and_then(Option::as_mut).filter(|_| offset % page_size == 0);
                        if let (Some(object), Some((_, _, counts))) = (object, abi::pager::forgotten(&self.message[..n])) {
                            let first = offset / page_size;
                            for (i, count) in counts.enumerate() {
                                let page = first.saturating_add(i as u64);
                                if page < object.pages && object.is_stored(page) && object.counts.forget_wanted(page, count) {
                                    object.mark(page, false);
                                    places.push(object.at + page * page_size);
                                }
                            }
                        }
                        self.forget(&places);
                    }
                    abi::pager::FILL => {
                        // Not a page given back since its last STORE
                        // (K288): that FILL was sent before, and the
                        // give-back answered it - answered again, it
                        // could land on the page sent once more since.
                        if let Some(object) = at_object
                            .and_then(|index| objects.get_mut(index))
                            .and_then(Option::as_mut)
                            .filter(inside)
                            .filter(|object| object.counts.fill_wanted(offset / page_size))
                        {
                            // Still waiting to be written: its latest bytes
                            // (a page kept twice waits twice; the later is
                            // the one written last).
                            let at = object.at + offset;
                            let waiting = self.pending.latest(at);
                            // Its neighbours after it, read with it in one
                            // go (swap-readahead-1): only for a page read
                            // from the file, and only those whose latest
                            // bytes are there - none waiting to be written.
                            let n = offset / page_size;
                            let pending = &self.pending;
                            let more = if self.ahead.on && waiting.is_none() && object.is_stored(n) {
                                swapkeep::ahead(n, object.pages, swapkeep::AHEAD_MOST, |m| {
                                    object.is_stored(m) && object.counts.fill_wanted(m) && pending.latest(object.at + m * page_size).is_none()
                                })
                            } else {
                                0
                            };
                            let ahead = (more > 0).then_some(&mut self.ahead);
                            let read = fill(&self.files, &self.sealer, object, offset, &mut self.page, waiting, more, ahead);
                            if read > 0 {
                                give_ahead(&self.sealer, object, n, read, &mut self.ahead, &mut self.page);
                            }
                        }
                        // The STOREs kept are not left waiting for ever
                        // behind page-ins (`swapkeep::order`).
                        if self.order.filled(self.pending.len()) && self.disk.writes_now() {
                            self.write(objects);
                        }
                    }
                    _ => {}
                }
            }
            // More already there: read it before writing anything.
            if !matches!(taaj::object_wait_until(&[pager], taaj::ticks()), Ok(Some(_))) {
                break;
            }
        }
        true
    }

    /// Every channel that was ready read (reclaim-recency-1): the STOREs
    /// kept written now, after the page-ins of the round were answered
    /// (`swapkeep::order`).
    fn round_done(&mut self, objects: &mut [Option<Object>]) {
        if !self.order.round_done(self.pending.len()) {
            return;
        }
        if self.disk.writes_now() {
            self.write(objects);
        } else if self.disk.give_back_after_stores(self.short) {
            // Swap is full: what this round brought goes back now, not at
            // the second's try (K288, swap-limits-1).
            self.give_back(objects);
        }
    }

    /// Writes the pages waiting, once (swapd-safe-1). What the file
    /// service does not take stays waiting, its bytes the only copy
    /// (swapd-keep-1), and is tried again each RETRY_TICKS from `main` -
    /// never waited for here. swapd-keep-1 waited, tick after tick, and
    /// read no channel meanwhile: on a full volume or a disk error every
    /// swapped program's next FILL waited for ever, the shell's too, so
    /// nobody could free the room (a review of the M5 stack). Pages
    /// waiting here cost what they did as the programs' own: the kernel
    /// freed each one's frame as it sent it. A refusal that will not pass
    /// by itself - the disk full, a disk error, read-only - gives them
    /// back to their objects instead (K288, `give_back`), and no new
    /// piece is taken until a write succeeds again.
    fn write(&mut self, objects: &mut [Option<Object>]) {
        if self.pending.is_empty() {
            // Nothing waits, so no write can say whether the disk takes
            // pages again: its free room is asked instead, each second
            // while new swap is refused (K288) - and only then.
            let room = if self.disk.refusing() {
                self.files.space(FILE).ok().map(|space| space.flags & taaj::files::SPACE_READ_ONLY == 0 && space.available.saturating_mul(u64::from(space.block_size)) >= ROOM_AGAIN)
            } else {
                None
            };
            if self.disk.nothing_waits(room).say_again {
                println!("[swapd] the disk has room again: new swap taken again ({} pages given back while it was full)", self.given_back);
                self.given_back = 0;
                self.said_given = false;
            }
            return;
        }
        // A few writes a turn of `main`'s loop, then the channels again
        // (`Waiting::write`, swap-margin-1): this turn's are spent, the
        // rest wait for the next (`main`'s timer while any wait).
        let until = self.turn_until;
        if self.wrote_this_turn && taaj::ticks() >= until {
            return;
        }
        self.order.wrote();
        let refusing = self.disk.refusing();
        let files = &self.files;
        let before = self.pending.len();
        let wrote = core::cell::Cell::new(self.wrote_this_turn);
        let (write_failed, sync_failed) = (core::cell::Cell::new(false), core::cell::Cell::new(false));
        // Synced before the bytes are let go (write-batch-1;
        // `write_and_sync`), in each slice `until` allows (swap-margin-1
        // round 2; joined in stack-batch-2), the writes and the sync
        // through one open file (swap-restart-1).
        let result = self.pending.write_through(
            self.page_size,
            &mut self.swap,
            || files.open(FILE, open::READ | open::WRITE),
            || !wrote.get() || taaj::ticks() < until,
            |file, at, run| {
                wrote.set(true);
                file.write_at(at, run).map(|_| ()).inspect_err(|_| write_failed.set(true))
            },
            |file| file.sync().inspect_err(|_| sync_failed.set(true)),
            // The file service dead or not answering: what it had of this
            // round may have died with it, uncommitted - no sync, which
            // the next service would answer, and every page kept
            // (batch2-swap-fix-1).
            |error| matches!(error, FileError::Unreachable(_)),
            // Its channel closed: the service that had it ended and the
            // next did not keep it - let go, and another opened next
            // round (swap-restart-1). Not for a timeout, nor a memory
            // object that could not be made for a long write: the file
            // is still there, and a write it took late stays ordered
            // before the next on the same channel.
            |error| matches!(error, FileError::Unreachable(taaj::Error::PeerClosed)),
        );
        self.wrote_this_turn = wrote.get();
        self.took |= self.pending.len() < before;
        let (wrote, error) = match result {
            Ok(()) => (swapkeep::disk::Wrote::All, None),
            Err(error) if may_pass(error) => (swapkeep::disk::Wrote::Passing, Some(error)),
            // Every write taken and the sync refused: the error a file
            // service started again owes the open file is passing once
            // (`Disk::sync_refused`, swap-restart-1).
            Err(error @ FileError::Refused(Status::DiskError)) if sync_failed.get() && !write_failed.get() => {
                let judged = self.disk.sync_refused();
                if judged == swapkeep::disk::Wrote::Passing {
                    println!("[swapd] a sync was refused after its writes were taken - a file service started again says so of writes it lost: {} pages kept, written again", self.pending.len());
                }
                (judged, Some(error))
            }
            Err(error) => (swapkeep::disk::Wrote::Lasting, Some(error)),
        };
        let then = self.disk.wrote(wrote);
        let why = error.map_or("", FileError::describe);
        if then.say_again {
            println!("[swapd] the file service takes pages again: every page kept{}", if refusing { ", new swap taken again" } else { "" });
            if refusing {
                println!("[swapd] {} pages given back while the disk was full", self.given_back);
                self.given_back = 0;
                self.said_given = false;
            }
        }
        if then.say_failing {
            println!("[swapd] {} pages not written: {why} - kept in swapd's memory, tried again each second", self.pending.len());
        }
        if then.say_refusing {
            println!("[swapd] the disk will not take pages ({why}): those waiting given back to their programs, no new swap taken until it does");
        }
        if then.give_back {
            self.give_back(objects);
        }
    }

    /// The pages waiting, given back to their objects (K288): the write
    /// was refused for good, so here they are only the kernel's memory
    /// moved into swapd's. Each page's latest bytes only, and only if
    /// the kernel finds no later STORE of it on its way
    /// (`abi::pager::give_back_word`, `swapkeep`): what it takes is
    /// dropped here, its page no longer in the file; what it does not
    /// stays waiting. Pages it will not take now (the program at its
    /// limit, no frame) are tried again at the next retry.
    fn give_back(&mut self, objects: &mut [Option<Object>]) {
        let size = self.page_size as usize;
        let places: Vec<u64> = self.pending.pages.iter().map(|page| page.at).collect();
        let (mut taken, mut kept, mut short) = (0usize, 0usize, false);
        let (pending, page, sealer) = (&self.pending, &mut self.page, &self.sealer);
        let drop = swapkeep::give_back(&places, |i| {
            let at = places[i];
            let Some(object) = objects.iter_mut().flatten().find(|object| at >= object.at && at < object.at + object.pages * size as u64) else {
                // Its object gone: `drop_waiting` drops it next.
                return swapkeep::Answer::Kept;
            };
            let offset = at - object.at;
            let n = offset / size as u64;
            page.copy_from_slice(pending.bytes(i));
            // Its check failed: never given as it is - kept, for a FILL
            // to find it so and say the page lost (K294).
            let answer = if !object.is_stored(n) || !sealer.open(at, page, &object.seals[n as usize]) {
                kept += 1;
                swapkeep::Answer::Kept
            } else {
                match taaj::memory_give_back(object.memory, offset, page, object.counts.stores(n)) {
                Ok(true) => {
                    object.mark(n, false);
                    object.counts.given_back(n);
                    taken += 1;
                    swapkeep::Answer::Taken
                }
                Ok(false) => swapkeep::Answer::Stale,
                Err(taaj::Error::OutOfMemory | taaj::Error::Interrupted) => {
                    kept += 1;
                    short = true;
                    swapkeep::Answer::Kept
                }
                // The object gone with its program (swap-restart-1:
                // swapd's handle no longer keeps it): kept here, and
                // dropped when its session ends (`drop_waiting`), as
                // for an object not found above - not Unsupported,
                // which would stop every other program's give-back.
                Err(taaj::Error::PeerClosed) => swapkeep::Answer::Kept,
                // An object the kernel does not see as swap, or a
                // refusal never expected: none of the rest asked. (A
                // kernel older than K288 takes a give-back as a FILL's
                // answer: Ok, as before K288's check.)
                Err(_) => swapkeep::Answer::Unsupported,
                }
            };
            // Not left in swapd's memory as it was in the program's.
            crypto::ct::wipe(page);
            answer
        });
        self.short = short;
        if taken == 0 {
            if kept > 0 && !self.said_kept {
                println!("[swapd] {kept} pages could not be given back yet (their programs at their limits, or no memory free): tried again each second");
                self.said_kept = true;
            }
            return;
        }
        self.said_kept = false;
        self.pending.keep(|i, _| !drop.get(i).copied().unwrap_or(false));
        self.given_back += taken as u64;
        if !self.said_given {
            println!("[swapd] {taken} pages given back to their programs ({} still waiting); more said when the disk takes pages again", self.pending.len());
            self.said_given = true;
        }
    }

    /// The copies at `places` (in order) dropped for a FORGET (K291):
    /// those still waiting are not written. Their places in the file stay
    /// their object's - its stretch is its whole size, given back when
    /// it goes - and are not read again unless a later STORE fills them.
    fn forget(&mut self, places: &[u64]) {
        if places.is_empty() {
            return;
        }
        self.drop_pending(|at| places.binary_search(&at).is_ok());
        let before = self.forgotten;
        self.forgotten += places.len() as u64;
        // Said at each new power of two: a few lines in a long run, and
        // the line a boot test can look for.
        if before.checked_ilog2() != self.forgotten.checked_ilog2() {
            println!("[swapd] pages their programs discarded: {} copies forgotten so far (K291)", self.forgotten);
        }
    }

    /// Drops the pages waiting in the file's stretch `start..start+bytes`
    /// (swapd-safe-1): its object is gone, so they are read by nobody,
    /// and its stretch is given back next - written later, they would
    /// land under the next object's pages. Before, a write that waited
    /// until done made sure of that.
    fn drop_waiting(&mut self, start: u64, bytes: u64) {
        self.drop_pending(|at| at >= start && at < start + bytes);
    }

    /// Drops the pages waiting whose place `gone` names.
    fn drop_pending(&mut self, gone: impl Fn(u64) -> bool) {
        if !self.pending.pages.iter().any(|page| gone(page.at)) {
            return;
        }
        self.pending.keep(|_, page| !gone(page.at));
        if self.pending.is_empty() && self.disk.failing() {
            println!("[swapd] no pages wait to be written any more");
            // Swap stays full if the disk refused for good: the next
            // second's look at the volume says when it has room.
            let _ = self.disk.nothing_waits(None);
        }
    }
}

fn main() -> i64 {
    let (Some(requests), Some(files)) = (taaj::startup_handle(0), taaj::startup_handle(1)) else {
        println!("[swapd] started without its channels");
        return 1;
    };
    let files = Files::new(files);
    // A fresh file each boot: nothing in it outlives the programs.
    let _ = files.make_directory("var");
    if files.write(FILE, &[]).is_err() {
        println!("[swapd] cannot make /{FILE}: no swap");
        return 2;
    }
    // Written through this (swap-restart-1). Opened now, not at the
    // first write: boot64's first `ps` sees the channel already, as its
    // last does. Not opened now, it is at the first write.
    let swap = files.open(FILE, open::READ | open::WRITE).ok();
    // The key (K183): no swap without one - pages are never written as
    // they are.
    let Some(sealer) = Sealer::new() else {
        println!("[swapd] no random key to seal pages with: no swap");
        return 2;
    };
    let page_size = taaj::page_size();
    let mut objects: Vec<Option<Object>> = Vec::new();
    let mut sessions: Vec<Option<Session>> = Vec::new();
    // The volume's size: a file on it is never bigger (taajfs's
    // max_file_size), so no stretch is given past it. A service that
    // cannot say (files in memory) leaves FILE_MAX.
    let limit = match files.space(FILE) {
        Ok(space) => FILE_MAX.min(space.blocks.saturating_mul(u64::from(space.block_size))),
        Err(_) => FILE_MAX,
    };
    let limit = limit - limit % page_size;
    // Each program's budget of it (K290): the settings', or the defaults.
    let (share, cap) = budget_settings(&files);
    let budget = swapkeep::budget::limit(limit, share, cap, page_size);
    let mut space = Space { file: FileSpace { free: Vec::new(), end: 0, limit }, budgets: swapkeep::budget::Budgets::new(budget) };
    // At least four batches, in this machine's pages: `batch`
    // (k161-pagesize-2's BATCH_BYTES) where swap-limits-1 had the fixed
    // BATCH of 64 (stack-night-1).
    let kept = swapkeep::kept::Kept::new(swapkeep::kept::max_pages(page_size, batch(page_size)));
    let mut keeper = Keeper {
        files,
        sealer,
        page_size,
        page: vec![0u8; page_size as usize],
        message: vec![0u8; abi::pager::HEADER + page_size as usize],
        // Pages to keep, not written yet, and their bytes: as many as
        // `kept` lets wait, taken now (swap-margin-1).
        pending: Waiting::new(kept.max(), page_size as usize, batch(page_size)),
        disk: swapkeep::disk::Disk::default(),
        said_kept: false,
        forgotten: 0,
        given_back: 0,
        said_given: false,
        short: false,
        kept,
        order: swapkeep::order::Order::new(swapkeep::order::BATCHES_WAITING * batch(page_size), swapkeep::order::FILLS_PER_WRITE),
        turn_until: 0,
        wrote_this_turn: false,
        took: false,
        swap,
        ahead: Ahead { on: true, worked: false, buffer: vec![0u8; ((1 + swapkeep::AHEAD_MOST) * page_size) as usize], window: ahead_window(page_size), taken: 0 },
    };
    println!("[swapd] ready: memory swapped to /{FILE}, up to {} MiB, each page encrypted with a key made at boot", limit >> 20);
    println!("[swapd] each program may keep {} MiB of it ({share}% of the file, {} MiB at most), in all its sessions", budget >> 20, cap >> 20);
    // Requests are read whole, however big, with every handle they
    // bring: a message that did not fit would stay in the channel and
    // be found ready again for ever (k208-1 review, 1).
    let mut request = vec![0u8; abi::MESSAGE_MAX as usize];
    // The most heap sessions open at once so far (swap-default-1).
    let mut most_sessions: usize = 0;
    // Everything swapd waits on is a key of one port (swapd-port-1):
    // requests, and each heap session's channel and pager channel (since
    // k289-1 there is no pager channel of swapd's own, nor objects with a
    // life: every swap object is a session's piece). A key is handed out once and
    // bound again when served, so a session that keeps sending goes to
    // the back of the port's queue: none keeps the others waiting, and
    // there is no limit of 256 handles to a wait (`object_wait`'s).
    let Ok(port) = taaj::port_create() else { return 3 };
    if !watch(port, requests, KEY_REQUESTS) {
        println!("[swapd] cannot watch its channels");
        return 3;
    }
    let mut ready = [0u64; 64];
    loop {
        // While pages wait unwritten, woken each RETRY_TICKS to try again.
        // And while new swap is refused, to see whether the disk has
        // room again (K288).
        // And while pager channels are set aside, to try what is kept
        // again (mail 492).
        // And while pages wait at all: a turn writes for TURN_TICKS at
        // most, and the rest must not wait for a channel to come ready
        // (swap-margin-1).
        let deadline = (keeper.disk.wants_timer() || keeper.kept.stopped() || !keeper.pending.is_empty()).then(|| taaj::ticks() + RETRY_TICKS);
        // A turn whose writing time ran out with pages waiting on a disk
        // that takes them: the next turn at once, not a second later -
        // its channels may be set aside at the cap meanwhile, and nothing
        // else would start it (swap-margin-1).
        let deadline = if keeper.disk.writes_now() && !keeper.pending.is_empty() && keeper.wrote_this_turn && taaj::ticks() >= keeper.turn_until {
            Some(taaj::ticks())
        } else {
            deadline
        };
        let count = taaj::port_wait(port, &mut ready, deadline);
        // A turn begins: it writes for TURN_TICKS at most (swap-margin-1).
        keeper.turn_until = taaj::ticks() + TURN_TICKS;
        keeper.wrote_this_turn = false;
        let count = match count {
            Ok(Some(count)) => count,
            Ok(None) => {
                keeper.write(&mut objects);
                unpark(&mut sessions, &mut objects, &mut space, &mut keeper, port);
                continue;
            }
            // Never expected: said, a tick waited, and on - swapd ending
            // would take every program's swap with it (k208-1 review, 5).
            Err(error) => {
                println!("[swapd] cannot wait: {error:?}");
                taaj::sleep(1);
                continue;
            }
        };
        for &key in &ready[..count] {
            let index = (key & 0xffff_ffff) as usize;
            // What the key stands for now, and whether it has anything:
            // a key handed out in this batch may stand for something
            // ended earlier in it, or for the next session given its
            // place - whose empty channel, read, would look closed and
            // end it. Nothing there: watched again, and on.
            let handle = match key >> 32 {
                KIND_FIXED if key == KEY_REQUESTS => Some(requests),
                KIND_SESSION => sessions.get(index).and_then(Option::as_ref).map(|session| session.channel),
                KIND_SESSION_PAGER => sessions.get(index).and_then(Option::as_ref).map(|session| session.pager),
                _ => None,
            };
            let Some(handle) = handle else { continue };
            if !matches!(taaj::object_wait_until(&[handle], taaj::ticks()), Ok(Some(_))) {
                if !watch(port, handle, key) {
                    // Not watched, it would never be served again (K293):
                    // ended as if its program had gone - or, swapd's own
                    // channels, swapd ends, as when it could not watch
                    // them at its start, and init starts it again.
                    match key >> 32 {
                        KIND_FIXED => return 3,
                        _ => end_session(&mut sessions, index, &mut objects, &mut space, &mut keeper, port),
                    }
                }
                continue;
            }
            match key >> 32 {
                KIND_FIXED if key == KEY_REQUESTS => {
                    take_request(requests, &mut request, port, &mut sessions, &mut most_sessions);
                    if !watch(port, requests, KEY_REQUESTS) {
                        return 3;
                    }
                }
                KIND_SESSION_PAGER => {
                    let Some(session) = sessions.get_mut(index).and_then(Option::as_mut) else { continue };
                    // Set aside while too many pages are kept (mail 492):
                    // not read, not watched, until `unpark`.
                    if keeper.kept.stopped() {
                        session.parked = true;
                        continue;
                    }
                    let (pager, pieces) = (session.pager, session.pieces.clone());
                    // Its program can send on it too: anything that is not
                    // a page's message (too big, with handles) ends the
                    // session. SESSION_TURN messages at most, then the
                    // others' turn.
                    // A pager channel not watched again would never be
                    // served: its pieces' FILLs unanswered, their programs
                    // waiting for good. The session ends instead (K293).
                    if !keeper.serve(pager, &mut objects, SESSION_TURN, |key| pieces.iter().find(|&&(k, _)| k == key).map(|&(_, object)| object)) {
                        end_session(&mut sessions, index, &mut objects, &mut space, &mut keeper, port);
                    } else if keeper.kept.stopped() {
                        if let Some(session) = sessions.get_mut(index).and_then(Option::as_mut) {
                            session.parked = true;
                        }
                    } else if !watch(port, pager, key) {
                        end_session(&mut sessions, index, &mut objects, &mut space, &mut keeper, port);
                    }
                }
                KIND_SESSION => {
                    let Some(session) = sessions.get(index).and_then(Option::as_ref) else { continue };
                    let channel = session.channel;
                    let mut message = [0u8; 32];
                    let mut handles = [0u64; 2];
                    match taaj::receive(channel, &mut message, &mut handles) {
                        // Closed - or anything that is not a request of the
                        // protocol's size: a message left unread would be
                        // found ready for ever, ahead of every later
                        // session (k208-1 review, 1). The session ends.
                        Err(_) => end_session(&mut sessions, index, &mut objects, &mut space, &mut keeper, port),
                        Ok((n, count)) => {
                            let pieces_now: usize = sessions.iter().flatten().map(|session| session.pieces.len()).sum();
                            let status = match (swap::Request::decode(&message[..n]), count) {
                                // The disk will not take pages (K288): no new
                                // swap - the program's heap takes reserved
                                // memory instead, as at any FULL.
                                (Some(swap::Request::Piece(_)), 2) if !keeper.disk.takes_pieces() => FULL,
                                (Some(swap::Request::Piece(piece)), 2) if pieces_now < PIECES_TOTAL_MAX => {
                                    add_piece(sessions[index].as_mut(), piece, handles[1], &mut objects, &mut space, page_size)
                                }
                                (Some(swap::Request::Piece(_)), 2) => FULL,
                                _ => REFUSED,
                            };
                            if count >= 1 {
                                let mut out = [0u8; 4];
                                if let Some(length) = (swap::Given { status }).encode(&mut out) {
                                    let _ = taaj::send(handles[0], &out[..length], &[]);
                                }
                                let _ = taaj::close(handles[0]);
                            }
                            // The piece's handle is swapd's now if it was taken.
                            if status != OK && count == 2 {
                                let _ = taaj::close(handles[1]);
                            }
                            if !watch(port, channel, key) {
                                end_session(&mut sessions, index, &mut objects, &mut space, &mut keeper, port);
                            }
                        }
                    }
                }
                // A key of something already ended, handed out before it
                // was unbound: nothing to do.
                _ => {}
            }
        }
        // Every ready channel read: the STOREs kept written now, after
        // the round's page-ins (`swapkeep::order`).
        keeper.round_done(&mut objects);
        // Pages kept may have gone (written, given back, a session
        // ended): reading starts again at half the cap.
        unpark(&mut sessions, &mut objects, &mut space, &mut keeper, port);
    }
}

/// Reading of pager channels started again, if the pages kept are down
/// to half `swapkeep::kept`'s cap (mail 492): each session set aside is
/// watched again - one whose channel cannot be is ended, as anywhere
/// (K293).
fn unpark(sessions: &mut [Option<Session>], objects: &mut [Option<Object>], space: &mut Space, keeper: &mut Keeper, port: Handle) {
    // At half, said; under the cap after a write took some, quietly
    // (`Kept::room`, swap-margin-1).
    let took = core::mem::take(&mut keeper.took);
    if keeper.kept.resumes(keeper.pending.len()) {
        println!("[swapd] pages kept in swapd's memory down to {}: pager channels read as before", keeper.pending.len());
    } else if !(took && keeper.kept.room(keeper.pending.len())) {
        return;
    }
    for index in 0..sessions.len() {
        let Some(session) = sessions[index].as_mut().filter(|session| session.parked) else { continue };
        session.parked = false;
        if !watch(port, session.pager, key(KIND_SESSION_PAGER, index)) {
            end_session(sessions, index, objects, space, keeper, port);
        }
    }
}

/// The port's keys: a kind in the high half, an index (into `objects` or
/// `sessions`) in the low.
const KIND_FIXED: u64 = 0;
const KIND_SESSION: u64 = 2;
const KIND_SESSION_PAGER: u64 = 3;
const KEY_REQUESTS: u64 = 1;

fn key(kind: u64, index: usize) -> u64 {
    (kind << 32) | index as u64
}

/// `channel` watched (again) under `key`: false if the port would not.
fn watch(port: Handle, channel: Handle, key: u64) -> bool {
    match taaj::port_bind(port, channel, key, abi::wait::READY) {
        Ok(()) => true,
        Err(error) => {
            println!("[swapd] cannot watch a channel: {error:?}");
            false
        }
    }
}

/// One request on swapd's own channel: a heap's session (K208) - also
/// what `taaj::swap::Swap` is made of since k289-1 - or a question. Its answer is sent on the first handle it
/// brought; what it brought and swapd does not keep is closed.
fn take_request(requests: Handle, request: &mut [u8], port: Handle, sessions: &mut Vec<Option<Session>>, most_sessions: &mut usize) {
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let (n, count) = match taaj::receive(requests, request, &mut handles) {
        Ok(got) => got,
        Err(error) => {
            // No room in swapd's table for its handles: the limits keep
            // this from happening; if it does, a tick waited rather than
            // a spin, and on.
            println!("[swapd] a request could not be read: {error:?}");
            taaj::sleep(1);
            return;
        }
    };
    let answer = handles.first().copied().filter(|_| count >= 1);
    // The answer sent; false if it could not be - the handle with it
    // then still swapd's (k208-1 review, 3).
    let reply = |status: u8, memory: Option<Handle>| -> bool {
        let Some(answer) = answer else { return false };
        let mut out = [0u8; 4];
        let Some(length) = (swap::Given { status }).encode(&mut out) else { return false };
        let given: Vec<Handle> = memory.into_iter().collect();
        taaj::send(answer, &out[..length], &given).is_ok()
    };
    // A Kept answer: OK and its two handles, or a refusal with none.
    // False if it could not be sent - the handles then still swapd's.
    let reply_kept = |status: u8, two: Option<(Handle, Handle)>| -> bool {
        let Some(answer) = answer else { return false };
        let mut out = [0u8; 4];
        let Some(length) = (swap::Kept { status }).encode(&mut out) else { return false };
        let given: Vec<Handle> = two.map(|(a, b)| vec![a, b]).unwrap_or_default();
        taaj::send(answer, &out[..length], &given).is_ok()
    };
    match swap::Request::decode(&request[..n]) {
        // Version 1's: the asker handed swapd the channel end it would
        // read from - and could keep a second handle to it, take its own
        // message from under swapd's look, and leave swapd's receive
        // waiting for ever (swapd-hostile-1). Refused: an old program's
        // heap takes reserved memory, as when swapd refuses anything.
        Some(swap::Request::Memory(_) | swap::Request::Heap(_)) => {
            reply(REFUSED, None);
        }
        // LiveMemory (K289): swapd made the object, so its pages counted
        // against swapd, not the asker - 64 objects of up to MEMORY_MAX
        // each, past any program's own limit, for any program given
        // "swap". Refused since k289-1: swap memory is a session's piece,
        // which the asker makes itself (`taaj::swap::Swap`).
        Some(swap::Request::LiveMemory(_)) => {
            reply_kept(REFUSED, None);
        }
        Some(swap::Request::HeapSession(_)) => {
            // A heap's session (K208): a pager channel of its own, whose
            // sending end the program makes its pieces with, and the
            // session's channel, whose sending end it registers them on.
            let open = sessions.iter().flatten().count();
            let made = if open < SESSIONS_MAX {
                match (sending_end(), sending_end()) {
                    (Some(pager), Some(channel)) => Some((pager, channel)),
                    // One made, not the other: the one closed.
                    (one, other) => {
                        for (ours, given) in one.into_iter().chain(other) {
                            let _ = taaj::close(ours);
                            let _ = taaj::close(given);
                        }
                        None
                    }
                }
            } else {
                None
            };
            match made {
                Some(((session_pager, their_pager), (channel, their_channel))) => {
                    if reply_kept(OK, Some((their_pager, their_channel))) {
                        let session = Session { channel, pager: session_pager, pieces: Vec::new(), parked: false };
                        let at = match sessions.iter().position(Option::is_none) {
                            Some(at) => {
                                sessions[at] = Some(session);
                                at
                            }
                            None => {
                                sessions.push(Some(session));
                                sessions.len() - 1
                            }
                        };
                        if watch(port, channel, key(KIND_SESSION, at)) && watch(port, session_pager, key(KIND_SESSION_PAGER, at)) {
                            // Every program's heap has one (swap-default-1):
                            // said only at a new most that is a power of
                            // two, not once a program.
                            let now = open + 1;
                            if now > *most_sessions {
                                *most_sessions = now;
                                if now.is_power_of_two() {
                                    println!("[swapd] heaps' sessions (K208): {now} open, the most so far");
                                }
                            }
                        } else {
                            // Not watched, it would never be served nor
                            // ended: ended now; its program's heap finds
                            // it closed and takes reserved memory.
                            let_go_session(sessions, at, port);
                        }
                    } else {
                        // Its asker gone before the answer: no session.
                        for handle in [session_pager, their_pager, channel, their_channel] {
                            let _ = taaj::close(handle);
                        }
                    }
                }
                None => {
                    reply_kept(FULL, None);
                }
            }
        }
        Some(swap::Request::Ping(_)) => {
            reply(OK, None);
        }
        Some(swap::Request::Version(_)) => {
            if let Some(answer) = answer {
                let mut out = [0u8; 3];
                out[1..].copy_from_slice(&swap::VERSION.to_le_bytes());
                let _ = taaj::send(answer, &out, &[]);
            }
        }
        _ => {
            reply(REFUSED, None);
        }
    }
    // Nothing a request brings is kept: swapd makes what it reads from.
    for &handle in &handles[..count] {
        let _ = taaj::close(handle);
    }
}

/// A channel swapd reads from, and the end it gives away: swapd's end,
/// and a copy of the other with only SEND and TRANSFER (the original
/// closed) - whoever holds it can send to swapd and end the channel by
/// closing it, never read what swapd is to read (swapd-hostile-1).
fn sending_end() -> Option<(Handle, Handle)> {
    let (theirs, ours) = taaj::channel_create().ok()?;
    let given = taaj::duplicate(theirs, abi::rights::SEND | abi::rights::TRANSFER);
    let _ = taaj::close(theirs);
    match given {
        Ok(given) => Some((ours, given)),
        Err(_) => {
            let _ = taaj::close(ours);
            None
        }
    }
}

/// A session with no pieces yet ended: its keys unbound, its handles
/// closed.
fn let_go_session(sessions: &mut [Option<Session>], at: usize, port: Handle) {
    let Some(session) = sessions[at].take() else { return };
    let _ = taaj::port_unbind(port, key(KIND_SESSION, at));
    let _ = taaj::port_unbind(port, key(KIND_SESSION_PAGER, at));
    let _ = taaj::close(session.channel);
    let _ = taaj::close(session.pager);
}

/// A heap's piece registered (K208): its stretch of the file kept, and
/// the handle kept. FULL if the file has no room, or the program that
/// made the piece has its budget of it in all its sessions (K290);
/// REFUSED for a size under PIECE_MIN or over
/// MEMORY_MAX, one that is not the object's (or a handle that is no
/// memory object, or one without WRITE), a key the session has already, or more pieces than
/// PIECES_MAX. Whether the object is a swap object asking on this
/// session's pager channel cannot be seen from here: if it is not, its
/// pages are never asked of swapd, and its stretch only waits for the
/// session's end.
fn add_piece(session: Option<&mut Session>, piece: swap::Piece, memory: Handle, objects: &mut Vec<Option<Object>>, space: &mut Space, page_size: u64) -> u8 {
    let Some(session) = session else { return REFUSED };
    // The size checked before it is rounded: nothing to overflow.
    if piece.size < PIECE_MIN || piece.size > abi::MEMORY_MAX {
        return REFUSED;
    }
    let Some(bytes) = piece.size.checked_next_multiple_of(page_size) else { return REFUSED };
    if taaj::memory_size(memory).ok() != Some(bytes) || session.object(piece.key).is_some() || session.pieces.len() >= PIECES_MAX {
        return REFUSED;
    }
    // WRITE on it (mail 492): MEMORY_SAME_ACCOUNT needs it, as
    // MEMORY_SUPPLY does to answer the piece's FILLs - a piece without it
    // is refused, not taken as a kernel without the call would make it,
    // with a budget of its own.
    if let Err(taaj::Error::AccessDenied) = taaj::memory_same_account(memory, memory) {
        return REFUSED;
    }
    // Whose it is (K290): the program that made it, asked of the kernel
    // against one piece of each program swapd holds pieces of - the
    // budget is that program's, in all its sessions, not this session's.
    let owner = match space.budgets.admit(bytes, |owner| same_program(objects, owner, memory)) {
        swapkeep::budget::Admit::Owner(owner) => owner,
        swapkeep::budget::Admit::Over { first } => {
            if first {
                println!("[swapd] a program asked for more swap than its budget ({} MiB, in all its sessions): refused, its heap takes other memory", space.budgets.limit() >> 20);
            }
            return FULL;
        }
    };
    let Some(at) = space.file.take(bytes) else {
        space.budgets.release(owner, bytes);
        return FULL;
    };
    let pages = bytes / page_size;
    let Some(counts) = swapkeep::Counts::new(pages) else {
        space.file.give_back(at, bytes);
        space.budgets.release(owner, bytes);
        return FULL;
    };
    let object = Object { memory, at, pages, stored: vec![0; pages.div_ceil(64) as usize], seals: vec![Seal::default(); pages as usize], counts, owner };
    let index = place(objects, object);
    session.pieces.push((piece.key, index));
    OK
}

/// Whether `memory` was made by the program `owner` stands for: asked of
/// the kernel (MEMORY_SAME_ACCOUNT) against that owner's pieces, the
/// first whose object is still there answering. An owner whose every
/// piece has gone (its program ended; its sessions end next) is no one
/// a new piece can be made by. A kernel without the call (UnknownCall;
/// swapd and the kernel are built together, so only one booted by hand)
/// makes every piece an owner of its own - a budget per piece, so in
/// effect none past the file's own limit - and says so once.
fn same_program(objects: &[Option<Object>], owner: usize, memory: Handle) -> bool {
    static SAID: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
    for object in objects.iter().flatten().filter(|object| object.owner == owner && object.memory != 0) {
        match taaj::memory_same_account(object.memory, memory) {
            Ok(same) => return same,
            Err(taaj::Error::PeerClosed) => continue,
            Err(error) => {
                if !SAID.swap(true, core::sync::atomic::Ordering::Relaxed) {
                    println!("[swapd] the kernel cannot say which program made a piece ({error:?}): each piece has a budget of its own");
                }
                return false;
            }
        }
    }
    false
}

/// The budget settings (K290), from /etc/settings if it says them and
/// they are numbers: the share in percent (at most 100), and the cap in
/// MiB. Anything else is the default, said.
fn budget_settings(files: &Files) -> (u64, u64) {
    let mut text = Vec::new();
    let settings = match files.read(SETTINGS, |piece| text.extend_from_slice(piece)) {
        Ok(_) => servicefile::settings::Settings::parse(core::str::from_utf8(&text).unwrap_or("")),
        Err(_) => servicefile::settings::Settings::default(),
    };
    let number = |name: &str, default: u64, most: u64| match settings.get(name) {
        None => default,
        Some(value) => match value.trim().parse::<u64>() {
            Ok(n) if n >= 1 && n <= most => n,
            _ => {
                println!("[swapd] {name}={value} is not a number from 1 to {most}: {default} taken");
                default
            }
        },
    };
    let share = number(SETTING_SHARE, swapkeep::budget::SHARE_DEFAULT, 100);
    let cap = number(SETTING_CAP, swapkeep::budget::CAP_DEFAULT_MIB, FILE_MAX >> 20);
    (share, cap << 20)
}

/// Closes swapd's handles of `which` objects, keeping their places and
/// stretches until `forget`: their frames go now if nothing else holds
/// them.
fn let_go(objects: &mut [Option<Object>], which: impl Iterator<Item = usize>) {
    for at in which {
        if let Some(object) = objects.get_mut(at).and_then(Option::as_mut) {
            if object.memory != 0 {
                let _ = taaj::close(object.memory);
                object.memory = 0;
            }
        }
    }
}

/// A heap's session ended (its program closed it, or ended): every
/// piece given back, after its pages still waiting are written.
fn end_session(sessions: &mut [Option<Session>], at: usize, objects: &mut [Option<Object>], space: &mut Space, keeper: &mut Keeper, port: Handle) {
    let Some(session) = sessions[at].take() else { return };
    // Its keys forgotten first: a binding outlives the handle closed.
    let _ = taaj::port_unbind(port, key(KIND_SESSION, at));
    let _ = taaj::port_unbind(port, key(KIND_SESSION_PAGER, at));
    // The pieces' handles go first, and only then are the pages waiting
    // written: memory may be what ran out, and the file service they
    // are written through may be waiting for some (k208-1's Bug 2).
    // (Since swap-restart-1 swapd's handles do not keep a piece alive -
    // the kernel freed its frames when the program and its mappings
    // went, even while swapd was waiting on the file service; here only
    // swapd's handles are closed.)
    let_go(objects, session.pieces.iter().map(|&(_, object)| object));
    let page_size = keeper.page_size;
    for &(_, object) in &session.pieces {
        forget(objects, space, keeper, object, page_size);
    }
    let _ = taaj::close(session.channel);
    let _ = taaj::close(session.pager);
}
