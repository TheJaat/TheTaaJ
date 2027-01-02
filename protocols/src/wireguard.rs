//! The `wireguard` protocol, version 1. WireGuard (wireguard-1), served by the wireguard service on "wireguard": tunnels imported from wg-quick's files, brought up and down, and shown - for the `wg` command. The tunnel itself reaches the network service as a card, "nic.wg". Answers are text, a line each; statuses: 0 OK, 1 NOT_FOUND (no tunnel of that name), 2 BAD_CONFIG (the file is refused: the text says on which line and for which key, never a value), 3 FAILED (the reason is the text), 4 BUSY (another tunnel is up), 5 REFUSED (no request of this protocol), 6 LOCKED (the keyring is locked: its keys cannot be sealed or unsealed yet). A private or preshared key is never said back or logged: it is sealed by keyd (keyring.wireguard's key wireguard.keys) into /var/wireguard/NAME.key as soon as it comes, and the configuration kept without it in /var/wireguard/NAME.conf.
//!
//! Written by tools/idl from idl/wireguard.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "wireguard";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_IMPORT: u8 = 1;
pub const OP_UP: u8 = 2;
pub const OP_DOWN: u8 = 3;
pub const OP_SHOW: u8 = 4;
pub const OP_SET: u8 = 5;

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

/// The wg-quick file `config` (its text, at most 12 KiB) kept as the tunnel `name` (1 to 15 letters, digits, `_`, `=`, `+`, `.` and `-`, as Linux's interface names): read strictly - PostUp and the other commands wg-quick runs are refused, as are keys it does not know - its secrets sealed and written apart. A tunnel of that name is replaced (not one that is up: BUSY). Answered Answer: OK with what was kept and any warning (DNS not applied, IPv6 not carried), BAD_CONFIG, LOCKED or FAILED.
///
/// Its handles, in order: answer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Import<'a> {
    pub name: &'a str,
    pub config: &'a [u8],
}

/// Its secret fields shown as their length alone: never formatted.
impl<'a> core::fmt::Debug for Import<'a> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Import")
            .field("name", &self.name)
            .field("config", &format_args!("<{} bytes, not shown>", self.config.len()))
            .finish()
    }
}

impl<'a> Import<'a> {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text8(out, &mut at, self.name)?;
        put_bytes(out, &mut at, self.config)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text8(message, &mut at)?;
        let config = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Import { name, config })
    }
}

/// The tunnel `name` up: its keys unsealed, its socket bound, the card's link up - net then asks its address by DHCP, which the card answers with the configuration's. The routes are `wg up`'s to set (it holds net.admin; this service does not): the answer's lines `lease ADDRESS/PREFIX GATEWAY`, `route NETWORK/PREFIX` for each IPv4 AllowedIP, `endpoint ADDRESS` for each peer's, and `all` if a peer's AllowedIPs take every address. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Up<'a> {
    pub name: &'a str,
}

impl<'a> Up<'a> {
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
        (at == message.len()).then_some(Up { name })
    }
}

/// The tunnel `name` down: every session's keys wiped, the socket closed, the card's link down. Answered Answer with the same lines as Up, for `wg down` to take its routes away by - also when this service was started again since (the tunnel is then already down).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Down<'a> {
    pub name: &'a str,
}

impl<'a> Down<'a> {
    pub const OP: u8 = 3;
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
        (at == message.len()).then_some(Down { name })
    }
}

/// What `wg show` says: the tunnel up, if one is - its public key, port, and each peer's public key, endpoint, AllowedIPs, last handshake, bytes in and out and persistent keepalive - then the tunnels kept. Never a private or preshared key. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Show;

impl Show {
    pub const OP: u8 = 4;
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
        (at == message.len()).then_some(Show)
    }
}

/// A setting of the tunnel up, `words`: `rekey-after SECONDS` - REKEY_AFTER_TIME shortened (1 to 120; a test's, to see a rekey soon; never lengthened). Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Set<'a> {
    pub words: &'a str,
}

impl<'a> Set<'a> {
    pub const OP: u8 = 5;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text(out, &mut at, self.words)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let words = get_text(message, &mut at)?;
        (at == message.len()).then_some(Set { words })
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
    Import(Import<'a>),
    Up(Up<'a>),
    Down(Down<'a>),
    Show(Show),
    Set(Set<'a>),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Import::OP => Import::decode(message).map(Request::Import),
            Up::OP => Up::decode(message).map(Request::Up),
            Down::OP => Down::decode(message).map(Request::Down),
            Show::OP => Show::decode(message).map(Request::Show),
            Set::OP => Set::decode(message).map(Request::Set),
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
        let sent = Import { name: "x", config: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Import::decode(&out[..n]), Some(sent));
        let shown = std::format!("{sent:?}");
        assert!(shown.contains("not shown") && !shown.contains(&std::format!("config: {:?}", b"x")), "{shown}");
        assert_eq!(Request::decode(&out[..n]), Some(Request::Import(sent)));
        let sent = Up { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Up::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Up(sent)));
        assert_eq!(Up::decode(&out[..n + 1]), None);
        let sent = Down { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Down::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Down(sent)));
        assert_eq!(Down::decode(&out[..n + 1]), None);
        let sent = Show;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Show::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Show(sent)));
        assert_eq!(Show::decode(&out[..n + 1]), None);
        let sent = Set { words: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Set::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Set(sent)));
        let sent = Answer { status: 7, text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
    }
}
