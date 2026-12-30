//! Log off (login-screen-1; `docs/design/login-screen.md`, "Log off"):
//! the steps a session is ended by, and when each is taken - decided
//! here, done by the log-in, so the host tests the order and the times.
//!
//! ```text
//!   asked (the menu, Ctrl+Alt+Delete O)       the session's shell ended
//!     │ CloseWindows: each window asked,         │
//!     │ as its close box would                   │
//!     ▼ WindowsGone, or GRACE_MS                 │
//!   Cover (the chooser's restarts stopped, ◀─────┘
//!          the log-in screen over everything)
//!   SealStarts (init's SEAL on the bound start channel)
//!     ▼ Sealed (init served or refused all it had), or SEAL_MS
//!   LockRing (keyd's Lock), Term (SIGTERM to the session's group)
//!     ▼ the group counts none, or TERM_MS
//!   KillAll (the kernel's SEAL on the group: sealed, SIGKILL to all),
//!     again every KILL_POLL_MS
//!     ▼ it counts none (past KILL_MS: Stuck said, once, and on asking -
//!     never the next log-in while one of the session's runs)
//!   Finished
//! ```

use alloc::vec;
use alloc::vec::Vec;

/// How long the session's programs are given to close their windows
/// when the user logs off (an editor asks about unsaved work). The
/// user's to decide; 10 s recommended (login-screen-1).
pub const GRACE_MS: u64 = 10_000;
/// How long init's answer to SEAL is waited for. init answers once it
/// has served or refused what the channel had; past this the group is
/// sealed by the kernel anyway (KillAll), which refuses any late start.
pub const SEAL_MS: u64 = 2_000;
/// How long after SIGTERM before the group is sealed and killed, at most.
pub const TERM_MS: u64 = 2_000;
/// How long KillAll is asked again while the group still counts
/// processes before that is said (Stuck). The kernel ends a killed
/// process the next time it would run in user mode (or before its first
/// instruction), so this is only ever reached by a fault. Asked again
/// after it all the same: the next user is never asked in while a
/// process of this session runs (fail closed).
pub const KILL_MS: u64 = 5_000;
/// How often the group is counted after SIGTERM, and sealed and killed
/// again after KillAll, while it still counts processes.
pub const TERM_POLL_MS: u64 = 100;
pub const KILL_POLL_MS: u64 = 10;

/// What the log-in does, in order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Do {
    /// SESSION_CLOSE_WINDOWS on the session's hold.
    CloseWindows,
    /// The session's chooser no longer started again; the log-in screen
    /// up, busy ("logging off"), before anything ends.
    Cover,
    /// init's SEAL on the session's bound start channel; its answer is
    /// `sealed`.
    SealStarts,
    /// The user's key ring locked (keyd's Lock on the log-in's copy).
    LockRing,
    /// SIGTERM to the session's group.
    Term,
    /// The group counted (signal 0); the answer to `counted`.
    Count,
    /// The kernel's SEAL on the group: sealed for good, every process in
    /// it sent SIGKILL; its answer (how many had not ended) to `counted`.
    KillAll,
    /// KILL_MS is over and `left` processes are still counted: said, once
    /// (a fault); KillAll goes on.
    Stuck { left: u32 },
    /// The group counts none: nothing more to do.
    Finished,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Windows { until: u64 },
    Sealing { until: u64 },
    Term { until: u64 },
    Kill { until: u64, said: bool },
    Done,
}

/// One session's log off.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LogOff {
    phase: Phase,
}

impl LogOff {
    /// Begun at `now` (ms): `asked`, the user chose Log off (its windows
    /// are asked to close first); else the session's shell ended, and
    /// nothing is waited for.
    pub fn start(asked: bool, now: u64) -> (LogOff, Vec<Do>) {
        let mut off = LogOff { phase: Phase::Done };
        let steps = if asked {
            off.phase = Phase::Windows { until: now.saturating_add(GRACE_MS) };
            vec![Do::CloseWindows]
        } else {
            off.cover(now)
        };
        (off, steps)
    }

    fn cover(&mut self, now: u64) -> Vec<Do> {
        self.phase = Phase::Sealing { until: now.saturating_add(SEAL_MS) };
        vec![Do::Cover, Do::SealStarts]
    }

    fn term(&mut self, now: u64) -> Vec<Do> {
        self.phase = Phase::Term { until: now.saturating_add(TERM_MS) };
        vec![Do::LockRing, Do::Term, Do::Count]
    }

    fn kill(&mut self, now: u64) -> Vec<Do> {
        if !matches!(self.phase, Phase::Kill { .. }) {
            self.phase = Phase::Kill { until: now.saturating_add(KILL_MS), said: false };
        }
        vec![Do::KillAll]
    }

    /// When the log-in must act next (ms), at `now`, if nothing comes
    /// first: a deadline, or the next count (Term) or kill (Kill).
    pub fn due(&self, now: u64) -> Option<u64> {
        match self.phase {
            Phase::Windows { until } | Phase::Sealing { until } => Some(until),
            Phase::Term { until } => Some(until.min(now.saturating_add(TERM_POLL_MS))),
            Phase::Kill { .. } => Some(now.saturating_add(KILL_POLL_MS)),
            Phase::Done => None,
        }
    }

    pub fn finished(&self) -> bool {
        self.phase == Phase::Done
    }

    /// The display said the session has no window left.
    pub fn windows_gone(&mut self, now: u64) -> Vec<Do> {
        match self.phase {
            Phase::Windows { .. } => self.cover(now),
            _ => Vec::new(),
        }
    }

    /// init answered SEAL (or the channel's control end could not be
    /// written: init seals it itself when that end closes).
    pub fn sealed(&mut self, now: u64) -> Vec<Do> {
        match self.phase {
            Phase::Sealing { .. } => self.term(now),
            _ => Vec::new(),
        }
    }

    /// The group counted `left` processes (after Count or KillAll).
    pub fn counted(&mut self, left: u32, now: u64) -> Vec<Do> {
        match self.phase {
            // None left after SIGTERM: sealed and killed anyway - SIGKILL
            // reaches a group set APART, which signal 0 does not count,
            // and the seal is what refuses a late start.
            Phase::Term { .. } if left == 0 => self.kill(now),
            Phase::Kill { .. } if left == 0 => {
                self.phase = Phase::Done;
                vec![Do::Finished]
            }
            _ => Vec::new(),
        }
    }

    /// The time is `now` (ms); `left`, the group's last count.
    pub fn tick(&mut self, now: u64, left: u32) -> Vec<Do> {
        match self.phase {
            Phase::Windows { until } if now >= until => self.cover(now),
            // No answer to SEAL in time: on - the kernel's seal refuses
            // whatever init might still start.
            Phase::Sealing { until } if now >= until => self.term(now),
            Phase::Term { until } if now >= until => self.kill(now),
            Phase::Term { .. } => vec![Do::Count],
            Phase::Kill { until, said: false } if now >= until => {
                self.phase = Phase::Kill { until, said: true };
                vec![Do::Stuck { left }, Do::KillAll]
            }
            Phase::Kill { .. } => vec![Do::KillAll],
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Vec<Do> = Vec::new();

    #[test]
    fn asked_waits_for_the_windows_then_ends_the_rest_in_order() {
        let (mut off, steps) = LogOff::start(true, 1000);
        assert_eq!(steps, [Do::CloseWindows], "nothing covered yet: an editor may ask about its work");
        assert_eq!(off.due(1500), Some(1000 + GRACE_MS));
        assert_eq!(off.tick(1500, 9), NONE, "still the grace");
        assert_eq!(off.counted(0, 1500), NONE, "a count is not asked for yet");
        assert_eq!(off.sealed(1500), NONE, "nothing sealed before the cover");
        assert_eq!(off.windows_gone(2000), [Do::Cover, Do::SealStarts]);
        assert_eq!(off.windows_gone(2001), NONE, "once");
        assert_eq!(off.counted(0, 2002), NONE, "nothing ended before the starts are sealed");
        assert_eq!(off.sealed(2100), [Do::LockRing, Do::Term, Do::Count]);
        assert_eq!(off.sealed(2101), NONE, "once");
        assert_eq!(off.due(2100), Some(2100 + TERM_POLL_MS), "counted again soon");
        assert_eq!(off.due(2100 + TERM_MS - 10), Some(2100 + TERM_MS), "never past the deadline");
        assert_eq!(off.counted(3, 2200), NONE, "three still ending");
        assert_eq!(off.tick(2300, 3), [Do::Count]);
        assert_eq!(off.counted(0, 2400), [Do::KillAll], "none counted: sealed and killed anyway");
        assert_eq!(off.counted(0, 2401), [Do::Finished]);
        assert!(off.finished());
        assert_eq!(off.due(3000), None);
        assert_eq!(off.tick(u64::MAX, 0), NONE);
    }

    #[test]
    fn the_grace_and_the_seal_run_out() {
        let (mut off, _) = LogOff::start(true, 0);
        assert_eq!(off.tick(GRACE_MS, 5), [Do::Cover, Do::SealStarts]);
        let t = GRACE_MS + SEAL_MS;
        assert_eq!(off.tick(t - 1, 5), NONE);
        assert_eq!(off.tick(t, 5), [Do::LockRing, Do::Term, Do::Count], "init silent: on");
        // A program that ignores SIGTERM: killed when TERM_MS is over.
        assert_eq!(off.counted(1, t + 10), NONE);
        assert_eq!(off.tick(t + TERM_MS, 1), [Do::KillAll]);
        assert_eq!(off.counted(1, t + TERM_MS + 1), NONE);
        assert_eq!(off.tick(t + TERM_MS + 2, 1), [Do::KillAll], "again each tick");
        assert_eq!(off.counted(0, t + TERM_MS + 3), [Do::Finished]);
    }

    #[test]
    fn the_shell_ended_covers_at_once() {
        let (mut off, steps) = LogOff::start(false, 50);
        assert_eq!(steps, [Do::Cover, Do::SealStarts]);
        assert_eq!(off.windows_gone(60), NONE);
        assert_eq!(off.sealed(60), [Do::LockRing, Do::Term, Do::Count]);
        assert_eq!(off.counted(0, 60), [Do::KillAll]);
        assert_eq!(off.counted(0, 61), [Do::Finished]);
    }

    #[test]
    fn a_kill_that_does_not_land_is_said_and_asked_again() {
        let (mut off, _) = LogOff::start(false, 0);
        off.sealed(0);
        assert_eq!(off.tick(TERM_MS, 2), [Do::KillAll]);
        assert_eq!(off.tick(TERM_MS + KILL_MS - 1, 2), [Do::KillAll]);
        assert_eq!(off.due(TERM_MS + 1), Some(TERM_MS + 1 + KILL_POLL_MS));
        assert_eq!(off.tick(TERM_MS + KILL_MS, 2), [Do::Stuck { left: 2 }, Do::KillAll], "said once");
        assert_eq!(off.tick(TERM_MS + KILL_MS + 10, 2), [Do::KillAll], "and on: never the next user while it runs");
        assert!(!off.finished());
        assert_eq!(off.counted(0, TERM_MS + KILL_MS + 20), [Do::Finished]);
        assert!(off.finished());
    }
}
