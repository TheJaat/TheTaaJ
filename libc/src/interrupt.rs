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
    /// the kernel's (the peer gone: PeerClosed).
    pub(crate) fn receive(channel: Handle, buffer: &mut [u8], unless: &Unless) -> Result<(usize, usize), Error> {
        loop {
            if unless.ran() && !matches!(taaj::poll(&[channel]), Ok(Some(_))) {
                return Err(Error::Interrupted);
            }
            let packed = abi::decode(taaj::syscall5(abi::call::CHANNEL_RECEIVE, channel, buffer.as_mut_ptr() as u64, buffer.len() as u64, 0, 0));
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
    pub(crate) fn write_stream(channel: Handle, bytes: &[u8], unless: &Unless) -> Result<(), (usize, Error)> {
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        message[0] = abi::stream::DATA;
        let mut went = 0;
        for chunk in bytes.chunks(abi::stream::DATA_MAX) {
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

    #[test]
    fn bytes_moved_are_said_not_eintr() {
        assert_eq!(cut_short(0), None);
        assert_eq!(cut_short(1), Some(1));
        assert_eq!(cut_short(4096), Some(4096));
    }
}
