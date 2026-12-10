//! Who a suspend waits for (K158's other half, suspend-3). A program
//! watching the power events (K159, `power.watch`) that has something
//! to do before the machine sleeps - save a document, flush a disk it
//! owns, tell a peer it is going - sends HOLD once on its watch channel.
//! When a suspend comes, power tells every watcher "suspending", then
//! waits for READY from each that holds: at most SUSPEND_WAIT_MS in
//! all, then it suspends anyway and says who did not answer. One stuck
//! program can delay a suspend by that much, never stop it - a laptop
//! whose lid is closed must sleep, or its battery dies in a bag.
//!
//! This is the bookkeeping, apart from the channels, so the host can
//! test it: watchers by their index in power's list.

use alloc::vec::Vec;

/// One suspend's wait: the holders not yet ready, and until when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Round {
    waiting: Vec<usize>,
    deadline: u64,
}

impl Round {
    /// A round for `holders` (watchers that sent HOLD), from `now`, in
    /// ticks of `ticks_per_second`.
    pub fn new(holders: impl IntoIterator<Item = usize>, now: u64, ticks_per_second: u64) -> Round {
        let mut waiting: Vec<usize> = holders.into_iter().collect();
        waiting.sort_unstable();
        waiting.dedup();
        let wait = u64::from(abi::power::SUSPEND_WAIT_MS) * ticks_per_second / 1000;
        Round { waiting, deadline: now.saturating_add(wait.max(1)) }
    }

    /// `who` said READY: true if it was waited for (a READY from one that
    /// does not hold, or a second one, changes nothing).
    pub fn ready(&mut self, who: usize) -> bool {
        let before = self.waiting.len();
        self.waiting.retain(|&w| w != who);
        self.waiting.len() != before
    }

    /// `who` went away (its channel closed): not waited for any more.
    pub fn gone(&mut self, who: usize) {
        self.waiting.retain(|&w| w != who);
    }

    /// Everyone ready, or the time is up at `now`.
    pub fn over(&self, now: u64) -> bool {
        self.waiting.is_empty() || now >= self.deadline
    }

    /// Who is still waited for.
    pub fn waiting(&self) -> &[usize] {
        &self.waiting
    }

    /// Until when.
    pub fn deadline(&self) -> u64 {
        self.deadline
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_ends_when_all_are_ready() {
        let mut r = Round::new([2, 0, 2], 1000, 100);
        assert_eq!(r.waiting(), &[0, 2], "sorted, each once");
        assert_eq!(r.deadline(), 1000 + u64::from(abi::power::SUSPEND_WAIT_MS) / 10);
        assert!(!r.over(1000));
        assert!(r.ready(2));
        assert!(!r.ready(2), "a second READY changes nothing");
        assert!(!r.ready(5), "nor one from a watcher that does not hold");
        assert!(!r.over(1001));
        assert!(r.ready(0));
        assert!(r.over(1001), "all ready: over before the deadline");
    }

    #[test]
    fn one_stuck_holder_delays_the_suspend_and_no_more() {
        let mut r = Round::new([1, 3], 0, 100);
        r.ready(1);
        assert!(!r.over(r.deadline() - 1));
        assert!(r.over(r.deadline()), "the time limit ends it");
        assert_eq!(r.waiting(), &[3], "and says who did not answer");
    }

    #[test]
    fn nobody_holding_is_no_wait_and_gone_is_not_waited_for() {
        assert!(Round::new([], 0, 100).over(0));
        let mut r = Round::new([4], 0, 100);
        r.gone(4);
        assert!(r.over(0));
        // A clock with very few ticks still waits a tick.
        assert_eq!(Round::new([1], 7, 0).deadline(), 8);
    }
}
