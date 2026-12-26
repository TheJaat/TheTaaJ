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

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use protocols::imaged::{LoadFile, Prepare, Prepared, Version, VERSION};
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
    let _ = taaj::close(imaged);
    i64::from(failed)
}
