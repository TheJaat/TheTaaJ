//! poll and select: waiting for any of several descriptors at once -
//! until one can be read without waiting, or written.
//!
//! What "ready" means for each kind of descriptor (descriptors.rs):
//!
//! ```text
//!  standard input, a pipe's read end   bytes held or a message come in
//!                                      (POLLIN), or the end (POLLHUP)
//!  a pipe's write end                  POLLOUT; POLLERR once the reader
//!                                      has closed (a write would EPIPE)
//!  standard output and error, a file   always ready, both ways: a file's
//!                                      read and write go to the file
//!                                      service and come back
//!  a socket (K49)                      POLLIN: bytes held or come, the
//!                                      end, a connection to accept, a
//!                                      datagram; POLLOUT: room on its
//!                                      channel (K64), or in its ring
//!                                      (K210) - sockets.rs `ready`
//! ```
//!
//! The kernel knows none of this: it knows channels. So poll asks each
//! descriptor whether it is ready, taking in any message already waiting
//! (pipes.rs, taaj::Input), and if none is, it waits on the channels of
//! those that may become so - OBJECT_WAIT, woken by a message or a closed
//! peer - and asks again. A wake is only a hint: a message that is not
//! part of the stream wakes poll without making anything readable, and
//! poll waits again until the deadline.

use core::ffi::{c_int, c_long, c_short, c_ulong};

use crate::descriptors::{fail, input_ready, open_at, Open};
use crate::errno::{EFAULT, EINTR, EINVAL};

pub const POLLIN: c_short = 0x001;
pub const POLLPRI: c_short = 0x002;
pub const POLLOUT: c_short = 0x004;
pub const POLLERR: c_short = 0x008;
pub const POLLHUP: c_short = 0x010;
pub const POLLNVAL: c_short = 0x020;
pub const POLLRDNORM: c_short = 0x040;
pub const POLLWRNORM: c_short = 0x100;

/// poll.h's struct pollfd.
#[repr(C)]
pub struct PollFd {
    pub fd: c_int,
    pub events: c_short,
    pub revents: c_short,
}

/// What one descriptor is now: its revents (before masking with what
/// was asked), and a channel whose message or closing might change that.
/// `unknown` when another thread holds it mid-read: nothing to wait on,
/// so look again soon.
struct Now {
    revents: c_short,
    /// A channel, and what of it to wait for (abi::wait: READY, or
    /// WRITABLE for a socket waiting for room).
    wait_on: Option<[taaj::Handle; 2]>,
    unknown: bool,
}

const READ: c_short = POLLIN | POLLRDNORM;
const WRITE: c_short = POLLOUT | POLLWRNORM;

fn now(fd: c_int) -> Now {
    let readable = |(bytes, ended): (bool, bool)| {
        (if bytes { READ } else { 0 }) | (if ended { POLLHUP } else { 0 })
    };
    match open_at(fd) {
        None => Now { revents: POLLNVAL, wait_on: None, unknown: false },
        Some(Open::Input) => match input_ready() {
            Some((state, handle)) => Now { revents: readable(state), wait_on: handle.map(|h| [h, abi::wait::READY]), unknown: false },
            None => Now { revents: 0, wait_on: None, unknown: true },
        },
        // The keyboard's state, and the screen always writable.
        Some(Open::Terminal) => match input_ready() {
            Some((state, handle)) => Now { revents: readable(state) | WRITE, wait_on: handle.map(|h| [h, abi::wait::READY]), unknown: false },
            None => Now { revents: WRITE, wait_on: None, unknown: true },
        },
        Some(Open::PipeRead(end)) => match end.ready() {
            Some(state) => Now { revents: readable(state), wait_on: Some([end.channel.0, abi::wait::READY]), unknown: false },
            // Being read: its channel still says when something comes.
            None => Now { revents: 0, wait_on: Some([end.channel.0, abi::wait::READY]), unknown: true },
        },
        Some(Open::PipeWrite(end)) => {
            // Nothing is sent back on a pipe: a write end that is
            // "ready" to receive has a closed peer. Otherwise writable
            // while its queue has room for a message (DATA_MAX bytes,
            // PIPE_BUF's and more) - else waited for (pipe-nonblock-1:
            // it said writable always, and a loop of O_NONBLOCK writes
            // would spin on EAGAIN).
            let channel = end.channel.0;
            if matches!(taaj::poll(&[channel]), Ok(Some(_))) {
                Now { revents: POLLERR, wait_on: None, unknown: false }
            } else if crate::pipes::writable_now(&end) {
                Now { revents: WRITE, wait_on: None, unknown: false }
            } else {
                Now { revents: 0, wait_on: Some([channel, abi::wait::WRITABLE]), unknown: false }
            }
        }
        Some(Open::Output | Open::Error) => Now { revents: WRITE, wait_on: None, unknown: false },
        // A file, or a shared memory object (J59): always ready, as a
        // regular file is on Unix.
        Some(Open::File(_) | Open::Shm(_)) => Now { revents: READ | WRITE, wait_on: None, unknown: false },
        // A window's channel (taaj_window_fd): a message waiting, or the
        // display gone (the window's next event says EPIPE), is POLLIN;
        // a handle the kernel no longer knows, POLLHUP.
        Some(Open::Watch(handle)) => match taaj::poll(&[handle]) {
            Ok(Some(_)) => Now { revents: READ, wait_on: None, unknown: false },
            Ok(None) => Now { revents: 0, wait_on: Some([handle, abi::wait::READY]), unknown: false },
            Err(_) => Now { revents: POLLHUP, wait_on: None, unknown: false },
        },
        // K49: what the socket says. Another thread in it (accept, a
        // read): looked at again soon.
        Some(Open::Socket(socket)) => match socket.try_lock() {
            Some(mut socket) => {
                let ready = socket.ready();
                let revents = (if ready.readable { READ } else { 0 }) | (if ready.writable { WRITE } else { 0 }) | (if ready.hung_up { POLLHUP } else { 0 });
                Now { revents, wait_on: ready.wait_on, unknown: ready.look_again }
            }
            None => Now { revents: 0, wait_on: None, unknown: true },
        },
    }
}

/// Fills each revents; how many are non-zero. The channels worth waiting
/// on go to `wait_on` (at most WAIT_HANDLES_MAX), and whether any
/// descriptor could not be looked at.
fn scan(fds: &mut [PollFd], wait_on: &mut alloc::vec::Vec<[taaj::Handle; 2]>) -> (c_int, bool) {
    let mut ready = 0;
    let mut unknown = false;
    wait_on.clear();
    for entry in fds.iter_mut() {
        entry.revents = 0;
        if entry.fd < 0 {
            continue; // POSIX: ignored, revents 0
        }
        let state = now(entry.fd);
        // POLLERR, POLLHUP and POLLNVAL are reported whether asked for
        // or not.
        entry.revents = state.revents & (entry.events | POLLERR | POLLHUP | POLLNVAL);
        if entry.revents != 0 {
            ready += 1;
        } else {
            unknown |= state.unknown;
            if let Some(handle) = state.wait_on {
                if !wait_on.contains(&handle) && wait_on.len() < abi::WAIT_HANDLES_MAX as usize {
                    wait_on.push(handle);
                }
            }
        }
    }
    (ready, unknown)
}

/// When `milliseconds` from now is, on the CPU's counter (nanoseconds
/// since boot); None for no timeout (negative).
fn deadline(milliseconds: i64) -> Option<u64> {
    u64::try_from(milliseconds).ok().map(|ms| taaj::monotonic_ns().saturating_add(ms.saturating_mul(1_000_000)))
}

/// A tick, in nanoseconds.
const TICK_NS: u64 = 1_000_000_000 / abi::TICKS_PER_SECOND;

/// The wait both poll and select make: until something in `fds` is
/// ready (its count), the deadline (0), or a signal's handler run on
/// this thread (-1, EINTR).
///
/// The timeout is measured on the clock, in nanoseconds, and waited for
/// to the nanosecond (K191): a 2 ms timeout is 2 ms, not the next tick's
/// 10. Waking before the end only means looking again.
///
/// Every wait is OBJECT_WAIT_UNLESS on the thread's count of handlers
/// run (`unless`, ppoll-1, on MaK-WSL's wait-unless-1), so:
/// - a handler run on this thread at any moment of the call - before a
///   wait, between two, or during one - ends it with EINTR, never waited
///   through. Before, one run after poll looked and before its wait
///   began was missed, and the wait went on to its deadline or for ever;
///   for ppoll and pselect that is POSIX's promise broken, the signal
///   their mask let in lost to them.
/// - a wait broken off by a signal that ran no handler here - one the
///   kernel woke every thread for, that another thread takes or this
///   one keeps pending (signal.c: the kernel keeps no mask) - is not
///   EINTR: the wait goes on, as a lock's does (locks-2). Before, any
///   signal to a program with threads could end a thread's poll with
///   EINTR and nothing handled.
fn wait(fds: &mut [PollFd], end: Option<u64>, unless: Unless) -> c_int {
    let mut wait_on = alloc::vec::Vec::new();
    loop {
        let (ready, unknown) = scan(fds, &mut wait_on);
        if ready > 0 {
            return ready;
        }
        if end.is_some_and(|end| taaj::monotonic_ns() >= end) {
            return 0;
        }
        // A descriptor another thread is reading is looked at again
        // a tick later.
        let mut until = end;
        if unknown {
            let tick = taaj::monotonic_ns() + TICK_NS;
            until = Some(until.map_or(tick, |until| until.min(tick)));
        }
        // No entries is a wait for the time or a signal alone.
        match taaj::object_wait_unless_ns(&wait_on, until, unless.word, unless.before) {
            Ok(_) => {}
            // A handler ran before this wait began.
            Err(taaj::Error::Changed) => return fail(EINTR),
            Err(taaj::Error::Interrupted) if unless.handler_ran() => return fail(EINTR),
            // Interrupted with no handler run here: waited on. A handle
            // that went away meanwhile: the next scan says so.
            Err(_) => {}
        }
    }
}

extern "C" {
    /// signal.c: where the calling thread's count of handlers run is.
    fn __taaj_handled_word() -> *const u32;
}

/// The calling thread's count of handlers run (signal.c's `handled`),
/// and what it held as the call began - for ppoll and pselect, before
/// their mask was set.
#[derive(Clone, Copy)]
struct Unless {
    word: *const u32,
    before: u32,
}

impl Unless {
    /// The count as it is now: poll's and select's.
    fn now() -> Unless {
        // SAFETY: signal.c's own word for this thread, which lasts as
        // long as the thread.
        let word = unsafe { __taaj_handled_word() };
        Unless { word, before: Self::load(word) }
    }

    fn handler_ran(self) -> bool {
        Self::load(self.word) != self.before
    }

    fn load(word: *const u32) -> u32 {
        // SAFETY: a 4-aligned u32 of this thread's, changed only with
        // atomic operations (signal.c), and only by this thread.
        unsafe { core::sync::atomic::AtomicU32::from_ptr(word.cast_mut()) }.load(core::sync::atomic::Ordering::SeqCst)
    }
}

/// `poll(fds, count, timeout)`: waits until one of the `count`
/// descriptors in `fds` is ready for what its `events` ask (each
/// `revents` says what it is ready for), for at most `timeout`
/// milliseconds - none if it is negative, a look without waiting if 0.
/// How many are ready; 0 on the timeout; -1 with EINTR if a signal's
/// handler ran, EINVAL for more than 1024 entries.
///
/// # Safety
/// `fds` must point to `count` pollfds.
#[no_mangle]
pub unsafe extern "C" fn poll(fds: *mut PollFd, count: c_ulong, timeout: c_int) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { poll_unless(fds, count, timeout, Unless::now()) }
}

/// `poll`, for ppoll (signal.c), its mask already set: `before` is the
/// thread's count of handlers run (at `word`) before it was - a handler
/// run since, as the mask let a signal in, is EINTR.
///
/// # Safety
/// As poll's; `word` points to the calling thread's count, 4-aligned,
/// for as long as the call lasts.
#[no_mangle]
pub unsafe extern "C" fn __taaj_poll_unless(fds: *mut PollFd, count: c_ulong, timeout: c_int, word: *const u32, before: u32) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { poll_unless(fds, count, timeout, Unless { word, before }) }
}

/// # Safety
/// As poll's.
unsafe fn poll_unless(fds: *mut PollFd, count: c_ulong, timeout: c_int, unless: Unless) -> c_int {
    if count > 1024 {
        return fail(EINVAL);
    }
    if fds.is_null() && count != 0 {
        return fail(EFAULT);
    }
    let fds = if count == 0 {
        &mut [][..]
    } else {
        // SAFETY: the caller's promise.
        unsafe { core::slice::from_raw_parts_mut(fds, count as usize) }
    };
    wait(fds, deadline(i64::from(timeout)), unless)
}

/// sys/select.h's fd_set: a bit for each of FD_SETSIZE descriptors, as
/// Linux lays it out.
pub const FD_SETSIZE: usize = 1024;
const BITS: usize = c_ulong::BITS as usize;

#[repr(C)]
pub struct FdSet {
    bits: [c_ulong; FD_SETSIZE / BITS],
}

impl FdSet {
    fn has(&self, fd: usize) -> bool {
        self.bits[fd / BITS] & (1 << (fd % BITS)) != 0
    }

    fn put(&mut self, fd: usize) {
        self.bits[fd / BITS] |= 1 << (fd % BITS);
    }
}

/// sys/time.h's `struct timeval`: a time_t (64 bits everywhere) and a
/// long.
#[repr(C)]
pub struct TimeVal {
    tv_sec: crate::system::TimeT,
    tv_usec: c_long,
}

/// `select(count, read, write, except, timeout)`: poll in the older
/// shape. The descriptors below `count` set in `read` are waited for
/// to be readable, those in `write` writable; on return each set has
/// only the ready ones left. `except` (out-of-band data) is never ready
/// here: it is emptied. `timeout` null waits for ever. How many bits
/// are set in all; 0 on the timeout; -1 with EBADF for a descriptor not
/// open, EINTR, or EINVAL for a count outside 0..=FD_SETSIZE.
///
/// # Safety
/// Each set null or valid; `timeout` null or valid.
#[no_mangle]
pub unsafe extern "C" fn select(
    count: c_int,
    read: *mut FdSet,
    write: *mut FdSet,
    except: *mut FdSet,
    timeout: *mut TimeVal,
) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { select_unless(count, read, write, except, timeout, Unless::now()) }
}

/// `select`, for pselect (signal.c), its mask already set: `word` and
/// `before` as `__taaj_poll_unless`'s.
///
/// # Safety
/// As select's; `word` as `__taaj_poll_unless`'s.
#[no_mangle]
pub unsafe extern "C" fn __taaj_select_unless(
    count: c_int,
    read: *mut FdSet,
    write: *mut FdSet,
    except: *mut FdSet,
    timeout: *mut TimeVal,
    word: *const u32,
    before: u32,
) -> c_int {
    // SAFETY: the caller's promise, passed on.
    unsafe { select_unless(count, read, write, except, timeout, Unless { word, before }) }
}

/// # Safety
/// As select's.
unsafe fn select_unless(
    count: c_int,
    read: *mut FdSet,
    write: *mut FdSet,
    except: *mut FdSet,
    timeout: *mut TimeVal,
    unless: Unless,
) -> c_int {
    let Ok(count) = usize::try_from(count) else { return fail(EINVAL) };
    if count > FD_SETSIZE {
        return fail(EINVAL);
    }
    // SAFETY: the caller's promise, for all four.
    let (mut read, mut write, except, timeout) =
        unsafe { (read.as_mut(), write.as_mut(), except.as_mut(), timeout.as_ref()) };
    let milliseconds = match timeout {
        None => -1,
        Some(t) if t.tv_sec < 0 || !(0..1_000_000).contains(&t.tv_usec) => return fail(EINVAL),
        Some(t) => t.tv_sec.saturating_mul(1000).saturating_add(i64::from((t.tv_usec + 999) / 1000)),
    };
    let mut fds = alloc::vec::Vec::new();
    for fd in 0..count {
        let mut events = 0;
        if read.as_ref().is_some_and(|set| set.has(fd)) {
            events |= POLLIN;
        }
        if write.as_ref().is_some_and(|set| set.has(fd)) {
            events |= POLLOUT;
        }
        if events != 0 {
            fds.push(PollFd { fd: fd as c_int, events, revents: 0 });
        }
    }
    // A descriptor not open is an error to select, not an answer.
    if fds.iter().any(|entry| open_at(entry.fd).is_none()) {
        return fail(crate::errno::EBADF);
    }
    let ready = wait(&mut fds, deadline(milliseconds), unless);
    if ready < 0 {
        return ready;
    }
    if let Some(set) = except {
        set.bits = [0; FD_SETSIZE / BITS];
    }
    for set in [read.as_deref_mut(), write.as_deref_mut()].into_iter().flatten() {
        set.bits = [0; FD_SETSIZE / BITS];
    }
    let mut bits = 0;
    for entry in &fds {
        let fd = entry.fd as usize;
        // A hang-up or an error counts as readable (a read says what
        // happened) and as writable (a write does).
        let readable = entry.revents & (POLLIN | POLLHUP | POLLERR) != 0 && entry.events & POLLIN != 0;
        let writable = entry.revents & (POLLOUT | POLLERR) != 0 && entry.events & POLLOUT != 0;
        if readable {
            if let Some(set) = read.as_deref_mut() {
                set.put(fd);
                bits += 1;
            }
        }
        if writable {
            if let Some(set) = write.as_deref_mut() {
                set.put(fd);
                bits += 1;
            }
        }
    }
    bits
}
