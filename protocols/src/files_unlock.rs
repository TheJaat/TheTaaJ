//! The `files_unlock` protocol, version 1. The system disk's lock (K109): an encrypted system disk, opened by each user's password (its user slots, `taajfs::slots`). The file service serves two names of it. "files.unlock" (init's shell only, the log-in) takes Unlock. "files.slots" (init's shell and an administrator's session) takes SlotAdd and SlotRemove. Both take State. A plain disk answers PLAIN to all but State. Statuses: 0 OK, 1 REFUSED (not on this channel, or already unlocked), 2 WRONG (a wrong name or password: the same for both, after the same work), 3 DAMAGED (the slots or the volume changed or damaged; the log says which), 4 FULL (32 slots in use), 5 LAST (the last slot is never removed), 6 NO_SUCH (no slot by that name), 7 PLAIN (the disk is not encrypted with user slots), 8 LOCKED (not unlocked yet), 9 DISK (the disk failed the write), 10 BAD (a name of 1 to 64 bytes, a password of 1 to 1024), 11 MEMORY (the password's Argon2id found no memory at that moment: nothing opened or written; try again).
//!
//! Written by tools/idl from idl/files_unlock.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "files_unlock";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_UNLOCK: u8 = 1;
pub const OP_SLOT_ADD: u8 = 2;
pub const OP_SLOT_REMOVE: u8 = 3;
pub const OP_STATE: u8 = 4;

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

/// The disk opened by `name`'s `password`, and its files served from then on. Answered Answer. The password is wiped as soon as it is used.
///
/// Its handles, in order: answer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Unlock<'a> {
    pub name: &'a str,
    pub password: &'a [u8],
}

/// Its secret fields shown as their length alone: never formatted.
impl<'a> core::fmt::Debug for Unlock<'a> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Unlock")
            .field("name", &self.name)
            .field("password", &format_args!("<{} bytes, not shown>", self.password.len()))
            .finish()
    }
}

impl<'a> Unlock<'a> {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text8(out, &mut at, self.name)?;
        put_bytes(out, &mut at, self.password)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text8(message, &mut at)?;
        let password = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Unlock { name, password })
    }
}

/// `name`'s slot made, or its password changed, with a new slot's costs; written before the answer. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SlotAdd<'a> {
    pub name: &'a str,
    pub password: &'a [u8],
}

/// Its secret fields shown as their length alone: never formatted.
impl<'a> core::fmt::Debug for SlotAdd<'a> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SlotAdd")
            .field("name", &self.name)
            .field("password", &format_args!("<{} bytes, not shown>", self.password.len()))
            .finish()
    }
}

impl<'a> SlotAdd<'a> {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text8(out, &mut at, self.name)?;
        put_bytes(out, &mut at, self.password)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text8(message, &mut at)?;
        let password = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(SlotAdd { name, password })
    }
}

/// `name`'s slot removed, before the answer. Never the last. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotRemove<'a> {
    pub name: &'a str,
}

impl<'a> SlotRemove<'a> {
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
        (at == message.len()).then_some(SlotRemove { name })
    }
}

/// What the disk is: answered Answer with OK and the state as its one byte of data - 0 plain, 1 locked, 2 unlocked.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State;

impl State {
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
        (at == message.len()).then_some(State)
    }
}

/// What every request is answered: a status, then what it says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer<'a> {
    pub status: u8,
    pub data: &'a [u8],
}

impl<'a> Answer<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Answer { status, data })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    Unlock(Unlock<'a>),
    SlotAdd(SlotAdd<'a>),
    SlotRemove(SlotRemove<'a>),
    State(State),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Unlock::OP => Unlock::decode(message).map(Request::Unlock),
            SlotAdd::OP => SlotAdd::decode(message).map(Request::SlotAdd),
            SlotRemove::OP => SlotRemove::decode(message).map(Request::SlotRemove),
            State::OP => State::decode(message).map(Request::State),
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
        let sent = Unlock { name: "x", password: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Unlock::decode(&out[..n]), Some(sent));
        let shown = std::format!("{sent:?}");
        assert!(shown.contains("not shown") && !shown.contains(&std::format!("password: {:?}", b"x")), "{shown}");
        assert_eq!(Request::decode(&out[..n]), Some(Request::Unlock(sent)));
        let sent = SlotAdd { name: "x", password: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(SlotAdd::decode(&out[..n]), Some(sent));
        let shown = std::format!("{sent:?}");
        assert!(shown.contains("not shown") && !shown.contains(&std::format!("password: {:?}", b"x")), "{shown}");
        assert_eq!(Request::decode(&out[..n]), Some(Request::SlotAdd(sent)));
        let sent = SlotRemove { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(SlotRemove::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::SlotRemove(sent)));
        let sent = State;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(State::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::State(sent)));
        assert_eq!(State::decode(&out[..n + 1]), None);
        let sent = Answer { status: 7, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
    }
}
