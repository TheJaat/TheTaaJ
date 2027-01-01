//! The `mdns` protocol, version 1. Multicast DNS and DNS-SD (mdns-1, RFC 6762 and 6763; docs/design/mdns.md): what programs ask of the machine's mdnsd - `.local` names' addresses, the services on the link, and (on "mdns.publish", administrators') a service of this machine's announced. Each request comes with a channel for the answer first among its handles; each waits at most `wait_ms` (5000 at most) for answers from the link, and at most 32 wait at once (NO_ROOM past that). Statuses (mdns::client): 0 OK, 1 BAD_REQUEST, 2 NO_SUCH (nothing answered by then), 3 NO_ROOM, 4 NOT_ALLOWED, 5 HELD (announcing is off: published when it is turned on). Names and TXT strings come from the link: a program writing them to a terminal escapes them (mdns::client::escape).
//!
//! Written by tools/idl from idl/mdns.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "mdns";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_RESOLVE: u8 = 1;
pub const OP_BROWSE: u8 = 2;
pub const OP_LOOKUP: u8 = 3;
pub const OP_STATUS: u8 = 4;
pub const OP_PUBLISH: u8 = 5;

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

/// `name`'s addresses (a `.local` name; BAD_REQUEST otherwise): `family` 4, 6 or 0 for both. Answered Addresses, or Answer with NO_SUCH.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resolve<'a> {
    pub family: u8,
    pub wait_ms: u16,
    pub name: &'a str,
}

impl<'a> Resolve<'a> {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.family)?;
        put_u16(out, &mut at, self.wait_ms)?;
        put_text(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let family = get_u8(message, &mut at)?;
        let wait_ms = get_u16(message, &mut at)?;
        let name = get_text(message, &mut at)?;
        (at == message.len()).then_some(Resolve { family, wait_ms, name })
    }
}

/// The instances of service type `kind` (`_ipp._tcp.local`) heard by the deadline: answered Instances.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Browse<'a> {
    pub wait_ms: u16,
    pub kind: &'a str,
}

impl<'a> Browse<'a> {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.wait_ms)?;
        put_text(out, &mut at, self.kind)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let wait_ms = get_u16(message, &mut at)?;
        let kind = get_text(message, &mut at)?;
        (at == message.len()).then_some(Browse { wait_ms, kind })
    }
}

/// Instance `instance` of `kind`: its host, port, TXT and the host's addresses. Answered Service, or Answer with NO_SUCH.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lookup<'a> {
    pub wait_ms: u16,
    pub instance: &'a str,
    pub kind: &'a str,
}

impl<'a> Lookup<'a> {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.wait_ms)?;
        put_text8(out, &mut at, self.instance)?;
        put_text(out, &mut at, self.kind)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let wait_ms = get_u16(message, &mut at)?;
        let instance = get_text8(message, &mut at)?;
        let kind = get_text(message, &mut at)?;
        (at == message.len()).then_some(Lookup { wait_ms, instance, kind })
    }
}

/// What mdnsd is doing: answered Answer with OK and its lines - the name announced, announcing on or off, the interfaces, the cache, the counters.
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

/// On "mdns.publish" only: `instance` of `kind` on `port`, with the TXT strings `txt` (each a length byte and its bytes; 1300 bytes at most), announced while `keep` is open - closed, it is said goodbye to. Answered Published once it is probed (with the name taken after any rename), or at once with HELD; or Answer (BAD_REQUEST, NO_ROOM: 16 at most, NOT_ALLOWED on "mdns").
///
/// Its handles, in order: answer, keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Publish<'a> {
    pub port: u16,
    pub instance: &'a str,
    pub kind: &'a str,
    pub txt: &'a [u8],
}

impl<'a> Publish<'a> {
    pub const OP: u8 = 5;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.port)?;
        put_text8(out, &mut at, self.instance)?;
        put_text8(out, &mut at, self.kind)?;
        put_bytes(out, &mut at, self.txt)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let port = get_u16(message, &mut at)?;
        let instance = get_text8(message, &mut at)?;
        let kind = get_text8(message, &mut at)?;
        let txt = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Publish { port, instance, kind, txt })
    }
}

/// A failure, or Status's lines.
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

/// Resolve's answer: OK, then each address, 16 bytes (an IPv4 one as ::ffff:a.b.c.d).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Addresses<'a> {
    pub status: u8,
    pub addresses: &'a [u8],
}

impl<'a> Addresses<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_bytes(out, &mut at, self.addresses)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let addresses = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Addresses { status, addresses })
    }
}

/// Browse's answer: OK, then each instance's label, a length byte and its bytes - a label may hold any byte, dots too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instances<'a> {
    pub status: u8,
    pub instances: &'a [u8],
}

impl<'a> Instances<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_bytes(out, &mut at, self.instances)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let instances = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Instances { status, instances })
    }
}

/// Lookup's answer: OK, the port, the host's name, its addresses (16 bytes each), then the TXT strings (each a length byte and its bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Service<'a> {
    pub status: u8,
    pub port: u16,
    pub host: &'a str,
    pub addresses: &'a [u8],
    pub txt: &'a [u8],
}

impl<'a> Service<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u16(out, &mut at, self.port)?;
        put_text8(out, &mut at, self.host)?;
        put_bytes8(out, &mut at, self.addresses)?;
        put_bytes(out, &mut at, self.txt)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let port = get_u16(message, &mut at)?;
        let host = get_text8(message, &mut at)?;
        let addresses = get_bytes8(message, &mut at)?;
        let txt = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Service { status, port, host, addresses, txt })
    }
}

/// Publish's answer: OK or HELD, and the instance's name now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Published<'a> {
    pub status: u8,
    pub instance: &'a str,
}

impl<'a> Published<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_text(out, &mut at, self.instance)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let instance = get_text(message, &mut at)?;
        (at == message.len()).then_some(Published { status, instance })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    Resolve(Resolve<'a>),
    Browse(Browse<'a>),
    Lookup(Lookup<'a>),
    Status(Status),
    Publish(Publish<'a>),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Resolve::OP => Resolve::decode(message).map(Request::Resolve),
            Browse::OP => Browse::decode(message).map(Request::Browse),
            Lookup::OP => Lookup::decode(message).map(Request::Lookup),
            Status::OP => Status::decode(message).map(Request::Status),
            Publish::OP => Publish::decode(message).map(Request::Publish),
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
        let sent = Resolve { family: 7, wait_ms: 0x1234, name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Resolve::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Resolve(sent)));
        let sent = Browse { wait_ms: 0x1234, kind: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Browse::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Browse(sent)));
        let sent = Lookup { wait_ms: 0x1234, instance: "x", kind: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Lookup::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Lookup(sent)));
        let sent = Status;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Status::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Status(sent)));
        assert_eq!(Status::decode(&out[..n + 1]), None);
        let sent = Publish { port: 0x1234, instance: "x", kind: "x", txt: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Publish::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Publish(sent)));
        let sent = Answer { status: 7, text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
        let sent = Addresses { status: 7, addresses: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Addresses::decode(&out[..n]), Some(sent));
        let sent = Instances { status: 7, instances: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Instances::decode(&out[..n]), Some(sent));
        let sent = Service { status: 7, port: 0x1234, host: "x", addresses: b"x", txt: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Service::decode(&out[..n]), Some(sent));
        let sent = Published { status: 7, instance: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Published::decode(&out[..n]), Some(sent));
    }
}
