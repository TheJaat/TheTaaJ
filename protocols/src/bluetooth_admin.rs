//! The `bluetooth_admin` protocol, version 1. Bluetooth's administration (K219, bt-le-1), served by btd on "bluetooth.admin": pairing with a device, and the bonds kept. Only what the user runs gets it (bt, from the shell); a program that only looks for devices gets "bluetooth". Answers are text; statuses: 0 OK, 1 NO_RADIO, 2 BUSY (a connection or pairing is already running), 3 FAILED (the reason is the text), 4 REFUSED (no request of this protocol, or nothing to answer: a passkey with no pairing asking for one), 5 SHOW (Pair: the text is six digits to type on the device; more answers follow), 6 ASK (Pair: type the six digits the device shows, as Passkey; more follow), 7 COMPARE (Pair: the text is six digits; does the device show the same? Answer with Confirm; more follow), 8 BAD (an address not as `bt list` writes it).
//!
//! Written by tools/idl from idl/bluetooth_admin.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "bluetooth_admin";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_PAIR: u8 = 1;
pub const OP_PASSKEY: u8 = 2;
pub const OP_CONFIRM: u8 = 3;
pub const OP_CANCEL: u8 = 4;
pub const OP_BONDS: u8 = 5;
pub const OP_FORGET: u8 = 6;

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

/// Connects to a device and pairs with it (Secure Connections only), or, if it has a bond, encrypts the link with it. `random`: 0 for an LE device's public address - or a classic device's, if the last search found it by inquiry and not by LE (bt-classic-1); 1 if the address is a random one (`bt list` says "LE random"); 2 for a classic device. Answered Answer as it goes - SHOW, ASK or COMPARE when the user must act - and last OK (the text says the method and whether it protects against a man in the middle) or FAILED. One at a time.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pair<'a> {
    pub address: &'a str,
    pub random: u8,
}

impl<'a> Pair<'a> {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text8(out, &mut at, self.address)?;
        put_u8(out, &mut at, self.random)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let address = get_text8(message, &mut at)?;
        let random = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Pair { address, random })
    }
}

/// The six digits the device shows, after Pair's ASK. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Passkey {
    pub value: u32,
}

impl Passkey {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.value)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let value = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Passkey { value })
    }
}

/// The user's answer to Pair's COMPARE: 1 the same, 0 not. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Confirm {
    pub same: u8,
}

impl Confirm {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.same)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let same = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Confirm { same })
    }
}

/// Gives up the connection or pairing running. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cancel;

impl Cancel {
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
        (at == message.len()).then_some(Cancel)
    }
}

/// The bonds kept: a line each - the address paired with, its identity address if it gave one, and whether the pairing protected against a man in the middle. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bonds;

impl Bonds {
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
        (at == message.len()).then_some(Bonds)
    }
}

/// Forgets a device's bond (by any of its addresses). Answered Answer: OK, or FAILED if there was none.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Forget<'a> {
    pub address: &'a str,
    pub random: u8,
}

impl<'a> Forget<'a> {
    pub const OP: u8 = 6;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text8(out, &mut at, self.address)?;
        put_u8(out, &mut at, self.random)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let address = get_text8(message, &mut at)?;
        let random = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Forget { address, random })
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
    Pair(Pair<'a>),
    Passkey(Passkey),
    Confirm(Confirm),
    Cancel(Cancel),
    Bonds(Bonds),
    Forget(Forget<'a>),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Pair::OP => Pair::decode(message).map(Request::Pair),
            Passkey::OP => Passkey::decode(message).map(Request::Passkey),
            Confirm::OP => Confirm::decode(message).map(Request::Confirm),
            Cancel::OP => Cancel::decode(message).map(Request::Cancel),
            Bonds::OP => Bonds::decode(message).map(Request::Bonds),
            Forget::OP => Forget::decode(message).map(Request::Forget),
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
        let sent = Pair { address: "x", random: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Pair::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Pair(sent)));
        assert_eq!(Pair::decode(&out[..n + 1]), None);
        let sent = Passkey { value: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Passkey::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Passkey(sent)));
        assert_eq!(Passkey::decode(&out[..n + 1]), None);
        let sent = Confirm { same: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Confirm::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Confirm(sent)));
        assert_eq!(Confirm::decode(&out[..n + 1]), None);
        let sent = Cancel;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Cancel::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Cancel(sent)));
        assert_eq!(Cancel::decode(&out[..n + 1]), None);
        let sent = Bonds;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Bonds::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Bonds(sent)));
        assert_eq!(Bonds::decode(&out[..n + 1]), None);
        let sent = Forget { address: "x", random: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Forget::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Forget(sent)));
        assert_eq!(Forget::decode(&out[..n + 1]), None);
        let sent = Answer { status: 7, text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
    }
}
