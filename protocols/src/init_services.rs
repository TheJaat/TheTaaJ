//! The `init_services` protocol, version 1. The services init supervises (K144, abi::init::services, serve_services in user/src/bin/init.rs), on "init.services", which the shell gives the `service` program only. Each request is a byte, then a service's name (all but List), with a channel for the answer first among its handles (others are closed). init does not serve Version yet.
//!
//! Written by tools/idl from idl/init_services.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "init_services";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_LIST: u8 = 1;
pub const OP_STATUS: u8 = 2;
pub const OP_STOP: u8 = 3;
pub const OP_START: u8 = 4;
pub const OP_RESTART: u8 = 5;
pub const OP_STALL: u8 = 6;
pub const OP_KILL: u8 = 7;
pub const OP_ENABLE: u8 = 8;
pub const OP_DISABLE: u8 = 9;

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

/// Every service: answered Answer with OK and a line each, NAME STATE and what else is known (running, stopped, given-up, absent).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct List;

impl List {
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
        (at == message.len()).then_some(List)
    }
}

/// One service's line: answered Answer with OK, or NO_SUCH.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status<'a> {
    pub name: &'a str,
}

impl<'a> Status<'a> {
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
        (at == message.len()).then_some(Status { name })
    }
}

/// The service stopped, and left stopped until Start. Not the registry, the shell, nor what stays to the end (REFUSED).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stop<'a> {
    pub name: &'a str,
}

impl<'a> Stop<'a> {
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
        (at == message.len()).then_some(Stop { name })
    }
}

/// The service started.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Start<'a> {
    pub name: &'a str,
}

impl<'a> Start<'a> {
    pub const OP: u8 = 4;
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
        (at == message.len()).then_some(Start { name })
    }
}

/// The service stopped and started at once, its restarts forgotten. Of "init": init ends, for keeper to start the next.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Restart<'a> {
    pub name: &'a str,
}

impl<'a> Restart<'a> {
    pub const OP: u8 = 5;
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
        (at == message.len()).then_some(Restart { name })
    }
}

/// init ("init" only) answers, then does nothing ever again: a hang, for tests. keeper ends it and starts the next.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stall<'a> {
    pub name: &'a str,
}

impl<'a> Stall<'a> {
    pub const OP: u8 = 6;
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
        (at == message.len()).then_some(Stall { name })
    }
}

/// The service's process ended at once, as if it had crashed, and started again by init as after any crash - one more of its restarts: a fault put in, for tests. The registry too; not the shell, nor what stays to the end (REFUSED).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kill<'a> {
    pub name: &'a str,
}

impl<'a> Kill<'a> {
    pub const OP: u8 = 7;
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
        (at == message.len()).then_some(Kill { name })
    }
}

/// A `start when-asked` service kept on at every boot (sshd-boot-1): init lists it in /etc/init/enabled, which it writes whole, then starts it now if it is not running. Any other service, or one not on this machine, is REFUSED; so is the request if the file could not be written - nothing is changed then.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Enable<'a> {
    pub name: &'a str,
}

impl<'a> Enable<'a> {
    pub const OP: u8 = 8;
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
        (at == message.len()).then_some(Enable { name })
    }
}

/// The service taken out of /etc/init/enabled - not started at boot any more - and stopped now if it runs (sshd-boot-1). Only `start when-asked` services (REFUSED otherwise).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Disable<'a> {
    pub name: &'a str,
}

impl<'a> Disable<'a> {
    pub const OP: u8 = 9;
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
        (at == message.len()).then_some(Disable { name })
    }
}

/// What each request is answered: 0 OK, 1 NO_SUCH, 2 REFUSED; then text - the lines asked for, or why not.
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
    List(List),
    Status(Status<'a>),
    Stop(Stop<'a>),
    Start(Start<'a>),
    Restart(Restart<'a>),
    Stall(Stall<'a>),
    Kill(Kill<'a>),
    Enable(Enable<'a>),
    Disable(Disable<'a>),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            List::OP => List::decode(message).map(Request::List),
            Status::OP => Status::decode(message).map(Request::Status),
            Stop::OP => Stop::decode(message).map(Request::Stop),
            Start::OP => Start::decode(message).map(Request::Start),
            Restart::OP => Restart::decode(message).map(Request::Restart),
            Stall::OP => Stall::decode(message).map(Request::Stall),
            Kill::OP => Kill::decode(message).map(Request::Kill),
            Enable::OP => Enable::decode(message).map(Request::Enable),
            Disable::OP => Disable::decode(message).map(Request::Disable),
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
        let sent = List;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(List::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::List(sent)));
        assert_eq!(List::decode(&out[..n + 1]), None);
        let sent = Status { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Status::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Status(sent)));
        let sent = Stop { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Stop::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Stop(sent)));
        let sent = Start { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Start::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Start(sent)));
        let sent = Restart { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Restart::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Restart(sent)));
        let sent = Stall { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Stall::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Stall(sent)));
        let sent = Kill { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Kill::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Kill(sent)));
        let sent = Enable { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Enable::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Enable(sent)));
        let sent = Disable { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Disable::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Disable(sent)));
        let sent = Answer { status: 7, text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
    }
}
