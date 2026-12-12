//! The `bluetooth` protocol, version 1. Bluetooth (K219), served by btd, the host, on "bluetooth": the radios, looking for devices, and what was found. Answers are text, a line each; statuses: 0 OK, 1 NO_RADIO (none is driven), 2 BUSY (a search is already running), 3 FAILED (the radio refused; the reason is the text), 4 REFUSED (no request of this protocol). Pairing, connecting and forgetting come with bt-5 and bt-6, on "bluetooth.admin".
//!
//! Written by tools/idl from idl/bluetooth.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "bluetooth";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_PING: u8 = 1;
pub const OP_RADIOS: u8 = 2;
pub const OP_SCAN: u8 = 3;
pub const OP_DEVICES: u8 = 4;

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

/// Init's watchdog asks: answered Answer with OK.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ping;

impl Ping {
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
        (at == message.len()).then_some(Ping)
    }
}

/// The radios driven: a line each - its number, where it is plugged in, its address, HCI version, maker, LE or not. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Radios;

impl Radios {
    pub const OP: u8 = 2;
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
        (at == message.len()).then_some(Radios)
    }
}

/// Looks for devices for `seconds` (1 to 30; others are taken as 10), classic inquiry and LE scanning, then answers Answer with what was found, a line each: address, LE or classic, the signal, the name if it said one, and whether it is a keyboard or mouse. Found devices stay listed for Devices. Nothing is connected to.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scan {
    pub seconds: u8,
}

impl Scan {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.seconds)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let seconds = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Scan { seconds })
    }
}

/// What the last search found, as Scan answers it, without looking again. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Devices;

impl Devices {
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
        (at == message.len()).then_some(Devices)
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
pub enum Request {
    Version(Version),
    Ping(Ping),
    Radios(Radios),
    Scan(Scan),
    Devices(Devices),
}

impl Request {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &[u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Ping::OP => Ping::decode(message).map(Request::Ping),
            Radios::OP => Radios::decode(message).map(Request::Radios),
            Scan::OP => Scan::decode(message).map(Request::Scan),
            Devices::OP => Devices::decode(message).map(Request::Devices),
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
        let sent = Ping;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Ping::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Ping(sent)));
        assert_eq!(Ping::decode(&out[..n + 1]), None);
        let sent = Radios;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Radios::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Radios(sent)));
        assert_eq!(Radios::decode(&out[..n + 1]), None);
        let sent = Scan { seconds: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Scan::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Scan(sent)));
        assert_eq!(Scan::decode(&out[..n + 1]), None);
        let sent = Devices;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Devices::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Devices(sent)));
        assert_eq!(Devices::decode(&out[..n + 1]), None);
        let sent = Answer { status: 7, text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
    }
}
