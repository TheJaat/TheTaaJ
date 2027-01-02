//! The `software` protocol, version 1. The Software window's changes (K236, appstore-1; docs/design/software-window.md), served by softwared on "software.admin" - an administrator's alone (session::ADMIN_ONLY). Each request is a change `pkg` can make, checked by the service itself: names well formed, bound to what the window showed (the index's and the details' SHA-256s, the versions, the set kept), every package fetched described by the repository and holding to it. One change at a time. Every request is answered Answer on the channel it carries - PROGRESS as it goes, then one last. The first PROGRESS of a change is "started"; a change whose channel is closed by then (its window gave up waiting) is dropped, nothing done. The window gives up after 5 minutes with no answer of any kind, so a long change keeps saying PROGRESS. Statuses: 0 OK (done; the text says what, a line a package), 1 PROGRESS (more follow: the text is the step, `done` of `total`), 2 FAILED (not done, nothing changed: the text says why), 3 UNREACHABLE (the repository could not be reached: nothing changed), 4 REFUSED (something did not check, or what the window showed has changed: nothing changed), 5 BAD (no request of this protocol, or a name, version or digest not well formed). `names` and `from` are "NAME X.Y.Z" pairs separated by single spaces, at most 64; `index`, `details` and `set` SHA-256s in 64 lowercase hex digits.
//!
//! Written by tools/idl from idl/software.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "software";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_REFRESH: u8 = 1;
pub const OP_INSTALL: u8 = 2;
pub const OP_REMOVE: u8 = 3;
pub const OP_UPDATE: u8 = 4;
pub const OP_CONFIRM: u8 = 5;
pub const OP_ROLLBACK: u8 = 6;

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

/// The kept source's index taken, as `pkg update SOURCE` takes it (checked, what was seen of its repository moved on, kept), and its `details` with it. Nothing is installed or updated. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refresh;

impl Refresh {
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
        (at == message.len()).then_some(Refresh)
    }
}

/// The packages named put in use as one change, fetched from the kept index: every package the install fetches - those chosen and each that comes with them, at the index's versions. Refused if the kept index is not `index` or its kept details not `details` (the words the page showed), if what the service works out itself is not exactly `names`, or if any is in use or would update one in use. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Install<'a> {
    pub index: &'a str,
    pub details: &'a str,
    pub names: &'a str,
}

impl<'a> Install<'a> {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text8(out, &mut at, self.index)?;
        put_text8(out, &mut at, self.details)?;
        put_text(out, &mut at, self.names)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let index = get_text8(message, &mut at)?;
        let details = get_text8(message, &mut at)?;
        let names = get_text(message, &mut at)?;
        (at == message.len()).then_some(Install { index, details, names })
    }
}

/// The packages named, at the versions in use, no longer in use, as one change. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Remove<'a> {
    pub names: &'a str,
}

impl<'a> Remove<'a> {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text(out, &mut at, self.names)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let names = get_text(message, &mut at)?;
        (at == message.len()).then_some(Remove { names })
    }
}

/// The packages named, at the index's newer versions, put in use as one change, the set before kept (J102) until Confirm: `names` every package fetched, `from` the versions in use that the window showed for those it replaces; `index` and `details` as for Install. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Update<'a> {
    pub index: &'a str,
    pub details: &'a str,
    pub from: &'a str,
    pub names: &'a str,
}

impl<'a> Update<'a> {
    pub const OP: u8 = 4;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text8(out, &mut at, self.index)?;
        put_text8(out, &mut at, self.details)?;
        put_text16(out, &mut at, self.from)?;
        put_text(out, &mut at, self.names)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let index = get_text8(message, &mut at)?;
        let details = get_text8(message, &mut at)?;
        let from = get_text16(message, &mut at)?;
        let names = get_text(message, &mut at)?;
        (at == message.len()).then_some(Update { index, details, from, names })
    }
}

/// The set an update kept let go, its snapshot deleted (`pkg confirm`) - if `set` is the SHA-256 of that set's list. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Confirm<'a> {
    pub set: &'a str,
}

impl<'a> Confirm<'a> {
    pub const OP: u8 = 5;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text8(out, &mut at, self.set)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let set = get_text8(message, &mut at)?;
        (at == message.len()).then_some(Confirm { set })
    }
}

/// The set an update kept put back in use (`pkg rollback`) - if `set` is the SHA-256 of that set's list. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rollback<'a> {
    pub set: &'a str,
}

impl<'a> Rollback<'a> {
    pub const OP: u8 = 6;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text8(out, &mut at, self.set)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let set = get_text8(message, &mut at)?;
        (at == message.len()).then_some(Rollback { set })
    }
}

/// What a request is answered, as it goes and last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer<'a> {
    pub status: u8,
    pub done: u64,
    pub total: u64,
    pub text: &'a str,
}

impl<'a> Answer<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u64(out, &mut at, self.done)?;
        put_u64(out, &mut at, self.total)?;
        put_text(out, &mut at, self.text)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let done = get_u64(message, &mut at)?;
        let total = get_u64(message, &mut at)?;
        let text = get_text(message, &mut at)?;
        (at == message.len()).then_some(Answer { status, done, total, text })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    Refresh(Refresh),
    Install(Install<'a>),
    Remove(Remove<'a>),
    Update(Update<'a>),
    Confirm(Confirm<'a>),
    Rollback(Rollback<'a>),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Refresh::OP => Refresh::decode(message).map(Request::Refresh),
            Install::OP => Install::decode(message).map(Request::Install),
            Remove::OP => Remove::decode(message).map(Request::Remove),
            Update::OP => Update::decode(message).map(Request::Update),
            Confirm::OP => Confirm::decode(message).map(Request::Confirm),
            Rollback::OP => Rollback::decode(message).map(Request::Rollback),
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
        let sent = Refresh;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Refresh::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Refresh(sent)));
        assert_eq!(Refresh::decode(&out[..n + 1]), None);
        let sent = Install { index: "x", details: "x", names: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Install::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Install(sent)));
        let sent = Remove { names: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Remove::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Remove(sent)));
        let sent = Update { index: "x", details: "x", from: "x", names: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Update::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Update(sent)));
        let sent = Confirm { set: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Confirm::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Confirm(sent)));
        assert_eq!(Confirm::decode(&out[..n + 1]), None);
        let sent = Rollback { set: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Rollback::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Rollback(sent)));
        assert_eq!(Rollback::decode(&out[..n + 1]), None);
        let sent = Answer { status: 7, done: 0x1234_5678_9abc_def0, total: 0x1234_5678_9abc_def0, text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
    }
}
