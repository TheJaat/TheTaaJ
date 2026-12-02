//! swapd - the swap service (E5).
//!
//! A program asks for swap memory on "swap" (`taaj::swap::Swap`): swapd
//! makes a paged object (K88) of that size, with itself as its pager,
//! and hands it over. The program maps it writable and uses it as any
//! memory. When the machine runs short, the kernel sends each page it
//! takes to swapd first (`pager::STORE`), and swapd writes it into its
//! file, /swap, at the page's place; when the page is touched again the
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

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;

use protocols::swap;
use taaj::files::Files;
use taaj::{println, Handle};

taaj::program!(main);

/// The file the pages are kept in.
const FILE: &str = "swap";
/// The most the file may hold: 1 GiB.
const FILE_MAX: u64 = 1 << 30;
/// What a request is answered.
const OK: u8 = 0;
const FULL: u8 = 1;
const REFUSED: u8 = 2;

/// One object handed out.
struct Object {
    memory: Handle,
    life: Handle,
    /// Where its stretch of the file starts, and how many pages.
    at: u64,
    pages: u64,
    /// The pages stored in the file, a bit each.
    stored: Vec<u64>,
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
    if files.write(FILE, &[]).is_err() {
        println!("[swapd] cannot make /{FILE}: no swap");
        return 2;
    }
    // The kernel asks on `ask`; swapd reads `pager`.
    let Ok((ask, pager)) = taaj::channel_create() else { return 3 };
    let page_size = taaj::page_size();
    let mut objects: Vec<Option<Object>> = Vec::new();
    let mut space = Space { free: Vec::new(), end: 0 };
    let mut page = vec![0u8; page_size as usize];
    let mut message = vec![0u8; abi::pager::HEADER + page_size as usize];
    println!("[swapd] ready: memory swapped to /{FILE}, up to {} MiB", FILE_MAX >> 20);
    loop {
        // What to wait on: the pager's channel, requests, and each
        // object's life.
        let mut waiting = vec![pager, requests];
        let lives: Vec<usize> = objects.iter().enumerate().filter_map(|(key, object)| object.as_ref().map(|_| key)).collect();
        waiting.extend(lives.iter().map(|&key| objects[key].as_ref().map_or(0, |object| object.life)));
        let Ok(ready) = taaj::object_wait(&waiting) else { return 4 };

        if ready == 0 {
            let Ok((n, _)) = taaj::receive(pager, &mut message, &mut []) else { return 5 };
            let Some((kind, key, offset)) = abi::pager::decode(&message[..n]) else { continue };
            let Some(object) = objects.get_mut(key as usize).and_then(Option::as_mut) else { continue };
            let n_page = offset / page_size;
            if n_page >= object.pages {
                continue;
            }
            let (word, bit) = ((n_page / 64) as usize, 1u64 << (n_page % 64));
            match kind {
                abi::pager::STORE if n == abi::pager::HEADER + page_size as usize => {
                    match files.write_from(FILE, object.at + offset, &message[abi::pager::HEADER..n]) {
                        Ok(_) => object.stored[word] |= bit,
                        Err(error) => println!("[swapd] a page not kept: {}", error.describe()),
                    }
                }
                abi::pager::FILL => {
                    page.fill(0);
                    if object.stored[word] & bit != 0 {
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
                    }
                    // A frame may take a moment, memory being short: the
                    // kernel gives pages back as it makes room.
                    for attempt in 0..50 {
                        match taaj::memory_supply(object.memory, offset, &page) {
                            Err(taaj::Error::OutOfMemory) if attempt < 49 => taaj::sleep(1),
                            Err(error) => {
                                println!("[swapd] a page not given: {error:?}");
                                break;
                            }
                            Ok(()) => break,
                        }
                    }
                }
                _ => {}
            }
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
                        Some((at, Ok(memory))) => match taaj::duplicate(memory, abi::rights::READ | abi::rights::WRITE | abi::rights::DUPLICATE) {
                            Ok(theirs) => {
                                let pages = bytes / page_size;
                                let object = Object { memory, life: handles[1], at, pages, stored: vec![0; pages.div_ceil(64) as usize] };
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
                if let Some(object) = objects[key].take() {
                    let _ = taaj::close(object.memory);
                    let _ = taaj::close(object.life);
                    space.give_back(object.at, object.pages * page_size);
                }
            }
        }
    }
}
