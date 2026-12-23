//! A pause before restarting a service whose starts end at once
//! (init-giveup-1).
//!
//! init restarts a service that ended, and gives up on it after the
//! file's `restarts` ends within its `restart_window`. With every restart
//! at once, a moment's trouble could use all of them up in milliseconds:
//! after a wake from sleep vconsole ended five times in 9 ms, its device
//! not back yet, and was given up on for good (suspend-lines-1).
//!
//! So a service that has worked here (`proven`: one of its processes ran
//! a second or more) and now ends within a second of its start, twice or
//! more in a row, is started again after a pause: 100 ms, doubling, at
//! most 2 s. The pauses before the file's `restarts` ends are kept within
//! half its window, so a service that ends at once for ever is still
//! given up on.
//!
//! A service that has never worked here - a driver for a controller with
//! no disk - is restarted at once and given up on at once, as before:
//! pauses there would only hold the boot back.

/// Ticks of the clock init counts in, a second.
pub const TICKS_PER_SECOND: u64 = 100;

/// A start that ends sooner than this ended quickly.
pub const QUICK_RUN: u64 = TICKS_PER_SECOND;

/// What init remembers of a service's recent starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Starts {
    /// How many starts in a row ended within QUICK_RUN.
    pub quick_ends: u32,
    /// One of its processes has run QUICK_RUN or longer.
    pub proven: bool,
}

impl Starts {
    /// A process that ran `ran` ticks was stopped, not ended by itself
    /// (a resume stops the drivers): only what it says of the service.
    pub fn stopped(&mut self, ran: u64) {
        if ran >= QUICK_RUN {
            self.proven = true;
        }
    }

    /// A process that ran `ran` ticks ended. The pause before the next
    /// start, in ticks, or None to start it again at once. `restarts` and
    /// `window` (seconds) are the file's rule.
    pub fn ended(&mut self, ran: u64, restarts: usize, window: u64) -> Option<u64> {
        if ran >= QUICK_RUN {
            self.quick_ends = 0;
            self.proven = true;
            return None;
        }
        self.quick_ends = self.quick_ends.saturating_add(1);
        if self.quick_ends < 2 || !self.proven {
            return None;
        }
        Some(pause(self.quick_ends).min(window * TICKS_PER_SECOND / (2 * restarts.max(1) as u64)))
    }
}

/// The pause after the `quick`th quick end in a row (2 or more): 100 ms,
/// doubling, at most 2 s.
fn pause(quick: u32) -> u64 {
    let tenths = 1u64 << quick.saturating_sub(2).min(5);
    (tenths * TICKS_PER_SECOND / 10).min(2 * TICKS_PER_SECOND)
}

#[cfg(test)]
mod tests {
    use super::{Starts, QUICK_RUN, TICKS_PER_SECOND};
    use alloc::vec::Vec;

    /// The pauses of `ends` quick ends in a row, under the default rule.
    fn pauses(starts: &mut Starts, ends: usize) -> Vec<Option<u64>> {
        (0..ends).map(|_| starts.ended(0, 5, 30)).collect()
    }

    #[test]
    fn never_worked_is_restarted_at_once() {
        // power64's q35: ahci, no disk, five ends - no pause at all.
        let mut starts = Starts::default();
        assert_eq!(pauses(&mut starts, 6), [None; 6]);
        assert!(!starts.proven);
    }

    #[test]
    fn worked_then_quick_ends_are_paused_doubling() {
        let mut starts = Starts::default();
        assert_eq!(starts.ended(5 * TICKS_PER_SECOND, 5, 30), None);
        // The first quick end at once; then 100, 200, 400, 800, 1600 ms,
        // then 2 s from there on.
        assert_eq!(pauses(&mut starts, 8), [None, Some(10), Some(20), Some(40), Some(80), Some(160), Some(200), Some(200)]);
    }

    #[test]
    fn a_long_run_starts_the_count_again() {
        let mut starts = Starts::default();
        starts.ended(QUICK_RUN, 5, 30);
        assert_eq!(pauses(&mut starts, 3), [None, Some(10), Some(20)]);
        assert_eq!(starts.ended(QUICK_RUN, 5, 30), None);
        assert_eq!(starts.quick_ends, 0);
        assert_eq!(pauses(&mut starts, 2), [None, Some(10)]);
    }

    #[test]
    fn just_under_a_second_is_quick() {
        let mut starts = Starts { quick_ends: 1, proven: true };
        assert_eq!(starts.ended(QUICK_RUN - 1, 5, 30), Some(10));
    }

    #[test]
    fn stopped_after_a_long_run_is_proven() {
        // vconsole: running since the boot, stopped by the resume, then
        // its new starts end at once.
        let mut starts = Starts::default();
        starts.stopped(QUICK_RUN - 1);
        assert!(!starts.proven);
        starts.stopped(60 * TICKS_PER_SECOND);
        assert!(starts.proven);
        assert_eq!(pauses(&mut starts, 3), [None, Some(10), Some(20)]);
    }

    #[test]
    fn the_pauses_fit_the_files_rule() {
        // `restart 8 in 5`: at most 5 s / 16, 31 ticks a pause, so eight
        // quick ends still come within the window and it is given up on.
        let mut starts = Starts { quick_ends: 0, proven: true };
        let all: Vec<u64> = (0..8).filter_map(|_| starts.ended(0, 8, 5)).collect();
        assert!(all.iter().all(|&p| p <= 5 * TICKS_PER_SECOND / 16));
        assert!(all.iter().sum::<u64>() <= 5 * TICKS_PER_SECOND / 2);
        // And a rule of 0 restarts does not divide by zero.
        assert!(Starts { quick_ends: 1, proven: true }.ended(0, 0, 30).is_some());
    }

    #[test]
    fn a_long_count_does_not_overflow() {
        let mut starts = Starts { quick_ends: u32::MAX - 1, proven: true };
        assert_eq!(starts.ended(0, 5, 30), Some(2 * TICKS_PER_SECOND));
        assert_eq!(starts.ended(0, 5, 30), Some(2 * TICKS_PER_SECOND));
    }
}
