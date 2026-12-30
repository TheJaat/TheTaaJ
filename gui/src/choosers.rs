//! One file chooser per session (K279, chooser-session-2): which chooser
//! a window's `Request::Choose` goes to, decided here and tested on the
//! host. The display keeps one `Routes` and asks it at every step of a
//! choice; it never decides by who logged in last.
//!
//! **Why.** chooser-session-1 kept the one machine-wide chooser to the
//! view of "who is at the keyboard" - a file the log-in writes, the last
//! session to start. With two sessions at once that over-granted: a user
//! logged in, then an administrator, and the user's still-open programs
//! chose through the whole disk.
//!
//! **What proves a window's session: the door it was opened through.**
//! A user's session is given its own `windows` (a channel the log-in
//! makes, handed by the registry's Give in place of the machine's), whose
//! receiving end - the session's *door* - the display holds and waits on
//! as it does on the machine's. A window opened through a session's door
//! is that session's for its whole life: the tag is the display's, taken
//! from the channel the OPEN came on, never from anything the program
//! says. A program cannot open a window through another session's door
//! (it has no copy of it), nor through the machine's (a user's session
//! has no `windows` but its own).
//!
//! **What a session is to the display:** its door, the sending end of
//! its own chooser's requests (a `chooser` process the log-in started
//! with that session's `files` - its view, nothing else), and its *hold*:
//! a channel end the log-in keeps for the session's life, so the other
//! end closing says the session ended - even if the log-in crashed.
//! Registered by the log-in on the display's session door (since
//! k279-door-1 a door of its own, `windows.sessions`, that only the
//! log-in is given: the display refuses SESSION on the machine's
//! `windows`); refused on a session's door, so a user cannot register a
//! session of their own (or nest one).
//!
//! **When a session ends** (its hold closed): every choice of its windows
//! not yet answered is answered `Cancelled` and its channel closed (the
//! chooser gives up, a `NAME.saving` is removed) - nothing is handed out
//! after the end. Its windows may stay open (a program that outlives its
//! session), but a choice from them is refused from then on: `Ended`,
//! never the machine's chooser.
//!
//! **A window whose session is not known** - one a display started again
//! brought back from the hold (K204) without a session with it - is
//! refused too (`Unknown`): failing closed, never falling back to the
//! machine's chooser, which has the whole disk.
//!
//! The machine's door (the registry's `windows`: init's programs, the
//! administrator's session, which has every name) keeps the machine's
//! chooser, with the whole disk, as before.

use alloc::vec::Vec;

use crate::desktop::Id;

/// A session's number in the display, from 1; never used again.
pub type SessionId = u32;

/// Sessions registered at once, at most: each adds two waits (its door
/// and its hold) to the display's list.
pub const SESSIONS_MAX: usize = 4;

/// Where a window was opened, as the display saw it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Door {
    /// The machine's door: init's programs, an administrator's session.
    Machine,
    /// A session's own door.
    Session(SessionId),
}

/// Why a choice is not passed to any chooser.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refusal {
    /// The window's session has ended.
    Ended,
    /// The window's session is not known (brought back after a restart
    /// with nothing saying whose it is, or never seen opening).
    Unknown,
    /// The machine has no chooser.
    NoChooser,
    /// The window's session's own chooser ended (crashed, or exited)
    /// while the session lives (TheJat-WSL's review point 3): refused,
    /// never the machine's chooser.
    ChooserGone,
}

/// Which chooser a window's choice goes to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Route<H> {
    /// The machine's chooser (the whole disk), if there is one.
    Machine(H),
    /// The chooser of the window's own session.
    Session { session: SessionId, chooser: H },
    Refused(Refusal),
}

/// Why a session was not registered.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotRegistered {
    /// It came through a session's door, not the machine's.
    FromSession,
    /// SESSIONS_MAX are registered.
    Full,
    /// One of its handles is another session's already: two sessions
    /// never share a door, a chooser or a hold.
    Shared,
    /// A chooser started again (`chooser_again`) for a session that is
    /// not live: ended, or never registered.
    Unknown,
}

impl NotRegistered {
    /// The byte the display answers on the hold (gui::protocol).
    pub fn why(self) -> u8 {
        match self {
            NotRegistered::FromSession => crate::protocol::SESSION_FROM_SESSION,
            NotRegistered::Full => crate::protocol::SESSION_FULL,
            NotRegistered::Shared => crate::protocol::SESSION_SHARED,
            NotRegistered::Unknown => crate::protocol::SESSION_UNKNOWN,
        }
    }
}

/// A session, as the display holds it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Session<H> {
    pub id: SessionId,
    /// Its windows' door (receiving end).
    pub door: H,
    /// Its chooser's requests (sending end).
    pub chooser: H,
    /// Closed by the other side when the session ends.
    pub hold: H,
}

/// A choice passed to a chooser and not over yet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Pending {
    window: Id,
    door: Door,
}

/// The display's routing of choices.
pub struct Routes<H> {
    machine: Option<H>,
    sessions: Vec<Session<H>>,
    /// Sessions that ended (their windows are refused).
    ended: Vec<SessionId>,
    /// The door each window came through. A window not here is not
    /// known.
    windows: Vec<(Id, Door)>,
    pending: Vec<Pending>,
    /// Sessions whose own chooser ended while they live.
    chooserless: Vec<SessionId>,
    /// The next session number: never one given before, across a
    /// display's restarts too (`next_number`, `resume_numbering`).
    next: SessionId,
}

impl<H: Copy + Eq> Routes<H> {
    /// The machine's chooser's requests, if there is one (startup handle
    /// 11).
    pub fn new(machine: Option<H>) -> Routes<H> {
        Routes { machine, sessions: Vec::new(), ended: Vec::new(), windows: Vec::new(), pending: Vec::new(), chooserless: Vec::new(), next: 1 }
    }

    /// How many windows came through `door` and are open (k125-lock-1:
    /// a session's limit).
    pub fn count(&self, door: Door) -> usize {
        self.windows.iter().filter(|&&(_, came)| came == door).count()
    }

    /// The windows that came through `door` and are open, oldest first
    /// (login-screen-1: a session's, each asked to close at its log off,
    /// and closed by the display when the session ends). A session's are
    /// still known after it ended (`end`), until each closes.
    pub fn windows_of(&self, door: Door) -> Vec<Id> {
        self.windows.iter().filter(|&&(_, came)| came == door).map(|&(w, _)| w).collect()
    }

    /// The sessions registered and not ended.
    pub fn sessions(&self) -> &[Session<H>] {
        &self.sessions
    }

    /// A session registered: its door, its chooser, its hold - sent on
    /// `came_through`, which must not be a session's door (the display
    /// passes `Machine` for its session door, `windows.sessions`, and
    /// refuses SESSION on the machine's `windows` before asking).
    pub fn register(&mut self, came_through: Door, door: H, chooser: H, hold: H) -> Result<SessionId, NotRegistered> {
        if came_through != Door::Machine {
            return Err(NotRegistered::FromSession);
        }
        // Every number used: never wrapped round to an old one.
        if self.next == SessionId::MAX {
            return Err(NotRegistered::Full);
        }
        let id = self.next;
        self.add(id, door, chooser, hold)?;
        self.next += 1;
        Ok(id)
    }

    /// The next session number this display would give: kept in the
    /// display's hold after every registration (`resume_numbering`
    /// takes it back), so that no number is given twice across a
    /// restart (TheJat-WSL's review of chooser-session-2, mail 325).
    pub fn next_number(&self) -> SessionId {
        self.next
    }

    /// A display started again: its numbers go on from where the one
    /// before stopped, never from 1 again. `kept_next` is the number the
    /// one before kept (`next_number`); `seen` is every session number
    /// still written anywhere in the hold - a kept session's, a kept
    /// window's door's. The next number is above all of them, so even a
    /// hold that lost `kept_next` (a keep init's full queue refused)
    /// gives no number a kept window still carries. A hold lost entirely
    /// brings no window back, so then nothing can collide.
    pub fn resume_numbering(&mut self, kept_next: Option<SessionId>, seen: impl IntoIterator<Item = SessionId>) {
        let above_seen = seen.into_iter().map(|id| id.saturating_add(1)).max().unwrap_or(1);
        self.next = self.next.max(kept_next.unwrap_or(1)).max(above_seen);
    }

    /// A window a display before this one kept, back with the door kept
    /// beside it (`None`: none was). True if it is known again, so its
    /// kept door stays. False - no door kept, or its session did not
    /// come back - it is not known (its choices refused), and the
    /// display forgets the door kept for it: nothing left in the hold
    /// can tag it with a session later, under any number (mail 325).
    pub fn window_back(&mut self, window: Id, kept: Option<Door>) -> bool {
        match kept {
            Some(door) => {
                self.opened(window, door);
                self.door(window).is_some()
            }
            None => {
                self.windows.retain(|&(w, _)| w != window);
                false
            }
        }
    }

    /// A session a display before this one had registered, back from
    /// the display's hold (K204) under its own number - so the windows
    /// kept with that number are its windows again. Refused as
    /// `register` refuses, and if the number is in use or has ended.
    pub fn restore(&mut self, id: SessionId, door: H, chooser: H, hold: H) -> Result<(), NotRegistered> {
        if id == 0 || self.ended.contains(&id) || self.sessions.iter().any(|s| s.id == id) {
            return Err(NotRegistered::Shared);
        }
        self.add(id, door, chooser, hold)?;
        self.next = self.next.max(id + 1);
        Ok(())
    }

    fn add(&mut self, id: SessionId, door: H, chooser: H, hold: H) -> Result<(), NotRegistered> {
        if self.sessions.len() >= SESSIONS_MAX {
            return Err(NotRegistered::Full);
        }
        // Handle numbers, not objects (mail 325, point 2): the kernel
        // has no call saying whether two handles name one object, and a
        // received handle always gets a new number. So this catches a
        // number the display already holds registered again (a display
        // bug), not a sender passing one channel twice - which can only
        // confuse that sender's own session.
        let mine = [door, chooser, hold];
        let distinct = mine.iter().enumerate().all(|(at, h)| !mine[..at].contains(h));
        let taken = self.sessions.iter().any(|s| [s.door, s.chooser, s.hold].iter().any(|h| mine.contains(h))) || self.machine.is_some_and(|m| mine.contains(&m));
        if !distinct || taken {
            return Err(NotRegistered::Shared);
        }
        self.sessions.push(Session { id, door, chooser, hold });
        Ok(())
    }

    /// Which session a chooser's requests' channel is (the display waits
    /// on it to see the chooser end).
    pub fn chooser_of(&self, chooser: H) -> Option<SessionId> {
        self.sessions.iter().find(|s| s.chooser == chooser).map(|s| s.id)
    }

    /// A session's own chooser ended while the session lives (review
    /// point 3): its windows' choices are refused from now on
    /// (`ChooserGone`) - never sent to the machine's chooser. Returns the
    /// windows whose choices were pending, each to be answered
    /// `Cancelled`, and the chooser's handle, for the display to close.
    pub fn chooser_ended(&mut self, id: SessionId) -> Option<(H, Vec<Id>)> {
        let chooser = self.sessions.iter().find(|s| s.id == id)?.chooser;
        if !self.chooserless.contains(&id) {
            self.chooserless.push(id);
        }
        Some((chooser, self.take_pending(id)))
    }

    /// A live session's chooser started again by its log-in, after the
    /// one before ended (K279, k279-restart-1): `chooser` (the new one's
    /// requests) takes its place, and the session's windows choose
    /// through it again - `ChooserGone` is over. Returns the old one's
    /// handle, for the display to close, and the windows whose choices
    /// were pending on it - each to be answered `Cancelled`: the old
    /// chooser is gone (the log-in saw its process end), so nothing it
    /// had open can be answered, whether or not the display had seen its
    /// channel close yet. Refused (`Shared`) if `chooser` is a handle the
    /// display holds already, and (`Unknown`) for a session not live -
    /// an ended session is never brought back by a new chooser.
    pub fn chooser_again(&mut self, id: SessionId, chooser: H) -> Result<(H, Vec<Id>), NotRegistered> {
        if !self.sessions.iter().any(|s| s.id == id) {
            return Err(NotRegistered::Unknown);
        }
        let taken = self.sessions.iter().any(|s| [s.door, s.chooser, s.hold].contains(&chooser)) || self.machine == Some(chooser);
        if taken {
            return Err(NotRegistered::Shared);
        }
        let session = self.sessions.iter_mut().find(|s| s.id == id).ok_or(NotRegistered::Unknown)?;
        let old = core::mem::replace(&mut session.chooser, chooser);
        self.chooserless.retain(|&s| s != id);
        Ok((old, self.take_pending(id)))
    }

    /// Whether a live session's own chooser is still taken to be there.
    pub fn has_chooser(&self, id: SessionId) -> bool {
        self.sessions.iter().any(|s| s.id == id) && !self.chooserless.contains(&id)
    }

    fn take_pending(&mut self, id: SessionId) -> Vec<Id> {
        let mut cancelled = Vec::new();
        self.pending.retain(|p| {
            let mine = p.door == Door::Session(id);
            if mine {
                cancelled.push(p.window);
            }
            !mine
        });
        cancelled
    }

    /// Which door a handle the display waits on is: a session's.
    pub fn door_of(&self, door: H) -> Option<SessionId> {
        self.sessions.iter().find(|s| s.door == door).map(|s| s.id)
    }

    /// Which session a hold is.
    pub fn hold_of(&self, hold: H) -> Option<SessionId> {
        self.sessions.iter().find(|s| s.hold == hold).map(|s| s.id)
    }

    /// A window opened through `door` (or brought back from the hold
    /// with the door it was kept with).
    pub fn opened(&mut self, window: Id, door: Door) {
        self.windows.retain(|&(w, _)| w != window);
        // A session's door that is not live is not a door to open by.
        if let Door::Session(s) = door {
            if !self.sessions.iter().any(|x| x.id == s) {
                return;
            }
        }
        self.windows.push((window, door));
    }

    /// The door a window came through, if known: kept with the window
    /// when the display keeps it (K204).
    pub fn door(&self, window: Id) -> Option<Door> {
        self.windows.iter().find(|&&(w, _)| w == window).map(|&(_, d)| d)
    }

    /// A window closed: forgotten, with a choice it had.
    pub fn closed(&mut self, window: Id) {
        self.windows.retain(|&(w, _)| w != window);
        self.pending.retain(|p| p.window != window);
    }

    /// Where `window`'s choice would go now.
    pub fn route(&self, window: Id) -> Route<H> {
        match self.door(window) {
            None => Route::Refused(Refusal::Unknown),
            Some(Door::Machine) => match self.machine {
                Some(chooser) => Route::Machine(chooser),
                None => Route::Refused(Refusal::NoChooser),
            },
            Some(Door::Session(id)) => match self.sessions.iter().find(|s| s.id == id) {
                Some(_) if self.chooserless.contains(&id) => Route::Refused(Refusal::ChooserGone),
                Some(session) => Route::Session { session: id, chooser: session.chooser },
                None if self.ended.contains(&id) => Route::Refused(Refusal::Ended),
                None => Route::Refused(Refusal::Unknown),
            },
        }
    }

    /// `window`'s choice begun: where it goes, now pending - or refused.
    pub fn begin(&mut self, window: Id) -> Route<H> {
        let route = self.route(window);
        if let (Route::Machine(_) | Route::Session { .. }, Some(door)) = (route, self.door(window)) {
            self.pending.retain(|p| p.window != window);
            self.pending.push(Pending { window, door });
        }
        route
    }

    /// A chooser answered `window`'s choice: true if what it sends may
    /// be handed to the window - its choice is pending and its session
    /// is live. False: the file that came with it is closed, not given.
    pub fn deliver(&self, window: Id) -> bool {
        let Some(pending) = self.pending.iter().find(|p| p.window == window) else { return false };
        // The window still came through the door the choice was routed by.
        self.door(window) == Some(pending.door)
            && match pending.door {
                Door::Machine => true,
                Door::Session(id) => self.sessions.iter().any(|s| s.id == id) && !self.chooserless.contains(&id),
            }
    }

    /// `window`'s choice over (answered and done, given up, refused).
    pub fn over(&mut self, window: Id) {
        self.pending.retain(|p| p.window != window);
    }

    /// A session ended (its hold closed): no longer registered, its
    /// windows refused from now on. Returns its handles, for the display
    /// to close, and the windows whose choices were pending - each to be
    /// answered `Cancelled`, its channel told ABANDONED and closed.
    pub fn end(&mut self, id: SessionId) -> Option<(Session<H>, Vec<Id>)> {
        let at = self.sessions.iter().position(|s| s.id == id)?;
        let session = self.sessions.remove(at);
        self.ended.push(id);
        self.chooserless.retain(|&s| s != id);
        let cancelled = self.take_pending(id);
        Some((session, cancelled))
    }
}

/// A session's chooser is started again after it ends, at most this
/// many times in `CHOOSER_RESTART_WINDOW_SECONDS` (k279-restart-1) - as
/// init does for a service (servicefile: 5 restarts in 30 s unless its
/// file says): one that keeps crashing is a bug to see, not to hide in a
/// tight loop. After that its session's choices stay refused
/// (`ChooserGone`) until the session ends, as before restarts existed.
pub const CHOOSER_RESTARTS_MAX: usize = 5;
/// The time those restarts are counted in, in seconds.
pub const CHOOSER_RESTART_WINDOW_SECONDS: u64 = 30;

/// When a session's chooser may be started again (k279-restart-1): the
/// log-in keeps one per session and asks it each time the chooser's
/// process ends. Times are ticks, from the caller's clock.
pub struct ChooserRestarts {
    /// The ticks of the restarts within the window, oldest first.
    recent: Vec<u64>,
    /// The window, in ticks.
    window: u64,
    given_up: bool,
}

impl ChooserRestarts {
    /// `ticks_per_second`: the caller's clock (abi::TICKS_PER_SECOND).
    pub fn new(ticks_per_second: u64) -> ChooserRestarts {
        ChooserRestarts { recent: Vec::new(), window: CHOOSER_RESTART_WINDOW_SECONDS.saturating_mul(ticks_per_second), given_up: false }
    }

    /// The chooser ended at `now`: true if it is to be started again
    /// (counted), false if it has ended too often - then never again for
    /// this session: giving up is for good, so a chooser that crashes at
    /// once is not retried each window for the session's whole life.
    pub fn again(&mut self, now: u64) -> bool {
        if self.given_up {
            return false;
        }
        self.recent.retain(|&at| now.saturating_sub(at) < self.window);
        if self.recent.len() >= CHOOSER_RESTARTS_MAX {
            self.given_up = true;
            return false;
        }
        self.recent.push(now);
        true
    }

    /// True once `again` has said no.
    pub fn given_up(&self) -> bool {
        self.given_up
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    // Handles as numbers: the machine's chooser 11; session A's door,
    // chooser and hold 20, 21, 22; session B's 30, 31, 32.
    const MACHINE: u64 = 11;

    fn two_sessions() -> (Routes<u64>, SessionId, SessionId) {
        let mut routes = Routes::new(Some(MACHINE));
        let a = routes.register(Door::Machine, 20, 21, 22).unwrap();
        let b = routes.register(Door::Machine, 30, 31, 32).unwrap();
        (routes, a, b)
    }

    #[test]
    fn a_window_of_a_session_is_served_by_that_sessions_chooser_only() {
        let (mut routes, a, b) = two_sessions();
        assert_eq!(routes.door_of(20), Some(a));
        assert_eq!(routes.door_of(30), Some(b));
        routes.opened(1, Door::Session(a));
        routes.opened(2, Door::Session(b));
        routes.opened(3, Door::Machine);
        assert_eq!(routes.route(1), Route::Session { session: a, chooser: 21 });
        assert_eq!(routes.route(2), Route::Session { session: b, chooser: 31 });
        assert_eq!(routes.route(3), Route::Machine(MACHINE));
        // Never another's: A's window gets neither B's chooser nor the machine's.
        for w in [1, 2] {
            let Route::Session { chooser, .. } = routes.route(w) else { panic!("window {w}: {:?}", routes.route(w)) };
            assert_ne!(chooser, MACHINE);
        }
    }

    /// The over-grant of chooser-session-1: a user logs in, then an
    /// administrator. The user's open window must keep the user's
    /// chooser - the administrator's log-in changes nothing for it.
    #[test]
    fn a_later_administrators_log_in_does_not_widen_a_users_open_chooser() {
        let mut routes = Routes::new(Some(MACHINE));
        let user = routes.register(Door::Machine, 20, 21, 22).unwrap();
        routes.opened(1, Door::Session(user));
        assert_eq!(routes.begin(1), Route::Session { session: user, chooser: 21 });
        // The administrator logs in: their session has every name, so its
        // windows come through the machine's door (chooser 11, the whole
        // disk); a session of theirs registered too changes nothing.
        let admin = routes.register(Door::Machine, 40, 41, 42).unwrap();
        routes.opened(5, Door::Machine);
        routes.opened(6, Door::Session(admin));
        assert_eq!(routes.route(1), Route::Session { session: user, chooser: 21 }, "the user's window must keep the user's chooser");
        assert!(routes.deliver(1));
        routes.over(1);
        assert_eq!(routes.begin(1), Route::Session { session: user, chooser: 21 });
        assert_eq!(routes.route(5), Route::Machine(MACHINE));
        assert_eq!(routes.route(6), Route::Session { session: admin, chooser: 41 });
        // And after the administrator's session ends, still the user's.
        routes.end(admin).unwrap();
        assert_eq!(routes.route(1), Route::Session { session: user, chooser: 21 });
    }

    #[test]
    fn a_window_whose_session_ended_gets_nothing() {
        let (mut routes, a, b) = two_sessions();
        routes.opened(1, Door::Session(a));
        routes.opened(2, Door::Session(b));
        assert!(matches!(routes.begin(1), Route::Session { .. }));
        assert!(matches!(routes.begin(2), Route::Session { .. }));
        assert_eq!(routes.hold_of(22), Some(a));
        let (session, cancelled) = routes.end(a).unwrap();
        assert_eq!(session, Session { id: a, door: 20, chooser: 21, hold: 22 });
        // Its open choice is answered Cancelled; an answer that comes
        // after anyway is not handed out.
        assert_eq!(cancelled, vec![1]);
        assert!(!routes.deliver(1));
        // A new choice from its window: refused, never the machine's.
        assert_eq!(routes.begin(1), Route::Refused(Refusal::Ended));
        assert!(!routes.deliver(1));
        // Its door is no door now: a window "opened" through it is not known.
        assert_eq!(routes.door_of(20), None);
        routes.opened(9, Door::Session(a));
        assert_eq!(routes.route(9), Route::Refused(Refusal::Unknown));
        // B is untouched: its choice still pending and deliverable.
        assert!(routes.deliver(2));
        assert_eq!(routes.route(2), Route::Session { session: b, chooser: 31 });
        // Ending twice does nothing.
        assert!(routes.end(a).is_none());
        // Its windows still known by their door (login-screen-1: the
        // display closes them), B's apart; gone as each closes.
        assert_eq!(routes.windows_of(Door::Session(a)), vec![1]);
        assert_eq!(routes.windows_of(Door::Session(b)), vec![2]);
        routes.closed(1);
        assert!(routes.windows_of(Door::Session(a)).is_empty());
        assert!(routes.windows_of(Door::Machine).is_empty());
    }

    #[test]
    fn two_choosers_never_share_state() {
        let (mut routes, a, b) = two_sessions();
        // No handle of one session is another's, nor the machine's.
        assert_eq!(routes.register(Door::Machine, 50, 21, 52), Err(NotRegistered::Shared));
        assert_eq!(routes.register(Door::Machine, 50, MACHINE, 52), Err(NotRegistered::Shared));
        assert_eq!(routes.register(Door::Machine, 50, 50, 52), Err(NotRegistered::Shared));
        assert_eq!(routes.register(Door::Machine, 30, 51, 52), Err(NotRegistered::Shared));
        // Each session's pending choices are its own: ending A ends only A's.
        routes.opened(1, Door::Session(a));
        routes.opened(2, Door::Session(b));
        routes.begin(1);
        routes.begin(2);
        let (_, cancelled) = routes.end(b).unwrap();
        assert_eq!(cancelled, vec![2]);
        assert!(routes.deliver(1));
        // Session numbers are never used again: a new session is not the
        // ended one, and B's windows do not become its.
        let c = routes.register(Door::Machine, 30, 31, 32).unwrap();
        assert_ne!(c, b);
        assert_eq!(routes.route(2), Route::Refused(Refusal::Ended));
    }

    /// TheJat-WSL's review point 3: a session's chooser that crashes or
    /// exits while its session lives - its open choices are answered
    /// Cancelled, and later ones refused, never the machine's chooser.
    #[test]
    fn a_sessions_chooser_ending_cancels_its_choices_and_never_falls_back() {
        let (mut routes, a, b) = two_sessions();
        routes.opened(1, Door::Session(a));
        routes.opened(2, Door::Session(b));
        routes.opened(3, Door::Machine);
        routes.begin(1);
        routes.begin(2);
        routes.begin(3);
        assert_eq!(routes.chooser_of(21), Some(a));
        assert!(routes.has_chooser(a));
        let (chooser, cancelled) = routes.chooser_ended(a).unwrap();
        assert_eq!((chooser, cancelled), (21, vec![1]));
        assert!(!routes.has_chooser(a));
        assert!(routes.has_chooser(b));
        assert!(!routes.deliver(1), "a late answer of the dead chooser is not handed out");
        assert_eq!(routes.begin(1), Route::Refused(Refusal::ChooserGone));
        assert_eq!(routes.route(1), Route::Refused(Refusal::ChooserGone));
        // Not another's: B's and the machine's choices go on.
        assert!(routes.deliver(2));
        assert!(routes.deliver(3));
        assert_eq!(routes.route(2), Route::Session { session: b, chooser: 31 });
        assert_eq!(routes.route(3), Route::Machine(MACHINE));
        // The session itself still lives (its windows open, its door
        // waited on) until its hold closes; then it ends as any.
        assert_eq!(routes.door_of(20), Some(a));
        assert!(routes.end(a).is_some());
        assert_eq!(routes.route(1), Route::Refused(Refusal::Ended));
        assert!(routes.chooser_ended(a).is_none());
    }

    /// A display started again (K204): the sessions and each window's
    /// door come back from its hold under their own numbers; a window
    /// whose session did not come back is refused, never the machine's.
    #[test]
    fn a_restarted_display_keeps_routing_or_refuses() {
        let mut routes = Routes::new(Some(MACHINE));
        assert_eq!(routes.restore(3, 20, 21, 22), Ok(()));
        routes.opened(1, Door::Session(3));
        routes.opened(2, Door::Session(2)); // its session was not kept
        routes.opened(4, Door::Machine);
        assert_eq!(routes.route(1), Route::Session { session: 3, chooser: 21 });
        assert_eq!(routes.route(2), Route::Refused(Refusal::Unknown));
        assert_eq!(routes.route(4), Route::Machine(MACHINE));
        // A new session never takes a kept number.
        assert_eq!(routes.register(Door::Machine, 30, 31, 32), Ok(4));
        assert_eq!(routes.restore(3, 40, 41, 42), Err(NotRegistered::Shared), "a number in use");
        assert_eq!(routes.restore(5, 20, 41, 42), Err(NotRegistered::Shared), "a handle in use");
        assert_eq!(routes.restore(0, 50, 51, 52), Err(NotRegistered::Shared));
        routes.end(3).unwrap();
        assert_eq!(routes.restore(3, 50, 51, 52), Err(NotRegistered::Shared), "an ended number");
    }

    /// The display's hold, as a restart sees it: the next number kept,
    /// the sessions kept, and each window's kept door.
    #[derive(Default)]
    struct KeptHold {
        next: Option<SessionId>,
        sessions: Vec<(SessionId, u64, u64, u64)>,
        doors: Vec<(Id, Door)>,
    }

    impl KeptHold {
        /// A session registered, kept as the display keeps it.
        fn register(&mut self, routes: &mut Routes<u64>, handles: (u64, u64, u64)) -> SessionId {
            let id = routes.register(Door::Machine, handles.0, handles.1, handles.2).unwrap();
            self.next = Some(routes.next_number());
            self.sessions.push((id, handles.0, handles.1, handles.2));
            id
        }

        /// A display started again, as `restore_sessions` and
        /// `restore_windows` do it: the numbering first, the sessions,
        /// then each window with its kept door - a door not known
        /// again forgotten.
        fn restart(&mut self) -> Routes<u64> {
            let mut routes = Routes::new(Some(MACHINE));
            let seen: Vec<SessionId> = self
                .sessions
                .iter()
                .map(|s| s.0)
                .chain(self.doors.iter().filter_map(|&(_, door)| match door {
                    Door::Session(id) => Some(id),
                    Door::Machine => None,
                }))
                .collect();
            routes.resume_numbering(self.next, seen);
            self.sessions.retain(|&(id, door, chooser, hold)| routes.restore(id, door, chooser, hold).is_ok());
            self.doors.retain(|&(window, door)| routes.window_back(window, Some(door)));
            routes
        }
    }

    /// TheJat-WSL's review of chooser-session-2 (mail 325, MEDIUM): a
    /// window left from an ended session must never become a later
    /// session's after a restart. bob's session 1 ends with his window
    /// W open; the display restarts with no session back (W refused);
    /// carol logs in; the display restarts again with carol's session:
    /// W must stay refused, never routed to carol's chooser.
    #[test]
    fn a_window_of_a_session_not_back_never_becomes_a_later_sessions() {
        const W: Id = 7;
        const X: Id = 8;
        let mut hold = KeptHold::default();
        let mut routes = Routes::new(Some(MACHINE));
        let bob = hold.register(&mut routes, (20, 21, 22));
        routes.opened(W, Door::Session(bob));
        hold.doors.push((W, Door::Session(bob)));
        // bob's session ends; W stays open (its door kept with it).
        routes.end(bob).unwrap();
        hold.sessions.retain(|s| s.0 != bob);
        // The first restart: no session back. W refused, and its door
        // forgotten - nothing left to tag it with later (half a).
        let mut routes = hold.restart();
        assert_eq!(routes.route(W), Route::Refused(Refusal::Unknown));
        assert!(!hold.doors.iter().any(|&(w, _)| w == W), "the door of a window whose session is not back must be forgotten");
        // carol logs in: never bob's number again (half b).
        let carol = hold.register(&mut routes, (30, 31, 32));
        assert_ne!(carol, bob, "a session number must never be given twice across a restart");
        routes.opened(X, Door::Session(carol));
        hold.doors.push((X, Door::Session(carol)));
        // The second restart: carol's session and her window come back;
        // W stays refused, never carol's.
        let routes = hold.restart();
        assert_eq!(routes.route(X), Route::Session { session: carol, chooser: 31 });
        assert_eq!(routes.route(W), Route::Refused(Refusal::Unknown), "W must never be routed to a later session's chooser");
        // A hold that lost the kept number still gives none a kept
        // window carries: above every number seen.
        let mut lost: Routes<u64> = Routes::new(Some(MACHINE));
        lost.resume_numbering(None, [7, 3]);
        assert_eq!(lost.register(Door::Machine, 40, 41, 42), Ok(8));
        // And a kept number above them all is kept to.
        let mut kept: Routes<u64> = Routes::new(Some(MACHINE));
        kept.resume_numbering(Some(12), [7]);
        assert_eq!(kept.register(Door::Machine, 40, 41, 42), Ok(12));
        // No door kept at all: not known, and nothing to keep.
        assert!(!kept.window_back(9, None));
        assert_eq!(kept.route(9), Route::Refused(Refusal::Unknown));
    }

    /// TheJat-WSL's review point 4: the fifth session is refused as
    /// full, with the byte the log-in shows the user why.
    #[test]
    fn the_fifth_session_is_refused_as_full() {
        let mut routes: Routes<u64> = Routes::new(Some(MACHINE));
        for n in 0..SESSIONS_MAX as u64 {
            routes.register(Door::Machine, 100 + 10 * n, 101 + 10 * n, 102 + 10 * n).unwrap();
        }
        let fifth = routes.register(Door::Machine, 200, 201, 202);
        assert_eq!(fifth, Err(NotRegistered::Full));
        assert_eq!(NotRegistered::Full.why(), crate::protocol::SESSION_FULL);
        let mut out = [0u8; 5];
        let n = crate::protocol::SessionAnswer::Refused(NotRegistered::Full.why()).encode(&mut out);
        assert_eq!(&out[..n], &[2, crate::protocol::SESSION_FULL]);
        // One ends: there is room again.
        routes.end(1).unwrap();
        assert!(routes.register(Door::Machine, 200, 201, 202).is_ok());
    }

    #[test]
    fn a_session_is_registered_only_through_the_machines_door() {
        let (mut routes, a, _) = two_sessions();
        assert_eq!(routes.register(Door::Session(a), 60, 61, 62), Err(NotRegistered::FromSession));
        routes.register(Door::Machine, 60, 61, 62).unwrap();
        routes.register(Door::Machine, 70, 71, 72).unwrap();
        assert_eq!(routes.register(Door::Machine, 80, 81, 82), Err(NotRegistered::Full));
    }

    #[test]
    fn a_window_not_known_is_refused_not_given_the_machines_chooser() {
        let (mut routes, a, _) = two_sessions();
        // Brought back after a restart with nothing saying whose it is.
        assert_eq!(routes.route(7), Route::Refused(Refusal::Unknown));
        assert_eq!(routes.begin(7), Route::Refused(Refusal::Unknown));
        assert!(!routes.deliver(7));
        // Closed and its number given to a machine window: the old tag is gone.
        routes.opened(8, Door::Session(a));
        routes.begin(8);
        routes.closed(8);
        assert!(!routes.deliver(8));
        routes.opened(8, Door::Machine);
        assert_eq!(routes.route(8), Route::Machine(MACHINE));
        assert!(!routes.deliver(8), "the closed window's choice is not the new one's");
        // No machine chooser: refused, not anything else.
        let mut none: Routes<u64> = Routes::new(None);
        none.opened(1, Door::Machine);
        assert_eq!(none.route(1), Route::Refused(Refusal::NoChooser));
    }

    /// k279-restart-1: a session's chooser that crashed, started again by
    /// its log-in - its windows choose through the new one, a choice the
    /// old one had open is cancelled, never handed out, and no other
    /// session (nor the machine) is touched.
    #[test]
    fn a_sessions_chooser_started_again_serves_its_windows_again() {
        let (mut routes, a, b) = two_sessions();
        routes.opened(1, Door::Session(a));
        routes.opened(2, Door::Session(b));
        routes.opened(3, Door::Machine);
        routes.begin(1);
        routes.begin(2);
        // Seen ending first (its channel closed), then started again.
        assert_eq!(routes.chooser_ended(a), Some((21, vec![1])));
        assert_eq!(routes.route(1), Route::Refused(Refusal::ChooserGone));
        assert_eq!(routes.chooser_again(a, 25), Ok((21, vec![])));
        assert!(routes.has_chooser(a));
        assert_eq!(routes.chooser_of(25), Some(a));
        assert_eq!(routes.chooser_of(21), None, "the dead chooser's channel is no longer the session's");
        assert_eq!(routes.begin(1), Route::Session { session: a, chooser: 25 });
        assert!(routes.deliver(1));
        // B's open choice and the machine's routing are untouched.
        assert!(routes.deliver(2));
        assert_eq!(routes.route(2), Route::Session { session: b, chooser: 31 });
        assert_eq!(routes.route(3), Route::Machine(MACHINE));
        // Started again before the display saw the old one's channel
        // close (the log-in saw the process end first): the old one's
        // open choice is cancelled all the same - it can never answer.
        assert_eq!(routes.chooser_again(a, 26), Ok((25, vec![1])));
        assert!(!routes.deliver(1), "a choice of the replaced chooser is not handed out");
        assert_eq!(routes.route(1), Route::Session { session: a, chooser: 26 });
    }

    /// A new chooser is never one of the display's own handles, and never
    /// brings an ended (or unknown) session back.
    #[test]
    fn a_chooser_started_again_is_refused_for_an_ended_session_or_a_handle_in_use() {
        let (mut routes, a, b) = two_sessions();
        for taken in [MACHINE, 20, 21, 22, 30, 31, 32] {
            assert_eq!(routes.chooser_again(a, taken), Err(NotRegistered::Shared), "handle {taken}");
        }
        assert_eq!(routes.sessions().iter().find(|s| s.id == a).map(|s| s.chooser), Some(21), "a refusal changes nothing");
        routes.opened(1, Door::Session(b));
        assert!(routes.end(b).is_some());
        assert_eq!(routes.chooser_again(b, 40), Err(NotRegistered::Unknown));
        assert_eq!(routes.route(1), Route::Refused(Refusal::Ended), "an ended session stays ended");
        assert_eq!(routes.chooser_again(99, 41), Err(NotRegistered::Unknown));
        assert_eq!(NotRegistered::Unknown.why(), crate::protocol::SESSION_UNKNOWN);
    }

    /// At most CHOOSER_RESTARTS_MAX restarts in the window; then given up
    /// for good. Restarts older than the window are not counted.
    #[test]
    fn a_chooser_that_keeps_crashing_is_given_up_on() {
        const TPS: u64 = 100;
        let window = CHOOSER_RESTART_WINDOW_SECONDS * TPS;
        let mut restarts = ChooserRestarts::new(TPS);
        // Spread out, a crash now and then is always started again.
        for n in 0..20u64 {
            assert!(restarts.again(n * window / 2), "restart {n}, half a window apart");
        }
        let mut restarts = ChooserRestarts::new(TPS);
        for n in 0..CHOOSER_RESTARTS_MAX as u64 {
            assert!(restarts.again(1000 + n), "restart {n}");
        }
        assert!(!restarts.given_up());
        assert!(!restarts.again(1000 + CHOOSER_RESTARTS_MAX as u64), "one more in the window");
        assert!(restarts.given_up());
        assert!(!restarts.again(1000 + 10 * window), "given up for good, even after the window");
        // The window's edge: a restart exactly a window after the first
        // no longer counts it.
        let mut restarts = ChooserRestarts::new(TPS);
        for n in 0..CHOOSER_RESTARTS_MAX as u64 {
            assert!(restarts.again(n));
        }
        assert!(restarts.again(window), "the first has left the window");
    }
}
