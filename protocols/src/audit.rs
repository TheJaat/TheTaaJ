//! The `audit` protocol, version 1. The audit log (K113): what init, the registry and the packages service do with their power, kept by auditd. Records come on "audit.in", which only they hold; reading takes "audit".
//!
//! Written by tools/idl from idl/audit.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "audit";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_PING: u8 = 1;
pub const OP_RECORD: u8 = 2;
pub const OP_READ: u8 = 3;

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

/// A record: one line of what was done. Never answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record<'a> {
    pub text: &'a str,
}

impl<'a> Record<'a> {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text(out, &mut at, self.text)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let text = get_text(message, &mut at)?;
        (at == message.len()).then_some(Record { text })
    }
}

/// The records kept from number `from` on; answered Answer with OK and a line each: NUMBER TICKS TEXT.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Read {
    pub from: u64,
}

impl Read {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.from)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let from = get_u64(message, &mut at)?;
        (at == message.len()).then_some(Read { from })
    }
}

/// What a request is answered: 0 OK, 2 REFUSED; and text.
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
    Ping(Ping),
    Record(Record<'a>),
    Read(Read),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Ping::OP => Ping::decode(message).map(Request::Ping),
            Record::OP => Record::decode(message).map(Request::Record),
            Read::OP => Read::decode(message).map(Request::Read),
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
        let sent = Record { text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Record::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Record(sent)));
        let sent = Read { from: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Read::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Read(sent)));
        assert_eq!(Read::decode(&out[..n + 1]), None);
        let sent = Answer { status: 7, text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
    }
}
