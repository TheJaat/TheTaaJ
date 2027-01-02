//! A request sent again while the queue it goes into is full (fs-bulk-2).
//!
//! A disk driver's request channel is every Region's and every Disk's of
//! that disk, and holds a bounded number of messages: a send that finds
//! it full is refused (QueueFull) because of other file systems' requests,
//! not because the disk refused anything. Taken as a failed write, a
//! refused FLUSH would have been a failed commit. So the disk client sends
//! again, `wait`ing between tries (its own oldest request answered, or the
//! processor yielded to the driver), until the deadline: only another
//! error, or the deadline passed with the queue still full, fails it.
//!
//! Kept apart from the client (user/src/disk.rs, which makes system
//! calls) so that the rule is tested on the host.

/// Calls `send` until it is not refused for a full queue (`is_full`):
/// between tries, `wait(tries)` - the tries so far - is called, and
/// `now()` compared with `deadline`. What `send` last gave is the answer:
/// Ok, any other error at once, or the full queue's error once `now()`
/// has reached `deadline`.
pub fn send_until<T, E>(
    mut send: impl FnMut() -> Result<T, E>,
    is_full: impl Fn(&E) -> bool,
    mut wait: impl FnMut(u32),
    mut now: impl FnMut() -> u64,
    deadline: u64,
) -> Result<T, E> {
    let mut tries = 0u32;
    loop {
        match send() {
            Err(error) if is_full(&error) && now() < deadline => {
                tries = tries.saturating_add(1);
                wait(tries);
            }
            answer => return answer,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;

    #[derive(Debug, PartialEq, Eq, Clone, Copy)]
    enum Fault {
        QueueFull,
        Device,
    }

    /// A driver's queue, mocked: full for its first `full_for` sends, and
    /// the clock one tick on at each wait.
    struct Queue {
        full_for: u32,
        sends: Cell<u32>,
        clock: Cell<u64>,
    }

    impl Queue {
        fn new(full_for: u32) -> Queue {
            Queue { full_for, sends: Cell::new(0), clock: Cell::new(0) }
        }

        fn send(&self, answer: Result<u8, Fault>) -> Result<u8, Fault> {
            let n = self.sends.get();
            self.sends.set(n + 1);
            if n < self.full_for { Err(Fault::QueueFull) } else { answer }
        }

        fn run(&self, answer: Result<u8, Fault>, deadline: u64) -> Result<u8, Fault> {
            send_until(
                || self.send(answer),
                |e| *e == Fault::QueueFull,
                |_| self.clock.set(self.clock.get() + 1),
                || self.clock.get(),
                deadline,
            )
        }
    }

    const FLUSH: u8 = 1;
    const WRITE_BLOCK: u8 = 2;

    #[test]
    fn a_flush_and_a_block_write_go_once_the_queue_has_room() {
        for op in [FLUSH, WRITE_BLOCK] {
            let queue = Queue::new(40);
            assert_eq!(queue.run(Ok(op), 1000), Ok(op));
            assert_eq!(queue.sends.get(), 41, "sent again until there was room");
            assert_eq!(queue.clock.get(), 40);
        }
    }

    #[test]
    fn a_queue_never_freed_fails_only_at_the_deadline() {
        for op in [FLUSH, WRITE_BLOCK] {
            let queue = Queue::new(u32::MAX);
            assert_eq!(queue.run(Ok(op), 1000), Err(Fault::QueueFull));
            assert_eq!(queue.clock.get(), 1000, "not a tick before the deadline");
        }
    }

    #[test]
    fn a_device_error_fails_at_once_full_queue_or_not() {
        let queue = Queue::new(0);
        assert_eq!(queue.run(Err(Fault::Device), 1000), Err(Fault::Device));
        assert_eq!(queue.sends.get(), 1);
        let queue = Queue::new(3);
        assert_eq!(queue.run(Err(Fault::Device), 1000), Err(Fault::Device));
        assert_eq!(queue.sends.get(), 4);
    }

    #[test]
    fn a_free_queue_is_sent_to_once_and_never_waited_on() {
        let queue = Queue::new(0);
        assert_eq!(queue.run(Ok(FLUSH), 0), Ok(FLUSH));
        assert_eq!((queue.sends.get(), queue.clock.get()), (1, 0));
    }

    #[test]
    fn the_tries_so_far_are_given_to_wait() {
        let seen = core::cell::RefCell::new(Vec::new());
        let sends = Cell::new(0);
        let r: Result<(), Fault> = send_until(
            || {
                sends.set(sends.get() + 1);
                if sends.get() <= 3 { Err(Fault::QueueFull) } else { Ok(()) }
            },
            |e| *e == Fault::QueueFull,
            |t| seen.borrow_mut().push(t),
            || 0,
            10,
        );
        assert_eq!(r, Ok(()));
        assert_eq!(*seen.borrow(), [1, 2, 3]);
    }
}
