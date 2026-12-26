//! Whether a start is healthy, not just alive (J102, j102-pkg-1; MaK-WSL's
//! condition 1, mail 623).
//!
//! An update - a kernel tried, a set of packages, the system's programs -
//! is marked good only once the start it is tried in is healthy: every
//! service init must run reached running ("up"), and none of them failed
//! during pkgboot's grace after it. init says "up" to pkgboot only once
//! `running_all` holds, and answers pkgboot's "grace" with "good" only
//! if `healthy_after_grace` does; otherwise nothing is marked, the
//! loader falls back to the kernel before, and pkgboot puts the
//! packages before back at that start.
//!
//! The services init must run: those whose file's `when` lines hold on
//! this machine (not `absent`), not `start when-asked` (an
//! administrator's choice, sshd), and not stopped on request (K144).

/// What init knows of one service, for these rules.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// Its `when` lines do not hold here: not this machine's.
    pub absent: bool,
    /// `start when-asked`: runs only if kept on or asked.
    pub when_asked: bool,
    /// Stopped on request (K144).
    pub stopped: bool,
    /// A console session (`session`): the machine's shell.
    pub session: bool,
    /// init gave up on it: it ended too often, or could not be started.
    pub given_up: bool,
    /// It has a process now (started, and not waiting to be started
    /// again - for memory, or after quick ends).
    pub running: bool,
}

impl Seen {
    /// Whether init must run it.
    pub fn required(&self) -> bool {
        !self.absent && !self.when_asked && !self.stopped
    }
}

/// Every service init must run is running, and none was given up on.
pub fn running_all(services: impl IntoIterator<Item = Seen>) -> bool {
    services.into_iter().filter(Seen::required).all(|seen| seen.running && !seen.given_up)
}

/// Whether a service's end since "up" counts against the start
/// (`ends_since_up`): any end of a service init must run (`required`),
/// whatever its code - a daemon ending with 0 and started again failed
/// as much as one that crashed - but a console session's (`session`,
/// the machine's shell) user-like ends (`user_like`): its user ends it,
/// `exit 1` as much as `exit`. A session's fault still counts. `seen` as
/// it was when it ended; `code` its exit code; `by_watchdog` whether
/// init's watchdog stopped it.
pub fn end_counts(seen: Seen, code: i64, by_watchdog: bool) -> bool {
    seen.required() && !(seen.session && user_like(code, by_watchdog))
}

/// A session's end its user (or someone stopping it) made: `exit` with
/// any code, or one of the stops `crashes::stopped` lists (SIGTERM,
/// SIGKILL, process_kill) - not by init's watchdog. A fault is not: the
/// kernel's kill for a fault (KILLED), SIGSEGV, SIGILL, SIGBUS, SIGFPE,
/// SIGABRT, or any other signal's end.
pub fn user_like(code: i64, by_watchdog: bool) -> bool {
    let exited = abi::signal::of_exit_code(code).is_none() && code != abi::KILLED && code != abi::STOPPED;
    !by_watchdog && (exited || crate::crashes::stopped(code))
}

/// At the end of the grace: still `running_all`, and no service init
/// must run ended since "up" (`ends_since_up`: each end init restarted,
/// or gave up on, counted - a service that crashed and was started again
/// in the grace is a start that failed, whatever it does now).
pub fn healthy_after_grace(services: impl IntoIterator<Item = Seen>, ends_since_up: u32) -> bool {
    ends_since_up == 0 && running_all(services)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running() -> Seen {
        Seen { running: true, ..Seen::default() }
    }

    #[test]
    fn every_required_service_running_is_up() {
        assert!(running_all([running(), running()]));
        assert!(running_all([]));
        // One not running, or given up on: not up.
        assert!(!running_all([running(), Seen::default()]));
        assert!(!running_all([running(), Seen { given_up: true, ..running() }]));
        assert!(!running_all([Seen { given_up: true, ..Seen::default() }]));
    }

    #[test]
    fn services_init_need_not_run_are_not_waited_for() {
        for not_required in [Seen { absent: true, ..Seen::default() }, Seen { when_asked: true, ..Seen::default() }, Seen { stopped: true, given_up: true, ..Seen::default() }] {
            assert!(!not_required.required());
            assert!(running_all([running(), not_required]));
        }
        assert!(running().required());
    }

    #[test]
    fn an_end_in_the_grace_is_not_healthy() {
        assert!(healthy_after_grace([running()], 0));
        assert!(!healthy_after_grace([running()], 1));
        assert!(!healthy_after_grace([Seen::default()], 0));
        assert!(healthy_after_grace([Seen { absent: true, ..Seen::default() }, running()], 0));
    }

    #[test]
    fn only_a_required_service_failing_counts_as_an_end() {
        use abi::signal::{exit_code, SIGABRT, SIGBUS, SIGFPE, SIGILL, SIGKILL, SIGSEGV, SIGTERM};
        let faults = [abi::KILLED, exit_code(SIGSEGV), exit_code(SIGILL), exit_code(SIGBUS), exit_code(SIGFPE), exit_code(SIGABRT)];
        let user_ends = [0, 1, 2, -1, 130, abi::STOPPED, exit_code(SIGKILL), exit_code(SIGTERM)];
        // A required service's end, whatever its code: counted.
        for code in faults.iter().chain(&user_ends) {
            assert!(end_counts(running(), *code, false));
            assert!(end_counts(running(), *code, true));
        }
        // The machine's shell (`session`): `exit 1` is its user's, not
        // counted; a segfault is a fault, counted.
        let shell = Seen { session: true, ..running() };
        assert!(!end_counts(shell, 1, false));
        assert!(end_counts(shell, exit_code(SIGSEGV), false));
        for code in user_ends {
            assert!(!end_counts(shell, code, false), "the shell's end {code} counted");
            // Stopped by init's watchdog: hung, counted.
            assert!(end_counts(shell, code, true), "the watchdog's stop {code} not counted");
        }
        for code in faults {
            assert!(end_counts(shell, code, false), "the shell's fault {code} not counted");
        }
        // Services init need not run: never (sshd `start when-asked`, one
        // stopped on request, not this machine's).
        for not_required in [Seen { when_asked: true, ..running() }, Seen { stopped: true, ..running() }, Seen { absent: true, ..running() }] {
            assert!(!end_counts(not_required, exit_code(SIGSEGV), false));
            assert!(!end_counts(not_required, 1, true));
        }
    }
}
