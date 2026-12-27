//! The `chooser` protocol, version 1. The file chooser (K279, gui::chooser): the display passes a window's request for a file on "chooser.in", a channel only the display and the chooser have (init's pair, never a name in the registry), with a channel made for that one choice. On the choice's channel the chooser opens its window and answers (display protocol Chosen, 27); the display then sends a save's end - Done or Abandoned - and closes it. A choice's channel closed before its end gives the save up.
//!
//! Written by tools/idl from idl/chooser.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "chooser";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_FORWARD: u8 = 1;
pub const OP_DONE: u8 = 2;
pub const OP_ABANDONED: u8 = 3;
pub const OP_FORWARD_KINDS: u8 = 4;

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

/// Display to chooser, on "chooser.in": window `window` asks for a file - `save` 1 a save, 0 an open; its title (at most 48 bytes) and suggested plain name (window protocol Choose). The handle: the choice's channel, the chooser's end.
///
/// Its handles, in order: choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Forward<'a> {
    pub window: u32,
    pub save: u8,
    pub title: &'a str,
    pub name: &'a str,
}

impl<'a> Forward<'a> {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.window)?;
        put_u8(out, &mut at, self.save)?;
        put_text8(out, &mut at, self.title)?;
        put_text(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let window = get_u32(message, &mut at)?;
        let save = get_u8(message, &mut at)?;
        let title = get_text8(message, &mut at)?;
        let name = get_text(message, &mut at)?;
        (at == message.len()).then_some(Forward { window, save, title, name })
    }
}

/// Display to chooser, on a save's choice channel: the program wrote the file (`kept` 1) - FILE.saving is renamed over FILE in one step - or gave it up (0) - FILE.saving is removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Done {
    pub kept: u8,
}

impl Done {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.kept)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let kept = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Done { kept })
    }
}

/// Display to chooser, on a choice's channel: the window that asked has closed - a save is given up, FILE.saving removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Abandoned;

impl Abandoned {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 0;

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
        (at == message.len()).then_some(Abandoned)
    }
}

/// Display to chooser, on "chooser.in" (K279's extension rules, small-power-1): Forward for a window's ChooseKinds - the same, and the kinds of file it takes (window protocol ChooseKinds; never empty). The handle: the choice's channel, the chooser's end.
///
/// Its handles, in order: choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForwardKinds<'a> {
    pub window: u32,
    pub save: u8,
    pub title: &'a str,
    pub name: &'a str,
    pub kinds: &'a str,
}

impl<'a> ForwardKinds<'a> {
    pub const OP: u8 = 4;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.window)?;
        put_u8(out, &mut at, self.save)?;
        put_text8(out, &mut at, self.title)?;
        put_text8(out, &mut at, self.name)?;
        put_text(out, &mut at, self.kinds)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let window = get_u32(message, &mut at)?;
        let save = get_u8(message, &mut at)?;
        let title = get_text8(message, &mut at)?;
        let name = get_text8(message, &mut at)?;
        let kinds = get_text(message, &mut at)?;
        (at == message.len()).then_some(ForwardKinds { window, save, title, name, kinds })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    Forward(Forward<'a>),
    Done(Done),
    Abandoned(Abandoned),
    ForwardKinds(ForwardKinds<'a>),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Forward::OP => Forward::decode(message).map(Request::Forward),
            Done::OP => Done::decode(message).map(Request::Done),
            Abandoned::OP => Abandoned::decode(message).map(Request::Abandoned),
            ForwardKinds::OP => ForwardKinds::decode(message).map(Request::ForwardKinds),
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
        let sent = Forward { window: 0x1234_5678, save: 7, title: "x", name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Forward::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Forward(sent)));
        let sent = Done { kept: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Done::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Done(sent)));
        assert_eq!(Done::decode(&out[..n + 1]), None);
        let sent = Abandoned;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Abandoned::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Abandoned(sent)));
        assert_eq!(Abandoned::decode(&out[..n + 1]), None);
        let sent = ForwardKinds { window: 0x1234_5678, save: 7, title: "x", name: "x", kinds: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(ForwardKinds::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::ForwardKinds(sent)));
    }
}
