//! The `nic` protocol, version 1. The network card protocol (abi::nic): what a card's driver (e1000, or nic for virtio, both through user/src/nic_service.rs) and its clients say. A client sends frames in pieces with no handle; a question comes with a channel for the answer; a listener gets the frames it asked for, in the same pieces. The driver does not answer Version yet: as any request it does not know, it is answered Answer with BAD_REQUEST.
//!
//! Written by tools/idl from idl/nic.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "nic";
pub const VERSION: u16 = 1;

pub const OP_VERSION: u8 = 0;
pub const OP_INFO: u8 = 1;
pub const OP_PART: u8 = 2;
pub const OP_LAST: u8 = 3;
pub const OP_LISTEN: u8 = 4;
pub const OP_STATS: u8 = 5;
pub const OP_STALL: u8 = 6;
pub const OP_DROP_FRAME: u8 = 7;
pub const OP_CRASH: u8 = 8;
pub const OP_HINT: u8 = 9;
pub const OP_CHECKED: u8 = 10;
pub const OP_LISTEN_RING: u8 = 11;
pub const OP_RING_READY: u8 = 12;
pub const OP_RING_SEND: u8 = 13;
pub const OP_GROUPS: u8 = 14;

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

/// What the card is: answered InfoAnswer, or Answer with BAD_REQUEST.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info;

impl Info {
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
        (at == message.len()).then_some(Info)
    }
}

/// Bytes of a frame, with more to come. From a client to the driver, or from the driver to a listener; no handle, no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part<'a> {
    pub bytes: &'a [u8],
}

impl<'a> Part<'a> {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes(out, &mut at, self.bytes)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let bytes = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Part { bytes })
    }
}

/// The last bytes of a frame, or all of it; as Part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Last<'a> {
    pub bytes: &'a [u8],
}

impl<'a> Last<'a> {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes(out, &mut at, self.bytes)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let bytes = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Last { bytes })
    }
}

/// From now on, frames of these types come to `frames`, and no longer to whoever listened for them before. Not answered. The types are big-endian u16s (the frame's bytes 12 and 13), at most 4; none means every frame no one else asked for.
///
/// Its handles, in order: frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Listen<'a> {
    pub types: &'a [u8],
}

impl<'a> Listen<'a> {
    pub const OP: u8 = 4;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes(out, &mut at, self.types)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let types = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Listen { types })
    }
}

/// What the driver has counted: answered StatsAnswer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stats;

impl Stats {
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
        (at == message.len()).then_some(Stats)
    }
}

/// A test: answered Answer with OK, then the driver does nothing for `ticks` (1 to abi::STALL_MAX).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stall {
    pub ticks: u64,
}

impl Stall {
    pub const OP: u8 = 6;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.ticks)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let ticks = get_u64(message, &mut at)?;
        (at == message.len()).then_some(Stall { ticks })
    }
}

/// The pieces so far are of a frame that will not be finished. No handle, no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DropFrame;

impl DropFrame {
    pub const OP: u8 = 7;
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
        (at == message.len()).then_some(DropFrame)
    }
}

/// A test (K82): answered Answer with OK, then the driver dies in the middle of the `frames`th frame it is given to send from now (1 to 1000000).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crash {
    pub frames: u64,
}

impl Crash {
    pub const OP: u8 = 8;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.frames)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let frames = get_u64(message, &mut at)?;
        (at == message.len()).then_some(Crash { frames })
    }
}

/// Before the pieces of a frame to send (K58): the card is to finish its checksum - the sum from `checksum_start`, put at `checksum_offset` past it - and, if `segment` is not 0, cut it into frames of that much TCP data. No handle, no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hint {
    pub checksum_start: u16,
    pub checksum_offset: u16,
    pub segment: u16,
}

impl Hint {
    pub const OP: u8 = 9;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.checksum_start)?;
        put_u16(out, &mut at, self.checksum_offset)?;
        put_u16(out, &mut at, self.segment)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let checksum_start = get_u16(message, &mut at)?;
        let checksum_offset = get_u16(message, &mut at)?;
        let segment = get_u16(message, &mut at)?;
        (at == message.len()).then_some(Hint { checksum_start, checksum_offset, segment })
    }
}

/// From the driver to a listener, in place of Last: the last bytes of a frame whose checksums the card checked and found right (K58).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Checked<'a> {
    pub bytes: &'a [u8],
}

impl<'a> Checked<'a> {
    pub const OP: u8 = 10;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes(out, &mut at, self.bytes)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let bytes = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Checked { bytes })
    }
}

/// Frames through shared rings (K54), in place of messages: as Listen, with `memory`, abi::nic::RING_MEMORY bytes, zeroed, for two rings - the frames received at RING_IN, written by the driver, and the frames to send at RING_OUT, written by the client (the ring crate's layout). Not answered: the client asks Info after it, and finds abi::nic::RING_TAKEN at the memory's start if the driver took the rings; a driver that did not closed both handles. A memory RING_SEND_SIZE bytes longer for each (K203 step 5, at most RING_SENDS_MAX) asks for further rings of frames to send, one a client's thread, the k-th's frames on the card's queue pair k; the driver says how many it took at RING_SENDS_AT (0: none). After those, a further RING_SEND_SIZE bytes for each ring of frames received a client's thread asks for (K228, at most RING_RECEIVES_MAX, `ring_receive_at`), each with one more handle after `memory`: a channel for that ring's RingReady doorbells; a TCP segment the card took in on queue pair p goes to the (p mod taken)-th, everything else to RING_IN; the driver says how many it took at RING_RECEIVES_AT. With at least two, the client may ask the card to steer each connection to one of them (RSS): their count at RING_STEER_AT and the Toeplitz key, RSS_KEY bytes, at RING_KEY_AT; the driver writes 1 at RING_STEERED_AT if the card does. A driver that takes no rings of frames received closes every handle, and the client asks again without them. RING_CAPACITY_LARGE at RING_CAPACITY_AT (net-fast-2; 0 asks RING_CAPACITY) asks for rings of that size, laid out by `ring_memory(capacity)` and the functions after it; the driver then sets RING_TAKEN_LARGE in place of RING_TAKEN, and closes both handles for any other value there.
///
/// Its handles, in order: frames, memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListenRing<'a> {
    pub types: &'a [u8],
}

impl<'a> ListenRing<'a> {
    pub const OP: u8 = 11;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes(out, &mut at, self.types)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let types = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(ListenRing { types })
    }
}

/// A doorbell, from the driver on a ring listener's channel: frames are in its ring (K54). Sent only when the listener has said it sleeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RingReady;

impl RingReady {
    pub const OP: u8 = 12;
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
        (at == message.len()).then_some(RingReady)
    }
}

/// A doorbell, from a client with rings: frames to send are in its ring (K54). Sent only when the driver has said it sleeps. No handle, no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RingSend;

impl RingSend {
    pub const OP: u8 = 13;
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
        (at == message.len()).then_some(RingSend)
    }
}

/// The groups whose frames this card takes from now on (K36: IPv6's), as well as its own and everyone's, in place of those before: `groups` is six bytes each, abi::nic::GROUPS_MAX at most. Answered Answer: OK, or BAD_REQUEST for too many or an address that is not a group's.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Groups<'a> {
    pub groups: &'a [u8],
}

impl<'a> Groups<'a> {
    pub const OP: u8 = 14;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes(out, &mut at, self.groups)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let groups = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Groups { groups })
    }
}

/// What Stall and Crash are answered, and any request the driver does not know: 0 OK, 1 BAD_REQUEST.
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

/// What Info is answered: OK, the card's six-byte address in order, 1 if the link is up, and what the card does itself (abi::nic's OFFLOAD_ bits: 1 checksum, 2 checked, 4 segment).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InfoAnswer {
    pub status: u8,
    pub address0: u8,
    pub address1: u8,
    pub address2: u8,
    pub address3: u8,
    pub address4: u8,
    pub address5: u8,
    pub link_up: u8,
    pub offloads: u8,
}

impl InfoAnswer {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u8(out, &mut at, self.address0)?;
        put_u8(out, &mut at, self.address1)?;
        put_u8(out, &mut at, self.address2)?;
        put_u8(out, &mut at, self.address3)?;
        put_u8(out, &mut at, self.address4)?;
        put_u8(out, &mut at, self.address5)?;
        put_u8(out, &mut at, self.link_up)?;
        put_u8(out, &mut at, self.offloads)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let address0 = get_u8(message, &mut at)?;
        let address1 = get_u8(message, &mut at)?;
        let address2 = get_u8(message, &mut at)?;
        let address3 = get_u8(message, &mut at)?;
        let address4 = get_u8(message, &mut at)?;
        let address5 = get_u8(message, &mut at)?;
        let link_up = get_u8(message, &mut at)?;
        let offloads = get_u8(message, &mut at)?;
        (at == message.len()).then_some(InfoAnswer { status, address0, address1, address2, address3, address4, address5, link_up, offloads })
    }
}

/// What Stats is answered: OK and the counters since the driver started (abi::nic::Stats).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatsAnswer {
    pub status: u8,
    pub received: u64,
    pub delivered: u64,
    pub not_ours: u64,
    pub dropped: u64,
    pub sent: u64,
    pub refused: u64,
}

impl StatsAnswer {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u64(out, &mut at, self.received)?;
        put_u64(out, &mut at, self.delivered)?;
        put_u64(out, &mut at, self.not_ours)?;
        put_u64(out, &mut at, self.dropped)?;
        put_u64(out, &mut at, self.sent)?;
        put_u64(out, &mut at, self.refused)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let received = get_u64(message, &mut at)?;
        let delivered = get_u64(message, &mut at)?;
        let not_ours = get_u64(message, &mut at)?;
        let dropped = get_u64(message, &mut at)?;
        let sent = get_u64(message, &mut at)?;
        let refused = get_u64(message, &mut at)?;
        (at == message.len()).then_some(StatsAnswer { status, received, delivered, not_ours, dropped, sent, refused })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    Info(Info),
    Part(Part<'a>),
    Last(Last<'a>),
    Listen(Listen<'a>),
    Stats(Stats),
    Stall(Stall),
    DropFrame(DropFrame),
    Crash(Crash),
    Hint(Hint),
    Checked(Checked<'a>),
    ListenRing(ListenRing<'a>),
    RingReady(RingReady),
    RingSend(RingSend),
    Groups(Groups<'a>),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Info::OP => Info::decode(message).map(Request::Info),
            Part::OP => Part::decode(message).map(Request::Part),
            Last::OP => Last::decode(message).map(Request::Last),
            Listen::OP => Listen::decode(message).map(Request::Listen),
            Stats::OP => Stats::decode(message).map(Request::Stats),
            Stall::OP => Stall::decode(message).map(Request::Stall),
            DropFrame::OP => DropFrame::decode(message).map(Request::DropFrame),
            Crash::OP => Crash::decode(message).map(Request::Crash),
            Hint::OP => Hint::decode(message).map(Request::Hint),
            Checked::OP => Checked::decode(message).map(Request::Checked),
            ListenRing::OP => ListenRing::decode(message).map(Request::ListenRing),
            RingReady::OP => RingReady::decode(message).map(Request::RingReady),
            RingSend::OP => RingSend::decode(message).map(Request::RingSend),
            Groups::OP => Groups::decode(message).map(Request::Groups),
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
        let sent = Info;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Info::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Info(sent)));
        assert_eq!(Info::decode(&out[..n + 1]), None);
        let sent = Part { bytes: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Part::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Part(sent)));
        let sent = Last { bytes: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Last::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Last(sent)));
        let sent = Listen { types: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Listen::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Listen(sent)));
        let sent = Stats;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Stats::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Stats(sent)));
        assert_eq!(Stats::decode(&out[..n + 1]), None);
        let sent = Stall { ticks: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Stall::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Stall(sent)));
        assert_eq!(Stall::decode(&out[..n + 1]), None);
        let sent = DropFrame;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(DropFrame::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::DropFrame(sent)));
        assert_eq!(DropFrame::decode(&out[..n + 1]), None);
        let sent = Crash { frames: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Crash::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Crash(sent)));
        assert_eq!(Crash::decode(&out[..n + 1]), None);
        let sent = Hint { checksum_start: 0x1234, checksum_offset: 0x1234, segment: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Hint::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Hint(sent)));
        assert_eq!(Hint::decode(&out[..n + 1]), None);
        let sent = Checked { bytes: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Checked::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Checked(sent)));
        let sent = ListenRing { types: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(ListenRing::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::ListenRing(sent)));
        let sent = RingReady;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(RingReady::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::RingReady(sent)));
        assert_eq!(RingReady::decode(&out[..n + 1]), None);
        let sent = RingSend;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(RingSend::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::RingSend(sent)));
        assert_eq!(RingSend::decode(&out[..n + 1]), None);
        let sent = Groups { groups: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Groups::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Groups(sent)));
        let sent = Answer { status: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
        assert_eq!(Answer::decode(&out[..n + 1]), None);
        let sent = InfoAnswer { status: 7, address0: 7, address1: 7, address2: 7, address3: 7, address4: 7, address5: 7, link_up: 7, offloads: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(InfoAnswer::decode(&out[..n]), Some(sent));
        assert_eq!(InfoAnswer::decode(&out[..n + 1]), None);
        let sent = StatsAnswer { status: 7, received: 0x1234_5678_9abc_def0, delivered: 0x1234_5678_9abc_def0, not_ours: 0x1234_5678_9abc_def0, dropped: 0x1234_5678_9abc_def0, sent: 0x1234_5678_9abc_def0, refused: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(StatsAnswer::decode(&out[..n]), Some(sent));
        assert_eq!(StatsAnswer::decode(&out[..n + 1]), None);
    }
}
