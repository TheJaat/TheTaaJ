//! The `imaged` protocol, version 1. Prepared images (K216, docs/shared-libraries.md): imaged links a dynamic program ahead of time with its libraries, all from the package store's sealed objects, into a sealed image init can start as it starts any program. Asked for on "imaged", only by libc's posix_spawn and only for a program with PT_DYNAMIC: a static program never asks. The request as TheJat-WSL decided it (mailbox, TheJat-WSL 7).
//!
//! Written by tools/idl from idl/imaged.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "imaged";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_PREPARE: u8 = 1;

/// The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    pub version: u16,
}

impl Version {
    pub const OP: u8 = 0;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.version)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let version = get_u16(message, &mut at)?;
        (at == message.len()).then_some(Version { version })
    }
}

/// Prepare the program in `file`, its sealed file object (read-only). `version` is 1 and `flags` 0 (reserved, refused otherwise). `path` is the program's resolved path, `length` bytes and at most PATH_MAX, said only in messages: what is prepared is keyed by the object's contents, never by the path. Answered Prepared on `answer`: the channel imaged is asked on is every asker's, as every service's here is, so the answer needs one of its own (written so on shlib-1, MaK-WSL's mailbox; TheJat-WSL 7 said one handle).
///
/// Its handles, in order: file, answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prepare<'a> {
    pub version: u16,
    pub flags: u16,
    pub length: u16,
    pub path: &'a str,
}

impl<'a> Prepare<'a> {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.version)?;
        put_u16(out, &mut at, self.flags)?;
        put_u16(out, &mut at, self.length)?;
        put_text(out, &mut at, self.path)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let version = get_u16(message, &mut at)?;
        let flags = get_u16(message, &mut at)?;
        let length = get_u16(message, &mut at)?;
        let path = get_text(message, &mut at)?;
        (at == message.len()).then_some(Prepare { version, flags, length, path })
    }
}

/// What Prepare is answered: 0 IMAGE, with the image (a sealed object, started from as a file is); 1 NOT_DYNAMIC; 2 REFUSED, and why; 3 NOT_NOW (busy, or a version it does not know), and why. A reason is UTF-8 and at most 256 bytes. On 1, 3 or no answer within 200 ms, libc starts the program as it always has.
///
/// Its handles, in order: image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prepared<'a> {
    pub status: u32,
    pub reason: &'a str,
}

impl<'a> Prepared<'a> {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u32(out, &mut at, self.status)?;
        put_text(out, &mut at, self.reason)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u32(message, &mut at)?;
        let reason = get_text(message, &mut at)?;
        (at == message.len()).then_some(Prepared { status, reason })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    Prepare(Prepare<'a>),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Prepare::OP => Prepare::decode(message).map(Request::Prepare),
            _ => None,
        }
    }
}

#[cfg(test)]
mod written_tests {
    use super::*;

    #[test]
    fn every_message_goes_out_and_comes_back() {
        let mut out = [0u8; 512];
        let sent = Version { version: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Version::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Version(sent)));
        assert_eq!(Version::decode(&out[..n + 1]), None);
        let sent = Prepare { version: 0x1234, flags: 0x1234, length: 0x1234, path: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Prepare::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Prepare(sent)));
        let sent = Prepared { status: 0x1234_5678, reason: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Prepared::decode(&out[..n]), Some(sent));
    }
}
