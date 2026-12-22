//! swapd - the swap service (E5).
//!
//! A program asks for swap memory on "swap" (`taaj::swap::Swap`): swapd
//! makes a paged object (K88) of that size, with itself as its pager,
//! and hands it over. The program maps it writable and uses it as any
//! memory. When the machine runs short, the kernel sends each page it
//! takes to swapd first (`pager::STORE`), and swapd writes it into its
//! file, /var/swap, at the page's place; when the page is touched again the
//! kernel asks for it (`pager::FILL`), and swapd reads it back - or
//! gives zeros, for a page never stored.
//!
//! Each object has a stretch of the file of its own, its size, given
//! when it is made and given back when its program closes the `life`
//! channel (or ends): a later object may then use it. The file never
//! grows past FILE_MAX.
//!
//! The pager channel is read before requests: the kernel's messages for
//! one page come in order (a STORE before the FILL that follows it), and
//! a page it waits for holds a program up.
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
use taaj::files::Files;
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

/// Pages kept at most before they are written: 256 KiB of 4 KiB pages.
const BATCH: usize = 64;

/// A page to keep, not written yet: where in the file, whose (key and
/// page), and where its bytes are in the batch.
struct Pending {
    at: u64,
    key: u64,
    page: u64,
    from: usize,
}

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

/// One object handed out, or a heap's piece registered (K208).
struct Object {
    memory: Handle,
    /// The channel whose closing gives it back: 0 for a heap's piece,
    /// which goes with its session.
    life: Handle,
    /// The key the kernel asks for it with on swapd's own pager channel
    /// (a `Memory` object's): never used twice, so that an object given
    /// back - whose program may still map it - never reaches the next
    /// object's pages (k208-1 review, 4). None for a heap's piece.
    global: Option<u64>,
    /// Where its stretch of the file starts, and how many pages.
    at: u64,
    pages: u64,
    /// The pages stored in the file, a bit each.
    stored: Vec<u64>,
    /// Each stored page's seal (K183).
    seals: Vec<Seal>,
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

/// Writes the pages waiting to be kept: sorted by where they go, each
/// run of pages side by side in the file written in one request. A page
/// whose write fails is forgotten (it comes back as zeros), and said.
fn write_pending(files: &Files, pending: &mut Vec<Pending>, data: &mut Vec<u8>, objects: &mut [Option<Object>], page_size: u64) {
    pending.sort_by_key(|page| page.at);
    let mut run: Vec<u8> = Vec::new();
    let mut first = 0;
    while first < pending.len() {
        let mut last = first;
        while last + 1 < pending.len() && pending[last + 1].at == pending[last].at + page_size {
            last += 1;
        }
        run.clear();
        for page in &pending[first..=last] {
            run.extend_from_slice(&data[page.from..page.from + page_size as usize]);
        }
        if let Err(error) = files.write_from(FILE, pending[first].at, &run) {
            println!("[swapd] {} pages not kept: {}", last - first + 1, error.describe());
            for page in &pending[first..=last] {
                if let Some(object) = objects.get_mut(page.key as usize).and_then(Option::as_mut) {
                    object.mark(page.page, false);
                }
            }
        }
        first = last + 1;
    }
    pending.clear();
    data.clear();
}

/// Answers a FILL: the page from the file if it was kept there, else
/// zeros. A frame may take a moment, memory being short: the kernel
/// gives pages back as it makes room.
fn fill(files: &Files, sealer: &Sealer, object: &Object, offset: u64, page: &mut [u8]) {
    page.fill(0);
    let n = offset / page.len() as u64;
    if object.is_stored(n) {
        let mut at = 0;
        while at < page.len() {
            let mut got = 0;
            let read = files.read_from(FILE, object.at + offset + at as u64, |piece| {
                let room = (page.len() - at).min(piece.len());
                page[at..at + room].copy_from_slice(&piece[..room]);
                got = room;
            });
            if read.is_err() || got == 0 {
                println!("[swapd] a page could not be read back: zeros");
                break;
            }
            at += got;
        }
        if at == page.len() && !sealer.open(object.at + offset, page, &object.seals[n as usize]) {
            // Changed in the file since it was written: not given as it
            // is. The program's page is lost, as a page a disk cannot
            // read is, and said so.
            println!("[swapd] a page in /{FILE} is not as it was written: its check failed - zeros");
            page.fill(0);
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
        Ok(()) | Err(taaj::Error::OutOfMemory) => {}
        Err(error) => println!("[swapd] a page not given: {error:?}"),
    }
}

/// The file's stretches, given and given back.
struct Space {
    /// Stretches given back: (start, bytes).
    free: Vec<(u64, u64)>,
    /// Where nothing has been given yet.
    end: u64,
}

impl Space {
    /// A stretch of `bytes`: a free one that is big enough, or more of
    /// the file. None if the file would grow past FILE_MAX.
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
        if start + bytes > FILE_MAX {
            return None;
        }
        self.end += bytes;
        Some(start)
    }

    fn give_back(&mut self, start: u64, bytes: u64) {
        self.free.push((start, bytes));
    }
}

/// The most heap sessions at once (K208): each is two of the handles
/// swapd waits on, and `object_wait` takes 256 at most - room left for
/// the requests, the pager and memory asked for by `Memory`.
const SESSIONS_MAX: usize = 90;
/// The most objects asked for by `Memory` at once: one handle waited on
/// each. With the sessions: 2 + 64 + 180 = 246 of the 256.
const MEMORY_OBJECTS_MAX: usize = 64;
/// The most pieces one session may have, and all sessions together:
/// each is a handle of swapd's, whose table takes 1024 (k208-1 review,
/// 2: a session of one-page pieces filled it, and swapd ended).
const PIECES_MAX: usize = 64;
const PIECES_TOTAL_MAX: usize = 256;
/// The smallest piece: the heap's own smallest growth.
const PIECE_MIN: u64 = 1 << 20;
/// The most of the file one session may keep: half of it, so that one
/// program cannot take all of swap.
const SESSION_BYTES_MAX: u64 = FILE_MAX / 2;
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
    /// The bytes of the file its pieces keep.
    bytes: u64,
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
/// for the next. Its pages still waiting must have been written first
/// (`Keeper::write`), so that the stretch is not reused under them.
fn forget(objects: &mut [Option<Object>], space: &mut Space, at: usize, page_size: u64) {
    if let Some(object) = objects.get_mut(at).and_then(Option::take) {
        if object.memory != 0 {
            let _ = taaj::close(object.memory);
        }
        if object.life != 0 {
            let _ = taaj::close(object.life);
        }
        space.give_back(object.at, object.pages * page_size);
    }
}

/// The swap pages' bookkeeping, shared by the pager channels.
struct Keeper {
    files: Files,
    sealer: Sealer,
    page_size: u64,
    page: Vec<u8>,
    message: Vec<u8>,
    pending: Vec<Pending>,
    data: Vec<u8>,
}

impl Keeper {
    /// Everything waiting on `pager`, in order: STOREs gathered, a FILL
    /// answered after them. `object` says which object a message's key
    /// is (its place in `objects`). False if `pager` cannot be read.
    fn serve(&mut self, pager: Handle, objects: &mut [Option<Object>], turn: usize, object: impl Fn(u64) -> Option<usize>) -> bool {
        let page_size = self.page_size;
        for _ in 0..turn {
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
                                self.pending.push(Pending { at, key: index as u64, page: offset / page_size, from: self.data.len() });
                                self.data.extend_from_slice(bytes);
                                object.mark(offset / page_size, true);
                            }
                        }
                        if self.pending.len() >= BATCH {
                            self.write(objects);
                        }
                    }
                    abi::pager::FILL => {
                        self.write(objects);
                        if let Some(object) = at_object.and_then(|index| objects.get_mut(index)).and_then(Option::as_mut).filter(inside) {
                            fill(&self.files, &self.sealer, object, offset, &mut self.page);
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
        self.write(objects);
        true
    }

    fn write(&mut self, objects: &mut [Option<Object>]) {
        write_pending(&self.files, &mut self.pending, &mut self.data, objects, self.page_size);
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
    // The key (K183): no swap without one - pages are never written as
    // they are.
    let Some(sealer) = Sealer::new() else {
        println!("[swapd] no random key to seal pages with: no swap");
        return 2;
    };
    // The kernel asks on `ask`; swapd reads `pager`.
    let Ok((ask, pager)) = taaj::channel_create() else { return 3 };
    let page_size = taaj::page_size();
    let mut objects: Vec<Option<Object>> = Vec::new();
    let mut sessions: Vec<Option<Session>> = Vec::new();
    let mut space = Space { free: Vec::new(), end: 0 };
    let mut keeper = Keeper {
        files,
        sealer,
        page_size,
        page: vec![0u8; page_size as usize],
        message: vec![0u8; abi::pager::HEADER + page_size as usize],
        // Pages to keep, not written yet, and their bytes.
        pending: Vec::with_capacity(BATCH),
        data: Vec::with_capacity(BATCH * page_size as usize),
    };
    println!("[swapd] ready: memory swapped to /{FILE}, up to {} MiB, each page encrypted with a key made at boot", FILE_MAX >> 20);
    // Requests are read whole, however big, with every handle they
    // bring: a message that did not fit would stay in the channel and
    // be found ready again for ever (k208-1 review, 1).
    let mut request = vec![0u8; abi::MESSAGE_MAX as usize];
    let mut next_global: u64 = 0;
    // Whose turn is first among the sessions: object_wait answers the
    // first ready, and one session must not keep the others waiting.
    let mut turn = 0usize;
    loop {
        // What to wait on: the pager's channel, requests, each object's
        // life, and each heap session's pager channel and session (K208).
        let mut waiting = vec![pager, requests];
        let lives: Vec<usize> = objects.iter().enumerate().filter_map(|(key, object)| object.as_ref().filter(|object| object.life != 0).map(|_| key)).collect();
        waiting.extend(lives.iter().map(|&key| objects[key].as_ref().map_or(0, |object| object.life)));
        let mut live_sessions: Vec<usize> = sessions.iter().enumerate().filter_map(|(at, session)| session.as_ref().map(|_| at)).collect();
        if !live_sessions.is_empty() {
            turn = turn.wrapping_add(1);
            let first = turn % live_sessions.len();
            live_sessions.rotate_left(first);
        }
        for &at in &live_sessions {
            if let Some(session) = &sessions[at] {
                waiting.push(session.pager);
                waiting.push(session.channel);
            }
        }
        let pieces_now: usize = sessions.iter().flatten().map(|session| session.pieces.len()).sum();
        let ready = match taaj::object_wait(&waiting) {
            Ok(ready) => ready,
            // Never expected (room is kept for every handle): said, a
            // tick waited, and on - swapd ending would take every
            // program's swap with it (k208-1 review, 5).
            Err(error) => {
                println!("[swapd] cannot wait on {} handles: {error:?}", waiting.len());
                taaj::sleep(1);
                continue;
            }
        };

        if ready == 0 {
            // Everything the kernel has sent, in order. Pages to keep are
            // gathered and written together - a request to the file
            // service is a commit, and one a page made swap crawl - but
            // always before a FILL is answered, which may want one. Only
            // the kernel sends on this channel.
            let globals: Vec<(u64, usize)> = objects.iter().enumerate().filter_map(|(at, object)| object.as_ref().and_then(|object| object.global).map(|key| (key, at))).collect();
            if !keeper.serve(pager, &mut objects, usize::MAX, |key| globals.iter().find(|&&(k, _)| k == key).map(|&(_, at)| at)) {
                return 5;
            }
        } else if ready == 1 {
            let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
            let (n, count) = match taaj::receive(requests, &mut request, &mut handles) {
                Ok(got) => got,
                Err(error) => {
                    // No room in swapd's table for its handles: the
                    // limits keep this from happening; if it does, a
                    // tick waited rather than a spin, and on.
                    println!("[swapd] a request could not be read: {error:?}");
                    taaj::sleep(1);
                    continue;
                }
            };
            let answer = handles.first().copied().filter(|_| count >= 1);
            // The answer sent; false if it could not be - the handle
            // with it then still swapd's (k208-1 review, 3).
            let reply = |status: u8, memory: Option<Handle>| -> bool {
                let Some(answer) = answer else { return false };
                let mut out = [0u8; 4];
                let Some(length) = (swap::Given { status }).encode(&mut out) else { return false };
                let given: Vec<Handle> = memory.into_iter().collect();
                taaj::send(answer, &out[..length], &given).is_ok()
            };
            // The handles kept from this request: not closed below.
            let mut kept = [false; abi::MESSAGE_HANDLES_MAX as usize];
            match (swap::Request::decode(&request[..n]), count) {
                (Some(swap::Request::Memory(swap::Memory { size })), 2) if size > 0 && size <= abi::MEMORY_MAX => {
                    let bytes = size.next_multiple_of(page_size);
                    let room = waiting.len() < abi::WAIT_HANDLES_MAX as usize && lives.len() < MEMORY_OBJECTS_MAX;
                    let key = next_global;
                    let made = if room { space.take(bytes).map(|at| (at, taaj::memory_paged(bytes, ask, key, true))) } else { None };
                    match made {
                        Some((at, Ok(memory))) => match taaj::duplicate(memory, abi::rights::READ | abi::rights::WRITE | abi::rights::TRANSFER) {
                            Ok(theirs) => {
                                if reply(OK, Some(theirs)) {
                                    next_global += 1;
                                    let pages = bytes / page_size;
                                    let object = Object {
                                        memory,
                                        life: handles[1],
                                        global: Some(key),
                                        at,
                                        pages,
                                        stored: vec![0; pages.div_ceil(64) as usize],
                                        seals: vec![Seal::default(); pages as usize],
                                    };
                                    place(&mut objects, object);
                                    kept[1] = true;
                                } else {
                                    let _ = taaj::close(theirs);
                                    let _ = taaj::close(memory);
                                    space.give_back(at, bytes);
                                }
                            }
                            Err(_) => {
                                let _ = taaj::close(memory);
                                space.give_back(at, bytes);
                                reply(REFUSED, None);
                            }
                        },
                        Some((at, Err(_))) => {
                            space.give_back(at, bytes);
                            reply(REFUSED, None);
                        }
                        None => {
                            reply(FULL, None);
                        }
                    }
                }
                (Some(swap::Request::Heap(_)), 2) => {
                    // A heap's session (K208): a pager channel of its own,
                    // whose sending end the program makes its pieces with.
                    let room = waiting.len() + 2 <= abi::WAIT_HANDLES_MAX as usize && live_sessions.len() < SESSIONS_MAX;
                    let made = if room { taaj::channel_create().ok() } else { None };
                    match made {
                        Some((theirs_ask, session_pager)) => match taaj::duplicate(theirs_ask, abi::rights::SEND | abi::rights::TRANSFER) {
                            Ok(given) => {
                                let _ = taaj::close(theirs_ask);
                                if reply(OK, Some(given)) {
                                    let session = Session { channel: handles[1], pager: session_pager, pieces: Vec::new(), bytes: 0 };
                                    match sessions.iter().position(Option::is_none) {
                                        Some(at) => sessions[at] = Some(session),
                                        None => sessions.push(Some(session)),
                                    }
                                    kept[1] = true;
                                    println!("[swapd] a heap's session opened (K208): {} open", live_sessions.len() + 1);
                                } else {
                                    // Its asker gone before the answer: no session.
                                    let _ = taaj::close(given);
                                    let _ = taaj::close(session_pager);
                                }
                            }
                            Err(_) => {
                                let _ = taaj::close(theirs_ask);
                                let _ = taaj::close(session_pager);
                                reply(REFUSED, None);
                            }
                        },
                        None => {
                            reply(FULL, None);
                        }
                    }
                }
                (Some(swap::Request::Ping(_)), _) => {
                    reply(OK, None);
                }
                (Some(swap::Request::Version(_)), _) => {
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
            for (at, &handle) in handles[..count].iter().enumerate() {
                if !kept[at] {
                    let _ = taaj::close(handle);
                }
            }
        } else if ready < 2 + lives.len() {
            // An object's life: its program closed it, or ended - or sent
            // something on it, which is not for swapd: the object is given
            // back then too, as a message left unread would be found ready
            // for ever (k208-1 review, 1).
            let key = lives[ready - 2];
            let mut nothing = [0u8; 1];
            let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
            match taaj::receive(waiting[ready], &mut nothing, &mut handles) {
                Ok((_, count)) => {
                    for &handle in &handles[..count] {
                        let _ = taaj::close(handle);
                    }
                }
                Err(_) => {
                    // Its frames let go of first, then its pages still
                    // waiting written: its stretch of the file may go to
                    // the next object at once.
                    let_go(&mut objects, core::iter::once(key));
                    keeper.write(&mut objects);
                    forget(&mut objects, &mut space, key, page_size);
                }
            }
        } else {
            // A heap session's: its pager channel, or the session itself.
            let which = ready - 2 - lives.len();
            let at = live_sessions[which / 2];
            let Some(session) = sessions[at].as_ref() else { continue };
            if which % 2 == 0 {
                let pieces = session.pieces.clone();
                // Its program can send on it too: anything that is not a
                // page's message (too big, with handles) ends the session.
                if !keeper.serve(session.pager, &mut objects, SESSION_TURN, |key| pieces.iter().find(|&&(k, _)| k == key).map(|&(_, object)| object)) {
                    end_session(&mut sessions, at, &mut objects, &mut space, &mut keeper);
                }
                continue;
            }
            let mut message = [0u8; 32];
            let mut handles = [0u64; 2];
            match taaj::receive(session.channel, &mut message, &mut handles) {
                // Closed - or anything that is not a request of the
                // protocol's size: a message left unread would be found
                // ready for ever, ahead of every later session (k208-1
                // review, 1). The session ends.
                Err(_) => end_session(&mut sessions, at, &mut objects, &mut space, &mut keeper),
                Ok((n, count)) => {
                    let status = match (swap::Request::decode(&message[..n]), count) {
                        (Some(swap::Request::Piece(piece)), 2) if pieces_now < PIECES_TOTAL_MAX => {
                            add_piece(sessions[at].as_mut(), piece, handles[1], &mut objects, &mut space, page_size)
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
                }
            }
        }
    }
}

/// A heap's piece registered (K208): its stretch of the file kept, and
/// the handle kept. FULL if the file has no room, or the session has
/// its share of it; REFUSED for a size under PIECE_MIN or over
/// MEMORY_MAX, one that is not the object's (or a handle that is no
/// memory object), a key the session has already, or more pieces than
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
    if session.bytes + bytes > SESSION_BYTES_MAX {
        return FULL;
    }
    let Some(at) = space.take(bytes) else { return FULL };
    let pages = bytes / page_size;
    let object = Object { memory, life: 0, global: None, at, pages, stored: vec![0; pages.div_ceil(64) as usize], seals: vec![Seal::default(); pages as usize] };
    let index = place(objects, object);
    session.pieces.push((piece.key, index));
    session.bytes += bytes;
    OK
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
fn end_session(sessions: &mut [Option<Session>], at: usize, objects: &mut [Option<Object>], space: &mut Space, keeper: &mut Keeper) {
    let Some(session) = sessions[at].take() else { return };
    // The pieces' frames go first - the program's mappings went with it,
    // so swapd's handles are the last - and only then are the pages
    // waiting written: memory may be what ran out, and the file service
    // they are written through may be waiting for some (k208-1's Bug 2).
    let_go(objects, session.pieces.iter().map(|&(_, object)| object));
    keeper.write(objects);
    for &(_, object) in &session.pieces {
        forget(objects, space, object, keeper.page_size);
    }
    let _ = taaj::close(session.channel);
    let _ = taaj::close(session.pager);
}
