//! Descriptors that travel (webkit-1, design webkit.md §10): one
//! description of a descriptor for both ways one reaches another
//! program - handed down to a program posix_spawn starts (spawn.rs, the
//! descriptor channel inherit reads), and sent over a SOCK_SEQPACKET
//! pair with sendmsg's SCM_RIGHTS.
//!
//! `describe` turns a descriptor into an `abi::descriptors` entry and a
//! copy of its handle; `adopt` turns an entry and its handle back into a
//! descriptor. What travels is a snapshot, not a shared open file
//! description: O_NONBLOCK, and a file's offset, are copied once and
//! then go their own way in each program. Bytes this program's reader
//! already took from a pipe or a pair stay here.
//!
//! What cannot travel is refused with EOPNOTSUPP: TCP and UDP sockets,
//! listeners, AF_UNIX sockets unnamed or bound, the ends of named
//! connections (their peer's pid and name would be lost), the terminal,
//! standard input that is the keyboard, standard output or error that is
//! the screen, window watches, and a file opened by no path of this
//! program's namespace (one the user picked in the chooser). A shared
//! memory object not yet sized has no object to send: EINVAL.
//!
//! What is adopted from a peer is not trusted (`From::Peer`): a FILE is
//! refused (its channel is the sender's to choose, perhaps served by the
//! sender itself, and its path is the sender's word), and a memory
//! object must be plain memory (`taaj::memory_info`) - a pager-backed
//! one would make every touch wait on its pager, perhaps for ever.

use alloc::string::String;
use alloc::sync::Arc;
use core::ffi::c_int;

use abi::descriptors::{Entry, SET_MAX};
use abi::stream::Rights;
use taaj::rights::{DUPLICATE, READ, RECEIVE, SEND, TRANSFER, WRITE};
use taaj::Handle;

use crate::descriptors::{shared, File, Open};
use crate::errno::{EIO, EMFILE, ENOMEM, EOPNOTSUPP};

/// A handle this library made a copy of to send: closed if it is
/// dropped unsent (`release` says it went).
pub(crate) struct Copied(Handle);

impl Copied {
    pub(crate) fn handle(&self) -> Handle {
        self.0
    }

    /// The handle, no longer closed here: it went with a message, or
    /// a descriptor holds it now.
    pub(crate) fn release(self) -> Handle {
        let handle = self.0;
        core::mem::forget(self);
        handle
    }
}

impl Drop for Copied {
    fn drop(&mut self) {
        let _ = taaj::close(self.0);
    }
}

/// `handle` as a copy this library made: closed if it is dropped unsent.
pub(crate) fn copied(handle: Handle) -> Copied {
    Copied(handle)
}

/// What a descriptor is, as an entry says it, with no number yet.
pub(crate) enum What {
    File { path: String, offset: u64, flags: c_int },
    Read,
    Write,
    Pair { flags: u8 },
    Shm { mode: u32 },
}

/// A descriptor described: what it is, and a copy of its handle.
pub(crate) struct Described {
    pub(crate) what: What,
    pub(crate) handle: Copied,
}

impl Described {
    /// Its entry, as descriptor `descriptor` (0 in a RIGHTS record,
    /// where the number means nothing).
    pub(crate) fn entry(&self, descriptor: u8) -> Entry<'_> {
        match &self.what {
            What::File { path, offset, flags } => Entry::File { descriptor, flags: *flags, offset: *offset, path },
            What::Read => Entry::Read { descriptor },
            What::Write => Entry::Write { descriptor },
            What::Pair { flags } => Entry::Pair { descriptor, flags: *flags },
            What::Shm { mode } => Entry::Shm { descriptor, mode: *mode },
        }
    }
}

/// A copy of `handle` with `rights`: errno if the kernel refuses.
fn copy(handle: Handle, rights: u32) -> Result<Copied, c_int> {
    taaj::duplicate(handle, rights).map(Copied).map_err(|error| match error {
        taaj::Error::TooManyHandles => EMFILE,
        taaj::Error::OutOfMemory => ENOMEM,
        _ => EIO,
    })
}

/// `open` as an entry and a copy of its handle; EOPNOTSUPP for what
/// cannot travel, EINVAL for a shared memory object not yet sized.
/// The caller holds no lock of the descriptor table: this takes the
/// descriptor's own (a file's, a socket's, an object's), and a named
/// object not yet sized here may ask the file service.
pub(crate) fn describe(open: &Open) -> Result<Described, c_int> {
    let stream = |handle: Option<Handle>, reads: bool| -> Result<Described, c_int> {
        let handle = handle.ok_or(EOPNOTSUPP)?;
        let rights = if reads { RECEIVE } else { SEND };
        Ok(Described { what: if reads { What::Read } else { What::Write }, handle: copy(handle, rights | DUPLICATE | TRANSFER)? })
    };
    match open {
        Open::Input if taaj::input_is_keyboard() => Err(EOPNOTSUPP),
        Open::Input => stream(taaj::stdin(), true),
        Open::Output if taaj::output_is_screen() => Err(EOPNOTSUPP),
        Open::Output => stream(taaj::stdout(), false),
        Open::Error if taaj::error_is_screen() => Err(EOPNOTSUPP),
        Open::Error => stream(taaj::stderr(), false),
        Open::PipeRead(end) => stream(Some(end.channel.0), true),
        Open::PipeWrite(end) => stream(Some(end.channel.0), false),
        Open::File(shared) => {
            let file = shared.lock();
            // A chosen file's "path" is no path here (CHOSEN_PATH).
            if !file.path.starts_with('/') {
                return Err(EOPNOTSUPP);
            }
            let handle = file.file.share().map(Copied).map_err(|_| EMFILE)?;
            Ok(Described { what: What::File { path: file.path.clone(), offset: file.offset, flags: file.flags }, handle })
        }
        // Only an unnamed pair's end travels, which says so outside its
        // lock (`SocketCell::travels`): any other socket may hold its
        // lock across a blocking call, and is never waited for. A pair's
        // end holds it only for a moment - but for a shutdown waiting
        // for room to send its PAIR_SHUT, which this then waits behind.
        Open::Socket(socket) if !socket.travels => Err(EOPNOTSUPP),
        Open::Socket(socket) => {
            let socket = socket.lock();
            let (channel, flags) = crate::sockets::pair_described(&socket)?;
            Ok(Described { what: What::Pair { flags }, handle: copy(channel, SEND | RECEIVE | DUPLICATE | TRANSFER)? })
        }
        Open::Shm(shm) => {
            let (object, writes, mode) = crate::shm::described(shm)?;
            let rights = READ | if writes { WRITE } else { 0 } | DUPLICATE | TRANSFER;
            Ok(Described { what: What::Shm { mode }, handle: copy(object, rights)? })
        }
        Open::Terminal | Open::Watch(_) => Err(EOPNOTSUPP),
    }
}

/// Who sent an entry.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum From {
    /// The program that started this one (the descriptor channel).
    Parent,
    /// The other end of a pair (recvmsg): not trusted.
    Peer,
}

/// Why `adopt` gave no descriptor; the handle is closed either way.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Refused {
    /// The entry or its handle is not one this library takes: a FILE
    /// from a peer, MOUNT or MASK, a handle without the rights its kind
    /// needs, memory that is not plain.
    Bad,
    /// No room for the copy it keeps (EMFILE) or no memory (ENOMEM):
    /// the entry was sound.
    Short(c_int),
}

/// `entry` and its `handle` as a descriptor, or why not - then the
/// handle is closed. MOUNT and MASK are no descriptors: the caller takes
/// them before (inherit), or never (recvmsg). A PAIR or SHM is kept as
/// a copy with exactly its rights, so it needs one free handle a moment.
pub(crate) fn adopt(entry: &Entry<'_>, handle: Handle, from: From) -> Result<Open, Refused> {
    let adopted = match *entry {
        // The trusted parent's file, a program given no file service can
        // still use. From a peer, refused (above).
        Entry::File { flags, offset, path, .. } if from == From::Parent => {
            // from_handle's File closes the handle if it fails.
            let file = taaj::files::File::from_handle(handle).map_err(|_| Refused::Bad)?;
            return Ok(Open::File(shared(File::new(file, String::from(path), offset, flags))));
        }
        // The parent's stream end is kept as it came (it copied it with
        // what an end needs). A peer's is kept as a copy with exactly
        // those rights, as a PAIR is: its handle may lack DUPLICATE, and
        // then could not be handed on (EIO) - now it is refused here.
        Entry::Read { .. } if from == From::Parent => return Ok(Open::PipeRead(Arc::new(crate::pipes::Reader::new(handle)))),
        Entry::Write { .. } if from == From::Parent => return Ok(Open::PipeWrite(Arc::new(crate::pipes::Writer::new(handle)))),
        Entry::Read { .. } => copy(handle, RECEIVE | DUPLICATE | TRANSFER).map(|end| Open::PipeRead(Arc::new(crate::pipes::Reader::new(end.release())))).map_err(refused),
        Entry::Write { .. } => copy(handle, SEND | DUPLICATE | TRANSFER).map(|end| Open::PipeWrite(Arc::new(crate::pipes::Writer::new(end.release())))).map_err(refused),
        // A pair's end has every right a pair's end uses, DUPLICATE
        // among them (else it could not be handed on, nor polled with a
        // copy): kept as a copy with exactly those.
        Entry::Pair { flags, .. } => {
            copy(handle, SEND | RECEIVE | DUPLICATE | TRANSFER).map(|end| crate::sockets::pair_adopted(end.release(), flags)).map_err(refused)
        }
        Entry::Shm { mode, .. } => adopt_shm(handle, mode),
        Entry::File { .. } | Entry::Mount { .. } | Entry::Mask { .. } => Err(Refused::Bad),
    };
    // Kept as a copy, or refused: the handle as it came is closed.
    let _ = taaj::close(handle);
    adopted
}

/// `copy`'s errno as `adopt`'s answer: EIO is the kernel's refusal of a
/// right the handle lacks; the rest are short of handles or memory.
fn refused(code: c_int) -> Refused {
    if code == EIO { Refused::Bad } else { Refused::Short(code) }
}

/// A memory object as a descriptor of an object with no name (from the
/// parent too: this library needs a kernel with MEMORY_INFO, webkit-1's,
/// which it is built and shipped with): plain
/// memory only, of the size the object says (whole pages), writable if a
/// copy with WRITE can be made - rights only shrink, so a read-only
/// descriptor stays read-only in every program it reaches. The caller
/// closes `object`.
fn adopt_shm(object: Handle, mode: u32) -> Result<Open, Refused> {
    let (kind, size) = taaj::memory_info(object).map_err(|_| Refused::Bad)?;
    if kind != abi::memory_info::PLAIN || size == 0 {
        return Err(Refused::Bad);
    }
    // Read-only only when WRITE is refused (copy's EIO: AccessDenied) -
    // not on a full table or no memory, which refuse it.
    let (copied, writes) = match copy(object, READ | WRITE | DUPLICATE | TRANSFER) {
        Ok(copied) => (copied, true),
        Err(EIO) => (copy(object, READ | DUPLICATE | TRANSFER).map_err(refused)?, false),
        Err(code) => return Err(Refused::Short(code)),
    };
    Ok(crate::shm::adopted(copied.release(), writes, size, mode))
}

/// The handles one receive on a pipe or a pair brought (design webkit.md
/// §10: every receive has room for a message's most, SET_MAX): each is
/// closed when this goes unless it was taken - so a record read without
/// asking for its descriptors, or one that is no RIGHTS record, never
/// leaves a handle in this program's table.
pub(crate) struct Arrivals {
    handles: [Handle; SET_MAX],
    /// How many came: handles[..count].
    count: usize,
    /// Which of them were taken (bit i: handles[i]).
    taken: u8,
}

const _: () = assert!(SET_MAX <= u8::BITS as usize);

impl Arrivals {
    pub(crate) fn new() -> Arrivals {
        Arrivals { handles: [0; SET_MAX], count: 0, taken: 0 }
    }

    /// The room a receive writes the handles into.
    pub(crate) fn room(&mut self) -> &mut [Handle] {
        &mut self.handles
    }

    /// The receive brought `count` handles (at most SET_MAX: the kernel
    /// writes no more than the room).
    pub(crate) fn came(&mut self, count: usize) {
        self.count = count.min(SET_MAX);
    }

    pub(crate) fn count(&self) -> usize {
        self.count
    }

    /// Handle `index`, now the caller's to close or keep; None if there
    /// is no such handle or it was taken.
    fn take(&mut self, index: usize) -> Option<Handle> {
        if index >= self.count || self.taken & (1 << index) != 0 {
            return None;
        }
        self.taken |= 1 << index;
        Some(self.handles[index])
    }
}

impl Drop for Arrivals {
    fn drop(&mut self) {
        for index in 0..self.count {
            if let Some(handle) = self.take(index) {
                let _ = taaj::close(handle);
            }
        }
    }
}

/// The descriptors a RIGHTS record brought from a peer, adopted, in the
/// record's order (each not yet given a number); `refused` if any of its
/// entries was not taken (MSG_CTRUNC).
pub(crate) struct Adopted {
    pub(crate) opens: [Option<Open>; SET_MAX],
    pub(crate) refused: bool,
}

impl Adopted {
    pub(crate) fn new() -> Adopted {
        Adopted { opens: core::array::from_fn(|_| None), refused: false }
    }

    /// Each of `rights`' entries with its handle from `arrivals` - the
    /// record's head already checked (`Rights::decode`: as many entries
    /// as handles) - adopted from the peer (`adopt`, `From::Peer`). An
    /// entry that does not decode, may not come in a record (MOUNT,
    /// MASK), or that `adopt` refuses for any reason - a FILE, memory
    /// that is not plain, a handle without the rights its kind needs,
    /// or no room for the copy it keeps - has its handle closed, and
    /// `refused` says so; the others are kept, in order and packed: a
    /// control buffer with room for k gets the first k taken, not the
    /// first k entries (MSG_CTRUNC says some were not given either way).
    pub(crate) fn take(&mut self, rights: &Rights<'_>, arrivals: &mut Arrivals) {
        let mut kept = 0;
        for (index, entry) in rights.entries().enumerate() {
            let Some(handle) = arrivals.take(index) else {
                self.refused = true;
                continue;
            };
            let adopted = match entry {
                Some(entry) => adopt(&entry, handle, From::Peer).ok(),
                None => {
                    let _ = taaj::close(handle);
                    None
                }
            };
            match adopted {
                Some(open) if kept < SET_MAX => {
                    self.opens[kept] = Some(open);
                    kept += 1;
                }
                _ => self.refused = true,
            }
        }
    }
}
