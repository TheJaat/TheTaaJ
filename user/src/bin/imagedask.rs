//! imagedask - asks imaged about programs, as libc's posix_spawn does,
//! and says what it answered (K216). For imaged's test: libc asks only
//! for a dynamic program, so imaged's "not dynamic" is seen only here.
//!
//!   usage: imagedask FILE...
//!          imagedask --paged PATH SECONDS [load|low] (`ask_paged`)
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
//! Last, a Load whose image is plain memory it did not seal, and keeps
//! mapped writable (loader-safe-1): "imagedask: Load with an unsealed
//! image of its own: refused: WHY (N us)".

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

/// `imagedask --paged PATH SECONDS` (loader-safe-1): the program file
/// at PATH as a spawner gets it - from its file service, paged if it is
/// big (`taaj::images`), none of it read here - held for SECONDS, then
/// handed to imaged with Prepare, and imaged's answer, or none, said
/// with how long it took: "imagedask: PATH: held (N bytes); asking in S
/// s", "imagedask: PATH: asked", then "imagedask: PATH: refused: WHY (N
/// ms)" (or "an image", "not dynamic", "not now", "no answer within 20
/// s"), then imaged's version asked again: "imagedask: then imaged
/// speaks version V, in N ms". For loader-safe-test.sh: the disk under
/// PATH can be made to stop answering meanwhile, and a spawner that
/// touched the file itself would wait on it first.
///
/// With `load` (loader-safe-1's review): handed over instead as the one
/// image of a Load of libnone.so - a clean object imaged reads, with a
/// deadline, rather than maps. Asked with version 5: WORKING answers are
/// waited past, and counted ("imagedask: PATH: N WORKING before the
/// answer").
///
/// With `low`: asked with Prepare at the first tick, after SECONDS, at
/// which the kernel says memory runs low (at most 30 s on) - the signal
/// comes and goes with the kernel's own reclaim, and an ask typed after
/// it was seen may find it gone; asked again so, up to LOW_TRIES times
/// in all, until imaged says "not now" - by then imaged has been woken
/// by the signal and remembers it (its `short`).
fn ask_paged(files: &taaj::files::Files, imaged: Handle, path: &str, seconds: u64, load: bool, low: bool) -> i64 {
    const LOW_TRIES: u32 = 5;
    for _ in 1..if low { LOW_TRIES } else { 1 } {
        match ask_paged_once(files, imaged, path, seconds, load, low) {
            0 => return 0,
            4 => continue,
            other => return other,
        }
    }
    match ask_paged_once(files, imaged, path, seconds, load, low) {
        4 => 0,
        other => other,
    }
}

/// One ask of `ask_paged`'s: 4 for an answer that is not "not now" with
/// `low`.
fn ask_paged_once(files: &taaj::files::Files, imaged: Handle, path: &str, seconds: u64, load: bool, low: bool) -> i64 {
    static IMAGES: taaj::sync::Mutex<taaj::images::Images> = taaj::sync::Mutex::new(taaj::images::Images::new());
    let (file, size) = match taaj::images::image_with(&IMAGES, files, path, true) {
        Ok(got) => got,
        Err(error) => {
            println!("imagedask: {path}: could not be had: {error:?}");
            return 1;
        }
    };
    println!("imagedask: {path}: held ({size} bytes); asking in {seconds} s");
    taaj::sleep(seconds.saturating_mul(abi::TICKS_PER_SECOND));
    if low {
        let Ok(pressure) = taaj::memory_pressure() else { return 3 };
        let until = taaj::ticks() + 30 * abi::TICKS_PER_SECOND;
        while taaj::poll(&[pressure]).ok().flatten().is_none() && taaj::ticks() < until {
            taaj::sleep(1);
        }
        let _ = taaj::close(pressure);
    }
    let mut request = [0u8; 7 + 4095];
    let Ok((ours, theirs)) = taaj::channel_create() else { return 3 };
    let started = taaj::monotonic_ns();
    let sent = if load {
        let Ok((images_ours, images_theirs)) = taaj::channel_create() else { return 3 };
        let mut message = [0u8; 8];
        let Some(image_length) = (Image { index: 0, global: 1 }).encode(&mut message) else { return 3 };
        let Some(length) = (Load { version: VERSION, flags: 0, count: 1, length: 10, name: "libnone.so" }).encode(&mut request) else { return 3 };
        // Version 5's Load is 3's: a Reserve after the images.
        let mut reserve = [0u8; 32];
        let Some(reserve_length) = (protocols::imaged::Reserve { low: 0, high: 0 }).encode(&mut reserve) else { return 3 };
        let images_sent = taaj::send(images_ours, &message[..image_length], &[file]).is_ok() && taaj::send(images_ours, &reserve[..reserve_length], &[]).is_ok();
        let _ = taaj::close(images_ours);
        images_sent && taaj::send(imaged, &request[..length], &[theirs, images_theirs]).is_ok()
    } else {
        let Some(length) = (Prepare { version: VERSION, flags: 0, length: path.len() as u16, path }).encode(&mut request) else { return 3 };
        taaj::send(imaged, &request[..length], &[file, theirs]).is_ok()
    };
    if !sent {
        println!("imagedask: {path}: imaged could not be asked");
        return 1;
    }
    println!("imagedask: {path}: asked{}", if low { " (memory low)" } else { "" });
    let mut answer = alloc::vec![0u8; 512];
    let mut given = [0 as Handle; 1];
    // Each WORKING gives imaged 20 s more (libc gives 10).
    let mut working = 0u32;
    let answered = loop {
        let answered = taaj::receive_until(ours, &mut answer, &mut given, taaj::ticks() + 20 * abi::TICKS_PER_SECOND);
        match answered {
            Ok((n, 0)) if matches!(Prepared::decode(&answer[..n]), Some(Prepared { status: 4, .. })) => working += 1,
            other => break other,
        }
    };
    let ms = (taaj::monotonic_ns() - started) / 1_000_000;
    if working > 0 {
        println!("imagedask: {path}: {working} WORKING before the answer");
    }
    let Ok((n, count)) = answered else {
        println!("imagedask: {path}: no answer within 20 s");
        return 1;
    };
    let _ = taaj::close(ours);
    let not_now = matches!(Prepared::decode(&answer[..n]), Some(Prepared { status: 3, .. }));
    match Prepared::decode(&answer[..n]) {
        Some(Prepared { status: 0, .. }) => println!("imagedask: {path}: an image ({ms} ms)"),
        Some(Prepared { status: 1, .. }) => println!("imagedask: {path}: not dynamic ({ms} ms)"),
        Some(Prepared { status: 2, reason }) => println!("imagedask: {path}: refused: {reason} ({ms} ms)"),
        Some(Prepared { status: 3, reason }) => println!("imagedask: {path}: not now: {reason} ({ms} ms)"),
        _ => println!("imagedask: {path}: an answer that is not Prepared ({ms} ms)"),
    }
    for &handle in &given[..count] {
        let _ = taaj::close(handle);
    }
    // And imaged asked again at once: its one thread is free, whatever
    // the disk under PATH is doing now.
    let mut request = [0u8; 3];
    let length = (Version { version: VERSION }).encode(&mut request).unwrap_or(0);
    let started = taaj::monotonic_ns();
    match ask(imaged, &request[..length], Vec::new()) {
        Some((answer, _)) if answer.len() == 3 => {
            println!("imagedask: then imaged speaks version {}, in {} ms", u16::from_le_bytes([answer[1], answer[2]]), (taaj::monotonic_ns() - started) / 1_000_000)
        }
        _ => println!("imagedask: then imaged did not say its version within the second"),
    }
    if low && !not_now { 4 } else { 0 }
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
    let arguments = taaj::arguments();
    match &arguments[..] {
        [flag, path, seconds] if flag == "--paged" => return ask_paged(&files, imaged, path, seconds.parse().unwrap_or(0), false, false),
        [flag, path, seconds, load] if flag == "--paged" && load == "load" => return ask_paged(&files, imaged, path, seconds.parse().unwrap_or(0), true, false),
        [flag, path, seconds, low] if flag == "--paged" && low == "low" => return ask_paged(&files, imaged, path, seconds.parse().unwrap_or(0), false, true),
        _ => {}
    }
    let mut failed = false;
    for name in arguments {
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
    // Load with plain memory it did not seal as the program's image
    // (loader-safe-1): it could write it while imaged reads it - refused.
    let asked = (|| {
        let bytes = alloc::vec![0x7fu8; page as usize];
        let memory = taaj::memory_create(bytes.len() as u64).ok()?;
        let address = taaj::memory_map(memory, true).ok()?;
        // SAFETY: the mapping is `bytes.len()` bytes, writable, and kept:
        // the object stays unsealed, written by this program meanwhile.
        unsafe { core::slice::from_raw_parts_mut(address, bytes.len()) }.copy_from_slice(&bytes);
        let (images_ours, images_theirs) = taaj::channel_create().ok()?;
        let mut message = [0u8; 8];
        let length = (Image { index: 0, global: 1 }).encode(&mut message)?;
        let handle = taaj::duplicate(memory, READ | TRANSFER).ok()?;
        taaj::send(images_ours, &message[..length], &[handle]).ok()?;
        let mut request = [0u8; 64];
        let length = (Load { version: 2, flags: 0, count: 1, length: 7, name: "libx.so" }).encode(&mut request)?;
        let answer = timed(&request[..length], &|theirs| alloc::vec![theirs, images_theirs]);
        let _ = taaj::close(images_ours);
        let _ = taaj::memory_unmap(address);
        let _ = taaj::close(memory);
        answer
    })();
    failed |= report("Load with an unsealed image", asked);
    let _ = taaj::close(pager);
    let _ = taaj::close(imaged);
    i64::from(failed)
}
