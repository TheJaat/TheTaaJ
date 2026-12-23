//! The `settings` protocol, version 1. The machine's settings (K150), kept by settingsd: "settings" to read and watch, "settings.change" to change them too - all but the guarded ones - and "settings.admin" to change the guarded ones too (settings-guard-1: names under servicefile::settings::GUARDED_PREFIXES, `ssh.` - ssh.admins lets administrators log in over SSH; only an administrator's session holds settings.admin). A setting is a name and a one-line value.
//!
//! Written by tools/idl from idl/settings.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "settings";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_PING: u8 = 1;
pub const OP_GET: u8 = 2;
pub const OP_SET: u8 = 3;
pub const OP_LIST: u8 = 4;
pub const OP_WATCH: u8 = 5;
pub const OP_CHANGED: u8 = 6;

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

/// A setting's value: answered Answer with OK and the value, or NO_SUCH.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Get<'a> {
    pub name: &'a str,
}

impl<'a> Get<'a> {
    pub const OP: u8 = 2;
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
        (at == message.len()).then_some(Get { name })
    }
}

/// `name=value`: the setting changed, kept and told to its watchers. Only on settings.change or settings.admin; a guarded name only on settings.admin - on settings.change it is REFUSED with the text `guarded: changed in an administrator's session only (settings.admin)`, and nothing changes.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Set<'a> {
    pub text: &'a str,
}

impl<'a> Set<'a> {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 1;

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
        (at == message.len()).then_some(Set { text })
    }
}

/// The settings whose names begin with `prefix`: answered Answer with a `name=value` line each.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct List<'a> {
    pub prefix: &'a str,
}

impl<'a> List<'a> {
    pub const OP: u8 = 4;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text(out, &mut at, self.prefix)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let prefix = get_text(message, &mut at)?;
        (at == message.len()).then_some(List { prefix })
    }
}

/// Each change to a setting whose name begins with `prefix`, told on `events` as Changed.
///
/// Its handles, in order: answer, events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Watch<'a> {
    pub prefix: &'a str,
}

impl<'a> Watch<'a> {
    pub const OP: u8 = 5;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text(out, &mut at, self.prefix)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let prefix = get_text(message, &mut at)?;
        (at == message.len()).then_some(Watch { prefix })
    }
}

/// A change, told to a watcher: `name=value`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Changed<'a> {
    pub text: &'a str,
}

impl<'a> Changed<'a> {
    pub const OP: u8 = 6;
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
        (at == message.len()).then_some(Changed { text })
    }
}

/// What a request is answered: 0 OK, 1 NO_SUCH, 2 REFUSED; and text.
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
    Get(Get<'a>),
    Set(Set<'a>),
    List(List<'a>),
    Watch(Watch<'a>),
    Changed(Changed<'a>),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Ping::OP => Ping::decode(message).map(Request::Ping),
            Get::OP => Get::decode(message).map(Request::Get),
            Set::OP => Set::decode(message).map(Request::Set),
            List::OP => List::decode(message).map(Request::List),
            Watch::OP => Watch::decode(message).map(Request::Watch),
            Changed::OP => Changed::decode(message).map(Request::Changed),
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
        let sent = Get { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Get::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Get(sent)));
        let sent = Set { text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Set::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Set(sent)));
        let sent = List { prefix: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(List::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::List(sent)));
        let sent = Watch { prefix: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Watch::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Watch(sent)));
        let sent = Changed { text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Changed::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Changed(sent)));
        let sent = Answer { status: 7, text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
    }
}
