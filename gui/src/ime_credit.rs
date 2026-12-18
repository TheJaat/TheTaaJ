//! What an input method may type (the review of K248, 2026-12-18): only
//! answers to keys the user typed to it.
//!
//! Any program holding the window server's connection can ask to be the
//! input method (`Request::InputMethod`, first come). Before this, its
//! `Commit` was typed into the window it typed into last at any moment,
//! on or off, so a program holding only "windows" could type a command
//! and Enter into a terminal whenever it liked. Now each key the server
//! hands the input method earns it credit, and each Commit spends one.
//! With none left, or none recent, a Commit is refused.
//!
//! How much a key earns: ime.rs commits at most twice for one key (what
//! was composed, then the key itself: `CommitAndPass`), and once when it
//! is turned off (Hangul and kana keep what is composed). The credit
//! lasts `LASTS` ticks after the last key: an input method answers in
//! milliseconds; one kept waiting by a busy machine has two seconds.
//! Keys that reached it just after Ctrl+Space turned it off (ime-1's bug
//! 3, given back as typed) were handed to it, so they earned their
//! credit like any other.
//!
//! Times are ticks given by the caller, so this is host-tested.

/// Credit for one key handed to the input method.
pub const PER_KEY: u32 = 2;
/// Credit for turning it off (what is composed may be committed).
pub const TURNED_OFF: u32 = 1;
/// The most held at once: a burst of typing, not a bank to spend later.
pub const MOST: u32 = 32;
/// Ticks a credit lasts after the last one earned (2 s).
pub const LASTS: u64 = 200;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Credit {
    held: u32,
    until: u64,
}

impl Credit {
    pub const fn new() -> Credit {
        Credit { held: 0, until: 0 }
    }

    /// `amount` earned at tick `now`: what was left counts only if it has
    /// not run out, and the whole lasts LASTS from now.
    pub fn earn(&mut self, amount: u32, now: u64) {
        let left = if now <= self.until { self.held } else { 0 };
        self.held = left.saturating_add(amount).min(MOST);
        self.until = now.saturating_add(LASTS);
    }

    /// One Commit at tick `now`: true (and spent) if credit is held and
    /// has not run out.
    pub fn spend(&mut self, now: u64) -> bool {
        if self.held == 0 || now > self.until {
            self.held = 0;
            return false;
        }
        self.held -= 1;
        true
    }

    /// A new input method, or none: nothing carried over.
    pub fn clear(&mut self) {
        *self = Credit::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_typed_nothing_committed() {
        let mut c = Credit::new();
        assert!(!c.spend(0), "a new input method may type nothing");
        assert!(!c.spend(1_000_000));
    }

    #[test]
    fn a_key_answers_with_at_most_two_commits() {
        let mut c = Credit::new();
        c.earn(PER_KEY, 10);
        assert!(c.spend(11), "what was composed");
        assert!(c.spend(11), "and the key itself");
        assert!(!c.spend(11), "but not a third");
    }

    #[test]
    fn credit_runs_out_and_is_not_banked() {
        let mut c = Credit::new();
        for t in 0..100 {
            c.earn(PER_KEY, t);
        }
        assert!(c.spend(99 + LASTS), "still within the time after the last key");
        assert!(!c.spend(100 + LASTS), "run out: typing an hour later is refused");
        // A key long after: only its own credit, not the old burst's.
        c.earn(PER_KEY, 10_000);
        assert!(c.spend(10_000) && c.spend(10_000) && !c.spend(10_000));
        // Never more than MOST at once.
        let mut many = Credit::new();
        for _ in 0..1000 {
            many.earn(PER_KEY, 5);
        }
        assert_eq!((0..2000).filter(|_| many.spend(5)).count(), MOST as usize);
    }

    #[test]
    fn turned_off_allows_one_and_clear_forgets() {
        let mut c = Credit::new();
        c.earn(TURNED_OFF, 7);
        assert!(c.spend(8) && !c.spend(8));
        c.earn(PER_KEY, 9);
        c.clear();
        assert!(!c.spend(9), "a new input method inherits nothing");
    }
}
