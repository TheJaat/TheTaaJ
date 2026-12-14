//! Whether init still answers (E3, init-hang-1), as keeper sees it: init
//! says, each time round its loop, how long at most until it says so
//! again; one silent for longer is hung.
//!
//! A machine that stood still - a virtual one its host gave no time, one
//! suspended - stands still for both. keeper, woken much later than it
//! asked to be, holds the time against the machine and gives init its
//! time again.

/// How much later than it asked keeper may be woken before the silence
/// is the machine's, not init's (as init's own AWAY for its services).
pub const AWAY: u64 = 50;

/// What to do about init now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// It has time left, or no limit.
    Wait,
    /// Its time passed while the machine stood still: it has it again.
    Excused,
    /// Hung: to be ended.
    Hung,
}

/// init's promise. A new init has made none: its start may take as long
/// as the machine's devices do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Alive {
    /// Its limit in ticks, and the tick it runs out.
    promise: Option<(u64, u64)>,
}

impl Alive {
    /// init said it will say so again within `limit` ticks; 0: it will
    /// not, and is not to be waited for (it is switching the machine off).
    pub fn said(&mut self, now: u64, limit: u64) {
        self.promise = (limit != 0).then(|| (limit, now.saturating_add(limit)));
    }

    /// When to look again, if nothing is heard.
    pub fn deadline(&self) -> Option<u64> {
        self.promise.map(|(_, until)| until)
    }

    /// Nothing was heard, at tick `now`.
    pub fn silent(&mut self, now: u64) -> Verdict {
        match self.promise {
            Some((limit, until)) if now > until.saturating_add(AWAY) => {
                self.said(now, limit);
                Verdict::Excused
            }
            Some((_, until)) if now >= until => Verdict::Hung,
            _ => Verdict::Wait,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_init_is_waited_for_as_long_as_it_takes() {
        let mut alive = Alive::default();
        assert_eq!(alive.deadline(), None);
        assert_eq!(alive.silent(u64::MAX), Verdict::Wait);
    }

    #[test]
    fn one_silent_past_its_own_limit_is_hung() {
        let mut alive = Alive::default();
        alive.said(100, 3000);
        assert_eq!(alive.deadline(), Some(3100));
        assert_eq!(alive.silent(3099), Verdict::Wait);
        assert_eq!(alive.silent(3100), Verdict::Hung);
        assert_eq!(alive.silent(3100 + AWAY), Verdict::Hung);
        // Heard again in time: its time again; a longer job, a longer one.
        alive.said(3000, 3000);
        assert_eq!(alive.silent(3100), Verdict::Wait);
        alive.said(3001, 60_000);
        assert_eq!((alive.silent(50_000), alive.deadline()), (Verdict::Wait, Some(63_001)));
    }

    #[test]
    fn a_machine_that_stood_still_is_not_held_against_it_once() {
        let mut alive = Alive::default();
        alive.said(100, 3000);
        assert_eq!(alive.silent(3101 + AWAY), Verdict::Excused);
        assert_eq!(alive.deadline(), Some(6101 + AWAY));
        assert_eq!(alive.silent(6101 + AWAY), Verdict::Hung, "still silent, and the machine ran");
    }

    #[test]
    fn one_switching_the_machine_off_is_left_alone() {
        let mut alive = Alive::default();
        alive.said(100, 3000);
        alive.said(200, 0);
        assert_eq!(alive.deadline(), None);
        assert_eq!(alive.silent(1 << 40), Verdict::Wait);
        alive.said(u64::MAX - 1, 3000);
        assert_eq!(alive.deadline(), Some(u64::MAX));
    }
}
