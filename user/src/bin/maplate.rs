//! maplate - the kernel's door for code into a running process, tried
//! from the outside (shlib-8): PROCESS_MAP_IMAGE maps only an image
//! imaged linked and marked with the linker handle, which only imaged
//! holds. For imaged's boot test.
//!
//!   usage: maplate
//!
//! Says one line for each try, "maplate: WHAT: refused (ERROR)" or
//! "maplate: WHAT: MAPPED" - every one must be refused - then "maplate:
//! every try refused" and exits 0, or "maplate: FAILED" and exits 1.

#![no_std]
#![no_main]

use abi::Error;
use taaj::{println, Handle};

taaj::program!(main);

/// `bytes` in a new memory object, sealed if `seal`.
fn object(bytes: &[u8], seal: bool) -> Option<Handle> {
    let memory = taaj::memory_create(bytes.len().max(1) as u64).ok()?;
    let address = taaj::memory_map(memory, true).ok()?;
    // SAFETY: the mapping is at least `bytes.len()` bytes, writable, and
    // unmapped before the seal.
    unsafe { core::slice::from_raw_parts_mut(address, bytes.len()) }.copy_from_slice(bytes);
    let _ = taaj::memory_unmap(address);
    if seal {
        taaj::memory_seal(memory).ok()?;
    }
    Some(memory)
}

fn main() -> i64 {
    let mut good = true;
    let mut expect = |what: &str, got: Result<u64, Error>, wanted: Error| {
        match got {
            Err(error) => println!("maplate: {what}: refused ({error:?})"),
            Ok(_) => println!("maplate: {what}: MAPPED"),
        }
        if got != Err(wanted) {
            good = false;
        }
    };
    // Its own start image: sealed, the kernel's own copy of what it was
    // started from - but not marked by imaged.
    let own = match taaj::process_image(0) {
        Ok(own) => own,
        Err(error) => {
            println!("maplate: FAILED: no handle to its own image ({error:?})");
            return 1;
        }
    };
    expect("its own start image, sealed, not marked", taaj::process_map_image(own), Error::AccessDenied);
    // Its bytes, copied into objects of its own: sealed, and not.
    let Ok(size) = taaj::memory_size(own) else { return 1 };
    let Ok(at) = taaj::memory_map(own, false) else { return 1 };
    // SAFETY: a read-only mapping of `size` bytes, unmapped below.
    let bytes = unsafe { core::slice::from_raw_parts(at, size as usize) };
    let (Some(sealed), Some(open)) = (object(bytes, true), object(bytes, false)) else {
        println!("maplate: FAILED: no memory for the copies");
        return 1;
    };
    let _ = taaj::memory_unmap(at);
    expect("a sealed copy it made itself", taaj::process_map_image(sealed), Error::AccessDenied);
    expect("an unsealed copy", taaj::process_map_image(open), Error::AccessDenied);
    // Marking needs the linker handle: any other is the wrong kind.
    expect("marking its copy with its own image's handle", taaj::memory_mark_linked(own, sealed).map(|()| 0), Error::WrongType);
    expect("the copy after that", taaj::process_map_image(sealed), Error::AccessDenied);
    // No image past the last.
    expect("a handle to its image 5", taaj::process_image(5), Error::NotFound);
    for handle in [own, sealed, open] {
        let _ = taaj::close(handle);
    }
    if good {
        println!("maplate: every try refused");
        0
    } else {
        println!("maplate: FAILED");
        1
    }
}
