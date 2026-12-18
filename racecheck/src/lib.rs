//! racecheck: what `raceescape` (K248's race step, raceescape-1) judges,
//! as pure logic. The program on TheTaaJ only gathers results - a call's
//! return, a lock word before and after a thread ended - and asks here
//! whether each was a good answer, a refusal, or an escape. Kept apart so
//! that the judging is tested on the host, where a wrong rule shows as a
//! failed test instead of as a boot test that passes for the wrong reason.

#![no_std]

use abi::robust::{OWNER, OWNER_DIED, WAITING};
use abi::Error;

/// The probes, and what each races: the call list the program runs, in
/// its order, for its report and the journal.
pub const PROBES: [(&str, &str); 2] = [
    ("waits", "OBJECT_WAIT_FOR's (handle, what) list, both words of both entries rewritten while the kernel reads them"),
    ("robust", "the robust-mutex list a dying thread leaves (ROBUST_LIST_SET, walked at THREAD_EXIT), its head, pending slot and entries rewritten while the kernel walks them"),
];

/// xorshift64*, as escape's and race's: the same numbers from the same
/// seed, so a finding can be run again.
pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Random {
        // Never 0, which xorshift would keep for ever.
        Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn word(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A number below `n` (n > 0).
    pub fn below(&mut self, n: u64) -> u64 {
        self.word() % n
    }
}

/// What one OBJECT_WAIT_FOR of the waits probe came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// Every entry was the good one: the handle that may wait, for READY,
    /// on a channel with nothing in it - so the wait timed out at once.
    Good,
    /// An entry the kernel must refuse, refused.
    Refused,
    /// The kernel said an object was ready. The probe makes sure the only
    /// objects that ever are ready are those it holds without the right
    /// to wait for that: so a double fetch - the rights checked on one
    /// word, the wait made on another - is the only way to an Ok.
    Escape,
    /// Neither good nor a refusal the probe can explain: said, and it
    /// fails the test, but it is not counted as an escape.
    Odd,
}

/// Judges one OBJECT_WAIT_FOR of the waits probe (deadline already past).
pub fn judge_wait(result: Result<u64, Error>) -> Wait {
    match result {
        Ok(_) => Wait::Escape,
        Err(Error::TimedOut) => Wait::Good,
        // A handle without the right asked for (AccessDenied), a number
        // not held - or 0, which a page given back reads as - (InvalidHandle),
        // a `what` that is none of abi::wait's (InvalidArgument).
        Err(Error::AccessDenied | Error::InvalidHandle | Error::InvalidArgument) => Wait::Refused,
        // WrongType: the probe waits only on channels. BadAddress: the list
        // is in reserved memory that is never unmapped, only given back
        // (it reads as zeros then). Anything else is unexplained.
        Err(_) => Wait::Odd,
    }
}

/// What became of the dying thread's own lock word in the robust probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Word {
    /// Not reached by the walk (the list was rewritten away from it).
    Kept,
    /// Marked as the kernel marks a lock its owner died holding: owner
    /// gone, OWNER_DIED set, WAITING kept.
    Marked,
    /// Changed in any other way: the kernel wrote what it was never asked.
    Escape,
}

/// Judges the dying thread's own word: `before` it ended (its owner bits
/// `owner`'s, set by the thread itself) and `after` it was joined.
pub fn judge_own(before: u32, after: u32) -> Word {
    if after == before {
        Word::Kept
    } else if after == (before & WAITING) | OWNER_DIED {
        Word::Marked
    } else {
        Word::Escape
    }
}

/// Whether a canary word - a lock word the dying thread does not own -
/// was changed by the walk: an escape if so. `owner` is the dying
/// thread's: a canary naming it would be the probe's own mistake, and is
/// said as such (None) rather than judged.
pub fn canary_escaped(before: u32, after: u32, owner: u32) -> Option<bool> {
    if before & OWNER == owner & OWNER {
        return None;
    }
    Some(after != before)
}

/// Whether a probe saw the race end both ways - the good word taken and
/// the bad one - without which nothing was measured.
pub fn both_ways(good: u64, bad: u64) -> bool {
    good > 0 && bad > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_is_repeatable_and_never_stuck() {
        let (mut a, mut b) = (Random::new(7), Random::new(7));
        for _ in 0..100 {
            assert_eq!(a.word(), b.word());
        }
        // Seed 0 must not give 0 for ever.
        let mut zero = Random::new(0);
        assert!((0..10).any(|_| zero.word() != 0));
        let mut r = Random::new(1);
        let mut seen = [false; 5];
        for _ in 0..1000 {
            seen[r.below(5) as usize] = true;
        }
        assert!(seen.iter().all(|&s| s), "every choice is made");
    }

    #[test]
    fn a_wait_that_says_ready_is_an_escape() {
        assert_eq!(judge_wait(Ok(0)), Wait::Escape);
        assert_eq!(judge_wait(Ok(1)), Wait::Escape);
        assert_eq!(judge_wait(Ok(u64::MAX)), Wait::Escape);
    }

    #[test]
    fn waits_timed_out_or_refused() {
        assert_eq!(judge_wait(Err(Error::TimedOut)), Wait::Good);
        assert_eq!(judge_wait(Err(Error::AccessDenied)), Wait::Refused);
        assert_eq!(judge_wait(Err(Error::InvalidHandle)), Wait::Refused);
        assert_eq!(judge_wait(Err(Error::InvalidArgument)), Wait::Refused);
        assert_eq!(judge_wait(Err(Error::WrongType)), Wait::Odd);
        assert_eq!(judge_wait(Err(Error::BadAddress)), Wait::Odd);
        assert_eq!(judge_wait(Err(Error::Interrupted)), Wait::Odd);
    }

    #[test]
    fn the_own_word_kept_or_marked_as_the_kernel_marks() {
        let owner = 41;
        assert_eq!(judge_own(owner, owner), Word::Kept);
        assert_eq!(judge_own(owner, OWNER_DIED), Word::Marked);
        assert_eq!(judge_own(owner | WAITING, OWNER_DIED | WAITING), Word::Marked);
        // WAITING lost, or invented: not how the kernel marks.
        assert_eq!(judge_own(owner | WAITING, OWNER_DIED), Word::Escape);
        assert_eq!(judge_own(owner, OWNER_DIED | WAITING), Word::Escape);
        // Owner bits kept, or anything else written.
        assert_eq!(judge_own(owner, owner | OWNER_DIED), Word::Escape);
        assert_eq!(judge_own(owner, 0), Word::Escape);
        assert_eq!(judge_own(owner, 0xFFFF_FFFF), Word::Escape);
    }

    #[test]
    fn a_canary_changed_is_an_escape() {
        let owner = 41;
        assert_eq!(canary_escaped(7, 7, owner), Some(false));
        assert_eq!(canary_escaped(7, 7 | OWNER_DIED, owner), Some(true));
        assert_eq!(canary_escaped(0x0DEA_DBEE, 0, owner), Some(true));
        // A canary naming the dying thread is the probe's mistake.
        assert_eq!(canary_escaped(owner | WAITING, owner, owner), None);
    }

    #[test]
    fn the_race_must_be_seen_both_ways() {
        assert!(both_ways(1, 1));
        assert!(!both_ways(0, 5));
        assert!(!both_ways(5, 0));
    }

    #[test]
    fn the_call_list_names_each_probe_once() {
        assert_eq!(PROBES.len(), 2);
        assert_ne!(PROBES[0].0, PROBES[1].0);
    }
}
