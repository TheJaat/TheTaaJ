//! The `login` protocol, version 1. Logging in from another machine (K185 step 4, logind-1; docs/design/k185-terminal-and-login.md, sections 4 and 5). logind serves "login.remote", given by init to the machine's sshd only: sshd carries the bytes and logind decides who a connection may start a session for. A session is started only with a proof - the bytes the client signed (RFC 4252 7: the session id, then the request up to its signature) and the signature, which logind checks again itself - by a key in the user's list, etc/ssh/authorized/NAME, and only once per session id. Every request is answered Answer. Statuses: 0 OK (started, or for Check: the key would do), 1 REFUSED (no such user, the key not listed, the proof not good or used before, an administrator while that is off, no user ever made, as many sessions as may be: which of these is logind's log's, never told), 2 LOCKED (the user's files are locked and there is no terminal to ask their password on: step 6), 3 BAD (not a request of this protocol, or its fields out of bounds), 4 FAILED (the session could not be made: its names, its home or its start; logind's log says which). On a started session's `session` channel logind sends Ended once, when the session's program has ended; sshd closing its end ends the session - a command at once, a shell after its hang-up.
//!
//! Written by tools/idl from idl/login.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "login";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_CHECK: u8 = 1;
pub const OP_SHELL: u8 = 2;
pub const OP_EXEC: u8 = 3;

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

/// Would `key` (an Ed25519 public key, 32 bytes, or an ECDSA P-256 point in SEC 1's uncompressed form, 65 bytes: ssh-ecdsa-1) let `user` in? For the client's question before it signs (USERAUTH_PK_OK). Answered Answer: OK or REFUSED. Limited per name in a minute (users::remote::CHECKS_PER_MINUTE): more are refused.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Check<'a> {
    pub user: &'a str,
    pub key: &'a [u8],
}

impl<'a> Check<'a> {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text8(out, &mut at, self.user)?;
        put_bytes8(out, &mut at, self.key)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let user = get_text8(message, &mut at)?;
        let key = get_bytes8(message, &mut at)?;
        (at == message.len()).then_some(Check { user, key })
    }
}

/// `user`'s shell on a terminal: `keys` is its standard input (receive), `screen` its standard output (send) - the pty's shell ends - with TERM `term`. `peer` is the client's address, for logind's log. `proof` (the bytes the client signed) and `signature` (64 bytes: Ed25519's, or ECDSA's r || s over SHA-256 for a P-256 `key`) are the proof, by `key` (32 or 65 bytes, as Check's). Answered Answer; the handles are taken whatever it answers.
///
/// Its handles, in order: answer, keys, screen, session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shell<'a> {
    pub user: &'a str,
    pub peer: &'a str,
    pub key: &'a [u8],
    pub signature: &'a [u8],
    pub proof: &'a [u8],
    pub term: &'a str,
}

impl<'a> Shell<'a> {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 4;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text8(out, &mut at, self.user)?;
        put_text8(out, &mut at, self.peer)?;
        put_bytes8(out, &mut at, self.key)?;
        put_bytes8(out, &mut at, self.signature)?;
        put_bytes8(out, &mut at, self.proof)?;
        put_text8(out, &mut at, self.term)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let user = get_text8(message, &mut at)?;
        let peer = get_text8(message, &mut at)?;
        let key = get_bytes8(message, &mut at)?;
        let signature = get_bytes8(message, &mut at)?;
        let proof = get_bytes8(message, &mut at)?;
        let term = get_text8(message, &mut at)?;
        (at == message.len()).then_some(Shell { user, peer, key, signature, proof, term })
    }
}

/// `user`'s `command` (`sh -c COMMAND`), with `input` (receive), `output` and `errors` (send) as its standard streams, and no terminal. The rest as Shell. Answered Answer; the handles are taken whatever it answers.
///
/// Its handles, in order: answer, input, output, errors, session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exec<'a> {
    pub user: &'a str,
    pub peer: &'a str,
    pub key: &'a [u8],
    pub signature: &'a [u8],
    pub proof: &'a [u8],
    pub command: &'a [u8],
}

impl<'a> Exec<'a> {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 5;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text8(out, &mut at, self.user)?;
        put_text8(out, &mut at, self.peer)?;
        put_bytes8(out, &mut at, self.key)?;
        put_bytes8(out, &mut at, self.signature)?;
        put_bytes8(out, &mut at, self.proof)?;
        put_bytes(out, &mut at, self.command)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let user = get_text8(message, &mut at)?;
        let peer = get_text8(message, &mut at)?;
        let key = get_bytes8(message, &mut at)?;
        let signature = get_bytes8(message, &mut at)?;
        let proof = get_bytes8(message, &mut at)?;
        let command = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Exec { user, peer, key, signature, proof, command })
    }
}

/// What every request is answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer {
    pub status: u8,
}

impl Answer {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Answer { status })
    }
}

/// On a session's channel, once: its program ended, with this status (0-255 as the program gave it; a signal or a fault as the kernel's code, which sshd sends the client as 255).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended {
    pub status: i64,
}

impl Ended {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_i64(out, &mut at, self.status)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_i64(message, &mut at)?;
        (at == message.len()).then_some(Ended { status })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    Check(Check<'a>),
    Shell(Shell<'a>),
    Exec(Exec<'a>),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Check::OP => Check::decode(message).map(Request::Check),
            Shell::OP => Shell::decode(message).map(Request::Shell),
            Exec::OP => Exec::decode(message).map(Request::Exec),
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
        let sent = Check { user: "x", key: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Check::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Check(sent)));
        assert_eq!(Check::decode(&out[..n + 1]), None);
        let sent = Shell { user: "x", peer: "x", key: b"x", signature: b"x", proof: b"x", term: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Shell::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Shell(sent)));
        assert_eq!(Shell::decode(&out[..n + 1]), None);
        let sent = Exec { user: "x", peer: "x", key: b"x", signature: b"x", proof: b"x", command: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Exec::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Exec(sent)));
        let sent = Answer { status: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
        assert_eq!(Answer::decode(&out[..n + 1]), None);
        let sent = Ended { status: -3 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Ended::decode(&out[..n]), Some(sent));
        assert_eq!(Ended::decode(&out[..n + 1]), None);
    }
}
