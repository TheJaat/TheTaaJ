//! The trusted path (K125): a key combination that always reaches the
//! system, whatever has the focus - Ctrl+Alt+Delete - and the screen
//! lock behind it.
//!
//! The window server keeps the combination for itself, as it keeps
//! Ctrl+Shift+C: no window is ever told of it, so no program can catch
//! it, and what it shows - a screen of the system's own, over everything
//! - no program can draw first. A program imitating the lock screen
//! cannot be reached by those keys: pressing them always brings up the
//! real one. While it is up, every key goes to it, and the pointer to
//! nobody.
//!
//! ```text
//!   Ctrl+Alt+Delete ──▶ the system's screen: L lock, Escape back
//!                          │ L, no passphrase yet, no log-in's check
//!                          ▼
//!                       choose a passphrase, Enter; again, Enter
//!                          │ the same twice                │ L, one set (or a check)
//!                          ▼                                ▼
//!                       locked: the passphrase, Enter ──▶ back to the windows
//!                          │ a log-in's check (k125-lock-1)
//!                          ▼
//!                       checking: the log-in says right ──▶ back to the windows
//!                                                wrong ──▶ locked, a wait
//! ```
//!
//! Whose password opens it (k125-lock-1). Before any user is made (K108)
//! the lock has a passphrase of its own, chosen at the first lock; its
//! hash is kept, with a salt (`hash` is the caller's - SHA-256 in the
//! window server), never the passphrase. Once someone has logged in,
//! the log-in gives the display a channel to check passwords on (its
//! CHECKER, `gui::protocol`): the lock then opens only for the password
//! of the user whose session it is, checked by the log-in itself
//! against the user list (`users::Logins`, Argon2id, its own waits) -
//! the display never sees a hash of it, and keeps no copy. The display
//! only passes what was typed on (`Outcome::Check`, `take_check`) and
//! is told right or wrong (`checked`).
//!
//! Wrong guesses cost time (k125-lock-1): after each, Enter is refused
//! for a wait that doubles - 1 s, 2 s, 4 s ... a minute at most, as the
//! log-in's own (`wait_after`) - on either kind of lock. The log-in's
//! wait, if longer, is taken (its count is per name, and survives this
//! display). What is typed is wiped (zeros written) as it is taken.

use alloc::string::String;
use alloc::vec::Vec;

/// The longest passphrase, in bytes: as long as the log-in takes
/// (login-screen-1: it was 64, and a user with a longer password could
/// log in but never open their lock).
pub const PASSPHRASE_MAX: usize = crate::greeter::TYPED_MAX;

/// The wait after the first wrong guess, and the longest, in ms: as
/// `users::Logins` waits at the log-in.
pub const WAIT_FIRST_MS: u64 = 1000;
pub const WAIT_MOST_MS: u64 = 60_000;

/// How long an answer from the log-in is waited for, in ms: its check is
/// Argon2id at 64 MiB and 3 passes, some seconds under emulation (the
/// log-in's own UNLOCK_WAIT_MS allows a minute for the same work in the
/// file service). No answer by then: still locked, and said.
pub const CHECK_PATIENCE_MS: u64 = 90_000;

/// The wait before the next guess after `wrong` wrong ones in a row.
pub fn wait_after(wrong: u32) -> u64 {
    match wrong {
        0 => 0,
        n => (WAIT_FIRST_MS << (n - 1).min(16)).min(WAIT_MOST_MS),
    }
}

/// What the system's screen shows now.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    /// Nothing: the windows.
    None,
    /// What Ctrl+Alt+Delete brought up: lock, or back.
    Menu,
    /// A passphrase being chosen: the first time, or again to be sure.
    Choosing { again: bool },
    /// Locked: only the passphrase opens it.
    Locked,
    /// Locked, and what was typed is with the log-in, being checked
    /// (k125-lock-1): no key does anything until it answers.
    Checking,
}

/// What a key did, for the server to draw and say.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// Nothing to show.
    Nothing,
    /// The system's screen changed: draw it again.
    Changed,
    /// It went: draw the windows again.
    Gone,
    Locked,
    Unlocked,
    /// A passphrase chosen, and the screen locked with it.
    Set,
    /// The second passphrase was not the first: choose again.
    Mismatch,
    /// Not the passphrase: still locked.
    Wrong,
    /// Enter too soon after a wrong guess: nothing was checked, and what
    /// was typed is gone. This many ms are left.
    Wait(u64),
    /// What was typed is to go to the log-in (`take_check`): the screen
    /// is `Checking` until `checked`.
    Check,
    /// The log-in did not answer in CHECK_PATIENCE_MS, or went: still
    /// locked.
    NoAnswer,
    /// The session whose password opened the lock ended while it was
    /// locked (`set_checker(false)`), and the lock had no passphrase of
    /// its own: open - what is behind it is the log-in's prompt.
    Ended,
    /// O on the system's screen with a session on (login-screen-1): the
    /// server tells the log-in (LOG_OFF); the screen went.
    LogOff,
}

/// The log-in's answer about a password (k125-lock-1).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Check {
    /// The session's user's password.
    Right,
    /// Not it - and the log-in's own wait before its next check, in ms.
    Wrong { wait_ms: u64 },
}

/// The trusted path's state.
pub struct Trusted {
    screen: Screen,
    /// What is being typed; its room taken once (PASSPHRASE_MAX), so it
    /// never moves and leaves no copy behind (`wipe`).
    typed: Vec<u8>,
    /// What was typed, while it goes to the log-in (`take_check`).
    pending: Vec<u8>,
    /// The first passphrase's hash, while it is typed again.
    first: Option<[u8; 32]>,
    /// The lock's passphrase's hash, salted, once one is chosen.
    lock: Option<[u8; 32]>,
    salt: [u8; 16],
    hash: fn(&[u8]) -> [u8; 32],
    /// Wrong passphrases since the last right one.
    pub wrong: u32,
    /// No guess is checked before this time (ms, the caller's clock).
    until: u64,
    /// The log-in checks the password (k125-lock-1): a session is on.
    checker: bool,
    /// When what was typed went to the log-in (ms).
    asked_at: u64,
}

/// Zeros over every byte `bytes` holds, then empty: written so that the
/// compiler cannot leave them out (they are never read again).
fn wipe(bytes: &mut Vec<u8>) {
    for byte in bytes.iter_mut() {
        // SAFETY: a valid, aligned byte of the vector.
        unsafe { core::ptr::write_volatile(byte, 0) };
    }
    bytes.clear();
}

impl Trusted {
    /// `salt`: anything a guess cannot know in advance (the server's clock
    /// when it started). `hash`: a cryptographic hash.
    pub fn new(salt: [u8; 16], hash: fn(&[u8]) -> [u8; 32]) -> Trusted {
        Trusted {
            screen: Screen::None,
            typed: Vec::with_capacity(PASSPHRASE_MAX),
            pending: Vec::with_capacity(PASSPHRASE_MAX),
            first: None,
            lock: None,
            salt,
            hash,
            wrong: 0,
            until: 0,
            checker: false,
            asked_at: 0,
        }
    }

    pub fn screen(&self) -> Screen {
        self.screen
    }

    /// Whether the system's screen is up: every key to it, the pointer
    /// to nobody, nothing of the windows shown.
    pub fn active(&self) -> bool {
        self.screen != Screen::None
    }

    /// Whether the screen is locked (checking counts): nothing of the
    /// windows may be shown, no key may reach them.
    pub fn locked(&self) -> bool {
        matches!(self.screen, Screen::Locked | Screen::Checking)
    }

    /// The combination (Ctrl+Alt+Delete): the system's screen comes up -
    /// or, locked, stays, with what was typed forgotten.
    pub fn attention(&mut self) -> Outcome {
        wipe(&mut self.typed);
        match self.screen {
            Screen::Locked | Screen::Checking => Outcome::Changed,
            _ => {
                self.screen = Screen::Menu;
                self.first = None;
                Outcome::Changed
            }
        }
    }

    /// Lock at once (Ctrl+Alt+L, Super+L): locked if a passphrase is
    /// chosen or the log-in checks, else as L on the system's screen -
    /// choose one first. Already locked: nothing changes.
    pub fn lock_now(&mut self) -> Outcome {
        if self.locked() {
            return Outcome::Nothing;
        }
        self.screen = Screen::Menu;
        self.key(b'l', 0)
    }

    /// Lock because the screen went off (lock-blank-1, K244) or the
    /// machine is about to sleep (k125-lock-1): locked if it can lock,
    /// whatever the system's screen showed - what was typed forgotten.
    /// Without a passphrase or a check, nothing: going off never asks for
    /// a passphrase (nobody is there to choose it); Ctrl+Alt+L does.
    /// Nothing too if already locked.
    pub fn lock_if_chosen(&mut self) -> Outcome {
        if !self.can_lock() || self.locked() {
            return Outcome::Nothing;
        }
        wipe(&mut self.typed);
        self.first = None;
        self.screen = Screen::Locked;
        Outcome::Locked
    }

    /// Whether it can lock without asking anything first: a passphrase is
    /// chosen, or the log-in checks the session's password.
    pub fn can_lock(&self) -> bool {
        self.lock.is_some() || self.checker
    }

    /// Whether the log-in checks the password now.
    pub fn checks(&self) -> bool {
        self.checker
    }

    /// The log-in gave a channel to check on (true), or it closed
    /// (false: the session ended, or the log-in went). Closed while
    /// checking: still locked, and said. Closed while locked: the lock's
    /// own passphrase opens it from now on, if one was chosen; if none
    /// was, it opens (`Ended`) - the session it kept is over, and what is
    /// behind it is the log-in asking for a name.
    pub fn set_checker(&mut self, on: bool) -> Outcome {
        let was = core::mem::replace(&mut self.checker, on);
        if on || !was {
            return Outcome::Nothing;
        }
        let checking = self.screen == Screen::Checking;
        wipe(&mut self.pending);
        if self.locked() && self.lock.is_none() {
            wipe(&mut self.typed);
            self.screen = Screen::None;
            self.wrong = 0;
            self.until = 0;
            return Outcome::Ended;
        }
        if checking {
            self.screen = Screen::Locked;
            return Outcome::NoAnswer;
        }
        Outcome::Nothing
    }

    /// How long before the next guess is checked, in ms, if a wait is on.
    pub fn waiting(&self, now: u64) -> Option<u64> {
        (now < self.until).then(|| self.until - now)
    }

    /// The text the screen shows: its heading, and the line under it - a
    /// passphrase as one '*' a character.
    pub fn lines(&self) -> (&'static str, String) {
        let stars = || "*".repeat(self.typed.iter().filter(|&&b| b & 0xC0 != 0x80).count());
        match self.screen {
            Screen::None => ("", String::new()),
            Screen::Menu if self.checker => ("TheTaaJ - the system's own screen", String::from("L: lock the screen    O: log off    Escape: back to the windows")),
            Screen::Menu => ("TheTaaJ - the system's own screen", String::from("L: lock the screen    Escape: back to the windows")),
            Screen::Choosing { again: false } => ("Choose a passphrase for the lock, then Enter", stars()),
            Screen::Choosing { again: true } => ("The same passphrase again, then Enter", stars()),
            Screen::Locked if self.checker => ("Locked - your password, then Enter", stars()),
            Screen::Locked => ("Locked - the passphrase, then Enter", stars()),
            Screen::Checking => ("Locked - checking the password", String::new()),
        }
    }

    /// One byte of a key (the terminal's bytes: Enter as '\n' or '\r',
    /// Backspace as 0x08 or 0x7F, Escape as 0x1B), at `now` (ms, any
    /// clock that only goes forward: the waits are counted on it).
    pub fn key(&mut self, byte: u8, now: u64) -> Outcome {
        match (self.screen, byte) {
            (Screen::None, _) => Outcome::Nothing,
            // With the log-in's answer on its way, no key does anything:
            // a second guess cannot be sent before the first is answered.
            (Screen::Checking, _) => Outcome::Nothing,
            (Screen::Menu, b'l' | b'L') => {
                wipe(&mut self.typed);
                if self.can_lock() {
                    self.screen = Screen::Locked;
                    Outcome::Locked
                } else {
                    self.screen = Screen::Choosing { again: false };
                    Outcome::Changed
                }
            }
            (Screen::Menu, 0x1B) => {
                self.screen = Screen::None;
                Outcome::Gone
            }
            // Log off (login-screen-1): only with a log-in's session on -
            // the log-in is the one told (its checker).
            (Screen::Menu, b'o' | b'O') if self.checker => {
                self.screen = Screen::None;
                Outcome::LogOff
            }
            (Screen::Menu, _) => Outcome::Nothing,
            // Escape while choosing: back to the menu; while locked, what
            // was typed goes.
            (Screen::Choosing { .. }, 0x1B) => {
                wipe(&mut self.typed);
                self.first = None;
                self.screen = Screen::Menu;
                Outcome::Changed
            }
            (Screen::Locked, 0x1B) => {
                wipe(&mut self.typed);
                Outcome::Changed
            }
            (_, 0x08 | 0x7F) => {
                // A character of more than one byte goes whole.
                while let Some(last) = self.typed.last_mut() {
                    let first = *last & 0xC0 != 0x80;
                    // SAFETY: a valid byte of the vector.
                    unsafe { core::ptr::write_volatile(last, 0) };
                    self.typed.pop();
                    if first {
                        break;
                    }
                }
                Outcome::Changed
            }
            (_, b'\n' | b'\r') => self.enter(now),
            (_, byte) if (0x20..0x80).contains(&byte) && self.typed.len() < PASSPHRASE_MAX => {
                self.typed.push(byte);
                Outcome::Changed
            }
            _ => Outcome::Nothing,
        }
    }

    /// A key's text (the terminal's bytes for it): one byte as `key`;
    /// a character of more than one byte (UTF-8: an accented letter, any
    /// script's) typed into the passphrase whole, if it fits - never cut
    /// in two at PASSPHRASE_MAX. Anything else (an arrow's sequence, a
    /// control character) does nothing.
    pub fn text(&mut self, text: &[u8], now: u64) -> Outcome {
        if let &[byte] = text {
            return self.key(byte, now);
        }
        let one_character = core::str::from_utf8(text).ok().filter(|t| t.chars().count() == 1 && !t.chars().any(char::is_control));
        match (self.screen, one_character) {
            (Screen::Choosing { .. } | Screen::Locked, Some(_)) if self.typed.len() + text.len() <= PASSPHRASE_MAX => {
                self.typed.extend_from_slice(text);
                Outcome::Changed
            }
            _ => Outcome::Nothing,
        }
    }

    fn enter(&mut self, now: u64) -> Outcome {
        if self.screen == Screen::Locked {
            // Too soon after a wrong one: not checked, and gone - a guess
            // typed during the wait is not kept for its end.
            if let Some(left) = self.waiting(now) {
                wipe(&mut self.typed);
                return Outcome::Wait(left);
            }
            if self.typed.is_empty() {
                return Outcome::Changed;
            }
            if self.checker {
                wipe(&mut self.pending);
                self.pending.extend_from_slice(&self.typed);
                wipe(&mut self.typed);
                self.screen = Screen::Checking;
                self.asked_at = now;
                return Outcome::Check;
            }
        }
        let hashed = self.salted(&self.typed);
        let empty = self.typed.is_empty();
        wipe(&mut self.typed);
        match self.screen {
            Screen::Choosing { again: false } if empty => Outcome::Changed,
            Screen::Choosing { again: false } => {
                self.first = Some(hashed);
                self.screen = Screen::Choosing { again: true };
                Outcome::Changed
            }
            Screen::Choosing { again: true } => {
                if self.first.take() == Some(hashed) {
                    self.lock = Some(hashed);
                    self.screen = Screen::Locked;
                    Outcome::Set
                } else {
                    self.screen = Screen::Choosing { again: false };
                    Outcome::Mismatch
                }
            }
            Screen::Locked => {
                if self.lock == Some(hashed) {
                    self.right();
                    Outcome::Unlocked
                } else {
                    self.wrong_one(now, 0);
                    Outcome::Wrong
                }
            }
            Screen::None | Screen::Menu | Screen::Checking => Outcome::Nothing,
        }
    }

    fn right(&mut self) {
        self.screen = Screen::None;
        self.wrong = 0;
        self.until = 0;
    }

    /// A wrong guess at `now`: counted, and the wait set - ours, or the
    /// log-in's if longer.
    fn wrong_one(&mut self, now: u64, theirs: u64) {
        self.wrong = self.wrong.saturating_add(1);
        self.until = now + wait_after(self.wrong).max(theirs.min(WAIT_MOST_MS));
    }

    /// What was typed, for the log-in to check (after `Outcome::Check`):
    /// the caller sends it and wipes it. Empty if nothing is waiting.
    pub fn take_check(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.pending)
    }

    /// The log-in's answer (k125-lock-1). Only while checking: an answer
    /// at any other time - none was asked for - changes nothing.
    pub fn checked(&mut self, answer: Check, now: u64) -> Outcome {
        if self.screen != Screen::Checking {
            return Outcome::Nothing;
        }
        match answer {
            Check::Right => {
                self.right();
                Outcome::Unlocked
            }
            Check::Wrong { wait_ms } => {
                self.screen = Screen::Locked;
                self.wrong_one(now, wait_ms);
                Outcome::Wrong
            }
        }
    }

    /// When an answer from the log-in is given up on (ms), if one is
    /// awaited.
    pub fn check_due(&self) -> Option<u64> {
        (self.screen == Screen::Checking).then(|| self.asked_at + CHECK_PATIENCE_MS)
    }

    /// The time is `now`: an answer awaited too long is given up on -
    /// still locked, counted as a wrong guess (a log-in that never
    /// answers must not let guesses through faster).
    pub fn tick(&mut self, now: u64) -> Outcome {
        match self.check_due() {
            Some(due) if now >= due => {
                self.screen = Screen::Locked;
                self.wrong_one(now, 0);
                Outcome::NoAnswer
            }
            _ => Outcome::Nothing,
        }
    }

    /// What a display started again needs to come back locked
    /// (k125-lock-1): whether it is, and the lock's own passphrase's salt
    /// and hash if one was chosen - 50 bytes. Kept in the display's hold,
    /// so that a display that crashed - or was made to - does not come
    /// back with the windows showing.
    pub fn kept(&self) -> [u8; 50] {
        let mut out = [0u8; 50];
        out[0] = u8::from(self.locked());
        if let Some(lock) = self.lock {
            out[1] = 1;
            out[2..18].copy_from_slice(&self.salt);
            out[18..50].copy_from_slice(&lock);
        }
        out
    }

    /// `kept`'s bytes as they will be once locked, if it can lock now
    /// without asking anything (a passphrase chosen, or the log-in
    /// checks) and is not locked already; None otherwise.
    pub fn kept_as_locked(&self) -> Option<[u8; 50]> {
        if self.locked() || !self.can_lock() {
            return None;
        }
        let mut out = self.kept();
        out[0] = 1;
        Some(out)
    }

    /// A lock made crash-safe (power-watch-1): `keep` is handed what a
    /// display started again needs to come back locked - and only then
    /// does `lock` (`lock_now`, `lock_if_chosen`, L on the system's
    /// screen) change anything. A display that stops anywhere after the
    /// decision to lock comes back locked: before, it could stop between
    /// locking and keeping, and the machine went to sleep and woke with
    /// the windows showing. Nothing is kept when it cannot lock without
    /// asking (`lock` then changes the screen at most, never the lock),
    /// nor when it is locked already. An unlock is kept after it changes
    /// the state (`kept`, by the caller): a stop between leaves the lock
    /// kept - closed, never open.
    pub fn locking(&mut self, keep: &mut dyn FnMut(&Trusted, &[u8; 50]), lock: impl FnOnce(&mut Trusted) -> Outcome) -> Outcome {
        if let Some(bytes) = self.kept_as_locked() {
            keep(self, &bytes);
        }
        lock(self)
    }

    /// `kept`'s bytes taken back: locked if it was. Anything not 50 bytes
    /// brings back no passphrase - but locked, if the first byte is not
    /// 0, whatever else is wrong: a damaged record fails closed.
    ///
    /// `checker`: whether the log-in's channel came back too. Locked with
    /// nothing that could open it - no passphrase of its own, no check -
    /// it is not locked: a lock nobody can open would keep the user out
    /// of their own windows for good.
    pub fn restore(&mut self, bytes: &[u8], checker: bool) -> bool {
        self.checker = checker;
        let mut locked = bytes.first() != Some(&0) && !bytes.is_empty();
        if let Ok(kept) = <&[u8; 50]>::try_from(bytes) {
            if kept[1] == 1 {
                self.salt.copy_from_slice(&kept[2..18]);
                let mut lock = [0u8; 32];
                lock.copy_from_slice(&kept[18..50]);
                self.lock = Some(lock);
            }
        }
        locked &= self.can_lock();
        if locked {
            wipe(&mut self.typed);
            self.screen = Screen::Locked;
        }
        locked
    }

    fn salted(&self, passphrase: &[u8]) -> [u8; 32] {
        let mut input = Vec::with_capacity(16 + passphrase.len());
        input.extend_from_slice(&self.salt);
        input.extend_from_slice(passphrase);
        let hashed = (self.hash)(&input);
        wipe(&mut input);
        hashed
    }
}

/// What the log-in knows of the session's user's key ring (keyd-lock-1):
/// keyd's ring follows the screen lock. The display says when the screen
/// locks (CHECK_LOCKED on the checker), the power service when the
/// machine is about to sleep - the log-in holds every suspend for it, as
/// the display does for the lock's drawing - and both lock the ring. Only
/// a right password at the lock, checked by the log-in itself, opens it
/// again: never a wrong one, never one checked across a sleep.
///
/// Decided here, done by the log-in (keyd's Lock on its copy of the
/// session's ring channel; Session with the password to unlock), which
/// tells `done` whether keyd did it, and `known` what keyd's State said
/// after an unlock that failed.
///
/// What the log-in believes is only a belief: keyd may have unlocked the
/// ring after an answer the log-in gave up waiting for (keyd-lock-1's
/// review, bug 1). So it never holds a lock back - every lock and every
/// suspend asks keyd, whose Lock of a locked ring is nothing - and when
/// unsure it believes "locked", so that the next right password asks
/// keyd to unlock.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RingLock {
    /// The session has a ring of its own (keyd unlocked it at the log-in).
    ring: bool,
    /// What the log-in believes: locked, unless keyd said otherwise.
    locked: bool,
    /// A suspend was announced and the machine is not known to be back
    /// (EVENT_SUSPENDING, then EVENT_WOKE): no password is checked, and
    /// none opens the ring (review point 4).
    sleeping: bool,
    /// How many suspends were announced: a check begun before one is not
    /// taken after it (`begin_check`, `counts`).
    sleeps: u32,
    /// When the log-in first ran after the suspend was announced
    /// (`now`): past SLEEP_MOST_MS of it, the machine is back, whether or
    /// not EVENT_WOKE came (second review, bug 3).
    sleep_seen_ms: Option<u64>,
    /// A SUSPENDING came since the last WOKE: its WOKE locks nothing
    /// more. A WOKE with none before it locks the ring (third review).
    suspend_seen: bool,
    /// The last Lock sent failed (keyd's channel full every try, keyd
    /// gone): the ring may be unlocked though `locked` says the screen
    /// needs the password. The next WOKE locks it again (fourth review),
    /// unless a right password unlocked it first (fifth review).
    lock_missed: bool,
}

/// How long the log-in runs after EVENT_SUSPENDING before it takes the
/// machine as back without EVENT_WOKE (a WOKE lost, the power service
/// started again): a program running is a machine awake, and the power
/// service's wait for READY is seconds.
pub const SLEEP_MOST_MS: u64 = 30_000;

/// How many times the log-in sends keyd's Lock while keyd's channel is
/// full (QueueFull) before it gives up, said loudly (second review).
pub const LOCK_TRIES: u32 = 10;

/// Whether to send Lock again after try `tries` (from 1) failed, full or
/// not.
pub fn lock_again(tries: u32, queue_full: bool) -> bool {
    queue_full && tries < LOCK_TRIES
}

/// What happened, for `RingLock::on`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RingEvent {
    /// The display's screen locked (Super+L, Ctrl+Alt+L, idle, the lock
    /// before a sleep, a display started again locked).
    ScreenLocked,
    /// The machine is about to sleep (EVENT_SUSPENDING).
    Suspending,
    /// It is back, or did not sleep (EVENT_WOKE).
    Woke,
    /// The power watch was lost (the power service let go of it, or
    /// started again): no WOKE will come on it (second review, bug 3).
    WatchLost,
    /// The log-in's answer to a password typed at the lock, for a check
    /// begun when `begin_check` said `began`.
    Checked { answer: Check, began: u32 },
}

/// What the log-in does about it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RingAction {
    Nothing,
    /// keyd's Lock: the ring's master key forgotten, its keys' channels
    /// closed.
    Lock,
    /// keyd's Session with the password just found right: the ring's
    /// master key unwrapped again.
    Unlock,
}

impl RingLock {
    /// `ring`: whether the session has a ring to lock.
    pub fn new(ring: bool) -> RingLock {
        RingLock { ring, locked: false, sleeping: false, sleeps: 0, sleep_seen_ms: None, suspend_seen: false, lock_missed: false }
    }

    /// Whether the last Lock sent failed, and no unlock came since: the
    /// ring may be unlocked (for the log-in's WOKE line).
    pub fn lock_missed(&self) -> bool {
        self.lock_missed
    }

    /// Whether the log-in believes the ring locked.
    pub fn locked(&self) -> bool {
        self.locked
    }

    /// Whether a password may be checked now: not while a suspend is on
    /// its way - the log-in's Argon2id would keep it from locking the
    /// ring in time (review point 3).
    pub fn may_check(&self) -> bool {
        !self.sleeping
    }

    /// Said when a check begins; given back with its answer.
    pub fn begin_check(&self) -> u32 {
        self.sleeps
    }

    /// Whether a right answer to a check begun at `began` counts: no
    /// suspend announced since, none on its way (review point 4). One
    /// that does not count is not given to the display as right either.
    pub fn counts(&self, began: u32) -> bool {
        !self.sleeping && began == self.sleeps
    }

    /// The log-in's clock (ms), told whenever it runs: a suspend
    /// announced SLEEP_MOST_MS of the log-in's running ago is over.
    pub fn now(&mut self, now_ms: u64) {
        if !self.sleeping {
            return;
        }
        match self.sleep_seen_ms {
            None => self.sleep_seen_ms = Some(now_ms),
            Some(seen) if now_ms.saturating_sub(seen) >= SLEEP_MOST_MS => {
                self.sleeping = false;
                self.sleep_seen_ms = None;
            }
            Some(_) => {}
        }
    }

    pub fn on(&mut self, event: RingEvent) -> RingAction {
        match event {
            RingEvent::Suspending => {
                self.sleeping = true;
                self.sleep_seen_ms = None;
                self.suspend_seen = true;
                self.sleeps = self.sleeps.wrapping_add(1);
            }
            RingEvent::WatchLost => {
                self.sleeping = false;
                self.sleep_seen_ms = None;
                return RingAction::Nothing;
            }
            RingEvent::Woke => {
                self.sleeping = false;
                self.sleep_seen_ms = None;
                // The machine slept with no SUSPENDING heard before it
                // (lost on a full channel, or on a watch let go of): the
                // ring was not locked for that sleep - locked now
                // (third review, the backstop).
                // So was a sleep whose Lock failed (fourth review).
                let seen = core::mem::replace(&mut self.suspend_seen, false);
                return if self.ring && (!seen || self.lock_missed) { RingAction::Lock } else { RingAction::Nothing };
            }
            _ => {}
        }
        if !self.ring {
            return RingAction::Nothing;
        }
        match event {
            RingEvent::ScreenLocked | RingEvent::Suspending => RingAction::Lock,
            RingEvent::Checked { answer: Check::Right, began } if self.locked && self.counts(began) => RingAction::Unlock,
            _ => RingAction::Nothing,
        }
    }

    /// keyd did `action` (`ok`), or could not. Either way a lock leaves
    /// the log-in believing "locked": a refused or unanswered Lock may
    /// still have been done, and believing so only costs an Unlock that
    /// was not needed. An unlock refused leaves it locked until `known`.
    pub fn done(&mut self, action: RingAction, ok: bool) {
        match action {
            RingAction::Lock => {
                self.locked = true;
                self.lock_missed = !ok;
            }
            // A right password unlocked it: what the failed Lock left is
            // settled, and a late WOKE locks nothing (fifth review).
            RingAction::Unlock if ok => {
                self.locked = false;
                self.lock_missed = false;
            }
            _ => {}
        }
    }

    /// What keyd's State said after an unlock that failed - it may have
    /// unlocked after all (an answer given up on). None: no answer, and
    /// the ring is believed locked.
    pub fn known(&mut self, unlocked: Option<bool>) {
        self.locked = unlocked != Some(true);
        // Unlocked after all: settled, as a successful unlock (sixth
        // review).
        if unlocked == Some(true) {
            self.lock_missed = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Not a cryptographic hash: enough to tell inputs apart here.
    fn hash(input: &[u8]) -> [u8; 32] {
        let mut out = [0u8; 32];
        for (n, &byte) in input.iter().enumerate() {
            out[n % 32] = out[n % 32].wrapping_mul(31).wrapping_add(byte);
        }
        out[31] = input.len() as u8;
        out
    }

    /// Typed at `now`: the last key's outcome.
    fn typed_at(t: &mut Trusted, bytes: &[u8], now: u64) -> Outcome {
        bytes.iter().map(|&b| t.key(b, now)).last().unwrap_or(Outcome::Nothing)
    }

    fn typed(t: &mut Trusted, bytes: &[u8]) -> Outcome {
        typed_at(t, bytes, 0)
    }

    #[test]
    fn going_off_locks_only_with_a_passphrase_chosen() {
        let mut t = Trusted::new([7; 16], hash);
        assert!(!t.can_lock());
        assert_eq!(t.lock_if_chosen(), Outcome::Nothing, "no passphrase: never asks for one");
        assert_eq!(t.screen(), Screen::None);
        // Chosen at a first Ctrl+Alt+L, then unlocked.
        t.lock_now();
        typed(&mut t, b"pass\npass\n");
        assert!(t.can_lock());
        typed(&mut t, b"pass\n");
        assert_eq!(t.screen(), Screen::None);
        // Half-typed on the menu, then the screen goes off: locked, the
        // half-typed forgotten.
        t.attention();
        assert_eq!(t.lock_if_chosen(), Outcome::Locked);
        assert_eq!(t.screen(), Screen::Locked);
        assert_eq!(t.lock_if_chosen(), Outcome::Nothing, "already locked");
        typed(&mut t, b"pass\n");
        assert_eq!(t.screen(), Screen::None, "the same passphrase opens it");
    }

    #[test]
    fn the_combination_brings_up_the_systems_screen_and_escape_goes_back() {
        let mut t = Trusted::new([7; 16], hash);
        assert!(!t.active());
        assert_eq!(t.key(b'x', 0), Outcome::Nothing, "no screen: keys are the windows'");
        assert_eq!(t.attention(), Outcome::Changed);
        assert!(t.active());
        assert_eq!(t.lines().0, "TheTaaJ - the system's own screen");
        assert_eq!(t.key(b'x', 0), Outcome::Nothing);
        assert_eq!(t.key(0x1B, 0), Outcome::Gone);
        assert!(!t.active());
    }

    #[test]
    fn the_first_lock_chooses_a_passphrase_twice_then_it_opens_the_lock() {
        let mut t = Trusted::new([7; 16], hash);
        t.attention();
        assert_eq!(t.key(b'l', 0), Outcome::Changed);
        assert_eq!(t.screen(), Screen::Choosing { again: false });
        // Enter on nothing: still asked.
        assert_eq!(t.key(b'\n', 0), Outcome::Changed);
        typed(&mut t, b"open sesame");
        assert_eq!(t.lines().1, "***********", "a star a byte, never the passphrase");
        t.key(b'\n', 0);
        assert_eq!(t.screen(), Screen::Choosing { again: true });
        // Not the same: chosen again, from the start.
        assert_eq!(typed(&mut t, b"open sesamo\n"), Outcome::Mismatch);
        assert_eq!(t.screen(), Screen::Choosing { again: false });
        typed(&mut t, b"open sesame\n");
        assert_eq!(typed(&mut t, b"open sesame\n"), Outcome::Set);
        assert_eq!(t.screen(), Screen::Locked);
        // Locked: a wrong one, Backspace, Escape; then the right one -
        // after the wait the wrong one earned.
        assert_eq!(typed_at(&mut t, b"guess\n", 1000), Outcome::Wrong);
        assert_eq!(t.wrong, 1);
        typed(&mut t, b"open sesamx\x08e");
        assert_eq!(t.lines().1.len(), 11);
        t.key(0x1B, 0);
        assert_eq!(t.lines().1, "", "Escape forgets what was typed");
        // The combination while locked: still locked.
        assert_eq!(t.attention(), Outcome::Changed);
        assert_eq!(t.screen(), Screen::Locked);
        assert_eq!(typed_at(&mut t, b"open sesame\r", 2000), Outcome::Unlocked);
        assert!(!t.active());
        assert_eq!(t.wrong, 0);
        // The next lock asks nothing: it locks.
        assert_eq!(t.lock_now(), Outcome::Locked);
        assert_eq!(t.lock_now(), Outcome::Nothing, "already locked");
        assert_eq!(typed_at(&mut t, b"open sesame\n", 2000), Outcome::Unlocked);
    }

    #[test]
    fn escape_while_choosing_goes_back_and_long_passphrases_are_cut() {
        let mut t = Trusted::new([0; 16], hash);
        assert_eq!(t.lock_now(), Outcome::Changed, "no passphrase yet: choose one");
        typed(&mut t, b"abc");
        assert_eq!(t.key(0x1B, 0), Outcome::Changed);
        assert_eq!(t.screen(), Screen::Menu);
        t.key(b'L', 0);
        for _ in 0..PASSPHRASE_MAX + 10 {
            t.key(b'a', 0);
        }
        assert_eq!(t.lines().1.len(), PASSPHRASE_MAX);
        assert_eq!(t.key(0x07, 0), Outcome::Nothing, "a control byte is no part of it");
        // The same passphrase with another salt is another hash.
        assert_ne!(Trusted::new([1; 16], hash).salted(b"x"), Trusted::new([2; 16], hash).salted(b"x"));
        assert_eq!(Trusted::new([1; 16], hash).lines().0, "");
    }

    #[test]
    fn the_waits_double_to_a_minute() {
        assert_eq!(wait_after(0), 0);
        assert_eq!(wait_after(1), 1000);
        assert_eq!(wait_after(2), 2000);
        assert_eq!(wait_after(3), 4000);
        assert_eq!(wait_after(6), 32_000);
        assert_eq!(wait_after(7), WAIT_MOST_MS);
        assert_eq!(wait_after(u32::MAX), WAIT_MOST_MS, "no overflow");
    }

    /// Locked with the lock's own passphrase "right" at time 0.
    fn locked_own() -> Trusted {
        let mut t = Trusted::new([3; 16], hash);
        t.lock_now();
        typed(&mut t, b"right\nright\n");
        assert_eq!(t.screen(), Screen::Locked);
        t
    }

    #[test]
    fn a_wrong_guess_makes_the_next_wait_and_one_typed_meanwhile_is_not_checked() {
        let mut t = locked_own();
        assert_eq!(typed_at(&mut t, b"nope\n", 10_000), Outcome::Wrong);
        assert_eq!(t.waiting(10_000), Some(1000));
        // The right one, too soon: not checked, forgotten, still locked.
        assert_eq!(typed_at(&mut t, b"right\n", 10_500), Outcome::Wait(500));
        assert_eq!(t.screen(), Screen::Locked);
        assert_eq!(t.lines().1, "", "typed during the wait: gone");
        assert_eq!(t.wrong, 1, "a refused Enter is no guess");
        // Two more wrong: the wait doubles each time.
        assert_eq!(typed_at(&mut t, b"nope\n", 11_000), Outcome::Wrong);
        assert_eq!(t.waiting(11_000), Some(2000));
        assert_eq!(typed_at(&mut t, b"nope\n", 13_000), Outcome::Wrong);
        assert_eq!(t.waiting(13_000), Some(4000));
        assert_eq!(t.waiting(17_000), None);
        assert_eq!(typed_at(&mut t, b"right\n", 17_000), Outcome::Unlocked);
        assert_eq!((t.wrong, t.waiting(17_000)), (0, None), "the right one forgets the count");
    }

    #[test]
    fn a_long_password_in_any_script_opens_the_lock() {
        // login-screen-1: the lock takes what the log-in takes - a
        // character's whole text, up to 256 bytes - or a user who logs in
        // with such a password could never open their lock.
        let mut t = Trusted::new([3; 16], hash);
        t.set_checker(true);
        assert_eq!(t.lock_now(), Outcome::Locked);
        // 50 two-byte letters: 100 bytes, 50 characters.
        let password = "\u{e9}".repeat(50);
        assert_eq!(password.len(), 100);
        for c in password.chars() {
            let mut one = [0u8; 4];
            assert_eq!(t.text(c.encode_utf8(&mut one).as_bytes(), 0), Outcome::Changed);
        }
        assert_eq!(t.lines().1, "*".repeat(50), "a star a character");
        // Backspace takes a whole character; typed again, as it was.
        assert_eq!(t.key(0x7F, 0), Outcome::Changed);
        assert_eq!(t.lines().1.len(), 49);
        assert_eq!(t.text("\u{e9}".as_bytes(), 0), Outcome::Changed);
        assert_eq!(t.text(b"\n", 0), Outcome::Check);
        let sent = t.take_check();
        assert_eq!(sent, password.as_bytes(), "every byte to the log-in");
        let mut message = [0u8; 1 + PASSPHRASE_MAX];
        let n = crate::protocol::CheckAsk { password: &sent }.encode(&mut message).expect("fits the checker's question");
        assert_eq!(crate::protocol::CheckAsk::decode(&message[..n]).map(|ask| ask.password), Some(password.as_bytes()));
        assert_eq!(t.checked(Check::Right, 1), Outcome::Unlocked);
        // Up to PASSPHRASE_MAX bytes, and a character never cut in two.
        t.lock_now();
        for _ in 0..PASSPHRASE_MAX - 1 {
            t.text(b"a", 0);
        }
        assert_eq!(t.text("\u{e9}".as_bytes(), 0), Outcome::Nothing, "one byte of room: not half a letter");
        assert_eq!(t.text(b"b", 0), Outcome::Changed);
        assert_eq!(t.text(b"c", 0), Outcome::Nothing, "full: no more");
        assert_eq!(t.lines().1.len(), PASSPHRASE_MAX);
        // An arrow's sequence, a control character: nothing.
        assert_eq!(t.text(b"\x1b[A", 0), Outcome::Nothing);
        assert_eq!(t.text("\u{85}".as_bytes(), 0), Outcome::Nothing);
    }

    #[test]
    fn o_logs_off_only_with_a_session_on() {
        let mut t = Trusted::new([3; 16], hash);
        t.attention();
        assert_eq!(t.key(b'o', 0), Outcome::Nothing, "no session: O is nothing");
        assert!(!t.lines().1.contains("log off"));
        t.set_checker(true);
        assert!(t.lines().1.contains("O: log off"));
        assert_eq!(t.key(b'O', 0), Outcome::LogOff);
        assert!(!t.active(), "the screen went");
        // Locked, O is part of the password, never a log off.
        t.lock_now();
        assert_eq!(t.key(b'o', 0), Outcome::Changed);
    }

    #[test]
    fn with_the_log_ins_check_the_password_goes_to_it_and_no_key_counts_meanwhile() {
        let mut t = Trusted::new([3; 16], hash);
        assert_eq!(t.set_checker(true), Outcome::Nothing);
        assert!(t.can_lock() && t.checks());
        // No passphrase to choose: L locks at once.
        assert_eq!(t.lock_now(), Outcome::Locked);
        assert_eq!(t.lines().0, "Locked - your password, then Enter");
        assert_eq!(typed_at(&mut t, b"hunter2\n", 5000), Outcome::Check);
        assert_eq!(t.screen(), Screen::Checking);
        assert!(t.locked() && t.active());
        assert_eq!(t.lines().1, "", "nothing of it shown");
        assert_eq!(t.take_check(), b"hunter2".to_vec());
        assert!(t.take_check().is_empty(), "taken once");
        // Keys while checking: nothing; the combination: still locked.
        assert_eq!(typed_at(&mut t, b"x\n", 5100), Outcome::Nothing);
        assert_eq!(t.attention(), Outcome::Changed);
        assert_eq!(t.screen(), Screen::Checking);
        // Wrong, with the log-in's wait longer than ours: theirs.
        assert_eq!(t.checked(Check::Wrong { wait_ms: 8000 }, 6000), Outcome::Wrong);
        assert_eq!(t.screen(), Screen::Locked);
        assert_eq!(t.waiting(6000), Some(8000));
        // An answer nobody asked for changes nothing.
        assert_eq!(t.checked(Check::Right, 6000), Outcome::Nothing);
        assert!(t.locked());
        assert_eq!(typed_at(&mut t, b"hunter2\n", 7000), Outcome::Wait(7000));
        assert_eq!(typed_at(&mut t, b"hunter2\n", 14_000), Outcome::Check);
        assert_eq!(t.checked(Check::Right, 15_000), Outcome::Unlocked);
        assert!(!t.active());
        assert_eq!(t.wrong, 0);
    }

    #[test]
    fn a_log_in_that_never_answers_is_given_up_on_and_counts_as_wrong() {
        let mut t = Trusted::new([3; 16], hash);
        t.set_checker(true);
        t.lock_now();
        typed_at(&mut t, b"pw\n", 1000);
        assert_eq!(t.check_due(), Some(1000 + CHECK_PATIENCE_MS));
        assert_eq!(t.tick(1000 + CHECK_PATIENCE_MS - 1), Outcome::Nothing);
        assert_eq!(t.tick(1000 + CHECK_PATIENCE_MS), Outcome::NoAnswer);
        assert_eq!(t.screen(), Screen::Locked);
        assert_eq!(t.wrong, 1);
        assert_eq!(t.check_due(), None);
        assert_eq!(t.tick(u64::MAX / 2), Outcome::Nothing);
    }

    #[test]
    fn the_session_ending_opens_a_lock_with_no_passphrase_of_its_own_and_not_one_with() {
        // Only the log-in's check: its session ended - open.
        let mut t = Trusted::new([3; 16], hash);
        t.set_checker(true);
        t.lock_now();
        typed(&mut t, b"half");
        assert_eq!(t.set_checker(false), Outcome::Ended);
        assert!(!t.active());
        assert!(!t.can_lock());
        // Ended while checking: the answer can never come; open too.
        t.set_checker(true);
        t.lock_now();
        typed(&mut t, b"pw\n");
        assert_eq!(t.set_checker(false), Outcome::Ended);
        assert!(t.take_check().is_empty(), "what was typed is gone");
        // A passphrase of its own chosen before the log-in: it opens the
        // lock again once the session ends - never nothing.
        let mut t = locked_own();
        typed(&mut t, b"right\n");
        t.set_checker(true);
        t.lock_now();
        typed_at(&mut t, b"guess\n", 100);
        assert_eq!(t.screen(), Screen::Checking);
        assert_eq!(t.set_checker(false), Outcome::NoAnswer);
        assert_eq!(t.screen(), Screen::Locked);
        assert_eq!(t.lines().0, "Locked - the passphrase, then Enter");
        assert_eq!(typed_at(&mut t, b"right\n", 100), Outcome::Unlocked);
        // Not locked when the session ends: nothing.
        t.set_checker(true);
        assert_eq!(t.set_checker(false), Outcome::Nothing);
        assert_eq!(t.set_checker(false), Outcome::Nothing, "twice");
    }

    #[test]
    fn a_display_started_again_comes_back_locked() {
        let mut t = locked_own();
        let kept = t.kept();
        assert_eq!(kept[0], 1);
        let mut again = Trusted::new([9; 16], hash);
        assert!(again.restore(&kept, false));
        assert_eq!(again.screen(), Screen::Locked);
        assert_eq!(typed(&mut again, b"right\n"), Outcome::Unlocked, "the same passphrase, its salt kept");
        // Unlocked when kept: not locked again, the passphrase kept.
        typed(&mut t, b"right\n");
        let mut again = Trusted::new([9; 16], hash);
        assert!(!again.restore(&t.kept(), false));
        assert!(!again.active());
        assert!(again.can_lock());
        // Locked by the log-in's check, which came back: locked.
        let mut t = Trusted::new([1; 16], hash);
        t.set_checker(true);
        t.lock_now();
        let mut again = Trusted::new([9; 16], hash);
        assert!(again.restore(&t.kept(), true));
        assert_eq!(again.lines().0, "Locked - your password, then Enter");
        // ... which did not: nothing could open it - not locked.
        let mut again = Trusted::new([9; 16], hash);
        assert!(!again.restore(&t.kept(), false));
        // A damaged record that says locked: locked if anything opens it.
        let mut again = Trusted::new([9; 16], hash);
        assert!(again.restore(&[1, 2, 3], true));
        assert!(!Trusted::new([9; 16], hash).restore(&[], true));
    }

    #[test]
    fn wipe_leaves_zeros_where_the_bytes_were() {
        let mut bytes = Vec::with_capacity(8);
        bytes.extend_from_slice(b"secret");
        let at = bytes.as_ptr();
        wipe(&mut bytes);
        assert!(bytes.is_empty());
        // SAFETY: the vector's room is still its own, 8 bytes.
        let left = unsafe { core::slice::from_raw_parts(at, 6) };
        assert_eq!(left, &[0; 6]);
    }

    /// keyd-lock-1's review, bug 1: what the log-in believes never stops a
    /// lock - keyd may have unlocked the ring after an answer the log-in
    /// gave up on, or after a refusal - so every lock asks keyd again.
    #[test]
    fn every_lock_asks_keyd_whatever_the_log_in_believes() {
        let mut ring = RingLock::new(true);
        assert_eq!(ring.on(RingEvent::ScreenLocked), RingAction::Lock);
        ring.done(RingAction::Lock, true);
        assert_eq!(ring.on(RingEvent::ScreenLocked), RingAction::Lock, "a second lock still goes to keyd");
        ring.done(RingAction::Lock, true);
        assert_eq!(ring.on(RingEvent::Suspending), RingAction::Lock, "a suspend after a lock still goes to keyd");
    }

    /// keyd-lock-1: the ring locked at the screen's lock and before a
    /// sleep, opened only by a right password.
    #[test]
    fn the_ring_follows_the_lock_and_only_a_right_password_opens_it() {
        let mut ring = RingLock::new(true);
        let right = |ring: &RingLock| RingEvent::Checked { answer: Check::Right, began: ring.begin_check() };
        let wrong = |ring: &RingLock| RingEvent::Checked { answer: Check::Wrong { wait_ms: 1000 }, began: ring.begin_check() };
        // Never locked by the log-in: a password opens nothing.
        assert_eq!(ring.on(right(&ring)), RingAction::Nothing, "never unlocked when the log-in did not lock it");
        assert_eq!(ring.on(wrong(&ring)), RingAction::Nothing);
        // The screen locks: the ring is locked.
        assert_eq!(ring.on(RingEvent::ScreenLocked), RingAction::Lock);
        ring.done(RingAction::Lock, true);
        assert!(ring.locked());
        // A wrong password never opens it, however often.
        for _ in 0..3 {
            assert_eq!(ring.on(wrong(&ring)), RingAction::Nothing);
        }
        assert!(ring.locked());
        // The right one does.
        assert_eq!(ring.on(right(&ring)), RingAction::Unlock);
        ring.done(RingAction::Unlock, true);
        assert!(!ring.locked());
        assert_eq!(ring.on(right(&ring)), RingAction::Nothing, "opened already");
        // keyd refused the unlock: still locked, the next right one tries again.
        assert_eq!(ring.on(RingEvent::ScreenLocked), RingAction::Lock);
        ring.done(RingAction::Lock, true);
        assert_eq!(ring.on(right(&ring)), RingAction::Unlock);
        ring.done(RingAction::Unlock, false);
        assert!(ring.locked());
        assert_eq!(ring.on(right(&ring)), RingAction::Unlock);
        ring.done(RingAction::Unlock, true);
        // A lock keyd refused, or did not answer, is believed done: the
        // next right password asks keyd to unlock rather than skip it.
        assert_eq!(ring.on(RingEvent::ScreenLocked), RingAction::Lock);
        ring.done(RingAction::Lock, false);
        assert!(ring.locked());
        // done() with Nothing changes nothing.
        ring.done(RingAction::Nothing, true);
        assert!(ring.locked());
        // No ring (an administrator's session, keyd absent): nothing to do.
        let mut none = RingLock::new(false);
        for event in [RingEvent::ScreenLocked, RingEvent::Suspending, RingEvent::Woke, right(&none), wrong(&none)] {
            assert_eq!(none.on(event), RingAction::Nothing);
        }
    }

    /// Review bug 1: after an unlock that failed, keyd's State decides -
    /// it may have unlocked after an answer the log-in gave up on.
    #[test]
    fn after_a_failed_unlock_keyd_s_state_decides() {
        let mut ring = RingLock::new(true);
        ring.on(RingEvent::ScreenLocked);
        ring.done(RingAction::Lock, true);
        let right = RingEvent::Checked { answer: Check::Right, began: ring.begin_check() };
        assert_eq!(ring.on(right), RingAction::Unlock);
        ring.done(RingAction::Unlock, false);
        ring.known(Some(true));
        assert!(!ring.locked(), "keyd unlocked it after all");
        // And the next lock still goes to keyd.
        assert_eq!(ring.on(RingEvent::ScreenLocked), RingAction::Lock);
        ring.done(RingAction::Lock, true);
        ring.done(RingAction::Unlock, false);
        ring.known(Some(false));
        assert!(ring.locked());
        ring.known(None);
        assert!(ring.locked(), "no answer: believed locked");
    }

    /// Review points 3 and 4: a suspend on its way stops checks, locks
    /// the ring, and a right answer to a check begun before it opens
    /// nothing - not even once the machine is back.
    #[test]
    fn no_check_and_no_unlock_across_a_suspend() {
        let mut ring = RingLock::new(true);
        ring.on(RingEvent::ScreenLocked);
        ring.done(RingAction::Lock, true);
        assert!(ring.may_check());
        let began = ring.begin_check();
        // The suspend comes while the password is being checked.
        assert_eq!(ring.on(RingEvent::Suspending), RingAction::Lock, "a suspend always locks");
        ring.done(RingAction::Lock, true);
        assert!(!ring.may_check(), "no Argon2id while a suspend is on its way");
        assert!(!ring.counts(began));
        assert_eq!(ring.on(RingEvent::Checked { answer: Check::Right, began }), RingAction::Nothing, "not while sleeping");
        // A right answer begun during the sleep counts for nothing either.
        let during = ring.begin_check();
        assert_eq!(ring.on(RingEvent::Checked { answer: Check::Right, began: during }), RingAction::Nothing);
        // Back: checks again - but the answer begun before the sleep stays void.
        assert_eq!(ring.on(RingEvent::Woke), RingAction::Nothing);
        assert!(ring.may_check());
        assert!(!ring.counts(began), "checked across a sleep: a new check is needed");
        assert_eq!(ring.on(RingEvent::Checked { answer: Check::Right, began }), RingAction::Nothing);
        let again = ring.begin_check();
        assert!(ring.counts(again));
        assert_eq!(ring.on(RingEvent::Checked { answer: Check::Right, began: again }), RingAction::Unlock);
        // Woke with nothing before it: checks as before, and (third
        // review) the ring locked - the sleep's SUSPENDING was not heard.
        let mut fresh = RingLock::new(true);
        assert_eq!(fresh.on(RingEvent::Woke), RingAction::Lock);
        assert!(fresh.may_check());
    }

    /// keyd-lock-1's second review, bug 3: a WOKE that never comes - the
    /// power watch lost mid-suspend, or WOKE dropped - does not refuse
    /// every password for the rest of the session.
    #[test]
    fn a_lost_wake_does_not_refuse_passwords_for_ever() {
        let mut ring = RingLock::new(true);
        ring.on(RingEvent::ScreenLocked);
        ring.done(RingAction::Lock, true);
        ring.on(RingEvent::Suspending);
        ring.done(RingAction::Lock, true);
        ring.now(1_000);
        assert!(!ring.may_check());
        ring.now(1_000 + SLEEP_MOST_MS - 1);
        assert!(!ring.may_check(), "within the bound: still going to sleep");
        ring.now(1_000 + SLEEP_MOST_MS);
        assert!(ring.may_check(), "the log-in ran SLEEP_MOST_MS after it: back");
        let began = ring.begin_check();
        assert_eq!(ring.on(RingEvent::Checked { answer: Check::Right, began }), RingAction::Unlock);
        // The bound counts from the log-in first running after the
        // announcement, not from an older clock.
        let mut late = RingLock::new(true);
        late.now(5);
        late.on(RingEvent::Suspending);
        late.now(500_000);
        assert!(!late.may_check(), "the first look after it starts the bound");
        late.now(500_000 + SLEEP_MOST_MS);
        assert!(late.may_check());
        // The watch lost: no WOKE will come - checked again at once.
        let mut lost = RingLock::new(true);
        lost.on(RingEvent::Suspending);
        lost.now(10);
        assert_eq!(lost.on(RingEvent::WatchLost), RingAction::Nothing);
        assert!(lost.may_check());
        // A new suspend starts a new bound.
        lost.on(RingEvent::Suspending);
        lost.now(20 + SLEEP_MOST_MS);
        assert!(!lost.may_check(), "a new suspend's bound, from its own first look");
        // A second suspend with no WOKE between (a WOKE lost): its own
        // bound too, not the first one's.
        let mut twice = RingLock::new(true);
        twice.on(RingEvent::Suspending);
        twice.now(10);
        twice.now(20);
        twice.on(RingEvent::Suspending);
        twice.now(10 + SLEEP_MOST_MS);
        assert!(!twice.may_check(), "the second suspend's bound starts at its own first look");
        twice.now(10 + 2 * SLEEP_MOST_MS);
        assert!(twice.may_check());
    }

    /// keyd's Lock is sent again while keyd's channel is full, a few
    /// times; anything else, or too many, ends it (said loudly).
    #[test]
    fn a_full_channel_s_lock_is_tried_again_a_few_times() {
        assert!(lock_again(1, true));
        assert!(lock_again(LOCK_TRIES - 1, true));
        assert!(!lock_again(LOCK_TRIES, true));
        assert!(!lock_again(1, false), "refused, or keyd gone: not again");
    }

    /// keyd-lock-1's third review: a WOKE with no SUSPENDING before it
    /// for that sleep (the SUSPENDING lost, or the watch taken again
    /// meanwhile) locks the ring - the machine slept, and nothing locked
    /// it before. A WOKE after a SUSPENDING locks nothing more.
    #[test]
    fn a_wake_with_no_suspend_before_it_locks_the_ring() {
        let mut ring = RingLock::new(true);
        assert_eq!(ring.on(RingEvent::Woke), RingAction::Lock, "slept with nothing locking the ring first");
        ring.done(RingAction::Lock, true);
        assert!(ring.locked());
        // The usual order: SUSPENDING locks, WOKE adds nothing.
        let mut usual = RingLock::new(true);
        assert_eq!(usual.on(RingEvent::Suspending), RingAction::Lock);
        usual.done(RingAction::Lock, true);
        assert_eq!(usual.on(RingEvent::Woke), RingAction::Nothing);
        // The sleep's bound or a lost watch ended the wait for WOKE: the
        // SUSPENDING was still seen, so its WOKE locks nothing more.
        let mut bound = RingLock::new(true);
        bound.on(RingEvent::Suspending);
        bound.now(0);
        bound.now(SLEEP_MOST_MS);
        assert!(bound.may_check());
        assert_eq!(bound.on(RingEvent::Woke), RingAction::Nothing);
        // A second WOKE with no SUSPENDING between: locks again.
        assert_eq!(bound.on(RingEvent::Woke), RingAction::Lock);
        // No ring: nothing.
        assert_eq!(RingLock::new(false).on(RingEvent::Woke), RingAction::Nothing);
    }

    /// keyd-lock-1's fourth review: SUSPENDING was heard, but its Lock
    /// failed (keyd's channel full every try, keyd gone) - the machine
    /// slept with the ring unlocked. Its WOKE locks it, as a WOKE with no
    /// SUSPENDING does; once a Lock went through, WOKE adds nothing.
    #[test]
    fn a_wake_after_a_failed_lock_locks_the_ring() {
        let mut ring = RingLock::new(true);
        assert_eq!(ring.on(RingEvent::Suspending), RingAction::Lock);
        ring.done(RingAction::Lock, false);
        assert_eq!(ring.on(RingEvent::Woke), RingAction::Lock, "slept with the ring unlocked, its Lock failed");
        ring.done(RingAction::Lock, true);
        // The next sleep's Lock went through: nothing more at its WOKE.
        assert_eq!(ring.on(RingEvent::Suspending), RingAction::Lock);
        ring.done(RingAction::Lock, true);
        assert_eq!(ring.on(RingEvent::Woke), RingAction::Nothing);
        // A screen lock's Lock that failed, then a sleep whose Lock went
        // through: nothing at the WOKE.
        let mut screen = RingLock::new(true);
        assert_eq!(screen.on(RingEvent::ScreenLocked), RingAction::Lock);
        screen.done(RingAction::Lock, false);
        assert_eq!(screen.on(RingEvent::Suspending), RingAction::Lock);
        screen.done(RingAction::Lock, true);
        assert_eq!(screen.on(RingEvent::Woke), RingAction::Nothing);
        // A failed Lock, a right password that unlocked, then a sleep
        // whose Lock went through: nothing at the WOKE.
        let mut opened = RingLock::new(true);
        assert_eq!(opened.on(RingEvent::ScreenLocked), RingAction::Lock);
        opened.done(RingAction::Lock, false);
        let began = opened.begin_check();
        assert_eq!(opened.on(RingEvent::Checked { answer: Check::Right, began }), RingAction::Unlock);
        opened.done(RingAction::Unlock, true);
        assert_eq!(opened.on(RingEvent::Suspending), RingAction::Lock);
        opened.done(RingAction::Lock, true);
        assert_eq!(opened.on(RingEvent::Woke), RingAction::Nothing);
    }

    /// keyd-lock-1's fifth review: SUSPENDING's Lock failed, the WOKE
    /// was lost or late (the sleep's bound ended the wait), and the user
    /// unlocked with their password. A WOKE coming after that locks
    /// nothing: the unlock settled what the failed Lock left.
    #[test]
    fn a_late_wake_after_the_user_unlocked_locks_nothing() {
        let mut ring = RingLock::new(true);
        assert_eq!(ring.on(RingEvent::Suspending), RingAction::Lock);
        ring.done(RingAction::Lock, false);
        assert!(ring.lock_missed());
        ring.now(0);
        ring.now(SLEEP_MOST_MS);
        assert!(ring.may_check());
        let began = ring.begin_check();
        assert_eq!(ring.on(RingEvent::Checked { answer: Check::Right, began }), RingAction::Unlock);
        ring.done(RingAction::Unlock, true);
        assert!(!ring.lock_missed());
        assert_eq!(ring.on(RingEvent::Woke), RingAction::Nothing, "a late WOKE locked a ring the user had just unlocked");
        // A failed unlock leaves the missed Lock: the late WOKE locks.
        let mut failed = RingLock::new(true);
        failed.on(RingEvent::Suspending);
        failed.done(RingAction::Lock, false);
        failed.now(0);
        failed.now(SLEEP_MOST_MS);
        let began = failed.begin_check();
        assert_eq!(failed.on(RingEvent::Checked { answer: Check::Right, began }), RingAction::Unlock);
        failed.done(RingAction::Unlock, false);
        assert_eq!(failed.on(RingEvent::Woke), RingAction::Lock);
        // Sixth review: a failed unlock that keyd's State says did unlock
        // after all settles the missed Lock as a successful one does.
        let mut said = RingLock::new(true);
        said.on(RingEvent::Suspending);
        said.done(RingAction::Lock, false);
        said.now(0);
        said.now(SLEEP_MOST_MS);
        let began = said.begin_check();
        assert_eq!(said.on(RingEvent::Checked { answer: Check::Right, began }), RingAction::Unlock);
        said.done(RingAction::Unlock, false);
        said.known(Some(true));
        assert!(!said.lock_missed());
        assert_eq!(said.on(RingEvent::Woke), RingAction::Nothing);
    }

    /// power-watch-1: the lock is kept before it is made - `keep` sees
    /// the screen still unlocked and is handed the bytes the lock will
    /// keep; a display started again from them is locked, with the same
    /// passphrase. Nothing kept when it cannot lock, or is locked.
    #[test]
    fn a_lock_is_kept_before_it_is_made() {
        let mut t = Trusted::new([5; 16], hash);
        let mut seen: Vec<(bool, [u8; 50])> = Vec::new();
        // No passphrase, no check: L asks for one, nothing kept.
        t.attention();
        assert_eq!(t.locking(&mut |t, bytes| seen.push((t.locked(), *bytes)), |t| t.key(b'l', 0)), Outcome::Changed);
        assert!(seen.is_empty(), "kept though it could not lock");
        for &b in b"abc\nabc\n" {
            t.key(b, 0);
        }
        assert!(t.locked());
        assert_eq!(t.locking(&mut |t, bytes| seen.push((t.locked(), *bytes)), Trusted::lock_now), Outcome::Nothing);
        assert!(seen.is_empty(), "kept though locked already");
        for &b in b"abc\n" {
            t.key(b, 0);
        }
        assert!(!t.locked());
        // Each way to lock: kept first, while unlocked, as it is kept after.
        for way in 0..3 {
            seen.clear();
            let outcome = match way {
                0 => t.locking(&mut |t, bytes| seen.push((t.locked(), *bytes)), Trusted::lock_now),
                1 => t.locking(&mut |t, bytes| seen.push((t.locked(), *bytes)), Trusted::lock_if_chosen),
                _ => {
                    t.attention();
                    t.locking(&mut |t, bytes| seen.push((t.locked(), *bytes)), |t| t.key(b'L', 0))
                }
            };
            assert_eq!(outcome, Outcome::Locked, "way {way}");
            assert_eq!(seen.len(), 1, "way {way}: kept once");
            assert!(!seen[0].0, "way {way}: kept after the lock was made");
            assert_eq!(seen[0].1, t.kept(), "way {way}: kept other than the lock keeps");
            let mut again = Trusted::new([9; 16], hash);
            assert!(again.restore(&seen[0].1, false), "way {way}: a display started from it is not locked");
            for &b in b"abc\n" {
                again.key(b, 0);
            }
            assert!(!again.locked(), "way {way}: the passphrase kept does not open it");
            for &b in b"abc\n" {
                t.key(b, 0);
            }
            assert!(!t.locked());
        }
    }
}
