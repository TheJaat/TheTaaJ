//! The `init` protocol, version 2. init's requests (abi::init, serve_request in user/src/bin/init.rs): a program started, on the channel the shell holds as "init". A Run has no fixed first byte: its first byte is `kind`, so it is written here as a message without one. init.services and init.power are protocols of their own (init_services, init_power). init does not serve Version yet.
//!
//! Written by tools/idl from idl/init.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "init";
pub const VERSION: u16 = 2;

pub const OP_VERSION: u8 = 0;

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

/// A program started. `kind` is BUILT_IN (1) or IMAGE (2), plus REPLY 0x80, ENVIRONMENT 0x40, DESCRIPTORS 0x20 and LOG 0x10; `flags` (two bytes, little-endian, since version 2) are abi::startup's handle flags (STDOUT, SERVICES, STDIN, STDERR, KEYBOARD, SCREEN), and GROUP (1 << 10, K100): a group of processes to start the program in; and SHELL (1 << 15), which is not one: a shell asks, and init's log says so. `name` is not empty. Without ENVIRONMENT, `arguments` is the command line, words each ending in a zero byte; with it, see RunWithEnvironment. The handles vary, so none are listed: the image if IMAGE, one per flag set, the descriptors' channel if DESCRIPTORS, the group if GROUP, and last a channel for the answer if REPLY.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run<'a> {
    pub kind: u8,
    pub flags: u16,
    pub name: &'a str,
    pub directory: &'a str,
    pub file: &'a str,
    pub arguments: &'a [u8],
}

impl<'a> Run<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u16(out, &mut at, self.flags)?;
        put_text8(out, &mut at, self.name)?;
        put_text8(out, &mut at, self.directory)?;
        put_text8(out, &mut at, self.file)?;
        put_bytes(out, &mut at, self.arguments)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let flags = get_u16(message, &mut at)?;
        let name = get_text8(message, &mut at)?;
        let directory = get_text8(message, &mut at)?;
        let file = get_text8(message, &mut at)?;
        let arguments = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Run { kind, flags, name, directory, file, arguments })
    }
}

/// A Run whose `kind` has ENVIRONMENT (abi::init::pack): `length` is how many bytes of `rest` are the arguments; the environment follows them, NAME=value words each ending in a zero byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunWithEnvironment<'a> {
    pub kind: u8,
    pub flags: u16,
    pub name: &'a str,
    pub directory: &'a str,
    pub file: &'a str,
    pub length: u16,
    pub rest: &'a [u8],
}

impl<'a> RunWithEnvironment<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u16(out, &mut at, self.flags)?;
        put_text8(out, &mut at, self.name)?;
        put_text8(out, &mut at, self.directory)?;
        put_text8(out, &mut at, self.file)?;
        put_u16(out, &mut at, self.length)?;
        put_bytes(out, &mut at, self.rest)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let flags = get_u16(message, &mut at)?;
        let name = get_text8(message, &mut at)?;
        let directory = get_text8(message, &mut at)?;
        let file = get_text8(message, &mut at)?;
        let length = get_u16(message, &mut at)?;
        let rest = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(RunWithEnvironment { kind, flags, name, directory, file, length, rest })
    }
}

/// What a Run is answered, on the request channel or (REPLY) the asker's own: "ok" with the new process's handle, or "error: " and why, with none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer<'a> {
    pub text: &'a str,
}

impl<'a> Answer<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_text(out, &mut at, self.text)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let text = get_text(message, &mut at)?;
        (at == message.len()).then_some(Answer { text })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Version(Version),
}

impl Request {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &[u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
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
        let sent = Run { kind: 7, flags: 0x1234, name: "x", directory: "x", file: "x", arguments: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Run::decode(&out[..n]), Some(sent));
        let sent = RunWithEnvironment { kind: 7, flags: 0x1234, name: "x", directory: "x", file: "x", length: 0x1234, rest: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(RunWithEnvironment::decode(&out[..n]), Some(sent));
        let sent = Answer { text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
    }
}
