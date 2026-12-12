//! When a driver started before its pin was routed asks for it again
//! (K14, gpu-pin-2).
//!
//! The GPU's driver is started early, before power, because the display
//! needs the screen. So when it starts, the kernel knows no route for
//! its pin, and it runs polled. init tells the kernel the route later,
//! once power has answered. The driver then asks again: every `every`
//! ticks, until `within` ticks after its start. After that it stays
//! polled, and says so once.

/// The retry's state: the next ask, if any is left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PinRetry {
    every: u64,
    until: u64,
    next: Option<u64>,
}

/// What came of a failed ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failed {
    /// Asked again at the next time.
    Again,
    /// The last one: no more asks (to be said once).
    GaveUp,
}

impl PinRetry {
    /// Started at `now`: the first ask `every` ticks on, the last no
    /// later than `within` ticks after `now`.
    pub fn new(now: u64, every: u64, within: u64) -> PinRetry {
        let every = every.max(1);
        let until = now.saturating_add(within);
        let first = now.saturating_add(every);
        PinRetry { every, until, next: (first <= until).then_some(first) }
    }

    /// No asks to make (never started, done or given up).
    pub const fn none() -> PinRetry {
        PinRetry { every: 1, until: 0, next: None }
    }

    /// Whether an ask is due at `now`.
    pub fn due(&self, now: u64) -> bool {
        self.next.is_some_and(|next| now >= next)
    }

    /// Whether asks are still to come.
    pub fn waiting(&self) -> bool {
        self.next.is_some()
    }

    /// The ask at `now` failed (no route yet): the next one, or none.
    pub fn failed(&mut self, now: u64) -> Failed {
        let next = now.saturating_add(self.every);
        // `now >= until` too: at the end of time `next` saturates to
        // `until`, and would be asked again at once, for ever.
        if now >= self.until || next > self.until {
            self.next = None;
            Failed::GaveUp
        } else {
            self.next = Some(next);
            Failed::Again
        }
    }

    /// The ask worked: no more.
    pub fn done(&mut self) {
        self.next = None;
    }

    /// A wait meant to end by `deadline` ends by the next ask, if sooner.
    pub fn wake(&self, deadline: u64) -> u64 {
        self.next.map_or(deadline, |next| next.min(deadline))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pin_is_asked_for_every_second_until_it_is_routed_or_the_time_is_up() {
        // Every 100 ticks, for 500 ticks from tick 1000.
        let mut retry = PinRetry::new(1000, 100, 500);
        assert!(retry.waiting() && !retry.due(1099) && retry.due(1100));
        assert_eq!(retry.wake(u64::MAX), 1100);
        assert_eq!(retry.wake(1050), 1050);
        // Failing at each due time: asked at 1100 .. 1500, then given up.
        let mut asked = alloc::vec::Vec::new();
        let mut now = 1100;
        loop {
            assert!(retry.due(now));
            asked.push(now);
            match retry.failed(now) {
                Failed::Again => now += 100,
                Failed::GaveUp => break,
            }
        }
        assert_eq!(asked, [1100, 1200, 1300, 1400, 1500]);
        assert!(!retry.waiting() && !retry.due(u64::MAX));
        assert_eq!(retry.wake(7), 7);
        // A late wake (the loop busy) asks once and goes on from then.
        let mut retry = PinRetry::new(0, 100, 1000);
        assert_eq!(retry.failed(350), Failed::Again);
        assert!(!retry.due(449) && retry.due(450));
        // Routed: no more asks.
        retry.done();
        assert!(!retry.waiting() && !retry.due(u64::MAX));
    }

    #[test]
    fn no_asks_when_there_is_no_time_and_none_near_the_end_of_time() {
        assert!(!PinRetry::new(0, 100, 50).waiting());
        assert!(!PinRetry::none().waiting());
        // A zero gap is taken as one tick, never a busy loop at one time.
        let mut retry = PinRetry::new(0, 0, 3);
        assert!(retry.due(1) && !retry.due(0));
        assert_eq!(retry.failed(1), Failed::Again);
        assert!(retry.due(2) && !retry.due(1));
        // Near the end of time: one ask, at the last tick, then none -
        // no wrap to an early tick.
        let mut end = PinRetry::new(u64::MAX - 5, 10, 100);
        assert!(end.waiting() && !end.due(u64::MAX - 1) && end.due(u64::MAX));
        assert_eq!(end.failed(u64::MAX), Failed::GaveUp);
        assert!(!end.waiting());
    }
}
