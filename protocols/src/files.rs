//! The `files` protocol, version 3. The file protocol: what a file service (fs, tmp, dev, proc) is asked, on the root channels init makes and on each opened file's own. Every request is laid out the same: its byte, a path (from the channel's directory, its length in two bytes), a number and data, whose meaning depends on the request; and a channel for the answer first among its handles. Answers in place (j115-13, an addition to version 3): on an opened file's or directory's own channel - never a root channel, which many share - a request whose byte has 128 added (HERE) brings no answer channel, its handles are only its own, and it is answered on that channel itself; a client sends one only on a channel whose Open took flag 256 (HERE). Every request is answered so but a lock's and a Scrub's or Trim's, refused BadRequest; one marked so on a root channel is let go unanswered, its handles closed.
//!
//! Written by tools/idl from idl/files.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "files";
pub const VERSION: u16 = 3;

pub const OP_VERSION: u8 = 0;
pub const OP_LIST: u8 = 65;
pub const OP_READ: u8 = 66;
pub const OP_WRITE: u8 = 67;
pub const OP_TRUNCATE: u8 = 68;
pub const OP_REMOVE: u8 = 69;
pub const OP_STAT: u8 = 70;
pub const OP_STALL: u8 = 71;
pub const OP_ACCESS: u8 = 72;
pub const OP_MKDIR: u8 = 73;
pub const OP_RENAME: u8 = 74;
pub const OP_READ_INTO: u8 = 75;
pub const OP_TOUCH: u8 = 76;
pub const OP_STREAM_OUT: u8 = 77;
pub const OP_STREAM_IN: u8 = 78;
pub const OP_WRITE_FROM: u8 = 79;
pub const OP_OPEN: u8 = 80;
pub const OP_WATCH: u8 = 81;
pub const OP_CHMOD: u8 = 82;
pub const OP_CHOWN: u8 = 83;
pub const OP_UTIMES: u8 = 84;
pub const OP_SYMLINK: u8 = 85;
pub const OP_READLINK: u8 = 86;
pub const OP_CRASH: u8 = 87;
pub const OP_LINK: u8 = 88;
pub const OP_MAP: u8 = 89;
pub const OP_ATTRS: u8 = 90;
pub const OP_ATTR_READ: u8 = 91;
pub const OP_ATTR_WRITE: u8 = 92;
pub const OP_ATTR_REMOVE: u8 = 93;
pub const OP_QUERY: u8 = 94;
pub const OP_INDEXES: u8 = 95;
pub const OP_MKINDEX: u8 = 96;
pub const OP_RMINDEX: u8 = 97;
pub const OP_LIVE: u8 = 98;
pub const OP_SPACE: u8 = 99;
pub const OP_SCRUB: u8 = 100;
pub const OP_TRIM: u8 = 101;
pub const OP_QUOTA_GET: u8 = 102;
pub const OP_QUOTA_SET: u8 = 103;
pub const OP_RESIZE: u8 = 104;
pub const OP_FLOCK: u8 = 105;
pub const OP_LOCK: u8 = 106;
pub const OP_WRITE_WHOLE: u8 = 107;
pub const OP_READ_INTO_AT: u8 = 108;
pub const OP_SNAPSHOT: u8 = 109;
pub const OP_CLONE: u8 = 110;
pub const OP_ROLLBACK: u8 = 111;
pub const OP_USER_KEY: u8 = 113;
pub const OP_SHM_OPEN: u8 = 114;
pub const OP_SHM_SIZE: u8 = 115;
pub const OP_SHM_UNLINK: u8 = 116;
pub const OP_SOCK_BIND: u8 = 117;
pub const OP_SOCK_CONNECT: u8 = 118;
pub const OP_DROP_CACHE: u8 = 119;
pub const OP_RING: u8 = 120;
pub const OP_CHANGES: u8 = 121;
pub const OP_REMOVE_KIND: u8 = 122;
pub const OP_POOL: u8 = 123;

/// No request's first byte. A listener's connection message (SockConnect) begins with 255: HERE with this byte, which no request is given.
pub const RESERVED: &[u8] = &[127];
/// Every request's first byte.
pub const OPS: &[u8] = &[0, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 96, 97, 98, 99, 100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 113, 114, 115, 116, 117, 118, 119, 120, 121, 122, 123];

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

/// The entries of the directory `name`, from entry `number` on: an Answer whose payload is, for each, a text8 name, its kind (u8) and size (u64), as many as fit; an empty payload is the end. With `data` the one byte 1 (LIST_IDS, version 3) each entry is followed by its file (u64, as Described's) and the payload starts with a 0 byte - no name is empty, so an older service's answer, which ignores `data`, is told apart.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct List<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> List<'a> {
    pub const OP: u8 = 65;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(List { name, number, data })
    }
}

/// Up to READ_MAX bytes of `name` from offset `number`: fewer means the end of the file.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Read<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Read<'a> {
    pub const OP: u8 = 66;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Read { name, number, data })
    }
}

/// `data` written into `name` at offset `number` (or APPEND), made if not there: a Written. From fs-meta-1 (an addition to version 3) fs answers it with the Described of the file after the write, whose first word is the Written's count, the new size: a client that reads only the Written reads the same; a writer keeps the rest as the answer to a Stat of the file, tagged as J115 says (Changes) with the count after it if that is one more than before it.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Write<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Write<'a> {
    pub const OP: u8 = 67;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Write { name, number, data })
    }
}

/// `name`'s size set to `number`, made if not there; growing fills with zeros.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Truncate<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Truncate<'a> {
    pub const OP: u8 = 68;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Truncate { name, number, data })
    }
}

/// `name` removed; a directory only if empty. `number` 0: where the service keeps an intent log (fs-meta-1), held as a plain write is - answered before its commit, on the disk within 50 ms or at the next fsync or other change (POSIX's unlink); `number` 2 (REMOVE_COMMIT): on the disk before its answer, for a program that orders other steps after it (a service from before commits every Remove before its answer); bits 4 (REMOVE_FILE) and 8 (REMOVE_DIRECTORY), as RemoveKind's below - which is how a client asks them: a service from before fs-small-1 ignores them here. `number` 1 (k184-wipe-1, `rm --wipe`, for key material): a file - not a directory (IsDirectory), not one open (Busy), not through a user's view (NotPermitted: it writes over the whole free space, as Trim's wipe) - removed and its bytes wiped: the removal and a record that a wipe of the free space is owed go to the disk in one commit, the wipe is stepped between requests, and a crash leaves it owed to the next mount. Answered 0x57495045 ("WIPE", u64 LE) then a byte: 0 the wipe under way, 1 the same but another name or a snapshot still reaches the bytes, 2 removed only (an encrypted volume's free blocks hold nothing readable). A service from before this removes and answers nothing: not wiped. NotSupported where there is no disk of TaajFS's.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Remove<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Remove<'a> {
    pub const OP: u8 = 69;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Remove { name, number, data })
    }
}

/// What `name` is: a Described. `number` 1 (STAT_FOLLOW) follows a symbolic link it ends in.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Stat<'a> {
    pub const OP: u8 = 70;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Stat { name, number, data })
    }
}

/// A test: answered, then nothing for `number` ticks (STALL_MAX at most). Only where files may be changed.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stall<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Stall<'a> {
    pub const OP: u8 = 71;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Stall { name, number, data })
    }
}

/// What this channel allows: an Answer of one byte, 1 if it is read-only.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Access<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Access<'a> {
    pub const OP: u8 = 72;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Access { name, number, data })
    }
}

/// An empty directory made at `name`, in a directory that exists.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mkdir<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Mkdir<'a> {
    pub const OP: u8 = 73;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Mkdir { name, number, data })
    }
}

/// `name` given the path in `data` instead, in one step, replacing what is there as POSIX's rename does.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rename<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Rename<'a> {
    pub const OP: u8 = 74;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Rename { name, number, data })
    }
}

/// The memory object fills with `name`'s bytes from offset `number`, at the same offset in it, up to READ_INTO_MAX: a Written of how many.
///
/// Its handles, in order: answer, memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadInto<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> ReadInto<'a> {
    pub const OP: u8 = 75;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(ReadInto { name, number, data })
    }
}

/// `name` marked changed now, nothing in it changed.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Touch<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Touch<'a> {
    pub const OP: u8 = 76;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Touch { name, number, data })
    }
}

/// `name` as a program's output: each stream DATA on `stream` added to its end until it closes; `number` 0 empties it first, 1 keeps it.
///
/// Its handles, in order: answer, stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamOut<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> StreamOut<'a> {
    pub const OP: u8 = 77;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(StreamOut { name, number, data })
    }
}

/// `name` as a program's input: its bytes from offset `number` sent on `stream` as DATA, which closes at the end.
///
/// Its handles, in order: answer, stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamIn<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> StreamIn<'a> {
    pub const OP: u8 = 78;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(StreamIn { name, number, data })
    }
}

/// Bytes from the memory object written into `name` at offset `number` (or APPEND): `data` is where in the object, u64, and how many, u64; up to WRITE_FROM_MAX. A Written.
///
/// Its handles, in order: answer, memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteFrom<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> WriteFrom<'a> {
    pub const OP: u8 = 79;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(WriteFrom { name, number, data })
    }
}

/// What `name` names, as a channel of its own (`node`): `number` is open's flags. A Described of it. Flag 128 (NOFOLLOW, version 3): a symbolic link as the last name is refused IsLink (30), in this request, not followed; links on the way are. Flag 256 (HERE, j115-13): the client will ask requests on `node` answered in place; a service that cannot refuses the Open BadRequest, having done nothing, as one from before does - asked again without it. Flag 512 (TWIN, j115-13), with the name "" and only HERE besides: a second channel to the directory the request came on, the same in path, rights and view - a client's private root for its path requests in place; refused BadRequest where not served so, Busy past three quarters of the open-files table. Flag 1024 (SOCKETS, unix-named-2), with TWIN: a twin for the client's named sockets' requests, which go on no other channel: Busy only with the open-files table full. Flag 2048 (FIRST, fs-meta-1, an addition to version 3): the Described is followed by the whole file, read in this request, if it is a plain file of 1 to 4096 bytes opened only to read and not through a user's view - nothing more otherwise; a client whose kept Stat answers (Changes) say the file is unchanged answers its reads from those bytes. A service from before refuses the flag BadRequest, having done nothing, and is asked again without it.
///
/// Its handles, in order: answer, node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Open<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Open<'a> {
    pub const OP: u8 = 80;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Open { name, number, data })
    }
}

/// Each change to `name`, told on `events` after it is on the disk (J69). A Described of it.
///
/// Its handles, in order: answer, events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Watch<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Watch<'a> {
    pub const OP: u8 = 81;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Watch { name, number, data })
    }
}

/// `name`'s mode set to `number` (0o7777 at most; kept, not enforced).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chmod<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Chmod<'a> {
    pub const OP: u8 = 82;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Chmod { name, number, data })
    }
}

/// `name`'s owner set to `number`'s low 32 bits, its group to the high.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chown<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Chown<'a> {
    pub const OP: u8 = 83;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Chown { name, number, data })
    }
}

/// `name`'s times set: `data` is when it was read, then when it changed, u64 nanoseconds since 1970 each; TIME_LEAVE leaves one.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Utimes<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Utimes<'a> {
    pub const OP: u8 = 84;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Utimes { name, number, data })
    }
}

/// A symbolic link made at `name`, pointing at `data` (1 to SYMLINK_MAX bytes).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Symlink<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Symlink<'a> {
    pub const OP: u8 = 85;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Symlink { name, number, data })
    }
}

/// What the symbolic link `name` points at: an Answer of those bytes; BadRequest if it is no link.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Readlink<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Readlink<'a> {
    pub const OP: u8 = 86;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Readlink { name, number, data })
    }
}

/// A test of K148: the service dies serving it, unanswered; refused (Poisoned) after it has twice. Only where files may be changed.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crash<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Crash<'a> {
    pub const OP: u8 = 87;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Crash { name, number, data })
    }
}

/// `name`'s file given a second name (J109), the path in `data`: as Rename. Not a directory (IsDirectory); NotPermitted where the store has no hard links.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Link<'a> {
    pub const OP: u8 = 88;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Link { name, number, data })
    }
}

/// `name`'s bytes from offset `number` (a multiple of 4096), for the length in `data` (u64 LE, at most 4 MiB), as a sealed memory object - the same one for everyone asking for the same bytes of the same, unchanged file (J79): a Written of how many of its bytes are the file's, and the object. NotPermitted where the store keeps none; Busy when the service holds all it may.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Map<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Map<'a> {
    pub const OP: u8 = 89;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Map { name, number, data })
    }
}

/// `name`'s attributes (J111), by name: an Answer whose payload is, for each, a text8 name, its type (u32, four letters) and its value's size (u16). None where the store keeps none. A directory has them as a file does where the store keeps them (TaajFS version 23, /tmp; taajfs-attrs-2), the root's at the name "".
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attrs<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Attrs<'a> {
    pub const OP: u8 = 90;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Attrs { name, number, data })
    }
}

/// One attribute of `name`, its name in `data`: an Answer of its type (u32) and value; NoAttribute if there is none.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttrRead<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> AttrRead<'a> {
    pub const OP: u8 = 91;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(AttrRead { name, number, data })
    }
}

/// `name` given an attribute of type `number`: `data` is its name (text8) and then its value. In place of one of the same name; TooBig if they no longer fit; NotSupported where the store keeps none.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttrWrite<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> AttrWrite<'a> {
    pub const OP: u8 = 92;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(AttrWrite { name, number, data })
    }
}

/// An attribute taken from `name`, its name in `data`; NoAttribute if there was none.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttrRemove<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> AttrRemove<'a> {
    pub const OP: u8 = 93;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(AttrRemove { name, number, data })
    }
}

/// The files under the directory `name` that match the query in `data` (J112: `MAIL:from == "alice" && rating > 3`): an Answer of their paths from that directory, each a text16, from the `number`th match on, as many as fit - none when there are no more. Answered from the volume's indexes: BadQuery if it is not a query, NotIndexed if no index can answer it, NotSupported where the store keeps none.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Query<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Query<'a> {
    pub const OP: u8 = 94;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Query { name, number, data })
    }
}

/// The attributes indexed on the volume `name` is on: an Answer of, for each, a text8 name and the type the index holds (u32).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Indexes<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Indexes<'a> {
    pub const OP: u8 = 95;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Indexes { name, number, data })
    }
}

/// The attribute named in `data` indexed, of type `number`, on the volume `name` is on. Exists if it is already; BadName for name, size and modified, which a query takes for a file's own.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mkindex<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Mkindex<'a> {
    pub const OP: u8 = 96;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Mkindex { name, number, data })
    }
}

/// The index of the attribute named in `data` dropped; NoAttribute if there is none.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rmindex<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Rmindex<'a> {
    pub const OP: u8 = 97;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Rmindex { name, number, data })
    }
}

/// A live query (J113): the files under the directory `name` that match the query in `data`, told on `events` - ENTERED (6) and the path from the directory for each, then CURRENT (8) - and after each commit that changes the answer, ENTERED and LEFT (7); ENDED (9) when it cannot be answered any more. `number` is flags: 1 (LIVE_MOVES, live-links-1, an addition to version 3) asks that a match renamed in the directory that still matches be told as MOVED (10), the old path, a 0 byte and the new - not LEFT and ENTERED; a service of before ignores it and says LEFT and ENTERED, and without it none is sent (a client of before takes an event it does not know for ENDED). Any other bit: BadRequest. Refused as Query is; Busy when the service keeps as many as it may. A Status alone.
///
/// Its handles, in order: answer, events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Live<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Live<'a> {
    pub const OP: u8 = 98;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Live { name, number, data })
    }
}

/// How big the volume `name` is on is, and how much room is left (K227: df, statvfs): an Answer of the block size (u32), the blocks, the free blocks and those a program may use (u64 each), the longest name (u32) and flags (u32: 1 read-only), little-endian; then (volid-1) the volume's id, 16 bytes, zeros where it has none - a client of before reads the first 36. NotSupported where the store cannot say.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Space<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Space<'a> {
    pub const OP: u8 = 99;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Space { name, number, data })
    }
}

/// A scrub of the volume `name` is on (J116): each metadata block read with its copy, and the bad one of a pair written again from the good one - in steps, between other requests. Answered when it is done: an Answer whose payload is four u64s - pairs read, mended, lost (neither good), unknown (no check to tell). A volume without copies: NotSupported; a channel for reading: ReadOnly; a scrub already running: Busy. (99 is left for Space, df-1's request 35 under version 1.)
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scrub<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Scrub<'a> {
    pub const OP: u8 = 100;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Scrub { name, number, data })
    }
}

/// Every free block of the volume `name` is on told to its disk (fstools-1: fstrim), but those a tree a crash could come back to reaches - in steps, between other requests. Answered when done: an Answer of how many (u64). NotSupported for a disk that takes no discards; Busy while one runs. Only on the root channel that may change files (ReadOnly on one for reading, NotPermitted on an opened file's), as QuotaGet, QuotaSet and Resize.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trim<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Trim<'a> {
    pub const OP: u8 = 101;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Trim { name, number, data })
    }
}

/// The quotas of the volume `name` is on (fstools-1): `number` an owner, or all (u64 max). An Answer of, for each, the owner (u32), the limits in blocks and files and the blocks and files used (u64 each). NotSupported where the volume keeps none.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuotaGet<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> QuotaGet<'a> {
    pub const OP: u8 = 102;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(QuotaGet { name, number, data })
    }
}

/// An owner's limits set (fstools-1): `number` the owner, `data` the limits in blocks and in files (u64 each, 0 for none).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuotaSet<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> QuotaSet<'a> {
    pub const OP: u8 = 103;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(QuotaSet { name, number, data })
    }
}

/// The volume `name` is on made bigger, online (fstools-1: growfs): to `number` blocks, or (0) as many as its disk or partition holds. An Answer of the old count and the new (u64 each). Smaller only with `data` [1] (shrink-1: shrinkfs) - what is past the new end moved below it first, Full if it does not fit; smaller without it: BadRequest. Past the disk: TooBig.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resize<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Resize<'a> {
    pub const OP: u8 = 104;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Resize { name, number, data })
    }
}

/// flock's lock of the whole of what this channel has open, held by the channel (locks-1): `number` 1 shared or 2 exclusive, + 4 not to wait; or 8 to let go. Ok when held; WouldBlock (26) when another's is in the way and it may not wait; Deadlock (27) when waiting would never end. Otherwise the answer waits until the lock can be had. Let go when the channel closes. (105: after every number version 2 uses.)
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flock<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Flock<'a> {
    pub const OP: u8 = 105;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Flock { name, number, data })
    }
}

/// fcntl's record locks on this channel's open file, held by the channel: `number` 0 GET, 1 SET, 2 SET_WAIT; `data` the lock, a type (u8: 0 read, 1 write, 2 unlock), its start and length (u64 LE each, length 0 to the end), and optionally the process's key (u64 LE): then the key owns it, on any of its channels, and a close of one lets go of all it holds on the file (POSIX's); else the channel does. GET: an Answer of the first lock in the way, the same three fields (type 2 if none). SET and SET_WAIT: as Flock.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lock<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Lock<'a> {
    pub const OP: u8 = 106;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Lock { name, number, data })
    }
}

/// `name`'s whole contents made `data`, the file made if it is not there (write-whole-1): a TRUNCATE to 0 and a WRITE at 0 in one request, so one commit. A Written: the size. Refused as Write is. (105 and 106 are locks-1's.)
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteWhole<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> WriteWhole<'a> {
    pub const OP: u8 = 107;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(WriteWhole { name, number, data })
    }
}

/// ReadInto with the object's place named (cp-big-2): `name`'s bytes from offset `number` into the memory object at `data`'s place - where, u64, and how many, u64, up to READ_INTO_MAX - so a big file is read through a window. A Written of how many; a place past the object a BadRequest.
///
/// Its handles, in order: answer, memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadIntoAt<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> ReadIntoAt<'a> {
    pub const OP: u8 = 108;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(ReadIntoAt { name, number, data })
    }
}

/// The snapshots of the volume `name` is on (J114, snap-3), by `number`: 0 take, 1 list, 2 delete, 3 list with times (j114-rest-1). Take and delete name the snapshot in `data` (one name, as a path's); list answers an Answer whose payload is each snapshot's name as a text8; list with times, each record when it was taken - nanoseconds since 1970, u64 LE, 0 if not known - then the name as a text8 (an older service: BadRequest). Only on the root channel that may change files, as Resize (ReadOnly on one for reading, NotPermitted on an opened file's); NotSupported where the store keeps none (not TaajFS).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Snapshot<'a> {
    pub const OP: u8 = 109;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Snapshot { name, number, data })
    }
}

/// The writable clones of the volume `name` is on (J114, snap-3), by `number`: 0 make - `data` the snapshot's name as a text8, then the clone's; 1 list, answered as Snapshot's; 2 delete, `data` the clone's name; 3 list with times (when each was made), as Snapshot's. A clone's files are at `.clones/NAME/...` on the volume (j114-rest-1). Refused as Snapshot is.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clone<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Clone<'a> {
    pub const OP: u8 = 110;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Clone { name, number, data })
    }
}

/// The volume `name` is on rolled back to a snapshot (J114, snap-3): `data` the snapshot's name as a text8, then the name to keep the live tree by as a snapshot, in the same commit (empty: one made from the time, rolled-back-SECONDS); `number` 1 keeps none. Answered an Answer whose payload is the kept snapshot's name (empty for none). Refused as Snapshot is. (112 is snap-3's, spare.)
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rollback<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Rollback<'a> {
    pub const OP: u8 = 111;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Rollback { name, number, data })
    }
}

/// Per-user keys on the volume `name` is on (K184, k184-2), by `number`: 0 add - `data` a user's number (u16 LE) then their 32-byte key, from their key ring (keyring's VolumeKey) - and their files open; since k184-3 each add is a session, counted: a user's second session must bring the same key (Exists if not, nothing counted); 1 remove - `data` the number - one session fewer, and when it was the last: what waits to be written of theirs written first, then what is cached of it forgotten and the key let go; 2 set - `name` an empty directory, `data` the number (0: none) - every file and directory made in it takes that key; since k184-wipe-1 `name` may be a directory with files in it (a home made before per-user keys), which needs the user's key loaded (Locked if not): it takes the key at once and its files are sealed with it one by one between requests, a record on the volume keeping what is left for the user's next log-in if their last session ends first; the Answer's payload a byte, 1 if such a re-seal was begun (or is under way), 0 if not; 3 the volume's 16-byte id, which a user's key is derived for, as the Answer's payload. A file whose user's key is not loaded is refused Locked (29). Refused as Snapshot is; NotSupported on a volume made without per-user keys. (113: 112 is snap-3's, spare.)
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UserKey<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> UserKey<'a> {
    pub const OP: u8 = 113;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(UserKey { name, number, data })
    }
}

/// A shared memory object (J59, POSIX shm_open), by name: `name` one name - 1 to 255 bytes, no '/' or NUL, not `.` or `..` (BadName) - in the file service's /shm, kept in memory only: gone when the service is, never on a disk. `number` 1 CREATE (made if not there, `data` its mode, u32 LE, kept as a file's is), 2 EXCLUSIVE (with CREATE: Exists if there), 4 WRITE (to write it). As for files, the channel is the permission: CREATE and WRITE need one that may change files (ReadOnly). A Described: its size (0 until a ShmSize) and mode, and as its stamp the object's id - never given twice while the service runs, and brought back by ShmSize; and, once it has a size, the object - the same one for everyone who opens the name, so what one writes all see: with WRITE and READ if WRITE was asked, READ alone if not. NotFound without CREATE for a name not there; Full past 256 names. Any other service: NotSupported.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShmOpen<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> ShmOpen<'a> {
    pub const OP: u8 = 114;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(ShmOpen { name, number, data })
    }
}

/// A shared memory object's size (J59, POSIX ftruncate on it), `number` bytes, 1 to 1 GiB (TooBig), `data` the object's id from its ShmOpen (u64 LE; BadRequest without): NotFound if the name is now another object's, so a program never sizes an object it did not open. The object is made then, zero-filled, and given as with ShmOpen - a Written of its size, and the object. Once made its size does not change (others may have it mapped): the same size again is Ok, another NotSupported. Full past the service's limit on all of /shm together (whole pages), or past an eighth of the memory the service has left; ReadOnly on a channel that may not change files; NotFound for a name not there.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShmSize<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> ShmSize<'a> {
    pub const OP: u8 = 115;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(ShmSize { name, number, data })
    }
}

/// A shared memory object's name removed (J59, POSIX shm_unlink): the name is free at once - a ShmOpen with CREATE makes a new object - and the object itself stays for as long as anyone holds it. ReadOnly on a channel that may not change files; NotFound if not there.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShmUnlink<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> ShmUnlink<'a> {
    pub const OP: u8 = 116;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(ShmUnlink { name, number, data })
    }
}

/// A named AF_UNIX socket's name made (unix-named-1, POSIX bind on a path): `name` becomes a socket node - kind 3 in a Described and a listing, holding nothing - where the channel may make a file, as Open with CREATE would (ReadOnly, NotFound; Exists for any name there, socket or not: C's EADDRINUSE). `number` the socket's type, 1 SOCK_STREAM or 5 SOCK_SEQPACKET; `data` its mode (u32 LE) and the binder's pid (u32 LE). After the answer channel, `port`: an end of a channel whose other end the binder keeps - the listener's port, which the service keeps in memory only, for as long as the node is there (a Remove lets go of it; a Rename moves it) and the binder holds its end, and to which it sends nothing but SockConnect's connections. NotSupported where the store has no socket nodes; Full past the service's table of ports, or past 32 ports of one client - the channel the bind came on and every channel opened from it: a session's view and /tmp, shared by all its programs; a program's private root (a program given a root sends its binds there, each its own client); the root's own, shared by every program that sends one there - asked before the node is made, so a refused bind makes nothing; BadRequest for a port that is not a channel's end with SEND and RECEIVE. A socket's node has one name: Link of it is NotPermitted.
///
/// Its handles, in order: answer, port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SockBind<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> SockBind<'a> {
    pub const OP: u8 = 117;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(SockBind { name, number, data })
    }
}

/// A connection to the named socket `name` (unix-named-1, POSIX connect on a path): the channel must reach the node and may write it, as opening it to write would need (NotFound, ReadOnly: C's ENOENT, EACCES). `number` the type, as SockBind's; `data` the connector's pid (u32 LE). After the answer channel, `connection`: the connector's end of a channel it made, which the service sends on to the listener's port - one message, the byte 255 (no request's: HERE with 127, reserved below) and the connector's pid (u32 LE), and the end as its one handle - and keeps nothing of. Answered Ok and the listener's pid (u32 LE). Refused (31, ECONNREFUSED) for a node that is no socket, or whose listener is gone, or whose port was bound for another node than the one at the name now (a roll back, a clone or a mount brought it), or for an end the kernel would not move; WrongType (32, EPROTOTYPE) for a listener of another type; WouldBlock if the port's queue is full or the kernel has no room for now; BadRequest for a connection that is not a channel's end. A pid is what the program's library said, never proof.
///
/// Its handles, in order: answer, connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SockConnect<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> SockConnect<'a> {
    pub const OP: u8 = 118;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(SockConnect { name, number, data })
    }
}

/// The service's block cache emptied of every block it keeps only to be read again (fs-cache-2, an addition to version 3), each one's page given back to the machine; those held to be written stay, and the cache grows again as it is used; the copies kept for Map go too. `name` empty, `number` 0. An Answer of the bytes given back (u64), what the service's memory fell by; 0 for a service with no cache. For `hibernate`: before the kernel's snapshot, whose image holds every page in use, and before a resume, which needs a free frame for each page of the image. ReadOnly on a channel that may not change files; NotPermitted through a user's view. A service from before refuses it BadRequest.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DropCache<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> DropCache<'a> {
    pub const OP: u8 = 119;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(DropCache { name, number, data })
    }
}

/// A ring for this channel's requests (K251 step 3, k251-rings-1): asked only in place (HERE), on an open file's or directory's own channel, `name` "", with one handle, the service's end of a new channel - the doorbell. Answered Ok with a memory object of 135168 bytes: two rings (the `ring` crate's layout), requests from offset 0 (65536 bytes of data), answers from 65728 (65536). A record's tag is the client's number for a request, and its answer's; a request's bytes are the request as it would be sent without HERE, an answer's the answer as it would come. Only List, Read, Write, Truncate, Remove, Stat, Mkdir, Rename, Touch, Chmod, Chown, Utimes, Symlink, Readlink, Link, Attrs, AttrRead, AttrWrite, AttrRemove and WriteWhole come through it (anything else is answered BadRequest there), each served as on this channel; at most 32 owed answers. The client rings the service - a message of one byte on the doorbell - only when the request ring's sleeping word is set, and after reading answers when its waiting word is; the service wakes a client whose answer ring's sleeping word is set with a shared futex on that word. The ring goes when this channel or the doorbell closes. BadRequest on a root channel or without the doorbell; Busy past 16 rings in the service.
///
/// Its handles, in order: answer, doorbell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ring<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Ring<'a> {
    pub const OP: u8 = 120;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Ring { name, number, data })
    }
}

/// What changed where (J115, j115-rest-1, an addition to version 3): asked only in place (HERE), on a client's private root - a twin of the root (Open with TWIN), not through a user's view - `name` "", `number` 0, no handle but the channel. Answered Ok with a memory object of at least 524320 bytes the client may only map to read: the service's table of changes (`fileserver::changes`). Word 0 is "TAAJCHG1"; word 1 the count of changes; word 2 the number of the last change that may have changed anything; then 32768 words, per hash of a path, the number of its last change or a change of a name in it; then 32768 more, the number of its last change that may change what is under it. A client keeps a STAT's answer tagged with word 1 read before it asked, and answers from it again while none of the words its path reaches is past the tag. NotSupported where the service keeps no table, or through a view; BadRequest from a service before it, or asked otherwise.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Changes<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Changes<'a> {
    pub const OP: u8 = 121;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Changes { name, number, data })
    }
}

/// Remove with unlink's or rmdir's check (fs-small-1, an addition to version 3), laid out as Remove and served as Remove with its `number`: bit 4 (REMOVE_FILE) only if `name` itself - a symbolic link as itself - is not a directory, IsDirectory and nothing removed if it is; bit 8 (REMOVE_DIRECTORY) only if it is one, NotDirectory if not; one of the two, with bit 2 (REMOVE_COMMIT) or without - neither, both, or any other bit is BadRequest. Checked in the same request as the removal, so a directory put there between a look and the removal is never taken by unlink. A request of its own, not Remove's bits alone, so that a service from before refuses it (BadRequest) rather than removing a directory unlink was asked: a client then looks (Stat) and removes (Remove) as before, and remembers the channel for a while. Not through a ring (BadRequest there).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoveKind<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> RemoveKind<'a> {
    pub const OP: u8 = 122;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(RemoveKind { name, number, data })
    }
}

/// A pool's administration (fs-pool-1, phase 3, an addition to version 3): `name` the pool's mount point; `number`'s low byte the kind - 0 STATUS (an Answer of text: the groups, the members with their states and counts, the walk), 1 SCRUB (every block the tree reaches read on every side, a bad side mended, in the background; answered at once), 2 REPLACE (`data` text8s: the member, the new disk), 3 ATTACH (the member, the new disk), 4 DETACH, 5 OFFLINE, 6 ONLINE (text8: the member), 7 ADD (columns u16, sides u16, the stripe unit u32, then a text8 per disk; columns and sides 0 finish the EMPTY group), 8 IMPORT (text8s: the members of the side kept, for a pool refused at start for a split brain); bit 8 (FORCE) a new disk that holds something written over, bit 9 (DISCARD) ONLINE's member taken back as a new disk; any other bit BadRequest. A change is answered with a byte - 0 done, 1 refused (nothing changed) - and the words. A member is named by its id (32 hex digits) or its disk; a disk as /mnt names it (disk, disk.2, disk.2:1). Only on the root channel that may change files (ReadOnly on one for reading, NotPermitted on an opened file's), as QuotaSet; NotSupported for a volume on no pool.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pool<'a> {
    pub name: &'a str,
    pub number: u64,
    pub data: &'a [u8],
}

impl<'a> Pool<'a> {
    pub const OP: u8 = 123;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text16(out, &mut at, self.name)?;
        put_u64(out, &mut at, self.number)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text16(message, &mut at)?;
        let number = get_u64(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Pool { name, number, data })
    }
}

/// What most requests are answered: a Status (0 Ok ... 25 NameTooLong, 26 WouldBlock, 27 Deadlock, 28 NoMedium, 29 Locked, 30 IsLink, 31 Refused, 32 WrongType), then what the request says.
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

/// What Write, WriteWhole, WriteFrom, ReadInto and ReadIntoAt are answered: the new size, or how many bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Written {
    pub status: u8,
    pub count: u64,
}

impl Written {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u64(out, &mut at, self.count)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let count = get_u64(message, &mut at)?;
        (at == message.len()).then_some(Written { status, count })
    }
}

/// What Stat, Open and Watch are answered: the kind 0 file, 1 directory, 2 symbolic link, 3 socket (unix-named-1); the change stamp and its time (ns); then the owner, group, mode, the times changed and read (ns), and the link count; then (version 3) which file it is on the service's volume - the same for every name of it, 0 where the path it was reached by says it (a file with one name). An older service sends the first 26 bytes, or (version 2) the first 58.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Described {
    pub status: u8,
    pub size: u64,
    pub kind: u8,
    pub stamp: u64,
    pub modified: u64,
    pub owner: u32,
    pub group: u32,
    pub mode: u32,
    pub changed: u64,
    pub accessed: u64,
    pub links: u32,
    pub file: u64,
}

impl Described {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u64(out, &mut at, self.size)?;
        put_u8(out, &mut at, self.kind)?;
        put_u64(out, &mut at, self.stamp)?;
        put_u64(out, &mut at, self.modified)?;
        put_u32(out, &mut at, self.owner)?;
        put_u32(out, &mut at, self.group)?;
        put_u32(out, &mut at, self.mode)?;
        put_u64(out, &mut at, self.changed)?;
        put_u64(out, &mut at, self.accessed)?;
        put_u32(out, &mut at, self.links)?;
        put_u64(out, &mut at, self.file)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let size = get_u64(message, &mut at)?;
        let kind = get_u8(message, &mut at)?;
        let stamp = get_u64(message, &mut at)?;
        let modified = get_u64(message, &mut at)?;
        let owner = get_u32(message, &mut at)?;
        let group = get_u32(message, &mut at)?;
        let mode = get_u32(message, &mut at)?;
        let changed = get_u64(message, &mut at)?;
        let accessed = get_u64(message, &mut at)?;
        let links = get_u32(message, &mut at)?;
        let file = get_u64(message, &mut at)?;
        (at == message.len()).then_some(Described { status, size, kind, stamp, modified, owner, group, mode, changed, accessed, links, file })
    }
}

/// What a request through a symbolic link is answered (status 16, Link): how many bytes of the name sent reach the link, then its target, for the client to go on from (J77).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Linked<'a> {
    pub status: u8,
    pub consumed: u16,
    pub length: u16,
    pub target: &'a [u8],
}

impl<'a> Linked<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_u16(out, &mut at, self.consumed)?;
        put_u16(out, &mut at, self.length)?;
        put_bytes(out, &mut at, self.target)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let consumed = get_u16(message, &mut at)?;
        let length = get_u16(message, &mut at)?;
        let target = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Linked { status, consumed, length, target })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    List(List<'a>),
    Read(Read<'a>),
    Write(Write<'a>),
    Truncate(Truncate<'a>),
    Remove(Remove<'a>),
    Stat(Stat<'a>),
    Stall(Stall<'a>),
    Access(Access<'a>),
    Mkdir(Mkdir<'a>),
    Rename(Rename<'a>),
    ReadInto(ReadInto<'a>),
    Touch(Touch<'a>),
    StreamOut(StreamOut<'a>),
    StreamIn(StreamIn<'a>),
    WriteFrom(WriteFrom<'a>),
    Open(Open<'a>),
    Watch(Watch<'a>),
    Chmod(Chmod<'a>),
    Chown(Chown<'a>),
    Utimes(Utimes<'a>),
    Symlink(Symlink<'a>),
    Readlink(Readlink<'a>),
    Crash(Crash<'a>),
    Link(Link<'a>),
    Map(Map<'a>),
    Attrs(Attrs<'a>),
    AttrRead(AttrRead<'a>),
    AttrWrite(AttrWrite<'a>),
    AttrRemove(AttrRemove<'a>),
    Query(Query<'a>),
    Indexes(Indexes<'a>),
    Mkindex(Mkindex<'a>),
    Rmindex(Rmindex<'a>),
    Live(Live<'a>),
    Space(Space<'a>),
    Scrub(Scrub<'a>),
    Trim(Trim<'a>),
    QuotaGet(QuotaGet<'a>),
    QuotaSet(QuotaSet<'a>),
    Resize(Resize<'a>),
    Flock(Flock<'a>),
    Lock(Lock<'a>),
    WriteWhole(WriteWhole<'a>),
    ReadIntoAt(ReadIntoAt<'a>),
    Snapshot(Snapshot<'a>),
    Clone(Clone<'a>),
    Rollback(Rollback<'a>),
    UserKey(UserKey<'a>),
    ShmOpen(ShmOpen<'a>),
    ShmSize(ShmSize<'a>),
    ShmUnlink(ShmUnlink<'a>),
    SockBind(SockBind<'a>),
    SockConnect(SockConnect<'a>),
    DropCache(DropCache<'a>),
    Ring(Ring<'a>),
    Changes(Changes<'a>),
    RemoveKind(RemoveKind<'a>),
    Pool(Pool<'a>),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            List::OP => List::decode(message).map(Request::List),
            Read::OP => Read::decode(message).map(Request::Read),
            Write::OP => Write::decode(message).map(Request::Write),
            Truncate::OP => Truncate::decode(message).map(Request::Truncate),
            Remove::OP => Remove::decode(message).map(Request::Remove),
            Stat::OP => Stat::decode(message).map(Request::Stat),
            Stall::OP => Stall::decode(message).map(Request::Stall),
            Access::OP => Access::decode(message).map(Request::Access),
            Mkdir::OP => Mkdir::decode(message).map(Request::Mkdir),
            Rename::OP => Rename::decode(message).map(Request::Rename),
            ReadInto::OP => ReadInto::decode(message).map(Request::ReadInto),
            Touch::OP => Touch::decode(message).map(Request::Touch),
            StreamOut::OP => StreamOut::decode(message).map(Request::StreamOut),
            StreamIn::OP => StreamIn::decode(message).map(Request::StreamIn),
            WriteFrom::OP => WriteFrom::decode(message).map(Request::WriteFrom),
            Open::OP => Open::decode(message).map(Request::Open),
            Watch::OP => Watch::decode(message).map(Request::Watch),
            Chmod::OP => Chmod::decode(message).map(Request::Chmod),
            Chown::OP => Chown::decode(message).map(Request::Chown),
            Utimes::OP => Utimes::decode(message).map(Request::Utimes),
            Symlink::OP => Symlink::decode(message).map(Request::Symlink),
            Readlink::OP => Readlink::decode(message).map(Request::Readlink),
            Crash::OP => Crash::decode(message).map(Request::Crash),
            Link::OP => Link::decode(message).map(Request::Link),
            Map::OP => Map::decode(message).map(Request::Map),
            Attrs::OP => Attrs::decode(message).map(Request::Attrs),
            AttrRead::OP => AttrRead::decode(message).map(Request::AttrRead),
            AttrWrite::OP => AttrWrite::decode(message).map(Request::AttrWrite),
            AttrRemove::OP => AttrRemove::decode(message).map(Request::AttrRemove),
            Query::OP => Query::decode(message).map(Request::Query),
            Indexes::OP => Indexes::decode(message).map(Request::Indexes),
            Mkindex::OP => Mkindex::decode(message).map(Request::Mkindex),
            Rmindex::OP => Rmindex::decode(message).map(Request::Rmindex),
            Live::OP => Live::decode(message).map(Request::Live),
            Space::OP => Space::decode(message).map(Request::Space),
            Scrub::OP => Scrub::decode(message).map(Request::Scrub),
            Trim::OP => Trim::decode(message).map(Request::Trim),
            QuotaGet::OP => QuotaGet::decode(message).map(Request::QuotaGet),
            QuotaSet::OP => QuotaSet::decode(message).map(Request::QuotaSet),
            Resize::OP => Resize::decode(message).map(Request::Resize),
            Flock::OP => Flock::decode(message).map(Request::Flock),
            Lock::OP => Lock::decode(message).map(Request::Lock),
            WriteWhole::OP => WriteWhole::decode(message).map(Request::WriteWhole),
            ReadIntoAt::OP => ReadIntoAt::decode(message).map(Request::ReadIntoAt),
            Snapshot::OP => Snapshot::decode(message).map(Request::Snapshot),
            Clone::OP => Clone::decode(message).map(Request::Clone),
            Rollback::OP => Rollback::decode(message).map(Request::Rollback),
            UserKey::OP => UserKey::decode(message).map(Request::UserKey),
            ShmOpen::OP => ShmOpen::decode(message).map(Request::ShmOpen),
            ShmSize::OP => ShmSize::decode(message).map(Request::ShmSize),
            ShmUnlink::OP => ShmUnlink::decode(message).map(Request::ShmUnlink),
            SockBind::OP => SockBind::decode(message).map(Request::SockBind),
            SockConnect::OP => SockConnect::decode(message).map(Request::SockConnect),
            DropCache::OP => DropCache::decode(message).map(Request::DropCache),
            Ring::OP => Ring::decode(message).map(Request::Ring),
            Changes::OP => Changes::decode(message).map(Request::Changes),
            RemoveKind::OP => RemoveKind::decode(message).map(Request::RemoveKind),
            Pool::OP => Pool::decode(message).map(Request::Pool),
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
        let sent = List { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(List::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::List(sent)));
        let sent = Read { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Read::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Read(sent)));
        let sent = Write { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Write::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Write(sent)));
        let sent = Truncate { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Truncate::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Truncate(sent)));
        let sent = Remove { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Remove::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Remove(sent)));
        let sent = Stat { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Stat::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Stat(sent)));
        let sent = Stall { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Stall::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Stall(sent)));
        let sent = Access { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Access::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Access(sent)));
        let sent = Mkdir { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Mkdir::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Mkdir(sent)));
        let sent = Rename { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Rename::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Rename(sent)));
        let sent = ReadInto { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(ReadInto::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::ReadInto(sent)));
        let sent = Touch { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Touch::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Touch(sent)));
        let sent = StreamOut { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(StreamOut::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::StreamOut(sent)));
        let sent = StreamIn { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(StreamIn::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::StreamIn(sent)));
        let sent = WriteFrom { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(WriteFrom::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::WriteFrom(sent)));
        let sent = Open { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Open::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Open(sent)));
        let sent = Watch { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Watch::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Watch(sent)));
        let sent = Chmod { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Chmod::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Chmod(sent)));
        let sent = Chown { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Chown::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Chown(sent)));
        let sent = Utimes { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Utimes::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Utimes(sent)));
        let sent = Symlink { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Symlink::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Symlink(sent)));
        let sent = Readlink { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Readlink::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Readlink(sent)));
        let sent = Crash { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Crash::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Crash(sent)));
        let sent = Link { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Link::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Link(sent)));
        let sent = Map { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Map::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Map(sent)));
        let sent = Attrs { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Attrs::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Attrs(sent)));
        let sent = AttrRead { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(AttrRead::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::AttrRead(sent)));
        let sent = AttrWrite { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(AttrWrite::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::AttrWrite(sent)));
        let sent = AttrRemove { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(AttrRemove::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::AttrRemove(sent)));
        let sent = Query { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Query::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Query(sent)));
        let sent = Indexes { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Indexes::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Indexes(sent)));
        let sent = Mkindex { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Mkindex::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Mkindex(sent)));
        let sent = Rmindex { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Rmindex::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Rmindex(sent)));
        let sent = Live { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Live::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Live(sent)));
        let sent = Space { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Space::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Space(sent)));
        let sent = Scrub { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Scrub::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Scrub(sent)));
        let sent = Trim { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Trim::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Trim(sent)));
        let sent = QuotaGet { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(QuotaGet::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::QuotaGet(sent)));
        let sent = QuotaSet { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(QuotaSet::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::QuotaSet(sent)));
        let sent = Resize { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Resize::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Resize(sent)));
        let sent = Flock { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Flock::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Flock(sent)));
        let sent = Lock { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Lock::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Lock(sent)));
        let sent = WriteWhole { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(WriteWhole::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::WriteWhole(sent)));
        let sent = ReadIntoAt { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(ReadIntoAt::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::ReadIntoAt(sent)));
        let sent = Snapshot { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Snapshot::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Snapshot(sent)));
        let sent = Clone { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Clone::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Clone(sent)));
        let sent = Rollback { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Rollback::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Rollback(sent)));
        let sent = UserKey { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(UserKey::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::UserKey(sent)));
        let sent = ShmOpen { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(ShmOpen::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::ShmOpen(sent)));
        let sent = ShmSize { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(ShmSize::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::ShmSize(sent)));
        let sent = ShmUnlink { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(ShmUnlink::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::ShmUnlink(sent)));
        let sent = SockBind { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(SockBind::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::SockBind(sent)));
        let sent = SockConnect { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(SockConnect::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::SockConnect(sent)));
        let sent = DropCache { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(DropCache::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::DropCache(sent)));
        let sent = Ring { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Ring::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Ring(sent)));
        let sent = Changes { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Changes::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Changes(sent)));
        let sent = RemoveKind { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(RemoveKind::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::RemoveKind(sent)));
        let sent = Pool { name: "x", number: 0x1234_5678_9abc_def0, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Pool::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Pool(sent)));
        let sent = Answer { status: 7, payload: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
        let sent = Written { status: 7, count: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Written::decode(&out[..n]), Some(sent));
        assert_eq!(Written::decode(&out[..n + 1]), None);
        let sent = Described { status: 7, size: 0x1234_5678_9abc_def0, kind: 7, stamp: 0x1234_5678_9abc_def0, modified: 0x1234_5678_9abc_def0, owner: 0x1234_5678, group: 0x1234_5678, mode: 0x1234_5678, changed: 0x1234_5678_9abc_def0, accessed: 0x1234_5678_9abc_def0, links: 0x1234_5678, file: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Described::decode(&out[..n]), Some(sent));
        assert_eq!(Described::decode(&out[..n + 1]), None);
        let sent = Linked { status: 7, consumed: 0x1234, length: 0x1234, target: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Linked::decode(&out[..n]), Some(sent));
    }
}
