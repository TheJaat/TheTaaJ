//! Whether init's watchdog holds a silent service's silence against it
//! while memory is short (K287, init-watchdog-1): the choice alone, for
//! init and the tests.
//!
//! A service is slow while memory is short - its pages on their way back
//! from swap, the file service busy writing others' - not hung, and a
//! restart frees nothing. K287 gave such a service its patience again
//! and again, but only while the kernel's pressure handle was ready at
//! the very look that found it silent: memory hovers around the level
//! under swap, and one look that found it not short stopped the service
//! (stack-night-2's swap64, memmanager64, aarch64-swap and
//! aarch64-swaplimit: tmp, dev, proc and packages stopped "one look
//! after" they were given more time). The pages it waited for were no
//! nearer for that look.
//!
//! So memory counts as short until it has been seen not short for a
//! while: CALM_FOR ticks since it was last seen short, and at least
//! CALM_LOOKS looks in that time that each found it not short, each
//! CALM_SPACING or more after the last one counted - init looks once
//! each time round its loop, and passes come in bursts, so a burst of
//! looks right after init was away would otherwise count as calm.

/// Ticks of the clock init counts in, a second.
pub const TICKS_PER_SECOND: u64 = 100;

/// How long memory must have been not short before a silent service's
/// silence counts again: 10 s, a few of a service's pings.
pub const CALM_FOR: u64 = 10 * TICKS_PER_SECOND;

/// Looks in that time that found memory not short, at least.
pub const CALM_LOOKS: u32 = 3;

/// The least time between two calm looks that both count: 1 s.
pub const CALM_SPACING: u64 = TICKS_PER_SECOND;

/// How long past its time a service may go unanswering while memory is
/// short, in ticks: its patience again and again, up to this. One hung
/// while memory is short is still stopped, this much later. 5 minutes:
/// K287's 60 s was too short - in swap64 (192 MiB, swapcheck's 160 MiB
/// of swap) net, dev, packages and tmp went 60 s unanswering with memory
/// short at every look, and were stopped; given longer, every one
/// answered, the slowest after 90 s (init-watchdog-1's measurement).
pub const SHORT_PATIENCE: u64 = 300 * TICKS_PER_SECOND;

/// What init has seen of memory being short.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pressure {
    /// The tick memory was last seen short; None if never.
    last_short: Option<u64>,
    /// Looks since then that found it not short, CALM_SPACING apart.
    calm_looks: u32,
    /// The tick of the last look counted in `calm_looks` (or of the
    /// last short one).
    counted_at: u64,
}

impl Pressure {
    pub const fn new() -> Pressure {
        Pressure { last_short: None, calm_looks: 0, counted_at: 0 }
    }

    /// A look at tick `now`: whether memory was short.
    pub fn look(&mut self, now: u64, short: bool) {
        if short {
            self.last_short = Some(now);
            self.calm_looks = 0;
            self.counted_at = now;
        } else if self.last_short.is_some() && now.saturating_sub(self.counted_at) >= CALM_SPACING {
            self.calm_looks = self.calm_looks.saturating_add(1);
            self.counted_at = now;
        }
    }

    /// Whether memory counts as short at tick `now`: short at the last
    /// look, or not calm for long enough since.
    pub fn short(&self, now: u64) -> bool {
        match self.last_short {
            None => false,
            Some(at) => self.calm_looks < CALM_LOOKS || now.saturating_sub(at) < CALM_FOR,
        }
    }
}

/// A silent service while memory is short: `since` is when its time
/// first ran out in this stretch (set here on the first). Some(first) if
/// it is given its patience again - `first` true the first time, to be
/// said once; None once SHORT_PATIENCE has passed since.
pub fn more_time(since: &mut Option<u64>, now: u64) -> Option<bool> {
    let first = *since.get_or_insert(now);
    if now.saturating_sub(first) >= SHORT_PATIENCE {
        return None;
    }
    Some(first == now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_short_is_never_short() {
        let mut pressure = Pressure::new();
        assert!(!pressure.short(0));
        for now in 0..10 {
            pressure.look(now * 100, false);
            assert!(!pressure.short(now * 100));
        }
    }

    #[test]
    fn short_holds_until_calm_for_long_enough_and_often_enough() {
        let mut pressure = Pressure::new();
        pressure.look(1000, true);
        assert!(pressure.short(1000));
        // One look not short: still short (the bug: this stopped tmp).
        pressure.look(1200, false);
        assert!(pressure.short(1200));
        // Looks enough, but not long enough.
        pressure.look(1400, false);
        pressure.look(1600, false);
        assert!(pressure.short(1600));
        assert!(pressure.short(1000 + CALM_FOR - 1));
        // Long enough and often enough: calm.
        assert!(!pressure.short(1000 + CALM_FOR));
        // Short again: the count starts over.
        pressure.look(3000, true);
        pressure.look(3100, false);
        assert!(pressure.short(3000 + CALM_FOR + 500), "one look in all that time is not enough");
        pressure.look(3200, false);
        assert!(pressure.short(3000 + CALM_FOR + 500));
        pressure.look(3300, false);
        assert!(!pressure.short(3000 + CALM_FOR + 500));
    }

    #[test]
    fn long_enough_but_one_burst_of_looks_is_not_calm() {
        // init away for a minute, then a burst of looks not short: one
        // counts.
        let mut pressure = Pressure::new();
        pressure.look(0, true);
        for now in 6000..6010 {
            pressure.look(now, false);
            assert!(pressure.short(now), "{now}");
        }
        // A second look a second after the first counted, then a third.
        pressure.look(6000 + CALM_SPACING - 1, false);
        assert!(pressure.short(6000 + CALM_SPACING - 1));
        pressure.look(6000 + CALM_SPACING, false);
        assert!(pressure.short(6000 + CALM_SPACING));
        pressure.look(6000 + 2 * CALM_SPACING, false);
        assert!(!pressure.short(6000 + 2 * CALM_SPACING));
    }

    #[test]
    fn more_time_up_to_short_patience_said_once() {
        let mut since = None;
        assert_eq!(more_time(&mut since, 500), Some(true));
        assert_eq!(more_time(&mut since, 900), Some(false));
        assert_eq!(more_time(&mut since, 500 + SHORT_PATIENCE - 1), Some(false));
        assert_eq!(more_time(&mut since, 500 + SHORT_PATIENCE), None);
        assert_eq!(since, Some(500), "the stretch's start is kept");
    }
}
