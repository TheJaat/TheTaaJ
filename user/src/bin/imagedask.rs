//! imagedask - asks imaged about programs, as libc's posix_spawn does,
//! and says what it answered (K216). For imaged's test: libc asks only
//! for a dynamic program, so imaged's "not dynamic" is seen only here.
//!
//!   usage: imagedask FILE...
//!
//! Each file is read, sealed into a memory object as posix_spawn seals
//! it, and handed to imaged with Prepare: "imagedask: FILE: not dynamic",
//! "...: an image of N bytes", "...: refused: WHY", or "...: not now:
//! WHY". Then imaged's version is asked; and LoadFile, an unsigned
//! library, asked on "imaged" - which every program that starts programs
//! has - must be refused (k261-macros-2: only on "build-code").
//!
//! Then two Loads whose image this program made itself, its own pager
//! never answering (k261-rest-1), each refused within the second -
//! imaged neither waits on that pager nor reads the image into its
//! memory: "imagedask: Load with a mixed image of its own: refused: WHY"
//! (a sealed page and a page of a clean paged object, composed) and
//! "...with a paged image of its own: refused: WHY" (the clean paged
//! object itself).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use protocols::imaged::{Image, Load, LoadFile, Prepare, Prepared, Version, VERSION};
use taaj::rights::{READ, TRANSFER};
use taaj::{eprintln, println, Handle};

taaj::program!(main);

/// The file's bytes in a new memory object, sealed.
fn sealed(bytes: &[u8]) -> Option<Handle> {
    let memory = taaj::memory_create(bytes.len().max(1) as u64).ok()?;
    let address = taaj::memory_map(memory, true).ok()?;
    // SAFETY: the mapping is at least `bytes.len()` bytes, writable, and
    // unmapped before the seal.
    unsafe { core::slice::from_raw_parts_mut(address, bytes.len()) }.copy_from_slice(bytes);
    let _ = taaj::memory_unmap(address);
    taaj::memory_seal(memory).ok()?;
    Some(memory)
}

/// Sends `message` with `handles` to imaged, and waits for the answer
/// on a channel of its own: the message and the handles that came.
fn ask(imaged: Handle, message: &[u8], mut handles: Vec<Handle>) -> Option<(Vec<u8>, Vec<Handle>)> {
    let (ours, theirs) = taaj::channel_create().ok()?;
    handles.push(theirs);
    taaj::send(imaged, message, &handles).ok()?;
    let mut answer = alloc::vec![0u8; 512];
    let mut given = [0 as Handle; 1];
    // A second: imaged answers at once, or not at all.
    let (n, count) = taaj::receive_until(ours, &mut answer, &mut given, taaj::ticks() + 100).ok()?;
    let _ = taaj::close(ours);
    answer.truncate(n);
    Some((answer, given[..count].to_vec()))
}

fn main() -> i64 {
    let Some(files) = taaj::file_service() else {
        eprintln!("imagedask: started without the file service");
        return 2;
    };
    let Some(imaged) = taaj::services().and_then(|services| services.lookup("imaged").ok()) else {
        eprintln!("imagedask: no imaged to ask");
        return 2;
    };
    let mut failed = false;
    for name in taaj::arguments() {
        let mut bytes = Vec::new();
        if let Err(error) = files.read(&name, |piece| bytes.extend_from_slice(piece)) {
            eprintln!("imagedask: {name}: {}", error.describe());
            failed = true;
            continue;
        }
        let Some(memory) = sealed(&bytes) else {
            eprintln!("imagedask: {name}: no memory for it");
            failed = true;
            continue;
        };
        let Ok(file) = taaj::duplicate(memory, READ | TRANSFER) else { return 3 };
        let _ = taaj::close(memory);
        let mut request = [0u8; 7 + 4095];
        let Some(length) = (Prepare { version: VERSION, flags: 0, length: name.len() as u16, path: &name }).encode(&mut request) else {
            return 3;
        };
        match ask(imaged, &request[..length], alloc::vec![file]) {
            Some((answer, given)) => match Prepared::decode(&answer) {
                Some(Prepared { status: 0, .. }) if given.len() == 1 => {
                    let size = taaj::memory_size(given[0]).unwrap_or(0);
                    // Sealed: a writable mapping is refused.
                    let sealed = taaj::memory_map(given[0], true).is_err();
                    println!("imagedask: {name}: an image of {size} bytes{}", if sealed { ", sealed" } else { ", NOT sealed" });
                    let _ = taaj::close(given[0]);
                }
                Some(Prepared { status: 1, .. }) => println!("imagedask: {name}: not dynamic"),
                Some(Prepared { status: 2, reason }) => println!("imagedask: {name}: refused: {reason}"),
                Some(Prepared { status: 3, reason }) => println!("imagedask: {name}: not now: {reason}"),
                _ => {
                    println!("imagedask: {name}: an answer that is not Prepared");
                    failed = true;
                }
            },
            None => {
                println!("imagedask: {name}: no answer");
                failed = true;
            }
        }
    }
    let mut request = [0u8; 3];
    let length = (Version { version: VERSION }).encode(&mut request).unwrap_or(0);
    match ask(imaged, &request[..length], Vec::new()) {
        Some((answer, _)) if answer.len() == 3 => println!("imagedask: imaged speaks version {}", u16::from_le_bytes([answer[1], answer[2]])),
        _ => {
            println!("imagedask: imaged did not say its version");
            failed = true;
        }
    }
    // LoadFile on "imaged" (k261-macros-2): refused by imaged itself,
    // before it reads anything - an empty images channel and a page as
    // the library are enough to ask.
    let asked = (|| {
        let library = sealed(b"\x7fELF not a library")?;
        let (images_ours, images_theirs) = taaj::channel_create().ok()?;
        let (ours, theirs) = taaj::channel_create().ok()?;
        let mut request = [0u8; 64];
        let length = (LoadFile { version: VERSION, flags: 0, count: 1, length: 7, name: "libx.so" }).encode(&mut request)?;
        taaj::send(imaged, &request[..length], &[theirs, images_theirs, library]).ok()?;
        let mut answer = alloc::vec![0u8; 512];
        let mut given = [0 as Handle; 1];
        let (n, _) = taaj::receive_until(ours, &mut answer, &mut given, taaj::ticks() + 100).ok()?;
        let _ = taaj::close(ours);
        let _ = taaj::close(images_ours);
        answer.truncate(n);
        Some(answer)
    })();
    match asked.as_deref().and_then(Prepared::decode) {
        Some(Prepared { status: 2, reason }) => println!("imagedask: LoadFile on imaged: refused: {reason}"),
        Some(Prepared { status, reason }) => {
            println!("imagedask: LoadFile on imaged: answered {status} ({reason}), NOT refused");
            failed = true;
        }
        None => {
            println!("imagedask: LoadFile on imaged: no answer");
            failed = true;
        }
    }
    // Images of its own, paged by itself (k261-rest-1). The pager's end
    // is kept open and never read: a page asked of it never comes.
    let page = taaj::page_size();
    let made = (|| {
        let (pager_ours, pager_theirs) = taaj::channel_create().ok()?;
        let paged = taaj::memory_paged_flags(2 * page, pager_theirs, 1, abi::pager::CLEAN).ok()?;
        let plain = sealed(&alloc::vec![0x5a; page as usize])?;
        let mixed = taaj::memory_compose(&[(paged, 0, 1), (plain, 0, 1)]).ok()?;
        Some((pager_ours, paged, mixed))
    })();
    let Some((pager, paged, mixed)) = made else {
        println!("imagedask: could not make an image of its own");
        return 1;
    };
    for (what, image) in [("a mixed image", mixed), ("a paged image", paged)] {
        let asked = (|| {
            let (images_ours, images_theirs) = taaj::channel_create().ok()?;
            let (ours, theirs) = taaj::channel_create().ok()?;
            let mut message = [0u8; 8];
            let length = (Image { index: 0, global: 1 }).encode(&mut message)?;
            let handle = taaj::duplicate(image, READ | TRANSFER).ok()?;
            taaj::send(images_ours, &message[..length], &[handle]).ok()?;
            let mut request = [0u8; 64];
            // Load's version 2: no thread-local reserve after the images.
            let length = (Load { version: 2, flags: 0, count: 1, length: 7, name: "libx.so" }).encode(&mut request)?;
            let started = taaj::monotonic_ns();
            taaj::send(imaged, &request[..length], &[theirs, images_theirs]).ok()?;
            let mut answer = alloc::vec![0u8; 512];
            let mut given = [0 as Handle; 1];
            let answered = taaj::receive_until(ours, &mut answer, &mut given, taaj::ticks() + 100).ok().map(|(n, _)| n);
            let _ = taaj::close(ours);
            let _ = taaj::close(images_ours);
            answered.map(|n| {
                answer.truncate(n);
                (answer, (taaj::monotonic_ns() - started) / 1000)
            })
        })();
        match asked.as_ref().and_then(|(answer, us)| Prepared::decode(answer).map(|p| (p, *us))) {
            Some((Prepared { status: 2, reason }, us)) => println!("imagedask: Load with {what} of its own: refused: {reason} ({us} us)"),
            Some((Prepared { status, reason }, _)) => {
                println!("imagedask: Load with {what} of its own: answered {status} ({reason}), NOT refused");
                failed = true;
            }
            None => {
                println!("imagedask: Load with {what} of its own: no answer within the second");
                failed = true;
            }
        }
    }
    let _ = taaj::close(pager);
    let _ = taaj::close(imaged);
    i64::from(failed)
}
