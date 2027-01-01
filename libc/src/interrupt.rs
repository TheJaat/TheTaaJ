//! EINTR (eintr-1): what a call that waits does when a signal's handler
//! runs on its thread meanwhile - POSIX's rule, per handler.
//!
//! The kernel ends a thread's wait (Interrupted) whenever a signal the
//! program catches comes, so that the thread goes back to user mode and
//! signal.c runs the handler there, before the call returns to libc. A
//! signal blocked on this thread wakes the wait too, but signal.c only
//! keeps it pending, and one another thread takes ran no handler here.
//! So what the call does next is decided by what signal.c counts per
//! thread: every handler run (`handled`), and those whose sigaction
//! lacked SA_RESTART (`restartless`):
//!
//! - `Rule::Restartable`: read and write of a pipe, a socket or the
//!   keyboard, waitpid, accept, recv, sem_wait, flock and F_SETLKW -
//!   EINTR if a handler without SA_RESTART ran (a read or write that
//!   moved bytes says how many instead); otherwise the wait goes on.
//! - `Rule::Always`: poll, select, nanosleep, sem_timedwait,
//!   sigtimedwait, pause, sigsuspend - EINTR after any handler.
//!
//! A signal ignored, or one whose default is to do nothing (SIGCHLD,
//! SIGWINCH, SIGURG, SIGCONT), runs no handler: it never interrupts.
//!
//! Each wait is OBJECT_WAIT_UNLESS on the rule's count, so a handler
//! that ran after the call looked and before its wait began ends it at
//! once (Changed) rather than being waited through.
//!
//! The deciding is here with no system calls, so that `make libc-test`
//! tests it on the host (this file alone); the waits are below it.

/// Which of POSIX's two rules a call that waits follows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rule {
    /// EINTR only after a handler installed without SA_RESTART.
    Restartable,
    /// EINTR after any handler, whatever SA_RESTART says.
    Always,
}

/// A thread's counts of handlers run (signal.c): all of them, and those
/// installed without SA_RESTART.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Counts {
    pub all: u32,
    pub restartless: u32,
}

/// Whether a call that waits under `rule`, its thread's counts `before`
/// as it began and `now`, ends with EINTR. (The counts wrap: a change is
/// any difference.)
pub fn interrupted(rule: Rule, before: Counts, now: Counts) -> bool {
    match rule {
        Rule::Restartable => now.restartless != before.restartless,
        Rule::Always => now.all != before.all,
    }
}

/// What a read or a write cut short by a signal says: how many bytes it
/// had moved, if any (POSIX: a partial count, not EINTR); else EINTR's
/// -1 (None).
pub fn cut_short(moved: usize) -> Option<usize> {
    (moved > 0).then_some(moved)
}

/// Where a write builds the messages it sends (signal-safe-1): each is
/// the stream's tag and up to the message's room of data, and the room
/// must be somewhere.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Room {
    /// A whole message's room on the stack - as it always was - when the
    /// stack has it to spare.
    Stack,
    /// SMALL_MESSAGE bytes on the stack, the write sent in pieces that
    /// size: when it fits in one, or is longer than any one message (and
    /// so never whole anyway - POSIX's PIPE_BUF rule is for writes of
    /// one message or less).
    Small,
    /// One message of just the write's size, from the heap: a write of
    /// more than a small message and at most one whole one (PIPE_BUF,
    /// fpathconf's _PC_PIPE_BUF = DATA_MAX), on a stack too short for
    /// it, so that it still goes whole - all of it or none. Never a
    /// handler waiting for its own thread's heap lock: no handler runs
    /// while the heap's lock is held (threads::hold_handlers_in_heap).
    Heap,
}

/// A small message: the tag and 511 bytes - room on a 4 KiB signal
/// stack (MINSIGSTKSZ) beside the handler and the calls below it.
pub const SMALL_MESSAGE: usize = 512;

/// Stack kept free below a whole message on the stack, for the calls the
/// write makes there (the send, the wait for room).
pub const STACK_SPARE: usize = 8 << 10;

/// Where a write of `bytes` builds its messages of at most `message`
/// bytes (MESSAGE_MAX), `stack_room` bytes of stack left below the
/// caller (threads::stack_room). A handler on a signal stack of
/// MINSIGSTKSZ (4 KiB) ran past its end with a 16 KiB message there, and
/// a thread of PTHREAD_STACK_MIN (16 KiB) would have too.
pub fn message_room(stack_room: usize, bytes: usize, message: usize) -> Room {
    if stack_room >= message.saturating_add(STACK_SPARE) {
        Room::Stack
    } else if bytes < SMALL_MESSAGE || bytes >= message {
        Room::Small
    } else {
        Room::Heap
    }
}

#[cfg(not(test))]
pub(crate) use waits::*;

#[cfg(not(test))]
mod waits {
    use super::{interrupted, Counts, Rule};
    use core::sync::atomic::{AtomicU32, Ordering};
    use taaj::{Error, Handle};

    extern "C" {
        /// signal.c: where the calling thread's counts are.
        fn __taaj_handled_word() -> *const u32;
        fn __taaj_restartless_word() -> *const u32;
    }

    fn load(word: *const u32) -> u32 {
        // SAFETY: a 4-aligned u32 of this thread's slot in signal.c,
        // which lasts as long as the thread, changed only atomically.
        unsafe { AtomicU32::from_ptr(word.cast_mut()) }.load(Ordering::SeqCst)
    }

    /// The calling thread's counts as a call that waits began, and the
    /// rule it follows.
    #[derive(Clone, Copy)]
    pub(crate) struct Unless {
        rule: Rule,
        all: *const u32,
        restartless: *const u32,
        before: Counts,
    }

    impl Unless {
        pub(crate) fn now(rule: Rule) -> Unless {
            // SAFETY: signal.c's, taking nothing.
            let (all, restartless) = unsafe { (__taaj_handled_word(), __taaj_restartless_word()) };
            Unless { rule, all, restartless, before: Counts { all: load(all), restartless: load(restartless) } }
        }

        /// For the calls that may restart.
        pub(crate) fn restartable() -> Unless {
            Unless::now(Rule::Restartable)
        }

        /// Whether a handler has run since that ends the call (EINTR).
        pub(crate) fn ran(&self) -> bool {
            interrupted(self.rule, self.before, Counts { all: load(self.all), restartless: load(self.restartless) })
        }

        /// The count the kernel compares as a wait begins: the rule's.
        fn word(&self) -> (*const u32, u32) {
            match self.rule {
                Rule::Restartable => (self.restartless, self.before.restartless),
                Rule::Always => (self.all, self.before.all),
            }
        }

        /// Waits until one of `entries` (a handle and what to wait for,
        /// abi::wait) is ready - Ok(Some(index)) - or the monotonic clock
        /// reaches `deadline` (Ok(None); None waits for ever), or a
        /// handler has run that ends the call: Err(Interrupted) - unless
        /// one of `entries` is ready by then, as Linux's calls look
        /// before they give up (a child's end and its SIGCHLD come
        /// together: waitpid says the child). A wait a signal broke off
        /// with no such handler is made again. Any other error is the
        /// kernel's (a handle gone): the caller looks.
        pub(crate) fn wait(&self, entries: &[[Handle; 2]], deadline: Option<u64>) -> Result<Option<usize>, Error> {
            let (word, expected) = self.word();
            loop {
                let ended = match taaj::object_wait_unless_ns(entries, deadline, word, expected) {
                    Ok(found) => return Ok(found),
                    Err(Error::Changed) => true,
                    Err(Error::Interrupted) => self.ran(),
                    Err(error) => return Err(error),
                };
                if ended {
                    if !entries.is_empty() {
                        if let Ok(Some(index)) = taaj::object_wait_for(entries, Some(0)) {
                            return Ok(Some(index));
                        }
                    }
                    return Err(Error::Interrupted);
                }
            }
        }

        /// `wait` for one channel to have a message (or its end).
        pub(crate) fn wait_ready(&self, channel: Handle) -> Result<(), Error> {
            self.wait(&[[channel, abi::wait::READY]], None).map(|_| ())
        }
    }

    /// A message from `channel`, waiting for one in the receive itself
    /// (k264-6) - Ok((bytes, handles)) as taaj::receive - or, after a
    /// handler that ends the call (`unless`), Err(Interrupted): one run
    /// before the receive began, with nothing there to take; or one
    /// that broke the receive off. A receive broken off by any other
    /// wake-up is made again. Not `wait_ready` and then a receive: a
    /// pipe read by several programs in turn (multiprocessing.Pool's
    /// task pipe, its workers taking a lock first) lost its messages
    /// to that - Pool.map hung after its first task. Any other error is
    /// the kernel's (the peer gone: PeerClosed; no room in this
    /// program's handle table for the message's handles, TooManyHandles,
    /// the message left where it was). `handles`: room for the handles
    /// a message brings (webkit-1: every receive on a pipe or a pair
    /// has room for a message's most, and closes what it does not use).
    pub(crate) fn receive(channel: Handle, buffer: &mut [u8], handles: &mut [Handle], unless: &Unless) -> Result<(usize, usize), Error> {
        loop {
            if unless.ran() && !matches!(taaj::poll(&[channel]), Ok(Some(_))) {
                return Err(Error::Interrupted);
            }
            let packed = abi::decode(taaj::syscall5(
                abi::call::CHANNEL_RECEIVE,
                channel,
                buffer.as_mut_ptr() as u64,
                buffer.len() as u64,
                handles.as_mut_ptr() as u64,
                handles.len() as u64,
            ));
            match packed {
                Err(Error::Interrupted) => {}
                Err(error) => return Err(error),
                Ok(packed) => return Ok(((packed & 0xFFFF_FFFF) as usize, (packed >> 32) as usize)),
            }
        }
    }

    /// Stream DATA messages of `bytes` on `channel` (a pipe's write end,
    /// standard output), waiting for room as taaj::write_to_stream_counted
    /// does - but a handler that ends the call (`unless`) ends the wait:
    /// Err((went, Interrupted)), `went` the bytes already sent. Other
    /// errors as write_to_stream_counted's, with the count.
    ///
    /// The message is built on the stack, never in the heap (cmake-hang-1):
    /// write() is async-signal-safe, and a handler's write lands wherever
    /// its thread was - inside malloc or free too, with the heap's lock
    /// held (a free of 64 KiB or more gives pages back to the kernel under
    /// it: a system call, at whose return a signal is delivered). A
    /// buffer allocated here then waited for that lock, which its own
    /// thread held, for ever: libuv's SIGCHLD handler unlocks its lock
    /// pipe with a write (a blocking pipe), and cmake hung so after a
    /// ninja ended - its one thread in FUTEX_WAIT on the heap's lock,
    /// every CPU idle (stack-night-1 and -2; `wakestress busy`,
    /// wake-test.sh, hung at its first child before this). As
    /// `pipes::write_now` and the reads, which never allocated.
    ///
    /// Where on the stack depends on how much is left (signal-safe-1,
    /// `message_room`): a whole message's room, or on a short stack - a
    /// handler's on a 4 KiB signal stack - a small one, or one message
    /// from the heap for a write that must go whole (PIPE_BUF).
    pub(crate) fn write_stream(channel: Handle, bytes: &[u8], unless: &Unless) -> Result<(), (usize, Error)> {
        with_message(bytes.len(), |message| {
            message[0] = abi::stream::DATA;
            let mut went = 0;
            for chunk in bytes.chunks(message.len() - 1) {
                message[1..=chunk.len()].copy_from_slice(chunk);
                loop {
                    match taaj::send(channel, &message[..=chunk.len()], &[]) {
                        Ok(()) => break,
                        Err(Error::QueueFull) => match unless.wait(&[[channel, abi::wait::WRITABLE]], None) {
                            Ok(_) => {}
                            // The channel's end gone: the next send says so.
                            Err(error) if error != Error::Interrupted => {}
                            Err(error) => return Err((went, error)),
                        },
                        Err(error) => return Err((went, error)),
                    }
                }
                went += chunk.len();
            }
            Ok(())
        })
        // No memory for a write that must go whole: nothing went.
        .unwrap_or(Err((0, Error::OutOfMemory)))
    }

    /// Stream DATA messages of `bytes` on `channel` while it has room,
    /// never waiting (a pipe's write end with O_NONBLOCK, a socketpair's
    /// MSG_DONTWAIT): (the bytes sent, the error that stopped it - None
    /// when all went). A message is all or none, so a write of DATA_MAX
    /// bytes or fewer goes whole or not at all (POSIX's PIPE_BUF rule):
    /// `with_message` keeps it one message even on a short stack.
    pub(crate) fn send_now(channel: Handle, bytes: &[u8]) -> (usize, Option<Error>) {
        with_message(bytes.len(), |message| {
            message[0] = abi::stream::DATA;
            let mut written = 0;
            for chunk in bytes.chunks(message.len() - 1) {
                message[1..=chunk.len()].copy_from_slice(chunk);
                if let Err(error) = taaj::send(channel, &message[..=chunk.len()], &[]) {
                    return (written, Some(error));
                }
                written += chunk.len();
            }
            (written, None)
        })
        .unwrap_or((0, Some(Error::OutOfMemory)))
    }

    /// Runs `f` on a message's room for a write of `bytes`: where
    /// `message_room` says (signal-safe-1). The room is at least the tag
    /// and one byte; a whole message (MESSAGE_MAX), a small one
    /// (SMALL_MESSAGE), or the tag and `bytes` exactly (from the heap).
    /// None if the heap has none: the write must go whole and cannot, so
    /// nothing goes (the caller says OutOfMemory) - cut into small pieces
    /// it would break the all-or-none promise of a write of PIPE_BUF
    /// bytes or fewer.
    pub(crate) fn with_message<R>(bytes: usize, f: impl FnOnce(&mut [u8]) -> R) -> Option<R> {
        const WHOLE: usize = abi::MESSAGE_MAX as usize;
        match super::message_room(crate::threads::stack_room(), bytes, WHOLE) {
            super::Room::Stack => Some(on_stack::<WHOLE, R>(f)),
            super::Room::Small => Some(on_stack::<{ super::SMALL_MESSAGE }, R>(f)),
            super::Room::Heap => {
                let mut room = alloc::vec::Vec::new();
                room.try_reserve_exact(bytes + 1).ok()?;
                room.resize(bytes + 1, 0);
                Some(f(&mut room))
            }
        }
    }

    /// `f` on N bytes of this frame: never inlined, so that a caller
    /// that takes the small room never has a whole message's frame.
    #[inline(never)]
    fn on_stack<const N: usize, R>(f: impl FnOnce(&mut [u8]) -> R) -> R {
        let mut room = [0u8; N];
        f(&mut room)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: Counts = Counts { all: 7, restartless: 3 };

    #[test]
    fn a_handler_with_sa_restart_ends_only_what_always_ends() {
        let now = Counts { all: 8, restartless: 3 };
        assert!(!interrupted(Rule::Restartable, START, now));
        assert!(interrupted(Rule::Always, START, now));
    }

    #[test]
    fn a_handler_without_sa_restart_ends_both() {
        let now = Counts { all: 8, restartless: 4 };
        assert!(interrupted(Rule::Restartable, START, now));
        assert!(interrupted(Rule::Always, START, now));
    }

    #[test]
    fn no_handler_ends_nothing() {
        // A signal kept pending, ignored, or taken by another thread.
        assert!(!interrupted(Rule::Restartable, START, START));
        assert!(!interrupted(Rule::Always, START, START));
    }

    #[test]
    fn the_counts_wrap() {
        let before = Counts { all: u32::MAX, restartless: u32::MAX };
        let now = Counts { all: 0, restartless: 0 };
        assert!(interrupted(Rule::Restartable, before, now));
        assert!(interrupted(Rule::Always, before, now));
    }

    const MESSAGE: usize = 16 << 10;

    #[test]
    fn a_stack_with_room_takes_a_whole_message() {
        for bytes in [0, 1, 511, 512, 4096, MESSAGE - 1, MESSAGE, 1 << 20] {
            assert_eq!(message_room(usize::MAX, bytes, MESSAGE), Room::Stack);
            assert_eq!(message_room(MESSAGE + STACK_SPARE, bytes, MESSAGE), Room::Stack);
        }
    }

    #[test]
    fn a_short_stack_sends_what_fits_a_small_message_from_the_stack() {
        // A handler's 4 KiB signal stack, a thread's 16 KiB one.
        for room in [0, 2048, 4096, 16 << 10, MESSAGE + STACK_SPARE - 1] {
            assert_eq!(message_room(room, 0, MESSAGE), Room::Small);
            assert_eq!(message_room(room, 1, MESSAGE), Room::Small);
            assert_eq!(message_room(room, SMALL_MESSAGE - 1, MESSAGE), Room::Small);
        }
    }

    #[test]
    fn a_short_stack_keeps_a_write_of_one_message_whole() {
        // More than a small message, at most DATA_MAX (PIPE_BUF): one
        // message from the heap, so it goes all or none.
        for bytes in [SMALL_MESSAGE, 4096, MESSAGE - 1] {
            assert_eq!(message_room(4096, bytes, MESSAGE), Room::Heap);
        }
    }

    #[test]
    fn a_short_stack_sends_more_than_a_message_in_small_pieces() {
        // Never whole anyway: past PIPE_BUF, POSIX lets it be cut.
        assert_eq!(message_room(4096, MESSAGE, MESSAGE), Room::Small);
        assert_eq!(message_room(4096, 1 << 20, MESSAGE), Room::Small);
    }

    #[test]
    fn the_room_needed_does_not_wrap() {
        assert_eq!(message_room(usize::MAX - 1, 10, usize::MAX), Room::Small);
    }

    #[test]
    fn bytes_moved_are_said_not_eintr() {
        assert_eq!(cut_short(0), None);
        assert_eq!(cut_short(1), Some(1));
        assert_eq!(cut_short(4096), Some(4096));
    }
}
