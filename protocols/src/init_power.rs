//! The `init_power` protocol, version 1. Switching off and resetting, asked of init (K28, abi::power, the off_in handling in user/src/bin/init.rs) on "init.power", which the shell keeps for its own poweroff and reboot. A request is a whole text, with no byte of its own, so it is written here as a message without one; no handles. init stops the services, then asks the power service. init does not serve Version yet.
//!
//! Written by tools/idl from idl/init_power.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "init_power";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;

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

/// The whole message is the ask: "power off" (ASK_OFF) or "reboot" (ASK_RESET); "lid" or "lid ACTION" (lid-1), "suspend" (suspend-1) and "battery" (battery-2), which init passes to the power service, and passes its answer back - power's text for lid and suspend, power's Batteries (protocol power) for battery; and "sessions" (login-followups-1, taaj::session::REMOTE_SESSIONS_ASK), which alone brings a handle - a channel init answers on, "sessions " and how many sessions over SSH are open (start channels bound on init.bind.remote), in decimal: the log-in's count for the question before Restart and Shut down; anything else is answered Refused. Asked on init's request channel instead, it is refused there too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ask<'a> {
    pub text: &'a str,
}

impl<'a> Ask<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_text(out, &mut at, self.text)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let text = get_text(message, &mut at)?;
        (at == message.len()).then_some(Ask { text })
    }
}

/// What an ask is answered, on the same channel, only if it cannot be done: "error: " and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refused<'a> {
    pub text: &'a str,
}

impl<'a> Refused<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_text(out, &mut at, self.text)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let text = get_text(message, &mut at)?;
        (at == message.len()).then_some(Refused { text })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Version(Version),
}

impl Request {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &[u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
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
        let sent = Ask { text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Ask::decode(&out[..n]), Some(sent));
        let sent = Refused { text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Refused::decode(&out[..n]), Some(sent));
    }
}
