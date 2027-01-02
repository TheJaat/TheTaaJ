//! Answers in place (j115-13, J115): the client's side of a request
//! answered on the open file's own channel, with no answer channel made
//! for it.
//!
//! Every request used to carry the far end of a channel made for its
//! answer, which the client then waited on and closed: about 5 us of the
//! 12 us a request costs on one CPU under KVM, against 8.5 us for a
//! plain round trip (entry 926). A channel to an open file or directory
//! is one client's: the client made it for the OPEN, and the service
//! hands it to nobody else. So a request on it can be answered on it -
//! one `call` (send and wait on the same end), nothing made or closed.
//!
//! What makes that safe is that the answer that comes on the channel is
//! the answer to *this* request. Four things could break it, and a
//! `Line` - one for each open file a program holds - keeps each away:
//!
//! - **Two threads** sending on one channel would each take the next
//!   answer, maybe the other's. A line is taken by one exchange at a
//!   time (`take`); a thread that finds it taken goes the old way, with
//!   an answer channel of its own, and does not wait for it.
//! - **A late answer**: a request that timed out, or whose wait failed
//!   after it was sent, may still be answered - and that answer would be
//!   taken as the next request's. Such a line is lost (`lose`): never
//!   used in place again. Its next requests go the old way, and each
//!   first empties the channel (`take_stale`), so what came late is let
//!   go - with any handle it brought - instead of lying there.
//! - **Another holder.** A copy of the channel handed to another program
//!   (`File::share`, `File::channel`) makes it no longer one client's: a
//!   line is `expose`d then, and goes the old way for good. The program
//!   given the copy gets a line that is off: it did not open it.
//!   (A copy made while an exchange is under way does not end that
//!   exchange: its answer still comes to this end, and the other holder
//!   never waits here - its own requests go the old way.)
//! - **Messages the service sends unasked.** There are none on an open
//!   file's channel: a watch's events, a live query's, a stream's data
//!   and a waiting lock's answer each come on a channel of their own
//!   (user/src/bin/common/serve.rs). A lock that may wait is never asked
//!   in place, and the service refuses one that is.

use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};

/// Not in place: a channel this program did not open, or whose service
/// did not take open::HERE.
const OFF: u8 = 0;
/// In place, and free.
const FREE: u8 = 1;
/// In place, and one exchange - or the emptying of a lost line - under
/// way.
const BUSY: u8 = 2;
/// Lost: an answer may still come that nobody waits for.
const LOST: u8 = 3;

/// One open file's way of being asked in place.
pub struct Line {
    state: AtomicU8,
    exposed: AtomicBool,
}

impl Line {
    /// A channel asked the old way only.
    pub const fn off() -> Line {
        Line { state: AtomicU8::new(OFF), exposed: AtomicBool::new(false) }
    }

    /// A channel this program opened with open::HERE, which its service
    /// took.
    pub const fn on() -> Line {
        Line { state: AtomicU8::new(FREE), exposed: AtomicBool::new(false) }
    }

    /// The line, for one exchange in place: true if it is in place, free
    /// and this program's alone. Given back with `give_back` or `lose`.
    pub fn take(&self) -> bool {
        !self.exposed.load(Ordering::Acquire) && self.state.compare_exchange(FREE, BUSY, Ordering::Acquire, Ordering::Relaxed).is_ok()
    }

    /// The exchange is over and nothing more will come for it: the
    /// answer came, or the request was never sent.
    pub fn give_back(&self) {
        let _ = self.state.compare_exchange(BUSY, FREE, Ordering::Release, Ordering::Relaxed);
    }

    /// The request went, and its answer may still come: never in place
    /// again.
    pub fn lose(&self) {
        self.state.store(LOST, Ordering::Release);
    }

    /// A copy of the channel goes to someone else: never in place again.
    pub fn expose(&self) {
        self.exposed.store(true, Ordering::Release);
    }

    /// For emptying a lost line before an old-way request: true if it is
    /// lost and nobody is emptying it already. Given back with
    /// `emptied`.
    pub fn take_stale(&self) -> bool {
        self.state.compare_exchange(LOST, BUSY, Ordering::Acquire, Ordering::Relaxed).is_ok()
    }

    /// Emptied: lost still - an answer may yet come later.
    pub fn emptied(&self) {
        self.state.store(LOST, Ordering::Release);
    }

    /// Whether requests may be answered in place on it now, or later.
    pub fn in_place(&self) -> bool {
        !self.exposed.load(Ordering::Acquire) && matches!(self.state.load(Ordering::Acquire), FREE | BUSY)
    }

    /// In place, this program's alone, and with nothing under way and
    /// nothing that may still come (fs-cache-1): a channel that can be
    /// parked, and taken back as a line `on` again.
    pub fn idle(&self) -> bool {
        !self.exposed.load(Ordering::Acquire) && self.state.load(Ordering::Acquire) == FREE
    }
}

impl Default for Line {
    fn default() -> Line {
        Line::off()
    }
}

#[cfg(test)]
mod tests {
    use super::Line;
    use crate::protocol::{self, open, Request, MESSAGE_MAX};

    #[test]
    fn a_line_is_taken_by_one_exchange_at_a_time() {
        let line = Line::on();
        assert!(line.take());
        // Another thread meanwhile: the old way.
        assert!(!line.take());
        line.give_back();
        assert!(line.take());
        line.give_back();
        assert!(line.in_place());
    }

    /// fs-cache-1: only a line in place, free and this program's alone is
    /// idle - one a closed file's channel may be parked with.
    #[test]
    fn only_a_free_unexposed_line_in_place_is_idle() {
        let line = Line::on();
        assert!(line.idle());
        assert!(line.take());
        assert!(!line.idle(), "an exchange under way");
        line.give_back();
        assert!(line.idle());
        line.expose();
        assert!(!line.idle(), "a copy given away");
        assert!(!Line::off().idle(), "not in place");
        let lost = Line::on();
        assert!(lost.take());
        lost.lose();
        assert!(!lost.idle(), "an answer may still come");
        assert!(lost.take_stale());
        lost.emptied();
        assert!(!lost.idle(), "lost for good");
    }

    #[test]
    fn a_line_that_is_off_is_never_taken() {
        let line = Line::off();
        assert!(!line.take());
        assert!(!line.take_stale());
        line.give_back();
        assert!(!line.take());
        assert!(!line.in_place());
    }

    #[test]
    fn a_late_answer_loses_the_line_for_good_and_it_is_emptied_by_one() {
        let line = Line::on();
        assert!(line.take());
        // Timed out after the request went.
        line.lose();
        assert!(!line.in_place());
        // A give_back after it (it cannot come, but) changes nothing.
        line.give_back();
        assert!(!line.take());
        // One emptier at a time; still lost after.
        assert!(line.take_stale());
        assert!(!line.take_stale());
        assert!(!line.take());
        line.emptied();
        assert!(!line.take());
        assert!(line.take_stale());
        line.emptied();
    }

    #[test]
    fn an_exposed_line_goes_the_old_way_even_mid_exchange() {
        let line = Line::on();
        assert!(line.take());
        line.expose();
        // The exchange under way ends as it would have.
        line.give_back();
        assert!(!line.take());
        assert!(!line.in_place());
    }

    #[test]
    fn threads_racing_for_a_line_never_hold_it_together() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let line = Arc::new(Line::on());
        let holders = Arc::new(AtomicUsize::new(0));
        let both = Arc::new(AtomicUsize::new(0));
        let taken = Arc::new(AtomicUsize::new(0));
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let (line, holders, both, taken) = (Arc::clone(&line), Arc::clone(&holders), Arc::clone(&both), Arc::clone(&taken));
                std::thread::spawn(move || {
                    for _ in 0..20_000 {
                        if line.take() {
                            if holders.fetch_add(1, Ordering::SeqCst) != 0 {
                                both.fetch_add(1, Ordering::SeqCst);
                            }
                            taken.fetch_add(1, Ordering::SeqCst);
                            holders.fetch_sub(1, Ordering::SeqCst);
                            line.give_back();
                        }
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(both.load(Ordering::SeqCst), 0);
        assert!(taken.load(Ordering::SeqCst) > 0);
    }

    #[test]
    fn a_marked_request_is_the_old_request_once_unmarked() {
        let mut message = [0u8; MESSAGE_MAX];
        for op in [protocol::STAT, protocol::READ, protocol::OPEN, protocol::SHM_UNLINK, protocol::VERSION_OP] {
            let n = Request { op, name: "a/b", number: 7, data: b"xy" }.encode(&mut message).unwrap();
            let old = message[..n].to_vec();
            assert!(!protocol::take_here(&mut message[..n]), "not marked");
            protocol::mark_here(&mut message[..n]);
            assert_ne!(message[..n], old[..]);
            // Never mistaken for a request of version 1.
            assert!(!protocol::old_form(&message[..n]));
            assert!(protocol::take_here(&mut message[..n]));
            assert_eq!(message[..n], old[..]);
        }
        assert!(!protocol::take_here(&mut []));
        protocol::mark_here(&mut []);
    }

    #[test]
    fn every_op_is_below_the_mark() {
        for op in [protocol::LIST, protocol::OPEN, protocol::SHM_UNLINK, protocol::LOCK, protocol::READ_INTO_AT] {
            assert_eq!(op & protocol::HERE, 0);
        }
        assert_eq!(open::ALL & open::HERE, 0, "HERE is not about what is opened");
    }

    #[test]
    fn open_here_is_taken_off_an_open_and_nothing_else() {
        let mut message = [0u8; MESSAGE_MAX];
        let flags = open::READ | open::WRITE | open::CREATE;
        let n = Request { op: protocol::OPEN, name: "docs/a", number: flags | open::HERE, data: b"" }.encode(&mut message).unwrap();
        assert!(protocol::take_open_here(&mut message[..n]));
        let request = Request::decode(&message[..n]).unwrap();
        assert_eq!((request.op, request.name, request.number), (protocol::OPEN, "docs/a", flags));
        // Taken once.
        assert!(!protocol::take_open_here(&mut message[..n]));
        // An open without it, and another request with that number: left.
        let n = Request::new(protocol::OPEN, "x", flags).encode(&mut message).unwrap();
        let old = message[..n].to_vec();
        assert!(!protocol::take_open_here(&mut message[..n]));
        assert_eq!(message[..n], old[..]);
        let n = Request::new(protocol::READ, "x", open::HERE).encode(&mut message).unwrap();
        assert!(!protocol::take_open_here(&mut message[..n]));
        assert_eq!(Request::decode(&message[..n]).unwrap().number, open::HERE);
        // Not a request at all.
        assert!(!protocol::take_open_here(&mut [protocol::OPEN, 9]));
    }
}
