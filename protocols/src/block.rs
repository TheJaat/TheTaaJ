//! The `block` protocol, version 5. The disk's driver protocol (abi::block): what fs and init ask blk, ahci, nvme or usb, a sector of 512 bytes at a time or many at once through a memory object. Every request comes with a channel for the answer first. Read, Stall, Crash and CrashAt are a byte and a u64; the answer is a status (0 OK, 1 IO_ERROR, 2 OUT_OF_RANGE, 3 READ_ONLY, 4 BAD_REQUEST, 5 NO_MEDIUM, 6 UNSUPPORTED) and a payload.
//!
//! Written by tools/idl from idl/block.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "block";
pub const VERSION: u16 = 5;

pub const OP_VERSION: u8 = 0;
pub const OP_INFO: u8 = 1;
pub const OP_READ: u8 = 2;
pub const OP_WRITE: u8 = 3;
pub const OP_READ_MANY: u8 = 4;
pub const OP_WRITE_MANY: u8 = 5;
pub const OP_STALL: u8 = 6;
pub const OP_FLUSH: u8 = 7;
pub const OP_CRASH: u8 = 8;
pub const OP_CRASH_AT: u8 = 9;
pub const OP_SHUT_DOWN: u8 = 10;
pub const OP_DISCARD: u8 = 11;
pub const OP_WRITE_MANY_FUA: u8 = 13;
pub const OP_IDENTITY: u8 = 14;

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

/// What disk this is: answered Described. The request is its byte alone.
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

/// One sector, answered Answer with its 512 bytes.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Read {
    pub sector: u64,
}

impl Read {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.sector)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let sector = get_u64(message, &mut at)?;
        (at == message.len()).then_some(Read { sector })
    }
}

/// One sector written: its 512 bytes follow.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Write<'a> {
    pub sector: u64,
    pub data: &'a [u8],
}

impl<'a> Write<'a> {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.sector)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let sector = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Write { sector, data })
    }
}

/// `count` sectors (1 to SECTORS_MAX) from `first`, into the memory object.
///
/// Its handles, in order: answer, memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadMany {
    pub first: u64,
    pub count: u32,
}

impl ReadMany {
    pub const OP: u8 = 4;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.first)?;
        put_u32(out, &mut at, self.count)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let first = get_u64(message, &mut at)?;
        let count = get_u32(message, &mut at)?;
        (at == message.len()).then_some(ReadMany { first, count })
    }
}

/// `count` sectors from the memory object, written from `first`.
///
/// Its handles, in order: answer, memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteMany {
    pub first: u64,
    pub count: u32,
}

impl WriteMany {
    pub const OP: u8 = 5;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.first)?;
        put_u32(out, &mut at, self.count)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let first = get_u64(message, &mut at)?;
        let count = get_u32(message, &mut at)?;
        (at == message.len()).then_some(WriteMany { first, count })
    }
}

/// A test: answered, then nothing for `ticks` (STALL_MAX at most).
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

/// Answered once every write answered before is on the medium. Its byte alone; only on the channel that may write.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flush;

impl Flush {
    pub const OP: u8 = 7;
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
        (at == message.len()).then_some(Flush)
    }
}

/// A test (K82): the driver dies in the middle of the `writes`th write from now.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crash {
    pub writes: u64,
}

impl Crash {
    pub const OP: u8 = 8;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.writes)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let writes = get_u64(message, &mut at)?;
        (at == message.len()).then_some(Crash { writes })
    }
}

/// A test: the driver dies in the next write that covers `sector`.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrashAt {
    pub sector: u64,
}

impl CrashAt {
    pub const OP: u8 = 9;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.sector)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let sector = get_u64(message, &mut at)?;
        (at == message.len()).then_some(CrashAt { sector })
    }
}

/// The machine is about to be switched off (K8): flushed, and the disk told. Its byte alone; init sends it.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShutDown;

impl ShutDown {
    pub const OP: u8 = 10;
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
        (at == message.len()).then_some(ShutDown)
    }
}

/// Since version 3 (J117, TRIM): `count` sectors from `first` no longer needed - the disk may throw them away (an SSD erases them ahead of time). Answered OK (taken: reads of them may now return anything) or UNSUPPORTED; never waits for the medium. Only on the channel that may write; a disk whose Described says no discard answers UNSUPPORTED.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Discard {
    pub first: u64,
    pub count: u32,
}

impl Discard {
    pub const OP: u8 = 11;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.first)?;
        put_u32(out, &mut at, self.count)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let first = get_u64(message, &mut at)?;
        let count = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Discard { first, count })
    }
}

/// Since version 4 (j115-commit-2): as WriteMany - the same fields and memory object - but answered only once its sectors are on the medium, not in the disk's cache (the disk's Force Unit Access: what a Flush after the write would give, for this write alone). Says nothing of any other write. Only where Described says the disk takes it - UNSUPPORTED elsewhere; only on the channel that may write. (Request 12, abi::block's FAIL, is a test's, and not described here.)
///
/// Its handles, in order: answer, memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteManyFua {
    pub first: u64,
    pub count: u32,
}

impl WriteManyFua {
    pub const OP: u8 = 13;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.first)?;
        put_u32(out, &mut at, self.count)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let first = get_u64(message, &mut at)?;
        let count = get_u32(message, &mut at)?;
        (at == message.len()).then_some(WriteManyFua { first, count })
    }
}

/// Since version 5 (installer-gui-1): what the disk says it is, answered Answer - its payload the model's length (u8, at most 40) and bytes, the serial number's length and bytes, and the disk's own logical block size (u32): abi::block::identity_parse reads it. The texts are the disk's, printable ASCII or empty, and untrusted. UNSUPPORTED from a driver that knows nothing of its disk (virtio's blk). Its byte alone; on either channel.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identity;

impl Identity {
    pub const OP: u8 = 14;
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
        (at == message.len()).then_some(Identity)
    }
}

/// What Info is answered; since version 2 (K10), how many requests the driver takes at once - 1 for one that answers each before it reads the next; since version 3 (J117), whether it takes Discard (1) or not (0), the sectors a discard is best aligned to and a multiple of (its granularity, at least 1), and the most sectors one Discard may name; since version 4 (j115-commit-2), whether it takes WriteManyFua (1) or not (0). A client reading only the first fields still works: one that wants the later ones checks the answer's length (abi::block::INFO_SIZE_V2, INFO_SIZE_V3, INFO_SIZE), as version 3's servers answer without the last byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Described {
    pub status: u8,
    pub sectors: u64,
    pub read_only: u8,
    pub depth: u8,
    pub discard: u8,
    pub discard_granularity: u32,
    pub discard_max: u32,
    pub write_many_fua: u8,
}

impl Described {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u64(out, &mut at, self.sectors)?;
        put_u8(out, &mut at, self.read_only)?;
        put_u8(out, &mut at, self.depth)?;
        put_u8(out, &mut at, self.discard)?;
        put_u32(out, &mut at, self.discard_granularity)?;
        put_u32(out, &mut at, self.discard_max)?;
        put_u8(out, &mut at, self.write_many_fua)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let sectors = get_u64(message, &mut at)?;
        let read_only = get_u8(message, &mut at)?;
        let depth = get_u8(message, &mut at)?;
        let discard = get_u8(message, &mut at)?;
        let discard_granularity = get_u32(message, &mut at)?;
        let discard_max = get_u32(message, &mut at)?;
        let write_many_fua = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Described { status, sectors, read_only, depth, discard, discard_granularity, discard_max, write_many_fua })
    }
}

/// What the other requests are answered: a status and, for Read, the sector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer<'a> {
    pub status: u8,
    pub payload: &'a [u8],
}

impl<'a> Answer<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_bytes(out, &mut at, self.payload)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let payload = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Answer { status, payload })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    Info(Info),
    Read(Read),
    Write(Write<'a>),
    ReadMany(ReadMany),
    WriteMany(WriteMany),
    Stall(Stall),
    Flush(Flush),
    Crash(Crash),
    CrashAt(CrashAt),
    ShutDown(ShutDown),
    Discard(Discard),
    WriteManyFua(WriteManyFua),
    Identity(Identity),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Info::OP => Info::decode(message).map(Request::Info),
            Read::OP => Read::decode(message).map(Request::Read),
            Write::OP => Write::decode(message).map(Request::Write),
            ReadMany::OP => ReadMany::decode(message).map(Request::ReadMany),
            WriteMany::OP => WriteMany::decode(message).map(Request::WriteMany),
            Stall::OP => Stall::decode(message).map(Request::Stall),
            Flush::OP => Flush::decode(message).map(Request::Flush),
            Crash::OP => Crash::decode(message).map(Request::Crash),
            CrashAt::OP => CrashAt::decode(message).map(Request::CrashAt),
            ShutDown::OP => ShutDown::decode(message).map(Request::ShutDown),
            Discard::OP => Discard::decode(message).map(Request::Discard),
            WriteManyFua::OP => WriteManyFua::decode(message).map(Request::WriteManyFua),
            Identity::OP => Identity::decode(message).map(Request::Identity),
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
        let sent = Read { sector: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Read::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Read(sent)));
        assert_eq!(Read::decode(&out[..n + 1]), None);
        let sent = Write { sector: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Write::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Write(sent)));
        let sent = ReadMany { first: 0x1234_5678_9abc_def0, count: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(ReadMany::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::ReadMany(sent)));
        assert_eq!(ReadMany::decode(&out[..n + 1]), None);
        let sent = WriteMany { first: 0x1234_5678_9abc_def0, count: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(WriteMany::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::WriteMany(sent)));
        assert_eq!(WriteMany::decode(&out[..n + 1]), None);
        let sent = Stall { ticks: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Stall::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Stall(sent)));
        assert_eq!(Stall::decode(&out[..n + 1]), None);
        let sent = Flush;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Flush::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Flush(sent)));
        assert_eq!(Flush::decode(&out[..n + 1]), None);
        let sent = Crash { writes: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Crash::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Crash(sent)));
        assert_eq!(Crash::decode(&out[..n + 1]), None);
        let sent = CrashAt { sector: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(CrashAt::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::CrashAt(sent)));
        assert_eq!(CrashAt::decode(&out[..n + 1]), None);
        let sent = ShutDown;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(ShutDown::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::ShutDown(sent)));
        assert_eq!(ShutDown::decode(&out[..n + 1]), None);
        let sent = Discard { first: 0x1234_5678_9abc_def0, count: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Discard::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Discard(sent)));
        assert_eq!(Discard::decode(&out[..n + 1]), None);
        let sent = WriteManyFua { first: 0x1234_5678_9abc_def0, count: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(WriteManyFua::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::WriteManyFua(sent)));
        assert_eq!(WriteManyFua::decode(&out[..n + 1]), None);
        let sent = Identity;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Identity::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Identity(sent)));
        assert_eq!(Identity::decode(&out[..n + 1]), None);
        let sent = Described { status: 7, sectors: 0x1234_5678_9abc_def0, read_only: 7, depth: 7, discard: 7, discard_granularity: 0x1234_5678, discard_max: 0x1234_5678, write_many_fua: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Described::decode(&out[..n]), Some(sent));
        assert_eq!(Described::decode(&out[..n + 1]), None);
        let sent = Answer { status: 7, payload: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
    }
}
