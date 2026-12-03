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
//! by the audited library (the Era's rule for real secrets, K177), with a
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

use crypto::{Audited, Suite};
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
        let tag = Audited::chacha20poly1305_seal(&self.key, &nonce_bytes(nonce), &at.to_le_bytes(), page);
        Seal { nonce, tag }
    }

    /// Decrypts `page`, read from `at`: false - and `page` not to be
    /// used - if it is not what was sealed there.
    fn open(&self, at: u64, page: &mut [u8], seal: &Seal) -> bool {
        Audited::chacha20poly1305_open(&self.key, &nonce_bytes(seal.nonce), &at.to_le_bytes(), page, &seal.tag).is_ok()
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

/// One object handed out.
struct Object {
    memory: Handle,
    life: Handle,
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
    for attempt in 0..50 {
        match taaj::memory_supply(object.memory, offset, page) {
            Err(taaj::Error::OutOfMemory) if attempt < 49 => taaj::sleep(1),
            Err(error) => {
                println!("[swapd] a page not given: {error:?}");
                break;
            }
            Ok(()) => break,
        }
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
    let Some(mut sealer) = Sealer::new() else {
        println!("[swapd] no random key to seal pages with: no swap");
        return 2;
    };
    // The kernel asks on `ask`; swapd reads `pager`.
    let Ok((ask, pager)) = taaj::channel_create() else { return 3 };
    let page_size = taaj::page_size();
    let mut objects: Vec<Option<Object>> = Vec::new();
    let mut space = Space { free: Vec::new(), end: 0 };
    let mut page = vec![0u8; page_size as usize];
    let mut message = vec![0u8; abi::pager::HEADER + page_size as usize];
    // Pages to keep, not written yet, and their bytes.
    let mut pending: Vec<Pending> = Vec::with_capacity(BATCH);
    let mut data: Vec<u8> = Vec::with_capacity(BATCH * page_size as usize);
    println!("[swapd] ready: memory swapped to /{FILE}, up to {} MiB, each page encrypted with a key made at boot", FILE_MAX >> 20);
    loop {
        // What to wait on: the pager's channel, requests, and each
        // object's life.
        let mut waiting = vec![pager, requests];
        let lives: Vec<usize> = objects.iter().enumerate().filter_map(|(key, object)| object.as_ref().map(|_| key)).collect();
        waiting.extend(lives.iter().map(|&key| objects[key].as_ref().map_or(0, |object| object.life)));
        let Ok(ready) = taaj::object_wait(&waiting) else { return 4 };

        if ready == 0 {
            // Everything the kernel has sent, in order. Pages to keep are
            // gathered and written together - a request to the file
            // service is a commit, and one a page made swap crawl - but
            // always before a FILL is answered, which may want one.
            loop {
                let Ok((n, _)) = taaj::receive(pager, &mut message, &mut []) else { return 5 };
                if let Some((kind, key, offset)) = abi::pager::decode(&message[..n]) {
                    match kind {
                        abi::pager::STORE if n == abi::pager::HEADER + page_size as usize => {
                            if let Some(object) = objects.get_mut(key as usize).and_then(Option::as_mut).filter(|object| offset / page_size < object.pages) {
                                let at = object.at + offset;
                                let bytes = &mut message[abi::pager::HEADER..n];
                                object.seals[(offset / page_size) as usize] = sealer.seal(at, bytes);
                                pending.push(Pending { at, key, page: offset / page_size, from: data.len() });
                                data.extend_from_slice(bytes);
                                object.mark(offset / page_size, true);
                            }
                            if pending.len() >= BATCH {
                                write_pending(&files, &mut pending, &mut data, &mut objects, page_size);
                            }
                        }
                        abi::pager::FILL => {
                            write_pending(&files, &mut pending, &mut data, &mut objects, page_size);
                            if let Some(object) = objects.get(key as usize).and_then(Option::as_ref).filter(|object| offset / page_size < object.pages) {
                                fill(&files, &sealer, object, offset, &mut page);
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
            write_pending(&files, &mut pending, &mut data, &mut objects, page_size);
        } else if ready == 1 {
            let mut request = [0u8; 32];
            let mut handles = [0u64; 2];
            let Ok((n, count)) = taaj::receive(requests, &mut request, &mut handles) else { return 6 };
            let answer = handles.first().copied().filter(|_| count >= 1);
            let reply = |status: u8, memory: Option<Handle>| {
                if let Some(answer) = answer {
                    let mut out = [0u8; 4];
                    if let Some(length) = (swap::Given { status }).encode(&mut out) {
                        let given: Vec<Handle> = memory.into_iter().collect();
                        let _ = taaj::send(answer, &out[..length], &given);
                    }
                }
            };
            match (swap::Request::decode(&request[..n]), count) {
                (Some(swap::Request::Memory(swap::Memory { size })), 2) if size > 0 && size <= abi::MEMORY_MAX => {
                    let bytes = size.next_multiple_of(page_size);
                    let key = objects.iter().position(Option::is_none).unwrap_or(objects.len());
                    let made = space.take(bytes).map(|at| (at, taaj::memory_paged(bytes, ask, key as u64, true)));
                    match made {
                        Some((at, Ok(memory))) => match taaj::duplicate(memory, abi::rights::READ | abi::rights::WRITE | abi::rights::TRANSFER) {
                            Ok(theirs) => {
                                let pages = bytes / page_size;
                                let object = Object {
                                    memory,
                                    life: handles[1],
                                    at,
                                    pages,
                                    stored: vec![0; pages.div_ceil(64) as usize],
                                    seals: vec![Seal::default(); pages as usize],
                                };
                                if key == objects.len() {
                                    objects.push(Some(object));
                                } else {
                                    objects[key] = Some(object);
                                }
                                reply(OK, Some(theirs));
                                let _ = taaj::close(handles[0]);
                                continue;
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
                        None => reply(FULL, None),
                    }
                }
                (Some(swap::Request::Ping(_)), _) => reply(OK, None),
                (Some(swap::Request::Version(_)), _) => {
                    if let Some(answer) = answer {
                        let mut out = [0u8; 3];
                        out[1..].copy_from_slice(&swap::VERSION.to_le_bytes());
                        let _ = taaj::send(answer, &out, &[]);
                    }
                }
                _ => reply(REFUSED, None),
            }
            for &handle in &handles[..count] {
                let _ = taaj::close(handle);
            }
        } else {
            // An object's life: its program closed it, or ended. Anything
            // else sent on it is not for swapd.
            let key = lives[ready - 2];
            let mut nothing = [0u8; 1];
            if let Err(taaj::Error::PeerClosed) = taaj::receive(waiting[ready], &mut nothing, &mut []) {
                // Its pages still waiting written first: its stretch of
                // the file may go to the next object at once.
                write_pending(&files, &mut pending, &mut data, &mut objects, page_size);
                if let Some(object) = objects[key].take() {
                    let _ = taaj::close(object.memory);
                    let _ = taaj::close(object.life);
                    space.give_back(object.at, object.pages * page_size);
                }
            }
        }
    }
}
