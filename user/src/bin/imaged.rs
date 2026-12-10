//! imaged - prepared images for programs that name an interpreter or
//! shared libraries (K216, docs/shared-libraries.md §3a).
//!
//! Startup handles, from init:
//!   0  "imaged"'s requests (receive only)
//!   1  its registry, on which only "packages" is: /system, read-only,
//!      where the shared libraries are (`/system/lib`)
//!
//! libc's posix_spawn asks it only for a dynamic program: Prepare
//! (idl/imaged.idl), with the program's sealed file object, read-only,
//! and a channel for the answer - the one imaged is asked on is every
//! asker's. What is done is plan.rs's, tested on the host: a static
//! program is NOT_DYNAMIC; one that names an interpreter and needs
//! nothing of it gets the trivial image - a sealed copy, its PT_INTERP
//! header made PT_NULL - which init starts as any file. The rest is
//! linked ahead of time (link.rs, shlib-2) with its libraries from
//! /system/lib, if its float ABI is this system's: one image, a static
//! position-independent program the kernel places and relocates as any
//! other. What cannot be linked is REFUSED, and why.
//!
//! It holds its requests, and /system to read: no other files, no other
//! service. What it reads is what it is handed, mapped read-only, and
//! the signed packages' libraries; what it hands back is sealed before
//! it goes, so the asker can never write the image init starts, nor
//! imaged change it afterwards.

#![no_std]
#![no_main]

extern crate alloc;

// A file of its own, beside this one: the AArch64 build takes only
// user/src/bin/*.rs (USER_A64_BINS), so imaged is one file there too.
#[path = "imaged/plan.rs"]
mod plan;
#[path = "imaged/link.rs"]
mod link;

use plan::Plan;
use protocols::imaged::{Prepare, Prepared, Request, Version, VERSION};
use alloc::string::String;
use alloc::vec::Vec;
use taaj::files::Files;
use taaj::services::Services;
use taaj::{println, Handle};

taaj::program!(main);

/// The longest reason sent (idl/imaged.idl: at most 256 bytes).
const REASON_MAX: usize = 256;
/// Room for any message, and any number of handles, a channel can
/// carry: a message too big for the buffer would stay first in the
/// queue, and every asker after it would wait behind it for good.
const MESSAGE_MAX: usize = abi::MESSAGE_MAX as usize;
const HANDLES_MAX: usize = abi::MESSAGE_HANDLES_MAX as usize;

fn close(handles: &[Handle]) {
    for &handle in handles {
        let _ = taaj::close(handle);
    }
}

/// Answers on `to`, with the image if there is one (moved, not copied).
fn answer(to: Handle, status: u32, reason: &str, image: Option<Handle>) {
    let mut out = [0u8; 4 + REASON_MAX];
    let Some(length) = (Prepared { status, reason }).encode(&mut out) else { return };
    let given: &[Handle] = match &image {
        Some(image) => core::slice::from_ref(image),
        None => &[],
    };
    if taaj::send(to, &out[..length], given).is_err() {
        // The asker gave up (its 200 ms passed): the image goes with it.
        close(given);
    }
}

/// The trivial image of the program in `file` (`bytes`, mapped): a new
/// memory object, the same bytes with the PT_INTERP header PT_NULL,
/// sealed. None if memory for it cannot be had.
fn trivial_image(bytes: &[u8], interp_at: usize) -> Option<Handle> {
    sealed(bytes, |copy| plan::make_image(copy, interp_at))
}

/// `bytes` in a new memory object, changed by `change`, sealed.
fn sealed(bytes: &[u8], change: impl FnOnce(&mut [u8])) -> Option<Handle> {
    let image = taaj::memory_create(bytes.len().max(1) as u64).ok()?;
    let Ok(address) = taaj::memory_map(image, true) else {
        close(&[image]);
        return None;
    };
    // SAFETY: the mapping is the object's, at least `bytes.len()` bytes,
    // writable, and unmapped before the seal below.
    let copy = unsafe { core::slice::from_raw_parts_mut(address, bytes.len()) };
    copy.copy_from_slice(bytes);
    change(copy);
    let _ = taaj::memory_unmap(address);
    // Sealed (J58): nobody - init, the asker, imaged - writes it again.
    if taaj::memory_seal(image).is_err() {
        close(&[image]);
        return None;
    }
    Some(image)
}

/// Prepare: the program in `file` judged, and `to` answered.
/// The libraries `bytes` needs, and theirs, read from /system/lib: each
/// once, in the order they were first named. Err(why) if one is not
/// there, or cannot be read.
fn libraries(path: &str, bytes: &[u8], packages: Option<&Files>) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut found: Vec<(String, Vec<u8>)> = Vec::new();
    let mut wanted = link::needed(path, bytes, true)?;
    while let Some(name) = wanted.first().cloned() {
        wanted.remove(0);
        if found.iter().any(|(have, _)| *have == name) {
            continue;
        }
        if found.len() >= link::LIBRARIES_MAX {
            return Err(alloc::format!("more than {} libraries", link::LIBRARIES_MAX));
        }
        // A name, never a path: a library is looked for in /system/lib
        // only, whatever the program says.
        if name.contains('/') || name.is_empty() || name.starts_with('.') {
            return Err(alloc::format!("it names a library by a path ({name}): only names in /system/lib are linked"));
        }
        let packages = packages.ok_or("imaged has no /system to find its libraries in")?;
        let mut library = Vec::new();
        if packages.read(&alloc::format!("lib/{name}"), |piece| library.extend_from_slice(piece)).is_err() {
            return Err(alloc::format!("its library {name} is not in /system/lib"));
        }
        wanted.extend(link::needed(&name, &library, false)?);
        found.push((name, library));
    }
    Ok(found)
}

/// The program linked with its libraries, sealed; or why not.
fn linked_image(path: &str, bytes: &[u8], packages: Option<&Files>) -> Result<(Handle, link::Image), String> {
    let found = libraries(path, bytes, packages)?;
    let image = link::link(
        path,
        bytes,
        |name| found.iter().find(|(have, _)| have == name).map(|(_, library)| &library[..]),
        plan::float_abi_refusal,
    )?;
    let handle = sealed(&image.bytes, |_| {}).ok_or("no memory for the image now")?;
    Ok((handle, image))
}

fn prepare(request: &Prepare, file: Handle, to: Handle, counts: &mut [u64; 3], packages: Option<&Files>) {
    if request.version != VERSION || request.flags != 0 {
        answer(to, plan::NOT_NOW, "a version or flags this imaged does not know", None);
        return;
    }
    let (Ok(size), Ok(address)) = (taaj::memory_size(file), taaj::memory_map(file, false)) else {
        answer(to, plan::REFUSED, "the program's file could not be read", None);
        return;
    };
    let Ok(length) = usize::try_from(size) else {
        let _ = taaj::memory_unmap(address);
        answer(to, plan::REFUSED, "the program's file could not be read", None);
        return;
    };
    // SAFETY: the mapping is `size` bytes, read-only, and unmapped below,
    // after its last use. The file is sealed: nobody writes it meanwhile.
    let bytes = unsafe { core::slice::from_raw_parts(address, length) };
    let path = request.path;
    match plan::plan(bytes) {
        Plan::NotDynamic => {
            counts[0] += 1;
            answer(to, plan::NOT_DYNAMIC, "", None);
        }
        Plan::Image { interp_at } => match trivial_image(bytes, interp_at) {
            Some(image) => {
                counts[1] += 1;
                println!("[imaged] prepared /{path}: its interpreter is not needed; started without it ({} so far)", counts[1]);
                answer(to, plan::IMAGE, "", Some(image));
            }
            None => answer(to, plan::NOT_NOW, "no memory for the image now", None),
        },
        Plan::Link => {
            let started = taaj::monotonic_ns();
            match linked_image(path, bytes, packages) {
                Ok((handle, image)) => {
                    counts[1] += 1;
                    let names: Vec<&str> = image.libraries.iter().map(|(name, _)| name.as_str()).collect();
                    println!(
                        "[imaged] linked /{path} with {} ahead of time: {} bytes, {} relocations for the kernel, in {} us",
                        names.join(", "),
                        image.bytes.len(),
                        image.relocations,
                        (taaj::monotonic_ns() - started) / 1000
                    );
                    answer(to, plan::IMAGE, "", Some(handle));
                }
                Err(why) => {
                    counts[2] += 1;
                    println!("[imaged] refused /{path}: {why}");
                    // The protocol's reason: at most 256 bytes, cut at a
                    // character.
                    let mut cut = why.len().min(256);
                    while !why.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    answer(to, plan::REFUSED, &why[..cut], None);
                }
            }
        }
        Plan::Refused(why) => {
            counts[2] += 1;
            println!("[imaged] refused /{path}: {why}");
            answer(to, plan::REFUSED, why, None);
        }
    }
    let _ = taaj::memory_unmap(address);
}

fn main() -> i64 {
    let Some(requests) = taaj::startup_handle(0) else {
        println!("[imaged] started without its channel");
        return 1;
    };
    // /system, for the libraries: without it, programs that need one are
    // refused, and the rest served as before.
    let packages = taaj::startup_handle(1).and_then(|names| Services::new(names).lookup("packages").ok()).map(Files::new);
    println!(
        "[imaged] ready: static programs start as they are; dynamic ones are linked ahead of time with /system/lib's libraries{} (K216)",
        if packages.is_some() { "" } else { " - but there is no /system: they are refused" }
    );
    // Not dynamic, imaged, refused.
    let mut counts = [0u64; 3];
    let mut message = alloc::vec![0u8; MESSAGE_MAX];
    loop {
        let mut handles = [0 as Handle; HANDLES_MAX];
        let Ok((n, count)) = taaj::receive(requests, &mut message, &mut handles) else { return 2 };
        let given = &handles[..count];
        match Request::decode(&message[..n]) {
            Some(Request::Version(Version { .. })) if count == Version::HANDLES => {
                let mut out = [0u8; 3];
                out[1..].copy_from_slice(&VERSION.to_le_bytes());
                let _ = taaj::send(given[0], &out, &[]);
            }
            Some(Request::Prepare(request)) if count == Prepare::HANDLES => prepare(&request, given[0], given[1], &mut counts, packages.as_ref()),
            // Not a request of this protocol, or not its handles: what
            // came is let go of, and nothing answered.
            _ => {}
        }
        close(given);
    }
}
