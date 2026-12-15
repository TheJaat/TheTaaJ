//! Signed programs (K106): the list of a disk's programs, each one's size
//! and SHA-256, signed as packages and indexes are (docs/signatures.md),
//! so that a program gets its manifest's grants only if it is one a key
//! the machine trusts signed. A program the list does not name, or names
//! with another size or hash, runs with no names.
//!
//! ```text
//!   TheTaaJ programs 1            the first line: what it is
//!   program NAME SIZE SHA256      for each program in /bin, sorted
//!                                 by name, each once
//!   signature block               context "TheTaaJ programs 1"
//! ```
//!
//! The list is `/bin/signed`, made at build time (`pkgtool programs`)
//! and checked against the keys in `/packages/trusted`, with their
//! policy. Programs from packages (/system) are signed already: each
//! package is.
//!
//! What it stops: a program in /bin changed or put there after the build
//! (by anything that can write /bin but has no signing key) gets no
//! grants. What it does not: a signed program run with arguments that
//! make it misbehave, or an old signed program put back with its old list
//! (a list has no sequence: the disk's own encryption and the update's
//! signed packages are what hold /bin as it was made).

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crypto::Suite;

use crate::signature::{self, Policy, PublicKey, Refused, Signer};

/// What the list's signature signs, and its first line.
pub const CONTEXT: &str = "TheTaaJ programs 1";
pub const MAGIC: &str = "TheTaaJ programs 1";
/// The list's place, from the disk's root.
pub const LIST: &str = "bin/signed";
/// The longest list taken, its signature block included.
pub const LIST_MAX: usize = 1024 * 1024;
/// The most programs one list names.
pub const PROGRAMS_MAX: usize = 8192;
/// The longest program name.
pub const NAME_MAX: usize = 64;

/// A program as the list names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub name: String,
    pub size: u64,
    pub sha256: [u8; 32],
}

/// A list, read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Programs {
    /// Sorted by name, each name once.
    pub programs: Vec<Program>,
}

/// Why a list is not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Signature(Refused),
    TooBig,
    Format(&'static str),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Signature(refused) => write!(f, "{}", crate::Error::Signature(*refused)),
            Refusal::TooBig => write!(f, "larger than a list of programs may be"),
            Refusal::Format(what) => write!(f, "not a list of programs: {what}"),
        }
    }
}

/// What the list says of one program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Named, with this size and hash.
    Signed,
    /// Not named.
    NotListed,
    /// Named, with another size.
    OtherSize,
    /// Named, the same size, another hash: changed since it was signed.
    Changed,
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Verdict::Signed => "signed",
            Verdict::NotListed => "not in the signed list",
            Verdict::OtherSize => "not the size the signed list says",
            Verdict::Changed => "changed since it was signed",
        })
    }
}

/// A program's name as a list may have it: a file name in /bin, no
/// slashes, nothing hidden, printable ASCII without spaces.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME_MAX
        && !name.starts_with('.')
        && name != "signed"
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+'))
}

fn number(text: &str) -> Option<u64> {
    let digits = !text.is_empty() && text.len() <= 19 && text.bytes().all(|b| b.is_ascii_digit());
    if !digits || (text.len() > 1 && text.starts_with('0')) {
        return None;
    }
    text.parse().ok()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| alloc::format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

impl Programs {
    /// The list of `programs`, sorted; None if a name is not allowed or
    /// is there twice, or there are too many.
    pub fn new(mut programs: Vec<Program>) -> Option<Programs> {
        programs.sort_by(|a, b| a.name.cmp(&b.name));
        let names_ok = programs.iter().all(|p| valid_name(&p.name));
        let once = programs.windows(2).all(|pair| pair[0].name != pair[1].name);
        (names_ok && once && programs.len() <= PROGRAMS_MAX).then_some(Programs { programs })
    }

    /// Its text, as the list holds it before its signature.
    pub fn text(&self) -> String {
        let mut text = alloc::format!("{MAGIC}\n");
        for program in &self.programs {
            text.push_str(&alloc::format!("program {} {} {}\n", program.name, program.size, hex(&program.sha256)));
        }
        text
    }

    /// The list's text read strictly: sorted, each name once.
    pub fn parse(text: &str) -> Result<Programs, Refusal> {
        let body = text.strip_suffix('\n').ok_or(Refusal::Format("its last line is not ended"))?;
        let mut lines = body.split('\n');
        if lines.next() != Some(MAGIC) {
            return Err(Refusal::Format("its first line is not \"TheTaaJ programs 1\""));
        }
        let mut programs: Vec<Program> = Vec::new();
        for line in lines {
            let words: Vec<&str> = line.split(' ').collect();
            let ["program", name, size, sha256] = words[..] else {
                return Err(Refusal::Format("a line this format does not have"));
            };
            if !valid_name(name) {
                return Err(Refusal::Format("a program's name not allowed"));
            }
            if programs.last().is_some_and(|last| last.name.as_str() >= name) {
                return Err(Refusal::Format("programs not sorted by name, or one twice"));
            }
            if programs.len() == PROGRAMS_MAX {
                return Err(Refusal::TooBig);
            }
            programs.push(Program {
                name: String::from(name),
                size: number(size).ok_or(Refusal::Format("a program's size that is not a number"))?,
                sha256: unhex(sha256).ok_or(Refusal::Format("a program's SHA-256 that is not 64 lower-case hex digits"))?,
            });
        }
        Ok(Programs { programs })
    }

    /// The program of this name, if the list names it.
    pub fn find(&self, name: &str) -> Option<&Program> {
        self.programs.binary_search_by(|p| p.name.as_str().cmp(name)).ok().map(|at| &self.programs[at])
    }

    /// Whether the size is the list's: asked first, before the file is
    /// read, so a program of another size is not hashed at all.
    pub fn size_ok(&self, name: &str, size: u64) -> Verdict {
        match self.find(name) {
            None => Verdict::NotListed,
            Some(program) if program.size != size => Verdict::OtherSize,
            Some(_) => Verdict::Signed,
        }
    }

    /// What the list says of the program `name`, `size` bytes long, its
    /// SHA-256 `digest`.
    pub fn check(&self, name: &str, size: u64, digest: &[u8; 32]) -> Verdict {
        match self.size_ok(name, size) {
            Verdict::Signed if self.find(name).is_some_and(|p| p.sha256 != *digest) => Verdict::Changed,
            verdict => verdict,
        }
    }
}

/// The list in `bytes` checked: the signature first, by a key trusted,
/// then the text.
pub fn open<S: Suite>(bytes: &[u8], trusted: &[PublicKey], policy: Policy) -> Result<Programs, Refusal> {
    if bytes.len() > LIST_MAX {
        return Err(Refusal::TooBig);
    }
    let (text, _) = signature::verify::<S>(CONTEXT, bytes, trusted, policy).map_err(Refusal::Signature)?;
    let text = core::str::from_utf8(text).map_err(|_| Refusal::Format("not text"))?;
    Programs::parse(text)
}

/// The list's bytes, signed by `key`.
pub fn build<S: Suite>(programs: &Programs, key: &Signer, random: &[u8; 32]) -> Vec<u8> {
    let mut bytes = programs.text().into_bytes();
    let block = signature::sign::<S>(CONTEXT, &bytes, key, random);
    bytes.extend_from_slice(&block);
    bytes
}

#[cfg(test)]
mod tests;
