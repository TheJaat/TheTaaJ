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
//! Then paged objects of its own, its own pager never answering
//! (k261-rest-1, clean-pager-1): a clean one is refused AccessDenied
//! (only the file services hold the clean-pages right) - "imagedask: a
//! clean paged object of its own: refused, AccessDenied" - and no mixed
//! image can be composed of a swap object ("...a mixed image of its own:
//! not composed"). A swap object, its every page asked of this program,
//! is handed to imaged as a Prepare's program file and as a Load's image,
//! each refused within the second - imaged neither waits on that pager
//! nor reads the object: "imagedask: Prepare with a paged program file of
//! its own: refused: WHY (N us)", "imagedask: Load with a paged image of
//! its own: refused: WHY (N us)". Between the two, BURST more such Prepares, all
//! refused ("imagedask: 20 more Prepares with a paged program file of
//! its own: all refused" - imaged's log says them at most once a
//! second), and a Prepare with a file it did not seal: "imagedask:
//! Prepare with an unsealed program file of its own: refused: WHY (N us)".

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use protocols::imaged::{Image, Load, LoadFile, Prepare, Prepared, Version, VERSION};
use taaj::rights::{READ, TRANSFER};
use taaj::{eprintln, println, Handle};

taaj::program!(main);

/// Prepares with a paged program file sent after the first, at once.
const BURST: usize = 20;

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
    // Paged objects of its own (k261-rest-1, clean-pager-1). The pager's
    // end is kept open and never read: a page asked of it never comes.
    let page = taaj::page_size();
    let Ok((pager, pager_theirs)) = taaj::channel_create() else { return 3 };
    // A clean object is the file services' alone (clean-pager-1): asked
    // with no clean-pages handle, and with a handle of another kind
    // (its own channel) in its place, the kernel refuses both.
    let without = taaj::memory_paged_clean(2 * page, pager_theirs, 1, 0);
    let other = taaj::memory_paged_clean(2 * page, pager_theirs, 1, pager);
    match (without, other) {
        (Err(taaj::Error::AccessDenied), Err(taaj::Error::AccessDenied)) => println!("imagedask: a clean paged object of its own: refused, AccessDenied"),
        (without, other) => {
            println!("imagedask: a clean paged object of its own: NOT refused AccessDenied ({:?}, {:?})", without.err(), other.err());
            failed = true;
        }
    }
    // A swap object (no ZERO: every page is asked of its pager), which
    // anyone may make - its pages counted against itself.
    let Ok(paged) = taaj::memory_paged_flags(2 * page, pager_theirs, 1, abi::pager::SWAP) else {
        println!("imagedask: could not make a paged object of its own");
        return 1;
    };
    let _ = taaj::close(pager_theirs);
    // No mixed image without a clean object: a swap object is no piece.
    match sealed(&alloc::vec![0x5a; page as usize]).map(|plain| taaj::memory_compose(&[(paged, 0, 1), (plain, 0, 1)])) {
        Some(Err(_)) => println!("imagedask: a mixed image of its own: not composed"),
        Some(Ok(_)) => {
            println!("imagedask: a mixed image of its own: composed of a swap object");
            failed = true;
        }
        None => return 3,
    }
    // Asks imaged with `request` and the handles `with` makes of the
    // answer's channel: the answer and how long it took, in
    // microseconds - or None after a second.
    let timed = |request: &[u8], with: &dyn Fn(Handle) -> Vec<Handle>| -> Option<(Vec<u8>, u64)> {
        let (ours, theirs) = taaj::channel_create().ok()?;
        let handles = with(theirs);
        let started = taaj::monotonic_ns();
        taaj::send(imaged, request, &handles).ok()?;
        let mut answer = alloc::vec![0u8; 512];
        let mut given = [0 as Handle; 1];
        let answered = taaj::receive_until(ours, &mut answer, &mut given, taaj::ticks() + 100).ok().map(|(n, _)| n);
        let _ = taaj::close(ours);
        answered.map(|n| {
            answer.truncate(n);
            (answer, (taaj::monotonic_ns() - started) / 1000)
        })
    };
    let report = |what: &str, asked: Option<(Vec<u8>, u64)>| -> bool {
        match asked.as_ref().and_then(|(answer, us)| Prepared::decode(answer).map(|p| (p, *us))) {
            Some((Prepared { status: 2, reason }, us)) => {
                println!("imagedask: {what} of its own: refused: {reason} ({us} us)");
                false
            }
            Some((Prepared { status, reason }, _)) => {
                println!("imagedask: {what} of its own: answered {status} ({reason}), NOT refused");
                true
            }
            None => {
                println!("imagedask: {what} of its own: no answer within the second");
                true
            }
        }
    };
    // Prepare with it as the program's file (clean-pager-1): refused at
    // once, never a page of it read - imaged would wait on this pager.
    let asked = (|| {
        let name = "paged";
        let mut request = [0u8; 64];
        let length = (Prepare { version: VERSION, flags: 0, length: name.len() as u16, path: name }).encode(&mut request)?;
        let file = taaj::duplicate(paged, READ | TRANSFER).ok()?;
        // Prepare's handles: the file, then the answer's channel (`ask`).
        timed(&request[..length], &|theirs| alloc::vec![file, theirs])
    })();
    failed |= report("Prepare with a paged program file", asked);
    // The same, again and again (clean-pager-1's review): every one
    // refused, and imaged's log says it at most once a second.
    let again = (0..BURST)
        .filter(|_| {
            let name = "paged";
            let mut request = [0u8; 64];
            let Some(length) = (Prepare { version: VERSION, flags: 0, length: name.len() as u16, path: name }).encode(&mut request) else { return false };
            let Ok(file) = taaj::duplicate(paged, READ | TRANSFER) else { return false };
            let asked = timed(&request[..length], &|theirs| alloc::vec![file, theirs]);
            matches!(asked.as_ref().and_then(|(answer, _)| Prepared::decode(answer)), Some(Prepared { status: 2, .. }))
        })
        .count();
    if again == BURST {
        println!("imagedask: {BURST} more Prepares with a paged program file of its own: all refused");
    } else {
        println!("imagedask: {BURST} more Prepares with a paged program file of its own: only {again} refused");
        failed = true;
    }
    // Prepare with a file it did not seal (clean-pager-1's review):
    // plain memory it could still write while imaged reads it.
    let asked = (|| {
        let bytes = b"\x7fELF not sealed";
        let memory = taaj::memory_create(bytes.len() as u64).ok()?;
        let address = taaj::memory_map(memory, true).ok()?;
        // SAFETY: the mapping is at least `bytes.len()` bytes, writable,
        // and unmapped at once - the object is left unsealed.
        unsafe { core::slice::from_raw_parts_mut(address, bytes.len()) }.copy_from_slice(bytes);
        let _ = taaj::memory_unmap(address);
        let file = taaj::duplicate(memory, READ | TRANSFER).ok()?;
        let name = "unsealed";
        let mut request = [0u8; 64];
        let length = (Prepare { version: VERSION, flags: 0, length: name.len() as u16, path: name }).encode(&mut request)?;
        timed(&request[..length], &|theirs| alloc::vec![file, theirs])
    })();
    failed |= report("Prepare with an unsealed program file", asked);
    // Load with it as the program's image (k261-rest-1): refused at once.
    let asked = (|| {
        let (images_ours, images_theirs) = taaj::channel_create().ok()?;
        let mut message = [0u8; 8];
        let length = (Image { index: 0, global: 1 }).encode(&mut message)?;
        let handle = taaj::duplicate(paged, READ | TRANSFER).ok()?;
        taaj::send(images_ours, &message[..length], &[handle]).ok()?;
        let mut request = [0u8; 64];
        // Load's version 2: no thread-local reserve after the images.
        let length = (Load { version: 2, flags: 0, count: 1, length: 7, name: "libx.so" }).encode(&mut request)?;
        // Load's: the answer's channel, then the images'.
        let answer = timed(&request[..length], &|theirs| alloc::vec![theirs, images_theirs]);
        let _ = taaj::close(images_ours);
        answer
    })();
    failed |= report("Load with a paged image", asked);
    let _ = taaj::close(pager);
    let _ = taaj::close(imaged);
    i64::from(failed)
}
