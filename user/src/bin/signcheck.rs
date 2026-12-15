//! signcheck: signed programs (K106) checked on TheTaaJ, as the shell and
//! init check them - the program read from the disk into a memory object,
//! then `taaj::signed::Trust::check` on that object.
//!
//!   signcheck NAME...   each /bin/NAME is signed by the disk's list; then
//!                       the refusals below, on NAME's image
//!
//! What it checks besides each NAME:
//!   - the list is there, opened by a key in /packages/trusted;
//!   - NAME's image with one byte changed is "changed since it was signed";
//!   - NAME's image as another /bin name is "not in the signed list";
//!   - as /tmp/NAME (or any path outside /bin and /system) it is not signed;
//!   - an image still mapped writable cannot be sealed, so is not signed;
//!   - a /system program is signed by its package.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use taaj::files::Files;
use taaj::println;
use taaj::signed::{Answer, Trust};
use taaj::Handle;

taaj::program!(main);

struct Checks(u32);

impl Checks {
    fn check(&mut self, ok: bool, what: &str) {
        if !ok {
            println!("[signcheck] FAILED: {what}");
            taaj::exit(1);
        }
        self.0 += 1;
    }
}

/// `path` read into a new memory object, as the shell's program_image
/// reads a program: the object and its size. Not sealed.
fn image(files: &Files, path: &str) -> Option<(Handle, u64)> {
    let size = files.size(path).ok()?;
    let memory = taaj::memory_create(size).ok()?;
    match files.read_into(path, memory) {
        Ok(got) if got == size => Some((memory, size)),
        _ => {
            let _ = taaj::close(memory);
            None
        }
    }
}

/// `image`'s byte at `at` flipped, through a writable mapping let go after.
fn flip(image: Handle, at: usize) -> bool {
    let Ok(address) = taaj::memory_map(image, true) else { return false };
    // SAFETY: a writable mapping of the object, which is at least `at`
    // + 1 bytes (the caller's), unmapped right after.
    unsafe { *address.add(at) ^= 0x01 };
    taaj::memory_unmap(address).is_ok()
}

fn unsigned(answer: &Answer, why: &str) -> bool {
    matches!(answer, Answer::Unsigned(said) if said.contains(why))
}

fn main() -> i64 {
    let names = taaj::arguments();
    let Some(files) = taaj::file_service() else {
        println!("[signcheck] FAILED: started without the file service");
        return 1;
    };
    if names.is_empty() {
        println!("usage: signcheck NAME...");
        return 2;
    }
    let mut checks = Checks(0);
    let trust = Trust::load(&files, "");
    let count = match &trust {
        Trust::Listed(list) => list.programs.len(),
        Trust::NoKeys => {
            checks.check(false, "no key in /packages/trusted: nothing can be checked");
            0
        }
        Trust::NoList(why) => {
            println!("[signcheck] FAILED: the signed list: {why}");
            return 1;
        }
    };
    println!("[signcheck] /bin/signed opened: {count} programs listed");
    checks.check(count > 0, "the list names programs");

    for name in &names {
        let path = alloc::format!("bin/{name}");
        let Some((memory, size)) = image(&files, &path) else {
            println!("[signcheck] FAILED: /{path} could not be read");
            return 1;
        };
        let answer = trust.check(&path, memory, size);
        checks.check(answer == Answer::Signed, &alloc::format!("/{path} is signed (it is {answer:?})"));
        println!("[signcheck] /{path}: signed, {size} bytes");
        let _ = taaj::close(memory);
    }

    let first = &names[0];
    let path = alloc::format!("bin/{first}");
    let read = |what: &str| -> (Handle, u64) {
        image(&files, &path).unwrap_or_else(|| {
            println!("[signcheck] FAILED: /{path} could not be read again ({what})");
            taaj::exit(1)
        })
    };

    // One byte changed, the same size: the hash says so.
    let (memory, size) = read("to change");
    checks.check(flip(memory, (size / 2) as usize), "a byte of the image changed");
    let answer = trust.check(&path, memory, size);
    checks.check(unsigned(&answer, "changed since it was signed"), &alloc::format!("a changed /{path} is not signed ({answer:?})"));
    println!("[signcheck] /{path} with one byte changed: not signed ({answer:?})");
    let _ = taaj::close(memory);

    // The same bytes under a name the list does not have, and outside /bin.
    let (memory, size) = read("to rename");
    let answer = trust.check("bin/signcheck-no-such-program", memory, size);
    checks.check(unsigned(&answer, "not in the signed list"), &alloc::format!("a program the list does not name ({answer:?})"));
    let tmp = alloc::format!("tmp/{first}");
    let answer = trust.check(&tmp, memory, size);
    checks.check(unsigned(&answer, "only programs in /bin and /system"), &alloc::format!("/{tmp} is not signed ({answer:?})"));
    println!("[signcheck] the same image as /{tmp}: not signed ({answer:?})");
    let answer = trust.check(&alloc::format!("bin/sub/{first}"), memory, size);
    checks.check(matches!(answer, Answer::Unsigned(_)), "a path under /bin/ is not a /bin program");
    // A /system program is its package's to sign.
    checks.check(trust.check("system/bin/anything", memory, size) == Answer::Signed, "a /system program is signed by its package");
    let _ = taaj::close(memory);

    // An image someone still has mapped writable cannot be sealed: its
    // bytes could change after the check.
    let (memory, size) = read("to hold writable");
    let Ok(held) = taaj::memory_map(memory, true) else {
        println!("[signcheck] FAILED: could not map the image writable");
        return 1;
    };
    let answer = trust.check(&path, memory, size);
    checks.check(unsigned(&answer, "could not be sealed"), &alloc::format!("an image mapped writable is not signed ({answer:?})"));
    let _ = taaj::memory_unmap(held);
    let _ = taaj::close(memory);

    let summary: String = alloc::format!("[signcheck] {} checks, all passed", checks.0);
    println!("{summary}");
    0
}
