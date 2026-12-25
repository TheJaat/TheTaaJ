//! The `wlan` protocol, version 2. Wi-Fi (K218, k218-sim-1), served by wlan, the station, on "wlan": networks found, joining one, leaving, and what it is doing. Its Ethernet frames go to the network service as any card's, on "nic.wlan". Answers are text, a line each; statuses: 0 OK, 1 NOT_FOUND (no network of that name answered), 2 WRONG_KEY (the 4-way handshake failed: the passphrase is probably wrong), 3 FAILED (the reason is the text), 4 BUSY (a scan or join is already running), 5 REFUSED (no request of this protocol, or a passphrase WPA2 does not allow). The passphrase is never said back or logged, and kept only when asked (JoinKeep), sealed by the keyring. Version 2 (k218-wifi-1): WPA3-Personal (SAE) networks are joined too, and networks are kept across boots - JoinKeep, Forget and Kept - in /var/wifi/networks, sealed with keyring.wifi's key wifi.networks; wlan joins the strongest network kept that it hears when it starts, or once the ring is unlocked.
//!
//! Written by tools/idl from idl/wlan.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "wlan";
pub const VERSION: u16 = 2;

pub const OP_VERSION: u8 = 0;
pub const OP_SCAN: u8 = 1;
pub const OP_JOIN: u8 = 2;
pub const OP_LEAVE: u8 = 3;
pub const OP_STATUS: u8 = 4;
pub const OP_JOIN_KEEP: u8 = 5;
pub const OP_FORGET: u8 = 6;
pub const OP_KEPT: u8 = 7;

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

/// Looks for networks on every channel, then answers Answer with what was found, a line each: the network's name, its address, channel, signal and security. Answered when the scan has ended (a few seconds).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scan;

impl Scan {
    pub const OP: u8 = 1;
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
        (at == message.len()).then_some(Scan)
    }
}

/// Joins the network `ssid` (1 to 32 bytes) with `passphrase` (WPA2- or WPA3-Personal: 8 to 63 printable characters): a scan, authentication (open system, or SAE since version 2), association and the 4-way handshake. Answered Answer when connected (OK, with the network's line) or when it has failed (NOT_FOUND, WRONG_KEY, FAILED).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Join<'a> {
    pub ssid: &'a [u8],
    pub passphrase: &'a [u8],
}

impl<'a> Join<'a> {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes8(out, &mut at, self.ssid)?;
        put_bytes(out, &mut at, self.passphrase)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let ssid = get_bytes8(message, &mut at)?;
        let passphrase = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Join { ssid, passphrase })
    }
}

/// Leaves the network joined, or stops a join. Answered Answer with OK.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Leave;

impl Leave {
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
        (at == message.len()).then_some(Leave)
    }
}

/// What the station is doing: a line - connected (to which network), joining, scanning or idle - and why the last join ended, if it failed; then the frames counted. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status;

impl Status {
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
        (at == message.len()).then_some(Status)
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

/// Since version 2: as Join, and once connected the network is kept - its name and passphrase, sealed by the keyring - to be joined again at the next start. Kept for this run alone while the ring is locked, and written once it is unlocked. Answered Answer as Join, its text saying whether it was kept.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JoinKeep<'a> {
    pub ssid: &'a [u8],
    pub passphrase: &'a [u8],
}

impl<'a> JoinKeep<'a> {
    pub const OP: u8 = 5;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes8(out, &mut at, self.ssid)?;
        put_bytes(out, &mut at, self.passphrase)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let ssid = get_bytes8(message, &mut at)?;
        let passphrase = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(JoinKeep { ssid, passphrase })
    }
}

/// Since version 2: the network `ssid` no longer kept (and written so). OK, or NOT_FOUND if it was not kept. A connection to it stays.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Forget<'a> {
    pub ssid: &'a [u8],
}

impl<'a> Forget<'a> {
    pub const OP: u8 = 6;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes8(out, &mut at, self.ssid)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let ssid = get_bytes8(message, &mut at)?;
        (at == message.len()).then_some(Forget { ssid })
    }
}

/// Since version 2: the networks kept, a name a line - never a passphrase - and whether the keyring has been read yet. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kept;

impl Kept {
    pub const OP: u8 = 7;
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
        (at == message.len()).then_some(Kept)
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    Scan(Scan),
    Join(Join<'a>),
    Leave(Leave),
    Status(Status),
    JoinKeep(JoinKeep<'a>),
    Forget(Forget<'a>),
    Kept(Kept),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Scan::OP => Scan::decode(message).map(Request::Scan),
            Join::OP => Join::decode(message).map(Request::Join),
            Leave::OP => Leave::decode(message).map(Request::Leave),
            Status::OP => Status::decode(message).map(Request::Status),
            JoinKeep::OP => JoinKeep::decode(message).map(Request::JoinKeep),
            Forget::OP => Forget::decode(message).map(Request::Forget),
            Kept::OP => Kept::decode(message).map(Request::Kept),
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
        let sent = Scan;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Scan::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Scan(sent)));
        assert_eq!(Scan::decode(&out[..n + 1]), None);
        let sent = Join { ssid: b"x", passphrase: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Join::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Join(sent)));
        let sent = Leave;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Leave::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Leave(sent)));
        assert_eq!(Leave::decode(&out[..n + 1]), None);
        let sent = Status;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Status::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Status(sent)));
        assert_eq!(Status::decode(&out[..n + 1]), None);
        let sent = Answer { status: 7, text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
        let sent = JoinKeep { ssid: b"x", passphrase: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(JoinKeep::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::JoinKeep(sent)));
        let sent = Forget { ssid: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Forget::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Forget(sent)));
        assert_eq!(Forget::decode(&out[..n + 1]), None);
        let sent = Kept;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Kept::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Kept(sent)));
        assert_eq!(Kept::decode(&out[..n + 1]), None);
    }
}
