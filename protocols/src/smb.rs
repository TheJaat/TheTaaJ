//! The `smb` protocol, version 1. SMB shares (smb-1, K302), served by smbfs on "smb.admin" (administrators' only): mounting a share of a Windows or Samba server at /mnt/smb/NAME/SHARE, unmounting it, and what is mounted. SMB 3.1.1 alone (never SMB1), NTLMv2 inside SPNEGO, every message after the session's set-up encrypted (AES-256-GCM or AES-128-GCM) or - only with the `sign-only` flag, for a server that cannot encrypt - signed; docs/design/smb.md. Answers are text, a line each; statuses: 0 OK, 1 NOT_FOUND (no such share on the server, or nothing mounted by that name), 2 WRONG_PASSWORD (the server refused the user or password), 3 FAILED (the reason is the text: the connection, a reply refused), 4 UNSUPPORTED (the server cannot give what is required: SMB 3.1.1, encryption, NTLMv2, a session that is not a guest's), 5 REFUSED (a bad name or request, or a mount of that name already), 6 BUSY (a mount is being made). The password is never said back or logged, and kept nowhere: wiped once the session is set up.
//!
//! Written by tools/idl from idl/smb.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "smb";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_MOUNT: u8 = 1;
pub const OP_UNMOUNT: u8 = 2;
pub const OP_MOUNTS: u8 = 3;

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

/// Mounts `share` of `server` (a DNS name or an address, as typed), on `port` (0: 445), as `name` (empty: the server, IPv6's ':' made '-'), at /mnt/smb/NAME/SHARE, as `user` in `domain` (empty: the server's own accounts). `flags` 1: sign-only (a server that cannot encrypt is taken; one that can is still encrypted). Answered Answer once the share is mounted (OK, with a line saying the cipher and signing) or has failed - the connection (the network service's connect time), then at most 30 s for the set-up; files are served meanwhile.
///
/// Its handles, in order: answer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Mount<'a> {
    pub server: &'a str,
    pub port: u16,
    pub share: &'a str,
    pub name: &'a str,
    pub user: &'a str,
    pub domain: &'a str,
    pub flags: u8,
    pub password: &'a [u8],
}

/// Its secret fields shown as their length alone: never formatted.
impl<'a> core::fmt::Debug for Mount<'a> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Mount")
            .field("server", &self.server)
            .field("port", &self.port)
            .field("share", &self.share)
            .field("name", &self.name)
            .field("user", &self.user)
            .field("domain", &self.domain)
            .field("flags", &self.flags)
            .field("password", &format_args!("<{} bytes, not shown>", self.password.len()))
            .finish()
    }
}

impl<'a> Mount<'a> {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text8(out, &mut at, self.server)?;
        put_u16(out, &mut at, self.port)?;
        put_text8(out, &mut at, self.share)?;
        put_text8(out, &mut at, self.name)?;
        put_text8(out, &mut at, self.user)?;
        put_text8(out, &mut at, self.domain)?;
        put_u8(out, &mut at, self.flags)?;
        put_bytes(out, &mut at, self.password)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let server = get_text8(message, &mut at)?;
        let port = get_u16(message, &mut at)?;
        let share = get_text8(message, &mut at)?;
        let name = get_text8(message, &mut at)?;
        let user = get_text8(message, &mut at)?;
        let domain = get_text8(message, &mut at)?;
        let flags = get_u8(message, &mut at)?;
        let password = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Mount { server, port, share, name, user, domain, flags, password })
    }
}

/// Unmounts `name`: the tree and session ended (a courtesy, a few seconds at most), the connection closed. OK, or NOT_FOUND.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unmount<'a> {
    pub name: &'a str,
}

impl<'a> Unmount<'a> {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text8(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text8(message, &mut at)?;
        (at == message.len()).then_some(Unmount { name })
    }
}

/// What is mounted, a line each: the name, the server and port, the share, the user, the cipher and signing algorithm, and up or down (and why). Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mounts;

impl Mounts {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Mounts)
    }
}

/// What a request is answered: its status, and its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer<'a> {
    pub status: u8,
    pub text: &'a str,
}

impl<'a> Answer<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_text(out, &mut at, self.text)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let text = get_text(message, &mut at)?;
        (at == message.len()).then_some(Answer { status, text })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    Mount(Mount<'a>),
    Unmount(Unmount<'a>),
    Mounts(Mounts),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Mount::OP => Mount::decode(message).map(Request::Mount),
            Unmount::OP => Unmount::decode(message).map(Request::Unmount),
            Mounts::OP => Mounts::decode(message).map(Request::Mounts),
            _ => None,
        }
    }
}

#[cfg(test)]
mod written_tests {
    extern crate std;
    use super::*;

    #[test]
    fn every_message_goes_out_and_comes_back() {
        let mut out = [0u8; 512];
        let sent = Version { version: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Version::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Version(sent)));
        assert_eq!(Version::decode(&out[..n + 1]), None);
        let sent = Mount { server: "x", port: 0x1234, share: "x", name: "x", user: "x", domain: "x", flags: 7, password: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Mount::decode(&out[..n]), Some(sent));
        let shown = std::format!("{sent:?}");
        assert!(shown.contains("not shown") && !shown.contains(&std::format!("password: {:?}", b"x")), "{shown}");
        assert_eq!(Request::decode(&out[..n]), Some(Request::Mount(sent)));
        let sent = Unmount { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Unmount::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Unmount(sent)));
        assert_eq!(Unmount::decode(&out[..n + 1]), None);
        let sent = Mounts;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Mounts::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Mounts(sent)));
        assert_eq!(Mounts::decode(&out[..n + 1]), None);
        let sent = Answer { status: 7, text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
    }
}
