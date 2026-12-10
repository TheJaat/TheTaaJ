//! What imaged does with a program it is asked to prepare (K216): the
//! deciding alone, with no system calls, tested on the host (`make
//! libc-test`, beside libc's half in libc/src/imaged.rs).
//!
//! This first imaged links nothing. It knows three kinds of program:
//!
//! - a static one: NOT_DYNAMIC (libc never asks for one, but imaged reads
//!   the file itself rather than trust that);
//! - one that names an interpreter (PT_INTERP) but needs nothing from
//!   one: a fixed-address program (ET_EXEC) whose PT_DYNAMIC, if any, is
//!   empty - so no library is needed and nothing is relocated. Its
//!   image is the same file with the PT_INTERP header made PT_NULL, which
//!   the kernel starts as it starts any static program. This is the
//!   trivial image, and the path every image will take: prepared,
//!   sealed, handed back, started by init;
//! - anything else dynamic (libraries named, relocations, a
//!   position-independent program): REFUSED, with why. Linking ahead of
//!   time is shlib-2's.

// The reading of a program's header is libc's, the same code, so the
// two never disagree on what is dynamic.
#[allow(dead_code)]
#[path = "../../../../libc/src/imaged.rs"]
mod decide;

pub use decide::{IMAGE, NOT_DYNAMIC, NOT_NOW, REFUSED};

const PT_NULL: u32 = 0;
const PT_DYNAMIC: u32 = 2;
const PT_INTERP: u32 = 3;
const ET_EXEC: u16 = 2;

/// What to answer, or the image to make.
#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    /// Answer NOT_DYNAMIC.
    NotDynamic,
    /// The trivial image: the program, with the program header at this
    /// offset in the file (its PT_INTERP) made PT_NULL.
    Image { interp_at: usize },
    /// Answer REFUSED, and why.
    Refused(&'static str),
}

/// What to do with the program whose bytes are `file`.
pub fn plan(file: &[u8]) -> Plan {
    match decide::dynamic(file) {
        None => return Plan::Refused("not a 64-bit little-endian ELF program imaged can read"),
        Some(false) => return Plan::NotDynamic,
        Some(true) => {}
    }
    // `dynamic` has checked the header and that the program headers are
    // in the file.
    let u16_at = |at: usize| u16::from_le_bytes([file[at], file[at + 1]]);
    let u32_at = |at: usize| u32::from_le_bytes([file[at], file[at + 1], file[at + 2], file[at + 3]]);
    let u64_at = |at: usize| u64::from_le_bytes(file[at..at + 8].try_into().unwrap_or([0xFF; 8]));
    if u16_at(16) != ET_EXEC {
        return Plan::Refused("a position-independent program: linking it ahead of time is not built yet (K216)");
    }
    let first = u64_at(32) as usize;
    let (size, count) = (usize::from(u16_at(54)), usize::from(u16_at(56)));
    let mut interp_at = None;
    for header in (0..count).map(|n| first + n * size) {
        match u32_at(header) {
            PT_INTERP if interp_at.is_none() => interp_at = Some(header),
            PT_INTERP => return Plan::Refused("two PT_INTERP headers"),
            PT_DYNAMIC if u64_at(header + 32) > 0 => {
                return Plan::Refused("it needs shared libraries or relocations: linking ahead of time is not built yet (K216)")
            }
            _ => {}
        }
    }
    match interp_at {
        Some(interp_at) => Plan::Image { interp_at },
        // Dynamic, `dynamic` said, and no PT_INTERP: a non-empty
        // PT_DYNAMIC, refused above.
        None => Plan::Refused("it needs shared libraries: linking ahead of time is not built yet (K216)"),
    }
}

/// Makes `image` (a copy of the program `plan` was asked about) the
/// trivial image: its PT_INTERP header PT_NULL. Nothing else changes.
pub fn make_image(image: &mut [u8], interp_at: usize) {
    image[interp_at..interp_at + 4].copy_from_slice(&PT_NULL.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An ELF header of type `kind` with these program headers (type,
    /// file size).
    fn elf(kind: u16, headers: &[(u32, u64)]) -> Vec<u8> {
        let mut file = vec![0u8; 64 + 56 * headers.len()];
        file[..4].copy_from_slice(b"\x7fELF");
        file[4] = 2;
        file[5] = 1;
        file[16..18].copy_from_slice(&kind.to_le_bytes());
        file[32..40].copy_from_slice(&64u64.to_le_bytes());
        file[54..56].copy_from_slice(&56u16.to_le_bytes());
        file[56..58].copy_from_slice(&(headers.len() as u16).to_le_bytes());
        for (i, &(kind, size)) in headers.iter().enumerate() {
            let at = 64 + 56 * i;
            file[at..at + 4].copy_from_slice(&kind.to_le_bytes());
            file[at + 32..at + 40].copy_from_slice(&size.to_le_bytes());
        }
        file
    }

    const LOAD: u32 = 1;

    #[test]
    fn a_static_program_is_not_dynamic() {
        // As every static program here: an empty PT_DYNAMIC.
        assert_eq!(plan(&elf(ET_EXEC, &[(LOAD, 100), (PT_DYNAMIC, 0)])), Plan::NotDynamic);
        assert_eq!(plan(&elf(ET_EXEC, &[(LOAD, 100)])), Plan::NotDynamic);
    }

    #[test]
    fn an_interpreter_named_and_not_needed_is_imaged_without_it() {
        let file = elf(ET_EXEC, &[(LOAD, 100), (PT_INTERP, 20), (PT_DYNAMIC, 0)]);
        let Plan::Image { interp_at } = plan(&file) else { panic!("{:?}", plan(&file)) };
        assert_eq!(interp_at, 64 + 56);
        let mut image = file.clone();
        make_image(&mut image, interp_at);
        // The image is static, and only those four bytes differ.
        assert_eq!(plan(&image), Plan::NotDynamic);
        assert_eq!(image.iter().zip(&file).filter(|(a, b)| a != b).count(), 1);
        assert_eq!(image.len(), file.len());
    }

    #[test]
    fn libraries_relocations_and_position_independence_are_refused() {
        assert!(matches!(plan(&elf(ET_EXEC, &[(PT_INTERP, 20), (PT_DYNAMIC, 160)])), Plan::Refused(_)));
        assert!(matches!(plan(&elf(ET_EXEC, &[(PT_DYNAMIC, 160)])), Plan::Refused(_)));
        assert!(matches!(plan(&elf(3, &[(PT_INTERP, 20)])), Plan::Refused(_)));
        assert!(matches!(plan(&elf(ET_EXEC, &[(PT_INTERP, 20), (PT_INTERP, 20)])), Plan::Refused(_)));
    }

    #[test]
    fn what_is_not_an_elf_program_is_refused() {
        assert!(matches!(plan(b"#!/bin/sh\n"), Plan::Refused(_)));
        let mut cut = elf(ET_EXEC, &[(PT_INTERP, 20)]);
        cut.truncate(100);
        assert!(matches!(plan(&cut), Plan::Refused(_)));
    }
}
