//! When to look for settingsd again after it went (power-setting-2's
//! rule, shared by every program that watches a setting through
//! `taaj::settings::Watched`): init restarts it, and a watch is
//! settingsd's own, so a watcher that saw it go must watch again and
//! read the value back. The first look after `first` ticks, then each
//! gap doubled while it is still not back, at most `most`; `back` (an
//! answer came) starts over.
//!
//! A file of its own, using nothing: the user crate is built for
//! TheTaaJ only, so the host tests it from gui's `tests/settings_retry.rs`,
//! which takes this file as a module of its own.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Retry {
    first: u64,
    most: u64,
    gap: u64,
    at: Option<u64>,
}

impl Retry {
    pub const fn new(first: u64, most: u64) -> Retry {
        Retry { first, most, gap: first, at: None }
    }

    /// settingsd went (or did not answer) at `now`: the next look is
    /// due after the gap, and the gap after it doubled. The tick it is
    /// due at.
    pub fn lost(&mut self, now: u64) -> u64 {
        let at = now.saturating_add(self.gap);
        self.at = Some(at);
        self.gap = self.gap.saturating_mul(2).min(self.most).max(self.first);
        at
    }

    /// The tick the next look is due at, while one is.
    pub fn at(&self) -> Option<u64> {
        self.at
    }

    /// True once, when the look is due at `now`: the caller looks.
    pub fn due(&mut self, now: u64) -> bool {
        self.at.take_if(|at| now >= *at).is_some()
    }

    /// The gap a look after the next `lost` waits.
    pub fn gap(&self) -> u64 {
        self.gap
    }

    /// It answered: back to the first gap, nothing due.
    pub fn back(&mut self) {
        self.gap = self.first;
        self.at = None;
    }
}
