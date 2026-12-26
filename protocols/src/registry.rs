//! The `registry` protocol, version 1. The service registry: who answers to which name, and who may ask. init tells it, on its admin channel, what each name is and each client's namespace; a client asks on its own channel, where only its names exist. Every request but Register, Namespace and Withdraw comes with a channel for the answer.
//!
//! Written by tools/idl from idl/registry.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "registry";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_REGISTER: u8 = 1;
pub const OP_NAMESPACE: u8 = 2;
pub const OP_LOOKUP: u8 = 3;
pub const OP_LIST: u8 = 4;
pub const OP_CRASH: u8 = 5;
pub const OP_NARROW: u8 = 6;
pub const OP_WITHDRAW: u8 = 7;
pub const OP_GIVE: u8 = 8;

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

/// init's: a name, the handle that comes with it, and the rights a client's copy gets.
///
/// Its handles, in order: service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Register<'a> {
    pub rights: u32,
    pub name: &'a str,
}

impl<'a> Register<'a> {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.rights)?;
        put_text(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let rights = get_u32(message, &mut at)?;
        let name = get_text(message, &mut at)?;
        (at == message.len()).then_some(Register { rights, name })
    }
}

/// init's: a namespace's label, then its names.
///
/// Its handles, in order: client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Namespace<'a> {
    pub names: &'a [u8],
}

impl<'a> Namespace<'a> {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_words(out, &mut at, self.names)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let names = get_words(message, &mut at)?;
        (at == message.len()).then_some(Namespace { names })
    }
}

/// The service called `name`: answered Answer with OK and a copy of it, or NOT_FOUND.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lookup<'a> {
    pub name: &'a str,
}

impl<'a> Lookup<'a> {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text(message, &mut at)?;
        (at == message.len()).then_some(Lookup { name })
    }
}

/// The names in the asker's namespace: answered Names.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct List;

impl List {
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
        (at == message.len()).then_some(List)
    }
}

/// A test: the registry ends, and init starts it again.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crash;

impl Crash {
    pub const OP: u8 = 5;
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
        (at == message.len()).then_some(Crash)
    }
}

/// A new namespace for a program: its label, then pairs of names - the name for the program, the name it means in the asker's namespace. Answered Answer with OK and the new channel.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Narrow<'a> {
    pub names: &'a [u8],
}

impl<'a> Narrow<'a> {
    pub const OP: u8 = 6;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_words(out, &mut at, self.names)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let names = get_words(message, &mut at)?;
        (at == message.len()).then_some(Narrow { names })
    }
}

/// init's: the name means nothing from now on - its service went (a USB stick pulled out). The registry drops its copy of the handle and closes nothing else: what clients were given stays theirs, and closes when the service closes its end. A lookup then finds nothing; the name may be registered again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Withdraw<'a> {
    pub name: &'a str,
}

impl<'a> Withdraw<'a> {
    pub const OP: u8 = 7;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text(message, &mut at)?;
        (at == message.len()).then_some(Withdraw { name })
    }
}

/// A new namespace with handles in it (K108, users-2): `names` is its label, then `given` names each meaning a handle sent after `answer` in the same order (a user's view of the files), then pairs as Narrow's. Only a namespace init made with "registry.give" in it may ask (login's). Each handle must be a channel's sending end; it is moved into the registry. At most 7. Answered Answer with OK and the new channel.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Give<'a> {
    pub given: u8,
    pub names: &'a [u8],
}

impl<'a> Give<'a> {
    pub const OP: u8 = 8;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.given)?;
        put_words(out, &mut at, self.names)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let given = get_u8(message, &mut at)?;
        let names = get_words(message, &mut at)?;
        (at == message.len()).then_some(Give { given, names })
    }
}

/// What Lookup and Narrow are answered: 0 OK, 1 NOT_FOUND, 2 BAD_REQUEST, with a handle if OK.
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

/// What List is answered: OK and the names - or NOT_FOUND alone, never an OK with fewer, if they do not fit (k261-cargo-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Names<'a> {
    pub status: u8,
    pub names: &'a [u8],
}

impl<'a> Names<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_words(out, &mut at, self.names)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let names = get_words(message, &mut at)?;
        (at == message.len()).then_some(Names { status, names })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    Register(Register<'a>),
    Namespace(Namespace<'a>),
    Lookup(Lookup<'a>),
    List(List),
    Crash(Crash),
    Narrow(Narrow<'a>),
    Withdraw(Withdraw<'a>),
    Give(Give<'a>),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Register::OP => Register::decode(message).map(Request::Register),
            Namespace::OP => Namespace::decode(message).map(Request::Namespace),
            Lookup::OP => Lookup::decode(message).map(Request::Lookup),
            List::OP => List::decode(message).map(Request::List),
            Crash::OP => Crash::decode(message).map(Request::Crash),
            Narrow::OP => Narrow::decode(message).map(Request::Narrow),
            Withdraw::OP => Withdraw::decode(message).map(Request::Withdraw),
            Give::OP => Give::decode(message).map(Request::Give),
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
        let sent = Register { rights: 0x1234_5678, name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Register::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Register(sent)));
        let sent = Namespace { names: b"x\0" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Namespace::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Namespace(sent)));
        let sent = Lookup { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Lookup::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Lookup(sent)));
        let sent = List;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(List::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::List(sent)));
        assert_eq!(List::decode(&out[..n + 1]), None);
        let sent = Crash;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Crash::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Crash(sent)));
        assert_eq!(Crash::decode(&out[..n + 1]), None);
        let sent = Narrow { names: b"x\0" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Narrow::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Narrow(sent)));
        let sent = Withdraw { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Withdraw::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Withdraw(sent)));
        let sent = Give { given: 7, names: b"x\0" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Give::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Give(sent)));
        let sent = Answer { status: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
        assert_eq!(Answer::decode(&out[..n + 1]), None);
        let sent = Names { status: 7, names: b"x\0" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Names::decode(&out[..n]), Some(sent));
    }
}
