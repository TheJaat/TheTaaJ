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
//! How long is a setting (suspend-wait-1): `power.suspend-wait`, in
//! milliseconds, SUSPEND_WAIT_MS (2 s) when not set. A machine with a
//! slow disk to flush may want longer, a laptop that must sleep at once
//! shorter - bounded both ways, so a typo can neither make the wait
//! nothing (a holder's data not saved) nor make a closed lid stay awake
//! for minutes in a bag.
//!
//! This is the bookkeeping, apart from the channels, so the host can
//! test it: watchers by their index in power's list.

use alloc::vec::Vec;

/// The setting's name in settingsd: under `power.`, so power's one
/// watch of that prefix (acpi_lid::PREFIX) sees it change.
pub const WAIT_SETTING: &str = "power.suspend-wait";

/// The shortest and the longest wait the setting may ask for, in ms.
/// 100 ms is still time for a holder that only has to say READY; 10 s
/// is five times the default and the most a closed lid should wait.
pub const WAIT_MIN_MS: u32 = 100;
pub const WAIT_MAX_MS: u32 = 10_000;

/// What a setting's `name=value` line says of the wait: None if it is
/// another setting; Some(None) for `power.suspend-wait` with a value
/// that is no number of ms in WAIT_MIN_MS..=WAIT_MAX_MS - kept as it
/// was, and said (as the action settings' typos are); Some(Some(ms))
/// otherwise. An empty value is the setting taken away: the default.
pub fn wait_from_setting(line: &str) -> Option<Option<u32>> {
    let (name, value) = line.split_once('=')?;
    if name != WAIT_SETTING {
        return None;
    }
    let value = value.trim();
    if value.is_empty() {
        return Some(Some(abi::power::SUSPEND_WAIT_MS));
    }
    // Digits only: no sign, no unit - "2s" or "-1" is a typo, not a
    // number to guess at.
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return Some(None);
    }
    Some(value.parse::<u32>().ok().filter(|ms| (WAIT_MIN_MS..=WAIT_MAX_MS).contains(ms)))
}

/// One suspend's wait: the holders not yet ready, and until when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Round {
    waiting: Vec<usize>,
    deadline: u64,
}

impl Round {
    /// A round for `holders` (watchers that sent HOLD), from `now`, in
    /// ticks of `ticks_per_second`, waiting `wait_ms` at most (the
    /// setting, or SUSPEND_WAIT_MS).
    pub fn new(holders: impl IntoIterator<Item = usize>, now: u64, ticks_per_second: u64, wait_ms: u32) -> Round {
        let mut waiting: Vec<usize> = holders.into_iter().collect();
        waiting.sort_unstable();
        waiting.dedup();
        let wait = u64::from(wait_ms) * ticks_per_second / 1000;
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
        let mut r = Round::new([2, 0, 2], 1000, 100, abi::power::SUSPEND_WAIT_MS);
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
        let mut r = Round::new([1, 3], 0, 100, abi::power::SUSPEND_WAIT_MS);
        r.ready(1);
        assert!(!r.over(r.deadline() - 1));
        assert!(r.over(r.deadline()), "the time limit ends it");
        assert_eq!(r.waiting(), &[3], "and says who did not answer");
    }

    #[test]
    fn nobody_holding_is_no_wait_and_gone_is_not_waited_for() {
        assert!(Round::new([], 0, 100, abi::power::SUSPEND_WAIT_MS).over(0));
        let mut r = Round::new([4], 0, 100, abi::power::SUSPEND_WAIT_MS);
        r.gone(4);
        assert!(r.over(0));
        // A clock with very few ticks still waits a tick.
        assert_eq!(Round::new([1], 7, 0, abi::power::SUSPEND_WAIT_MS).deadline(), 8);
    }

    #[test]
    fn the_wait_is_the_setting() {
        assert_eq!(Round::new([1], 1000, 100, 500).deadline(), 1050, "500 ms at 100 ticks a second");
        assert_eq!(Round::new([1], 0, 100, WAIT_MAX_MS).deadline(), 1000);
    }

    #[test]
    fn the_setting_read_bounded() {
        assert_eq!(wait_from_setting("power.suspend-wait=500"), Some(Some(500)));
        assert_eq!(wait_from_setting("power.suspend-wait= 750 "), Some(Some(750)), "spaces around it");
        assert_eq!(wait_from_setting("power.suspend-wait=100"), Some(Some(WAIT_MIN_MS)), "the bounds are allowed");
        assert_eq!(wait_from_setting("power.suspend-wait=10000"), Some(Some(WAIT_MAX_MS)));
        assert_eq!(wait_from_setting("power.suspend-wait="), Some(Some(abi::power::SUSPEND_WAIT_MS)), "taken away: the default");
        for typo in ["99", "10001", "0", "2s", "-1", "+500", "1e3", "x", "99999999999999999999"] {
            assert_eq!(wait_from_setting(&alloc::format!("power.suspend-wait={typo}")), Some(None), "{typo}: kept as it was");
        }
        assert_eq!(wait_from_setting("power.lid=off"), None, "another setting");
        assert_eq!(wait_from_setting("power.suspend-waits=500"), None, "not a prefix match");
        assert!(WAIT_SETTING.starts_with(crate::acpi_lid::PREFIX), "power's one watch covers it");
    }
}
