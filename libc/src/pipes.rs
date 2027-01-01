//! Pipes: `pipe`, and what a descriptor is when it is one end of a
//! stream channel - a pipe's, or one handed to a program by whoever
//! started it.
//!
//! A pipe here is a channel, the same kind of thing a program's standard
//! output already is: what is written on one end is stream DATA
//! messages (abi::stream), read from the other. So the write end of a
//! pipe can be given to a program as its standard output, the read end
//! as its standard input (spawn.rs), and the program cannot tell it from
//! any other output or input.
//!
//! An end is shared by every descriptor `dup` made of it, and its handle
//! is closed when the last of them is: the reader sees the end of the
//! stream only once every write end - in this program and in any it
//! gave one to - is closed. That is Unix's rule too, and why a program
//! that hands a pipe's write end to another closes its own.
//!
//! Writing to a pipe nobody reads is POSIX's broken pipe
//! (descriptors.rs's `broken_pipe`, k264-2): SIGPIPE at its default
//! ends the program, ignored the write fails with EPIPE, caught the
//! handler runs and the write fails with EPIPE. (It was EPIPE alone:
//! a program that ignores nothing went on writing into nowhere.)
//!
//! **O_NONBLOCK** (pipe-nonblock-1) is kept on the end, so every
//! descriptor `dup` made of it shares it, as POSIX's open file
//! description does; `fcntl(F_SETFL)`, `pipe2` and `ioctl(FIONBIO)` set
//! it. Then nothing waits: a read with nothing there fails with EAGAIN
//! (`Reader::read_now`); a write finding the pipe full (a send never
//! waits, QueueFull) fails with EAGAIN if it wrote nothing, or says how
//! much it wrote. A write of DATA_MAX bytes or fewer (fpathconf's
//! _PC_PIPE_BUF) is one message: all of it or none.
//!
//! **Capacity** (pipe-capacity-1): a pipe's channel is a stream channel
//! (abi::channel_flags::STREAM), which holds abi::stream::CAPACITY bytes
//! - 64 KiB, Linux's - however they were written: a small write joins
//! the last message waiting, whole, in the kernel. It held 32 messages,
//! so 32 writes of a byte filled it. A read asks the kernel for no
//! more than it wants (`asked_room`), so what it did not ask for stays
//! in the pipe for any reader, as POSIX's pipe does. No kernel change was needed: the channel
//! says whether a message is there (taaj::poll) and whether a send
//! would find room (abi::wait::WRITABLE), without waiting.

use crate::descriptors::{broken_pipe, fail, with, Open};
use crate::errno::{EAGAIN, EBADMSG, EFAULT, EINTR, EINVAL, EMFILE, EPIPE, EIO, ENFILE, ENOMEM};
use crate::interrupt::Unless;
use crate::passing::{Adopted, Arrivals};
use abi::stream::Rights;
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ffi::c_int;
use core::sync::atomic::{AtomicBool, Ordering};
use taaj::sync::Mutex;
use taaj::{Error, Handle};

/// A channel end, closed when the last copy goes.
pub(crate) struct Channel(pub(crate) Handle);

impl Drop for Channel {
    fn drop(&mut self) {
        let _ = taaj::close(self.0);
    }
}

/// The end of a stream that is read: the channel, and what a message
/// brought, kept until it has all been asked for. The channel needs no
/// lock (spawn.rs hands its handle on while a thread may be reading);
/// the bytes held have one, so two threads reading the same end take
/// turns, and each byte goes to one of them.
pub(crate) struct Reader {
    pub(crate) channel: Channel,
    held: Mutex<Held>,
    /// O_NONBLOCK, for every descriptor of this end.
    pub(crate) nonblocking: AtomicBool,
    /// One end of a socketpair (k264-4, sockets.rs): the channel is
    /// written on too, and a PAIR_SHUT message from the other end is
    /// the end of what it sends (its shutdown(SHUT_WR)), as a closed
    /// peer is. A pipe's reader takes no such message from anyone.
    pair: bool,
}

/// From one end of a socketpair to the other (k264-4): nothing more
/// comes - its shutdown(SHUT_WR). One byte, so never a DATA message
/// (those are two bytes and more); only a pair's reader looks for it.
pub(crate) const PAIR_SHUT: u8 = 0x53;

/// What a reader took from the channel and has not handed out yet.
///
/// Every receive lands in `room`, a message's worth made with the reader
/// (signal-safe-1): never in a vector grown at a read - the first read
/// of a pipe inside a signal handler then allocated, and a handler runs
/// wherever its thread was, inside malloc too - nor in a message on the
/// stack, which is 16 KiB (MESSAGE_MAX) and a signal stack may be 4
/// (MINSIGSTKSZ). POSIX calls read async-signal-safe; here it still is
/// not wholly: the reader's lock (`Reader::held`) is held across the
/// wait, so a handler reading the very pipe its thread is blocked
/// reading waits for ever (said in the journal, NNN-signal-safe-1).
struct Held {
    room: Box<[u8]>,
    /// The bytes held: room[taken..length] (none when they are equal).
    taken: usize,
    length: usize,
    ended: bool,
}

impl Held {
    fn new() -> Held {
        Held { room: alloc::vec![0u8; abi::MESSAGE_MAX as usize].into_boxed_slice(), taken: 0, length: 0, ended: false }
    }

    fn has_bytes(&self) -> bool {
        self.taken < self.length
    }

    /// As many of the bytes held as fit in `out`, handed out: how many.
    fn hand_out(&mut self, out: &mut [u8]) -> usize {
        let n = out.len().min(self.length - self.taken);
        out[..n].copy_from_slice(&self.room[self.taken..self.taken + n]);
        self.taken += n;
        n
    }
}

impl Reader {
    pub(crate) fn new(channel: Handle) -> Reader {
        Reader { channel: Channel(channel), held: Mutex::new(Held::new()), nonblocking: AtomicBool::new(false), pair: false }
    }

    /// One end of a socketpair (k264-4): read as a pipe's, and ended by
    /// the other end's PAIR_SHUT as by its closing.
    pub(crate) fn for_pair(channel: Handle) -> Reader {
        Reader { pair: true, ..Reader::new(channel) }
    }

    /// One receive on the channel into `held.room`, with nothing held
    /// (so none is lost): at most `asked` bytes (`asked_room`), or the
    /// whole message when the channel refuses to cut it (BufferTooSmall).
    /// `receive` makes it, waiting (interrupt::receive) or not; what it
    /// says is handed back for `take_in`.
    ///
    /// Every receive has room for a message's handles (webkit-1, design
    /// webkit.md §10), and a stream takes none: whatever came is closed
    /// (`Arrivals`). A message with handles - only a raw send makes one
    /// on a stream - read with no room for them was refused
    /// (BufferTooSmall) and read as the end.
    fn receive_into(held: &mut Held, asked: usize, mut receive: impl FnMut(&mut [u8], &mut [Handle]) -> Result<(usize, usize), Error>) -> Result<(usize, usize), Error> {
        held.taken = 0;
        held.length = 0;
        let mut arrivals = Arrivals::new();
        let received = match receive(&mut held.room[..asked], arrivals.room()) {
            Err(Error::BufferTooSmall) => receive(&mut held.room, arrivals.room()),
            received => received,
        };
        if let Ok((_, count)) = received {
            arrivals.came(count);
        }
        received
    }

    /// What one receive into `held.room` brought, taken in: a DATA
    /// message's bytes held, the end (the peer gone, or a pair's
    /// PAIR_SHUT) noted; anything else is not part of the stream.
    /// EMFILE if this program's handle table had no room for the
    /// message's handles: the kernel left it where it was, and it is not
    /// the end (§10) - it is read once descriptors are closed.
    fn take_in(&self, held: &mut Held, received: Result<(usize, usize), Error>) -> Result<(), c_int> {
        match received {
            Ok((length, _)) if length > 1 && held.room[0] == abi::stream::DATA => {
                held.taken = 1;
                held.length = length;
            }
            Ok((1, _)) if self.pair && held.room[0] == PAIR_SHUT => held.ended = true,
            Ok(_) => {} // empty, or not part of the stream
            Err(Error::TooManyHandles) => return Err(EMFILE),
            Err(_) => held.ended = true,
        }
        Ok(())
    }

    /// Whether bytes taken from the channel wait here to be read. A
    /// thread reading now holds them (and the lock): they are its, so
    /// not held for anyone else.
    pub(crate) fn has_held(&self) -> bool {
        self.held.try_lock().is_some_and(|held| held.has_bytes())
    }

    /// The bytes taken from the channel and not yet read, taken out:
    /// for spawn.rs, which hands them to a new program ahead of the
    /// channel's (`forwarded`).
    pub(crate) fn take_held(&self) -> Vec<u8> {
        let Some(mut held) = self.held.try_lock() else { return Vec::new() };
        let rest = held.room[held.taken..held.length].to_vec();
        held.taken = held.length;
        rest
    }

    /// A read as `read(2)` makes it: `read`'s, or with O_NONBLOCK
    /// `read_now`'s - EAGAIN for nothing there yet.
    pub(crate) fn read_as_asked(&self, out: &mut [u8]) -> isize {
        let read = if self.nonblocking.load(Ordering::Relaxed) { self.read_now(out) } else { self.read(out) };
        read.map_or_else(fail, |n| n as isize)
    }

    /// As `read`, but never waiting: EAGAIN if nothing is there now - or
    /// if another thread is reading this end (it holds the bytes, and
    /// is waiting for the next message itself).
    pub(crate) fn read_now(&self, out: &mut [u8]) -> Result<usize, c_int> {
        let mut held = self.held.try_lock().ok_or(EAGAIN)?;
        loop {
            if held.has_bytes() {
                return Ok(held.hand_out(out));
            }
            if held.ended {
                return Ok(0);
            }
            // A message, or the end, there now: the receive below does
            // not wait.
            if !matches!(taaj::poll(&[self.channel.0]), Ok(Some(_))) {
                return Err(EAGAIN);
            }
            let received = Self::receive_into(&mut held, asked_room(out.len()), |room, handles| taaj::receive(self.channel.0, room, handles));
            self.take_in(&mut held, received)?;
        }
    }

    /// Up to `out.len()` bytes, waiting until there are some; 0 at the
    /// end, when every writer has closed its end and all was read.
    /// EINTR if a handler installed without SA_RESTART ran on this
    /// thread while it waited (eintr-1, interrupt.rs); EMFILE if a
    /// message's handles found no room (`take_in`).
    pub(crate) fn read(&self, out: &mut [u8]) -> Result<usize, c_int> {
        let unless = Unless::restartable();
        let mut held = self.held.lock();
        loop {
            if held.has_bytes() {
                return Ok(held.hand_out(out));
            }
            if held.ended {
                return Ok(0);
            }
            // A message or the end, or the handler's EINTR - waited for
            // in the receive (k264-6: interrupt::receive says why). No
            // more than was asked for (`asked_room`).
            let received = Self::receive_into(&mut held, asked_room(out.len()), |room, handles| crate::interrupt::receive(self.channel.0, room, handles, &unless));
            if received == Err(Error::Interrupted) {
                return Err(EINTR);
            }
            self.take_in(&mut held, received)?;
        }
    }
}

/// What one record read brought (`Reader::read_record`): how many bytes
/// were given, and whether the record had more than fitted (MSG_TRUNC;
/// the rest is dropped).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Record {
    pub(crate) length: usize,
    pub(crate) truncated: bool,
}

impl Record {
    /// `data` given to `out`, as much as fits.
    fn give(out: &mut [u8], data: &[u8]) -> Record {
        let length = out.len().min(data.len());
        out[..length].copy_from_slice(&data[..length]);
        Record { length, truncated: length < data.len() }
    }
}

impl Reader {
    /// One whole message read as a record (unix-named-1: a
    /// SOCK_SEQPACKET pair's end, a plain channel): its bytes, as many as
    /// fit in `out` - the rest dropped, as Linux drops what a
    /// SOCK_SEQPACKET read has no room for (`Record::truncated`) - or 0
    /// at the end (the peer gone, or its PAIR_SHUT). `dont_wait`: EAGAIN
    /// if nothing is there now, or another thread is reading. Waiting, a
    /// handler without SA_RESTART ends it: EINTR. Records are not read in
    /// parts: the message lands in `Held`'s room (not on the stack,
    /// signal-safe-1) and is never held there.
    ///
    /// A RIGHTS record (webkit-1, design webkit.md §10: sendmsg's
    /// SCM_RIGHTS) gives its data the same way, and its descriptors to
    /// `adopted` - adopted from the peer, not yet numbered - if the
    /// caller asks for them (recvmsg with a control buffer); else they
    /// are closed, as Linux drops descriptors a plain read does not ask
    /// for. Every receive has room for a message's most handles, and any
    /// not adopted is closed (`Arrivals`): a DATA or shut record, or one
    /// of a kind not known, that a raw send made with handles leaves
    /// none behind. A RIGHTS record whose head is not sound (its count,
    /// its lengths: where its data starts is not known) is dropped,
    /// every handle closed: EBADMSG. No room in this program's handle
    /// table for a record's handles: EMFILE, the record left where it
    /// is - not the end, as it was - so that it is read once
    /// descriptors are closed.
    pub(crate) fn read_record(&self, out: &mut [u8], dont_wait: bool, mut adopted: Option<&mut Adopted>) -> Result<Record, c_int> {
        let unless = Unless::restartable();
        let mut guard = if dont_wait { self.held.try_lock().ok_or(EAGAIN)? } else { self.held.lock() };
        let held = &mut *guard;
        // Bytes a read of the stream left (a record end read as a
        // stream, then as records): theirs first, as one record.
        if held.has_bytes() {
            let record = Record::give(out, &held.room[held.taken..held.length]);
            held.taken = held.length;
            return Ok(record);
        }
        loop {
            if held.ended {
                return Ok(Record { length: 0, truncated: false });
            }
            if dont_wait && !matches!(taaj::poll(&[self.channel.0]), Ok(Some(_))) {
                return Err(EAGAIN);
            }
            let mut arrivals = Arrivals::new();
            let length = match crate::interrupt::receive(self.channel.0, &mut held.room, arrivals.room(), &unless) {
                Ok((length, count)) => {
                    arrivals.came(count);
                    length
                }
                Err(Error::Interrupted) => return Err(EINTR),
                Err(Error::TooManyHandles) => return Err(EMFILE),
                Err(_) => {
                    held.ended = true;
                    continue;
                }
            };
            let message = &held.room[..length];
            match message.first() {
                Some(&abi::stream::DATA) => return Ok(Record::give(out, &message[1..])),
                Some(&abi::stream::RIGHTS) => {
                    let rights = Rights::decode(message, arrivals.count()).ok_or(EBADMSG)?;
                    if let Some(adopted) = adopted.as_deref_mut() {
                        adopted.take(&rights, &mut arrivals);
                    }
                    return Ok(Record::give(out, rights.data()));
                }
                Some(&PAIR_SHUT) if length == 1 => held.ended = true,
                _ => {} // not part of the stream
            }
        }
    }

    /// Whether a read would not wait, found out without waiting:
    /// `(bytes, ended)`. None if another thread is reading now (and so
    /// holds the bytes): what it is waiting for, poll can wait for too,
    /// on the channel.
    ///
    /// Bytes waiting in the channel are left there (pipe-capacity-1): a
    /// receive into one byte takes only a message of one byte (a pair's
    /// PAIR_SHUT, an empty DATA) and is refused, BufferTooSmall, by one
    /// with bytes - which says there are some. Taken in here, they were
    /// this process's alone: a pipe several programs read (Pool's
    /// workers poll it, then read) lost to the one that polled whatever
    /// a message held, several writes once small writes join.
    pub(crate) fn ready(&self) -> Option<(bool, bool)> {
        let mut held = self.held.try_lock()?;
        loop {
            if held.has_bytes() {
                return Some((true, false));
            }
            if held.ended {
                return Some((false, true));
            }
            if !matches!(taaj::poll(&[self.channel.0]), Ok(Some(_))) {
                return Some((false, false));
            }
            // One byte: a message with bytes is refused, and stays.
            held.taken = 0;
            held.length = 0;
            match taaj::receive(self.channel.0, &mut held.room[..1], &mut []) {
                Err(Error::BufferTooSmall) => return Some((true, false)),
                received => {
                    // (No handles fit: one with any is BufferTooSmall,
                    // above, before the kernel looks for room for them.
                    // Were it EMFILE, a read would say so: readable.)
                    if self.take_in(&mut held, received).is_err() {
                        return Some((true, false));
                    }
                }
            }
        }
    }
}

/// The receive buffer for a read of `asked` bytes: the stream's tag and
/// that many bytes, at least one, at most a message's (pipe-capacity-1).
/// A pipe's channel is a stream channel: the kernel hands a reader the
/// first part of a longer message and keeps the rest for the next read
/// - by whichever program - as POSIX's pipe does. Read whole, a message
/// that held several writes (small writes join) was this process's
/// alone, and a pipe several programs read (multiprocessing's task
/// pipe) lost to one what the others were to read. Any other channel
/// (standard input from a program, a socketpair) refuses a buffer
/// smaller than its message, BufferTooSmall: the reader then takes it
/// whole into `Held`, as before.
fn asked_room(asked: usize) -> usize {
    asked.clamp(1, abi::stream::DATA_MAX) + 1
}

/// The end of a stream that is written: the channel, and O_NONBLOCK.
pub(crate) struct Writer {
    pub(crate) channel: Channel,
    /// O_NONBLOCK, for every descriptor of this end.
    pub(crate) nonblocking: AtomicBool,
}

impl Writer {
    pub(crate) fn new(channel: Handle) -> Writer {
        Writer { channel: Channel(channel), nonblocking: AtomicBool::new(false) }
    }
}

/// A pipe's read end, shared by its descriptors (and threads).
pub(crate) type ReadEnd = Arc<Reader>;
/// A pipe's write end, shared by its descriptors.
pub(crate) type WriteEnd = Arc<Writer>;

/// Writes `bytes` on a write end, as stream DATA messages: waiting for
/// room, or with O_NONBLOCK `write_now`. The reader gone: `broken_pipe`
/// - SIGPIPE, unless `after_some` (a later buffer of a writev after
/// bytes went: EPIPE alone, and writev says the count). The reader gone
/// part way through: `went`.
pub(crate) fn write(end: &WriteEnd, bytes: &[u8], after_some: bool) -> isize {
    if end.nonblocking.load(Ordering::Relaxed) {
        return write_now(end, bytes, after_some);
    }
    match crate::interrupt::write_stream(end.channel.0, bytes, &Unless::restartable()) {
        Ok(()) => bytes.len() as isize,
        Err((went, error)) => went_or(went, error, after_some),
    }
}

/// A blocking write to a stream that ended early, after `went` bytes:
/// those bytes' count, if any went - as Linux's write of a pipe whose
/// reader goes part way says (k264-3; it said EPIPE, as if nothing had
/// gone) - and the next write meets the closed reader whole, SIGPIPE and
/// all, as a later buffer of a writev and a non-blocking write already
/// did (k264-1's review, `write_now`). (Linux raises SIGPIPE with the
/// count too; here it comes with the next write, which a program that
/// writes on after a short count makes at once.) None went: the reader
/// gone, `broken_pipe`; a handler without SA_RESTART run while it waited
/// for room, EINTR (eintr-1; with bytes gone, their count).
pub(crate) fn went_or(went: usize, error: Error, after_some: bool) -> isize {
    match error {
        _ if went > 0 => went as isize,
        Error::Interrupted => fail(EINTR),
        Error::PeerClosed => broken_pipe(!after_some),
        // A write that must go whole on a short stack, and no memory for
        // its message (interrupt::with_message): nothing went.
        Error::OutOfMemory => fail(ENOMEM),
        _ => fail(EIO),
    }
}

/// A write that never waits: a message of up to DATA_MAX bytes at a
/// time while the queue has room. EAGAIN if not even the first found
/// room - so DATA_MAX bytes or fewer go all or none (POSIX's PIPE_BUF
/// rule) - else how many bytes went; a peer gone, a broken pipe as for
/// any write (SIGPIPE too, as Linux's non-blocking write), unless some
/// went first: then the count, and the next write meets it.
fn write_now(end: &WriteEnd, bytes: &[u8], after_some: bool) -> isize {
    let (written, stopped) = crate::interrupt::send_now(end.channel.0, bytes);
    let code = match stopped {
        None => return written as isize,
        // No room in the queue, or no memory for a message that must go
        // whole (interrupt::with_message): try again.
        Some(Error::QueueFull | Error::OutOfMemory) => EAGAIN,
        Some(Error::PeerClosed) if written == 0 => return broken_pipe(!after_some),
        Some(Error::PeerClosed) => EPIPE,
        Some(_) => EIO,
    };
    if written > 0 { written as isize } else { fail(code) }
}

/// Whether a write on `end` would not wait now: room in the queue, or a
/// peer gone (which the write then says). Without waiting (poll).
pub(crate) fn writable_now(end: &WriteEnd) -> bool {
    matches!(taaj::object_wait_for(&[[end.channel.0, abi::wait::WRITABLE]], Some(0)), Ok(Some(_)))
}

/// `pipe(fds)`: a new pipe; `fds[0]` reads what `fds[1]` writes. The
/// two lowest free descriptors.
///
/// # Safety
/// `fds` must be valid for writing two ints.
#[no_mangle]
pub unsafe extern "C" fn pipe(fds: *mut c_int) -> c_int {
    if fds.is_null() {
        return fail(EFAULT);
    }
    // A stream channel (pipe-capacity-1): 64 KiB of data, as Linux's
    // pipe holds, however small the writes - each its own message, 32
    // writes of a byte filled a pipe (test_io's test_reentrant_write_*).
    let Ok((read_end, write_end)) = taaj::channel_create_stream() else { return fail(ENFILE) };
    let ends = with(|state| {
        let Some(read) = state.free_slot() else {
            let _ = taaj::close(read_end);
            return None;
        };
        state.table[read] = Some(Open::PipeRead(Arc::new(Reader::new(read_end))));
        let Some(write) = state.free_slot() else {
            state.table[read] = None; // closes read_end
            return None;
        };
        state.table[write] = Some(Open::PipeWrite(Arc::new(Writer::new(write_end))));
        Some((read, write))
    });
    match ends {
        Some((read, write)) => {
            // SAFETY: the caller's promise.
            unsafe {
                *fds = read as c_int;
                *fds.add(1) = write as c_int;
            }
            0
        }
        None => {
            let _ = taaj::close(write_end);
            fail(EMFILE)
        }
    }
}

/// `pipe2(fds, flags)`: as pipe; with O_CLOEXEC both ends are kept from
/// the programs this one starts (spawn.rs); with O_NONBLOCK neither end
/// waits (above). Any other flag: EINVAL, and no pipe.
///
/// # Safety
/// As pipe.
#[no_mangle]
pub unsafe extern "C" fn pipe2(fds: *mut c_int, flags: c_int) -> c_int {
    if flags & !(O_CLOEXEC | O_NONBLOCK) != 0 {
        return fail(EINVAL);
    }
    // SAFETY: the caller's promise.
    let made = unsafe { pipe(fds) };
    if made == 0 && flags != 0 {
        // SAFETY: pipe wrote both.
        let (read, write) = unsafe { (*fds, *fds.add(1)) };
        with(|state| {
            if flags & O_CLOEXEC != 0 {
                state.set_cloexec(read as usize, true);
                state.set_cloexec(write as usize, true);
            }
            if flags & O_NONBLOCK != 0 {
                if let Some(Some(Open::PipeRead(end))) = state.table.get(read as usize) {
                    end.nonblocking.store(true, Ordering::Relaxed);
                }
                if let Some(Some(Open::PipeWrite(end))) = state.table.get(write as usize) {
                    end.nonblocking.store(true, Ordering::Relaxed);
                }
            }
        });
    }
    made
}

/// open's O_CLOEXEC (fcntl.h).
pub(crate) const O_CLOEXEC: c_int = 0o2000000;
/// O_NONBLOCK (fcntl.h).
pub(crate) const O_NONBLOCK: c_int = 0o4000;

/// A pipe for this library's own use (the shell's, system's, popen's):
/// both ends close-on-exec, so that a program started while it is open
/// does not get them - and, holding a write end, keep a reader from ever
/// seeing the end. The ends it does mean a program to have it gets by
/// dup2, which clears the mark.
pub(crate) fn private_pipe(fds: &mut [c_int; 2]) -> c_int {
    // SAFETY: room for two.
    unsafe { pipe2(fds.as_mut_ptr(), O_CLOEXEC) }
}
