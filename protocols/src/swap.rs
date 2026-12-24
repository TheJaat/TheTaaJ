//! The `swap` protocol, version 2. Swap (E5): memory a program may have more of than the machine has free, kept by swapd. Its pages go to a file on the disk when memory runs short, and come back when touched. Asked for on "swap".
//!
//! Written by tools/idl from idl/swap.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "swap";
pub const VERSION: u16 = 2;

pub const OP_VERSION: u8 = 0;
pub const OP_MEMORY: u8 = 1;
pub const OP_PING: u8 = 2;
pub const OP_HEAP: u8 = 3;
pub const OP_PIECE: u8 = 4;
pub const OP_LIVE_MEMORY: u8 = 5;
pub const OP_HEAP_SESSION: u8 = 6;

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

/// Version 1's, refused since version 2 (answered Given REFUSED): `life` was a channel end the asker handed swapd, and an asker that kept a second handle to it could take its own message from under swapd's receive, which then waited for ever - every program's swap with it (swapd-hostile-1). Use LiveMemory. Was: memory of `size` bytes (rounded up to whole pages), zeroed: answered Given with OK and the memory, which the asker maps writable. It lasts while the `life` channel's other end is open: closing it, or ending, gives it back.
///
/// Its handles, in order: answer, life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Memory {
    pub size: u64,
}

impl Memory {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.size)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let size = get_u64(message, &mut at)?;
        (at == message.len()).then_some(Memory { size })
    }
}

/// Init's watchdog asks: answered Given with OK, and no memory.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ping;

impl Ping {
    pub const OP: u8 = 2;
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

/// What a request is answered: 0 OK, 1 FULL (the swap file has no room), 2 REFUSED; and the memory, as a handle.
///
/// Its handles, in order: memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Given {
    pub status: u8,
}

impl Given {
    pub const HANDLES: usize = 1;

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
        (at == message.len()).then_some(Given { status })
    }
}

/// Version 1's, refused since version 2 (answered Given REFUSED), for the reason Memory is: `session` was the asker's channel end. Use HeapSession. Was: a heap's session (K208): the asker's heap made of swap objects of its own. Answered Given with OK and `memory` the sending end of a pager channel of the asker's own (SEND only): it makes each piece of its heap itself - memory_paged with the SWAP flag, asking on that end - so the pages are counted against it, and registers each on `session` (Piece). The session lasts while `session`'s other end is open: closing it, or ending, gives every piece back.
///
/// Its handles, in order: answer, session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Heap;

impl Heap {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 2;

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
        (at == message.len()).then_some(Heap)
    }
}

/// Sent on a heap's session, not on "swap": the piece `memory` (a swap object asking on the session's pager channel, with WRITE), `key` the key it was made with - one no other piece of the session has. Answered Given on `answer`: OK, its stretch of the file kept for it; FULL, no room (the asker uses other memory); REFUSED.
///
/// Its handles, in order: answer, memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Piece {
    pub key: u64,
    pub size: u64,
}

impl Piece {
    pub const OP: u8 = 4;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.key)?;
        put_u64(out, &mut at, self.size)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let key = get_u64(message, &mut at)?;
        let size = get_u64(message, &mut at)?;
        (at == message.len()).then_some(Piece { key, size })
    }
}

/// Refused since k289-1 (answered Kept REFUSED): swapd made the object, so its pages were counted against swapd, not the asker - 64 objects of up to MEMORY_MAX each, past the asker's own limit (K289). Use a HeapSession of one piece (`taaj::swap::Swap`). Was: memory of `size` bytes (rounded up to whole pages), zeroed: answered Kept with OK, `memory` the memory (which the asker maps writable) and `channel` the sending end of its life: it lasted while that end was open; closing it, or ending, gave it back.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveMemory {
    pub size: u64,
}

impl LiveMemory {
    pub const OP: u8 = 5;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.size)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let size = get_u64(message, &mut at)?;
        (at == message.len()).then_some(LiveMemory { size })
    }
}

/// A heap's session (K208): the asker's heap made of swap objects of its own. Answered Kept with OK, `memory` the sending end of a pager channel of the asker's own (SEND only) - it makes each piece of its heap itself, memory_paged with the SWAP flag asking on that end, so the pages are counted against it - and `channel` the sending end of its session, on which it registers each piece (Piece). The session lasts while `channel` is open: closing it, or ending, gives every piece back.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeapSession;

impl HeapSession {
    pub const OP: u8 = 6;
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
        (at == message.len()).then_some(HeapSession)
    }
}

/// What HeapSession (and LiveMemory, refused) are answered: 0 OK, 1 FULL, 2 REFUSED (as Given); with OK, the two handles each says.
///
/// Its handles, in order: memory, channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kept {
    pub status: u8,
}

impl Kept {
    pub const HANDLES: usize = 2;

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
        (at == message.len()).then_some(Kept { status })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Version(Version),
    Memory(Memory),
    Ping(Ping),
    Heap(Heap),
    Piece(Piece),
    LiveMemory(LiveMemory),
    HeapSession(HeapSession),
}

impl Request {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &[u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Memory::OP => Memory::decode(message).map(Request::Memory),
            Ping::OP => Ping::decode(message).map(Request::Ping),
            Heap::OP => Heap::decode(message).map(Request::Heap),
            Piece::OP => Piece::decode(message).map(Request::Piece),
            LiveMemory::OP => LiveMemory::decode(message).map(Request::LiveMemory),
            HeapSession::OP => HeapSession::decode(message).map(Request::HeapSession),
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
        let sent = Memory { size: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Memory::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Memory(sent)));
        assert_eq!(Memory::decode(&out[..n + 1]), None);
        let sent = Ping;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Ping::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Ping(sent)));
        assert_eq!(Ping::decode(&out[..n + 1]), None);
        let sent = Given { status: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Given::decode(&out[..n]), Some(sent));
        assert_eq!(Given::decode(&out[..n + 1]), None);
        let sent = Heap;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Heap::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Heap(sent)));
        assert_eq!(Heap::decode(&out[..n + 1]), None);
        let sent = Piece { key: 0x1234_5678_9abc_def0, size: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Piece::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Piece(sent)));
        assert_eq!(Piece::decode(&out[..n + 1]), None);
        let sent = LiveMemory { size: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(LiveMemory::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::LiveMemory(sent)));
        assert_eq!(LiveMemory::decode(&out[..n + 1]), None);
        let sent = HeapSession;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(HeapSession::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::HeapSession(sent)));
        assert_eq!(HeapSession::decode(&out[..n + 1]), None);
        let sent = Kept { status: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Kept::decode(&out[..n]), Some(sent));
        assert_eq!(Kept::decode(&out[..n + 1]), None);
    }
}
