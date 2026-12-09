//! Prepared images (K216, docs/shared-libraries.md): what libc's
//! posix_spawn decides before it asks init to start a program.
//!
//! A program that is linked against shared libraries is first handed to
//! `imaged`, which links it ahead of time into a sealed image that init
//! starts as it starts any file. A static program never asks: its start
//! is exactly what it was. The request, and what each answer means, is
//! as TheJat-WSL decided it (mailbox, TheJat-WSL 7; idl/imaged.idl).
//!
//! Only the deciding is here, with no system calls, so that it is
//! tested on the host (`make libc-test` compiles this file alone); the
//! asking itself is spawn.rs's, through `Ask`.

/// The protocol's version libc speaks (idl/imaged.idl).
pub const VERSION: u16 = 1;
/// Prepare's operation number (idl/imaged.idl).
pub const OP_PREPARE: u8 = 1;
/// How long libc waits for an answer before starting the program as it
/// always has: 200 ms, in the kernel's 10 ms ticks.
pub const PATIENCE_TICKS: u64 = 20;
/// The longest path sent (POSIX's PATH_MAX here). A longer one is cut:
/// it is only for messages.
pub const PATH_MAX: usize = 4095;
/// The longest reason read from an answer.
pub const REASON_MAX: usize = 256;

pub const IMAGE: u32 = 0;
pub const NOT_DYNAMIC: u32 = 1;
pub const REFUSED: u32 = 2;
pub const NOT_NOW: u32 = 3;

/// Whether a program is linked against shared libraries: it has a
/// PT_INTERP, or a PT_DYNAMIC that holds something. None if it is not
/// a 64-bit little-endian ELF file libc can read the header of.
///
/// A PT_DYNAMIC alone is not enough: every static program TheTaaJ links
/// today has an empty one (size 0, at offset 0, from the linker), and
/// those must never ask.
pub fn dynamic(file: &[u8]) -> Option<bool> {
    const PT_DYNAMIC: u32 = 2;
    const PT_INTERP: u32 = 3;
    if file.len() < 64 || file[..4] != *b"\x7fELF" || file[4] != 2 || file[5] != 1 {
        return None;
    }
    let u16_at = |at: usize| u16::from_le_bytes([file[at], file[at + 1]]);
    let program_headers = u64::from_le_bytes(file[32..40].try_into().ok()?);
    let size = usize::from(u16_at(54));
    let count = usize::from(u16_at(56));
    if count == 0 {
        return Some(false);
    }
    if size < 56 {
        return None;
    }
    let first = usize::try_from(program_headers).ok()?;
    let end = first.checked_add(size.checked_mul(count)?)?;
    if end > file.len() {
        return None;
    }
    for header in (first..end).step_by(size) {
        let kind = u32::from_le_bytes(file[header..header + 4].try_into().ok()?);
        let file_size = u64::from_le_bytes(file[header + 32..header + 40].try_into().ok()?);
        if kind == PT_INTERP || (kind == PT_DYNAMIC && file_size > 0) {
            return Some(true);
        }
    }
    Some(false)
}

/// Prepare, written into `out`: its length. The path is cut to
/// PATH_MAX bytes (at a character's start), being only for messages.
pub fn prepare(path: &str, out: &mut [u8]) -> Option<usize> {
    let mut cut = path.len().min(PATH_MAX);
    while !path.is_char_boundary(cut) {
        cut -= 1;
    }
    let path = &path.as_bytes()[..cut];
    let length = 1 + 2 + 2 + 2 + path.len();
    let out = out.get_mut(..length)?;
    out[0] = OP_PREPARE;
    out[1..3].copy_from_slice(&VERSION.to_le_bytes());
    out[3..5].copy_from_slice(&0u16.to_le_bytes());
    out[5..7].copy_from_slice(&(path.len() as u16).to_le_bytes());
    out[7..].copy_from_slice(path);
    Some(length)
}

/// An answer read: its status and reason. None if it is not one.
pub fn prepared(message: &[u8]) -> Option<(u32, &str)> {
    let status = u32::from_le_bytes(message.get(..4)?.try_into().ok()?);
    let reason = core::str::from_utf8(&message[4..]).ok()?;
    Some((status, &reason[..floor(reason, REASON_MAX)]))
}

fn floor(text: &str, most: usize) -> usize {
    let mut at = text.len().min(most);
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// What imaged did with a Prepare, as the asker saw it.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer<'a, H> {
    /// An answer, with the image if one came.
    Given { status: u32, reason: &'a str, image: Option<H> },
    /// No imaged, no answer within PATIENCE_TICKS, or one that could
    /// not be read.
    None,
}

/// What posix_spawn does next.
#[derive(Debug, PartialEq, Eq)]
pub enum Start<'a, H> {
    /// Hand init the file, as always.
    File,
    /// Hand init this image instead of the file.
    Image(H),
    /// ENOEXEC, with imaged's reason for the log.
    Refused(&'a str),
}

/// The way to imaged, for spawn.rs: on TheTaaJ a channel from the
/// registry; in the tests, a pretend one.
pub trait Ask {
    type Handle;
    /// Sends Prepare with the file's handle and waits for the answer,
    /// at most PATIENCE_TICKS; `reason` is where its text goes.
    fn ask<'a>(&mut self, request: &[u8], reason: &'a mut [u8; REASON_MAX]) -> Answer<'a, Self::Handle>;
    /// Lets go of a handle that came but is not used.
    fn close(&mut self, handle: Self::Handle);
}

/// The whole decision for one start: the program's first bytes (its
/// header and program headers, or all of it), its path for messages.
/// A static program, or one that is no ELF file libc can read, asks
/// nothing: the file goes to init as it always has.
pub fn decide<'a, A: Ask>(asker: &mut A, file: &[u8], path: &str, reason: &'a mut [u8; REASON_MAX]) -> Start<'a, A::Handle> {
    if dynamic(file) != Some(true) {
        return Start::File;
    }
    let mut request = [0u8; 7 + PATH_MAX];
    let Some(length) = prepare(path, &mut request) else {
        return Start::File;
    };
    match asker.ask(&request[..length], reason) {
        Answer::Given { status: IMAGE, image: Some(image), .. } => Start::Image(image),
        Answer::Given { status: REFUSED, reason, image } => {
            if let Some(image) = image {
                asker.close(image);
            }
            Start::Refused(reason)
        }
        // NOT_DYNAMIC, NOT_NOW, IMAGE with no image, a status not known,
        // or no answer: as it always was (a program that needs its
        // libraries then fails as it did, ENOEXEC from the kernel).
        Answer::Given { image, .. } => {
            if let Some(image) = image {
                asker.close(image);
            }
            Start::File
        }
        Answer::None => Start::File,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An ELF header and program headers of the given types and sizes.
    fn elf(headers: &[(u32, u64)]) -> Vec<u8> {
        let mut file = vec![0u8; 64 + 56 * headers.len()];
        file[..4].copy_from_slice(b"\x7fELF");
        file[4] = 2;
        file[5] = 1;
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

    /// An imaged that answers what the test gave it, and remembers what
    /// it was asked and what was let go of.
    #[derive(Default)]
    struct Pretend {
        answer: Option<(u32, &'static str, Option<u32>)>,
        asked: Vec<Vec<u8>>,
        closed: Vec<u32>,
    }

    impl Ask for Pretend {
        type Handle = u32;
        fn ask<'a>(&mut self, request: &[u8], reason: &'a mut [u8; REASON_MAX]) -> Answer<'a, u32> {
            self.asked.push(request.to_vec());
            match self.answer {
                Some((status, text, image)) => {
                    reason[..text.len()].copy_from_slice(text.as_bytes());
                    Answer::Given { status, reason: core::str::from_utf8(&reason[..text.len()]).unwrap(), image }
                }
                None => Answer::None,
            }
        }
        fn close(&mut self, handle: u32) {
            self.closed.push(handle);
        }
    }

    #[test]
    fn a_static_program_with_the_empty_dynamic_header_never_asks() {
        // As every static program TheTaaJ links today: LOADs and an
        // empty PT_DYNAMIC.
        let file = elf(&[(1, 0x1000), (1, 0x200), (2, 0)]);
        let mut imaged = Pretend { answer: Some((IMAGE, "", Some(7))), ..Default::default() };
        let mut reason = [0; REASON_MAX];
        assert_eq!(decide(&mut imaged, &file, "/bin/chello", &mut reason), Start::File);
        assert!(imaged.asked.is_empty());
    }

    #[test]
    fn what_is_not_an_elf_file_never_asks() {
        let mut imaged = Pretend::default();
        let mut reason = [0; REASON_MAX];
        for file in [&b"#!/bin/sh\n"[..], &[0u8; 100][..], &elf(&[(2, 16)])[..63]] {
            assert_eq!(decide(&mut imaged, file, "x", &mut reason), Start::File);
        }
        // Program headers said to be past the end.
        let mut file = elf(&[(2, 16)]);
        file[56] = 9;
        assert_eq!(dynamic(&file), None);
        assert!(imaged.asked.is_empty());
    }

    #[test]
    fn a_dynamic_program_asks_once_with_the_decided_request() {
        let file = elf(&[(1, 0x1000), (2, 0x150)]);
        let mut imaged = Pretend { answer: Some((IMAGE, "", Some(7))), ..Default::default() };
        let mut reason = [0; REASON_MAX];
        assert_eq!(decide(&mut imaged, &file, "/bin/hello", &mut reason), Start::Image(7));
        let mut wanted = vec![OP_PREPARE, 1, 0, 0, 0, 10, 0];
        wanted.extend_from_slice(b"/bin/hello");
        assert_eq!(imaged.asked, vec![wanted]);
        // PT_INTERP alone is enough.
        assert_eq!(dynamic(&elf(&[(3, 20)])), Some(true));
    }

    #[test]
    fn each_answer_does_what_was_decided() {
        let file = elf(&[(2, 0x150)]);
        let mut reason = [0; REASON_MAX];
        // REFUSED: ENOEXEC with the reason; an image sent anyway is let go.
        let mut imaged = Pretend { answer: Some((REFUSED, "libm.so not in the store", Some(9))), ..Default::default() };
        assert_eq!(decide(&mut imaged, &file, "p", &mut reason), Start::Refused("libm.so not in the store"));
        assert_eq!(imaged.closed, vec![9]);
        // NOT_DYNAMIC, NOT_NOW, an unknown status, IMAGE without an
        // image, and no answer at all: the file, as always.
        for answer in [Some((NOT_DYNAMIC, "", None)), Some((NOT_NOW, "busy", None)), Some((77, "", Some(4))), Some((IMAGE, "", None)), None] {
            let mut imaged = Pretend { answer, ..Default::default() };
            assert_eq!(decide(&mut imaged, &file, "p", &mut reason), Start::File);
            assert_eq!(imaged.closed, if answer == Some((77, "", Some(4))) { vec![4] } else { vec![] });
        }
    }

    #[test]
    fn a_long_path_is_cut_and_an_answer_is_read_back() {
        let path = "é".repeat(PATH_MAX);
        let mut out = vec![0u8; 8 + PATH_MAX];
        let length = prepare(&path, &mut out).unwrap();
        let sent = u16::from_le_bytes([out[5], out[6]]) as usize;
        assert!(sent <= PATH_MAX && sent % 2 == 0 && length == 7 + sent);
        let mut answer = 2u32.to_le_bytes().to_vec();
        answer.extend_from_slice("x".repeat(300).as_bytes());
        assert_eq!(prepared(&answer), Some((2, &*"x".repeat(REASON_MAX))));
        assert_eq!(prepared(&[1, 0]), None);
    }
}
