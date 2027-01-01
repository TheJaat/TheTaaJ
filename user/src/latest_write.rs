//! One write to a service at a time, and only the latest value
//! (settings-sound-2): the settings window's Sound page keeps the volume
//! in settingsd without waiting for its answer, so a slow settingsd
//! does not freeze the page. A click while a write is out is held, not
//! sent - a newer click replaces it - and sent when the write out
//! ends: answered, refused, or given up on after `patience` ticks. So
//! twenty quick clicks make at most two writes in flight and held, and
//! the last value is always the last one sent.
//!
//! A file of its own, using nothing: the user crate is built for
//! TheTaaJ only, so the host tests it from gui's `tests/latest_write.rs`,
//! which takes this file as a module of its own (as `settings_retry`).

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LatestWrite<T> {
    patience: u64,
    /// The write out, and the tick it is given up at.
    out: Option<(T, u64)>,
    /// The latest value asked for while it was out: not yet sent.
    held: Option<T>,
    /// The last value whose write ended kept - a write before the last
    /// too (ui-font-setting-1): what the service keeps as far as is
    /// known, for a caller to go back to when a later write fails.
    kept: Option<T>,
}

impl<T: Copy + PartialEq> LatestWrite<T> {
    pub const fn new(patience: u64) -> LatestWrite<T> {
        LatestWrite { patience, out: None, held: None, kept: None }
    }

    /// `value` asked for at `now`: Some(value) if it is to be sent now
    /// (it is then the write out), None if it is held behind the write
    /// out (replacing what was held).
    pub fn want(&mut self, value: T, now: u64) -> Option<T> {
        if self.out.is_some() {
            self.held = Some(value);
            return None;
        }
        self.out = Some((value, now.saturating_add(self.patience)));
        Some(value)
    }

    /// The write out, if any.
    pub fn out(&self) -> Option<T> {
        self.out.map(|(value, _)| value)
    }

    /// What is held behind it, if anything.
    pub fn held(&self) -> Option<T> {
        self.held
    }

    /// The last value whose write ended kept, if any (`ended`).
    pub fn kept(&self) -> Option<T> {
        self.kept
    }

    /// The tick the write out is given up at.
    pub fn due(&self) -> Option<u64> {
        self.out.map(|(_, at)| at)
    }

    /// The write out has waited its patience by `now`.
    pub fn expired(&self, now: u64) -> bool {
        matches!(self.out, Some((_, at)) if now >= at)
    }

    /// The write out ended at `now` - `kept`, or not (refused, not sent,
    /// or given up on). Then the held value, if any, is to be sent now
    /// and is the write out; a held value the same as one just kept is
    /// dropped instead (nothing to change). A value not kept is never
    /// sent again by itself: the caller says so, and a later click
    /// tries again.
    pub fn ended(&mut self, kept: bool, now: u64) -> Option<T> {
        let (value, _) = self.out.take()?;
        if kept {
            self.kept = Some(value);
        }
        let next = self.held.take()?;
        if kept && next == value {
            return None;
        }
        self.want(next, now)
    }
}
