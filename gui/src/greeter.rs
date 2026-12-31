//! The log-in screen (K108, login-screen-1; `docs/design/login-screen.md`):
//! the display's own screen that asks for a name and a password once a
//! user is made, as GDM, the Windows logon and the macOS login window do.
//!
//! It is one of the system's screens, as the lock is (`trusted`): drawn
//! by the window server over everything, every key to it, the pointer to
//! nobody, nothing of the windows shown - so no program can draw it
//! first or read what is typed into it. It decides nothing: the log-in
//! (init's first shell) says what to ask (`ask`, `wait`, `busy`, `hide`),
//! and is sent what was typed (`take_name`, `take_password`), which it
//! alone checks against the user list. The display never sees a hash.
//!
//! ```text
//!   hidden ──ask(name)──▶ asking: name field ─Enter─▶ NAME to the log-in,
//!                           │  ▲ Tab                  the password field
//!                           ▼  │
//!                         password field ─Enter─▶ PASSWORD (and NAME first,
//!                                                 if it was not sent): busy
//!   busy/waiting: no key does anything; the log-in's next `ask` ends it
//!   hide: the session is on - every byte typed wiped
//!
//!   Restart, Shut down (login-followups-1): two buttons after the fields
//!     ─Enter─▶ POWER asked of the log-in ─▶ its CONFIRM: the question
//!     (and how many sessions over SSH it ends) ─Enter─▶ POWER,
//!     confirmed: busy. Escape: the button again
//! ```
//!
//! Keyboard only: Tab moves on - the name, the password, Restart, Shut
//! down, and round - and Shift+Tab back; Enter goes on,
//! Escape empties the field, Backspace deletes. What is typed is kept in
//! room taken once, so it never moves and leaves no copy behind, and is
//! wiped (zeros written) whenever it is let go of.
//!
//! The buttons are GDM's and the Windows logon's: anyone at the keyboard
//! may restart or switch off the machine before logging in, as they may
//! with its power button. The display only asks: the log-in, which holds
//! init.power, words the question - only it can ask init how many
//! sessions over SSH would end - and does it.

use alloc::string::String;
use alloc::vec::Vec;

/// The longest name or password, in bytes: the log-in's own TYPED_MAX.
pub const TYPED_MAX: usize = 256;

/// The longest note the log-in shows under the fields, in bytes.
pub const NOTE_MAX: usize = 200;

/// How long the greeter waits for the log-in's answer to a password, in
/// ms - Argon2id at 64 MiB, or an encrypted disk's unlock in the file
/// service, some seconds under emulation (as `trusted::CHECK_PATIENCE_MS`).
pub const ANSWER_PATIENCE_MS: u64 = 90_000;
/// How long after the question for Restart or Shut down comes up Enter is
/// not taken as its answer (login-followups-1): the Enter that asked it,
/// held, repeats - and must never answer it too. A fresh press after it
/// does.
pub const CONFIRM_SETTLE_MS: u64 = 500;

/// Which field takes the keys.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    Name,
    Password,
}

/// The log-in screen's power buttons (login-followups-1), in their order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Power {
    Restart,
    ShutDown,
}

impl Power {
    /// Its button's label, and what the screen reader says of it.
    pub fn name(self) -> &'static str {
        match self {
            Power::Restart => "Restart",
            Power::ShutDown => "Shut down",
        }
    }

    /// The question before it.
    pub fn question(self) -> &'static str {
        match self {
            Power::Restart => "Restart the computer?",
            Power::ShutDown => "Shut down the computer?",
        }
    }

    /// What is shown while it is done.
    pub fn busy(self) -> &'static str {
        match self {
            Power::Restart => "Restarting...",
            Power::ShutDown => "Shutting down...",
        }
    }

    /// Its byte in the messages: 1 restart, 2 shut down.
    pub fn code(self) -> u8 {
        match self {
            Power::Restart => 1,
            Power::ShutDown => 2,
        }
    }

    pub fn from_code(code: u8) -> Option<Power> {
        match code {
            1 => Some(Power::Restart),
            2 => Some(Power::ShutDown),
            _ => None,
        }
    }
}

/// What the greeter shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    /// Nothing: a session is on (or no log-in has asked yet).
    Hidden,
    /// The fields, one taking keys.
    Asking,
    /// The note and a countdown to `until` (ms): nothing typed is taken.
    Waiting { until: u64 },
    /// The note alone ("checking", "logging off"): nothing typed is taken.
    /// `since` is when, for `ANSWER_PATIENCE_MS`; None when the log-in
    /// itself said busy (it says when it is done).
    Busy { since: Option<u64> },
    /// The log-in's question before `power` (login-followups-1): Enter
    /// does it, Escape goes back to its button.
    Confirming { power: Power },
}

/// What a key or a message did, for the server to draw, say and send.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Nothing,
    /// Draw it again.
    Changed,
    /// The other field takes the keys now.
    Moved,
    /// Enter in the name field: `take_name` to the log-in (NAME).
    Name,
    /// Enter in the password field: `take_name` (NAME) and then
    /// `take_password` (PASSWORD) to the log-in, in that order - NAME
    /// again, so that a name changed after it was sent is the one checked.
    Password,
    /// The log-in did not answer a password in ANSWER_PATIENCE_MS: the
    /// fields again, the name kept.
    NoAnswer,
    /// It came up (it was hidden).
    Shown,
    /// It went: the windows.
    Gone,
    /// Enter on a power button (login-followups-1): POWER, not
    /// confirmed, to the log-in, which answers with its question.
    PowerAsked(Power),
    /// Enter at the question: POWER, confirmed, to the log-in.
    PowerChosen(Power),
}

/// The greeter's state.
pub struct Greeter {
    state: State,
    field: Field,
    /// What is typed in each field; room taken once (TYPED_MAX).
    name: Vec<u8>,
    password: Vec<u8>,
    /// What the log-in said under the fields.
    note: String,
    /// The power button with the focus (login-followups-1), if one has;
    /// else `field` takes the keys.
    button: Option<Power>,
    /// When the question for Restart or Shut down came up (ms): Enter is
    /// not its answer before CONFIRM_SETTLE_MS more.
    confirm_at: u64,
}

/// Zeros over every byte `bytes` holds, then empty: written so that the
/// compiler cannot leave them out (they are never read again).
pub fn wipe(bytes: &mut Vec<u8>) {
    for byte in bytes.iter_mut() {
        // SAFETY: a valid, aligned byte of the vector.
        unsafe { core::ptr::write_volatile(byte, 0) };
    }
    bytes.clear();
}

/// The note cut to NOTE_MAX bytes at a character's edge, and to one line.
fn note_of(text: &str) -> String {
    let line = text.split(['\n', '\r']).next().unwrap_or("");
    let mut end = line.len().min(NOTE_MAX);
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    String::from(&line[..end])
}

impl Default for Greeter {
    fn default() -> Greeter {
        Greeter::new()
    }
}

impl Greeter {
    pub fn new() -> Greeter {
        Greeter { state: State::Hidden, field: Field::Name, name: Vec::with_capacity(TYPED_MAX), password: Vec::with_capacity(TYPED_MAX), note: String::new(), button: None, confirm_at: 0 }
    }

    /// The power button with the focus, if one has it (login-followups-1).
    pub fn button(&self) -> Option<Power> {
        self.button
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn field(&self) -> Field {
        self.field
    }

    /// Whether it is up: every key to it, the pointer to nobody, nothing
    /// of the windows drawn, nothing locks (it is a lock already).
    pub fn shown(&self) -> bool {
        self.state != State::Hidden
    }

    pub fn note(&self) -> &str {
        &self.note
    }

    fn wipe_both(&mut self) {
        wipe(&mut self.name);
        wipe(&mut self.password);
    }

    fn appear(&mut self) -> Outcome {
        if self.state == State::Hidden {
            Outcome::Shown
        } else {
            Outcome::Changed
        }
    }

    /// The log-in asks for `field`, with `note` under it. For the name:
    /// both fields emptied (a new try). For the password: the name kept
    /// as typed - it is what the log-in was sent - and the password
    /// emptied.
    ///
    /// A field that is taking keys already is not emptied (the log-in's
    /// answer to a display started again, or to SHOWN, may come while
    /// someone types): what is being typed into it is kept - and so is
    /// the focus on a power button reached from it by Tab.
    pub fn ask(&mut self, field: Field, note: &str) -> Outcome {
        let typing = self.state == State::Asking && self.field == field;
        let outcome = self.appear();
        match field {
            _ if typing => {}
            Field::Name => self.wipe_both(),
            Field::Password => wipe(&mut self.password),
        }
        if !typing {
            self.button = None;
        }
        self.field = field;
        self.note = note_of(note);
        self.state = State::Asking;
        outcome
    }

    /// The log-in says wait `ms` (after a wrong password), with `note`:
    /// nothing typed is taken until its next `ask`. The countdown shown
    /// is the log-in's own wait; `now` is the caller's clock (ms).
    pub fn wait(&mut self, ms: u64, note: &str, now: u64) -> Outcome {
        let outcome = self.appear();
        self.wipe_both();
        self.field = Field::Name;
        self.button = None;
        self.note = note_of(note);
        self.state = State::Waiting { until: now.saturating_add(ms) };
        outcome
    }

    /// The log-in is busy (checking, logging a session off): `note`
    /// alone, nothing typed taken - and it covers everything at once, the
    /// windows and a lock alike.
    pub fn busy(&mut self, note: &str) -> Outcome {
        let outcome = self.appear();
        self.wipe_both();
        self.button = None;
        self.note = note_of(note);
        self.state = State::Busy { since: None };
        outcome
    }

    /// The session is on: gone, everything typed wiped.
    pub fn hide(&mut self) -> Outcome {
        self.wipe_both();
        self.note.clear();
        self.field = Field::Name;
        self.button = None;
        match core::mem::replace(&mut self.state, State::Hidden) {
            State::Hidden => Outcome::Nothing,
            _ => Outcome::Gone,
        }
    }

    /// Ctrl+Alt+Delete over it: what was typed is forgotten, the name
    /// field takes the keys. There is nothing behind it to go back to.
    /// The question before Restart or Shut down is put away too.
    pub fn attention(&mut self) -> Outcome {
        if !matches!(self.state, State::Asking | State::Confirming { .. }) {
            return Outcome::Nothing;
        }
        self.wipe_both();
        self.field = Field::Name;
        self.button = None;
        if matches!(self.state, State::Confirming { .. }) {
            self.note.clear();
        }
        self.state = State::Asking;
        Outcome::Changed
    }

    /// The log-in's question before `power` (login-followups-1), its
    /// answer to POWER not confirmed: `note` says what it ends (sessions
    /// over SSH). Taken only while that button has the focus - a question
    /// that comes after the focus moved on is dropped.
    pub fn confirm(&mut self, power: Power, note: &str, now: u64) -> Outcome {
        if self.state != State::Asking || self.button != Some(power) {
            return Outcome::Nothing;
        }
        self.confirm_at = now;
        self.note = note_of(note);
        self.state = State::Confirming { power };
        Outcome::Changed
    }

    /// Tab (`back`: Shift+Tab): the focus to the next stop - the name,
    /// the password, Restart, Shut down, and round - or the one before.
    pub fn tab(&mut self, back: bool) -> Outcome {
        if self.state != State::Asking {
            return Outcome::Nothing;
        }
        // The stops in order: 0 name, 1 password, 2 Restart, 3 Shut down.
        let at = match (self.button, self.field) {
            (Some(Power::Restart), _) => 2,
            (Some(Power::ShutDown), _) => 3,
            (None, Field::Name) => 0,
            (None, Field::Password) => 1,
        };
        let next = if back { (at + 3) % 4 } else { (at + 1) % 4 };
        match next {
            0 => (self.button, self.field) = (None, Field::Name),
            1 => (self.button, self.field) = (None, Field::Password),
            2 => self.button = Some(Power::Restart),
            _ => self.button = Some(Power::ShutDown),
        }
        Outcome::Moved
    }

    /// The seconds left of a wait, if one is on at `now` (ms).
    pub fn waiting(&self, now: u64) -> Option<u64> {
        match self.state {
            State::Waiting { until } if now < until => Some(until - now),
            _ => None,
        }
    }

    /// When an answer to a password is given up on (ms), if one is awaited.
    pub fn answer_due(&self) -> Option<u64> {
        match self.state {
            State::Busy { since: Some(since) } => Some(since.saturating_add(ANSWER_PATIENCE_MS)),
            _ => None,
        }
    }

    /// The time is `now` (ms): a password's answer awaited too long is
    /// given up on - the fields again, the password field taking keys,
    /// and a note saying so. A wait that has run out changes nothing by
    /// itself: the log-in asks again when its own wait is over.
    pub fn tick(&mut self, now: u64) -> Outcome {
        match self.answer_due() {
            Some(due) if now >= due => {
                wipe(&mut self.password);
                self.state = State::Asking;
                self.field = Field::Password;
                self.note = String::from("The log-in did not answer. Try again.");
                Outcome::NoAnswer
            }
            _ => Outcome::Nothing,
        }
    }

    /// One byte of a key (the terminal's bytes: Enter as '\n' or '\r',
    /// Backspace as 0x08 or 0x7F, Escape as 0x1B, Tab as 0x09), at `now`
    /// (ms). With two fields, Tab and Shift+Tab are the same move: the
    /// caller passes either as Tab.
    pub fn key(&mut self, byte: u8, now: u64) -> Outcome {
        // The question before Restart or Shut down: Enter does it, Escape
        // puts it away; nothing else.
        if let State::Confirming { power } = self.state {
            return match byte {
                // Too soon: the asking Enter's own repeat, not an answer.
                b'\n' | b'\r' if now < self.confirm_at.saturating_add(CONFIRM_SETTLE_MS) => Outcome::Nothing,
                b'\n' | b'\r' => {
                    self.state = State::Busy { since: Some(now) };
                    self.note = String::from(power.busy());
                    self.button = None;
                    Outcome::PowerChosen(power)
                }
                0x1B => {
                    self.state = State::Asking;
                    self.note.clear();
                    Outcome::Changed
                }
                _ => Outcome::Nothing,
            };
        }
        if self.state != State::Asking {
            return Outcome::Nothing;
        }
        // A power button with the focus: Enter asks the log-in, Tab moves
        // on, and nothing else does anything (nothing is typed into it).
        if let Some(power) = self.button {
            return match byte {
                b'\t' => self.tab(false),
                b'\n' | b'\r' => Outcome::PowerAsked(power),
                _ => Outcome::Nothing,
            };
        }
        match byte {
            b'\t' => self.tab(false),
            0x1B => {
                let typed = self.typed_mut();
                if typed.is_empty() {
                    return Outcome::Nothing;
                }
                wipe(typed);
                Outcome::Changed
            }
            0x08 | 0x7F => {
                let typed = self.typed_mut();
                if typed.is_empty() {
                    return Outcome::Nothing;
                }
                // The last character, whole: bytes taken from the end
                // while the one taken was a continuation byte - the
                // character before it is left alone.
                while let Some(last) = typed.last_mut() {
                    let continuation = *last & 0xC0 == 0x80;
                    // SAFETY: a valid byte of the vector.
                    unsafe { core::ptr::write_volatile(last, 0) };
                    typed.pop();
                    if !continuation {
                        break;
                    }
                }
                Outcome::Changed
            }
            b'\n' | b'\r' => self.enter(now),
            byte if (0x20..0x7F).contains(&byte) => {
                let typed = self.typed_mut();
                if typed.len() >= TYPED_MAX {
                    return Outcome::Nothing;
                }
                typed.push(byte);
                Outcome::Changed
            }
            _ => Outcome::Nothing,
        }
    }

    /// A key's text (the terminal's bytes for it), at `now` (ms): one
    /// byte as `key`; a character of more than one byte (UTF-8) typed
    /// whole, if it fits - never cut in two at TYPED_MAX, so a password
    /// set with `passwd` in any script can be typed here. Anything else
    /// (an arrow's sequence, a control character) does nothing.
    pub fn text(&mut self, text: &[u8], now: u64) -> Outcome {
        if let &[byte] = text {
            return self.key(byte, now);
        }
        if self.state != State::Asking || self.button.is_some() {
            return Outcome::Nothing;
        }
        let one_character = core::str::from_utf8(text).is_ok_and(|t| t.chars().count() == 1 && !t.chars().any(char::is_control));
        let typed = self.typed_mut();
        if !one_character || typed.len() + text.len() > TYPED_MAX {
            return Outcome::Nothing;
        }
        typed.extend_from_slice(text);
        Outcome::Changed
    }

    fn typed_mut(&mut self) -> &mut Vec<u8> {
        match self.field {
            Field::Name => &mut self.name,
            Field::Password => &mut self.password,
        }
    }

    fn enter(&mut self, now: u64) -> Outcome {
        match self.field {
            Field::Name if self.name.is_empty() => Outcome::Nothing,
            Field::Name => {
                self.field = Field::Password;
                Outcome::Name
            }
            // A password with no name: the name first.
            Field::Password if self.name.is_empty() => {
                self.field = Field::Name;
                Outcome::Moved
            }
            Field::Password if self.password.is_empty() => Outcome::Nothing,
            Field::Password => {
                self.state = State::Busy { since: Some(now) };
                self.note = String::from("Checking...");
                Outcome::Password
            }
        }
    }

    /// A copy of the name, for NAME (after `Outcome::Name` or
    /// `Outcome::Password`). The field keeps it: it is shown while the
    /// password is asked. The caller wipes the copy once it is sent.
    pub fn take_name(&self) -> Vec<u8> {
        self.name.clone()
    }

    /// The password, for PASSWORD (after `Outcome::Password`): moved out,
    /// the field left empty. The caller wipes it once it is sent.
    pub fn take_password(&mut self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.password.len());
        out.extend_from_slice(&self.password);
        wipe(&mut self.password);
        out
    }

    /// The name as shown (as typed; a byte that is not UTF-8 as '?').
    pub fn name_shown(&self) -> String {
        String::from_utf8_lossy(&self.name).into_owned()
    }

    /// The password as shown: one '*' a character.
    pub fn password_shown(&self) -> String {
        let characters = self.password.iter().filter(|&&b| b & 0xC0 != 0x80).count();
        "*".repeat(characters)
    }

    /// The lines the greeter shows, top to bottom: its heading; the two
    /// fields (with a mark at the one taking keys) and the power buttons
    /// (the focused one in brackets) - or, waiting or busy, none; or the
    /// question before Restart or Shut down; the note; and the countdown
    /// of a wait at `now`.
    pub fn lines(&self, now: u64) -> Vec<String> {
        let mut lines = Vec::new();
        if self.state == State::Hidden {
            return lines;
        }
        lines.push(String::from("Log in to TheTaaJ"));
        if self.state == State::Asking {
            let on = |field: Field| self.button.is_none() && self.field == field;
            let mark = |field: Field| if on(field) { "> " } else { "  " };
            let caret = |field: Field| if on(field) { "_" } else { "" };
            lines.push(alloc::format!("{}Name:     {}{}", mark(Field::Name), self.name_shown(), caret(Field::Name)));
            lines.push(alloc::format!("{}Password: {}{}", mark(Field::Password), self.password_shown(), caret(Field::Password)));
            let button = |power: Power| if self.button == Some(power) { alloc::format!("[ {} ]", power.name()) } else { alloc::format!("  {}  ", power.name()) };
            lines.push(alloc::format!("{}   {}", button(Power::Restart), button(Power::ShutDown)));
        }
        if let State::Confirming { power } = self.state {
            lines.push(String::from(power.question()));
        }
        if !self.note.is_empty() {
            lines.push(self.note.clone());
        }
        if let State::Confirming { power } = self.state {
            lines.push(alloc::format!("Enter: {}. Escape: cancel.", power.name().to_ascii_lowercase()));
        }
        if let Some(left) = self.waiting(now) {
            lines.push(alloc::format!("Try again in {} s.", left.div_ceil(1000)));
        }
        lines
    }

    /// What the screen reader says for `outcome` (K127): the heading and
    /// the field when it comes up or moves, the note when it changes,
    /// each character of the name as it is typed (`byte`, the key's), and
    /// "star" for each of the password's - never a byte of a password.
    pub fn spoken(&self, outcome: Outcome, byte: Option<u8>, note_changed: bool) -> String {
        self.spoken_text(outcome, byte.as_ref().map(core::slice::from_ref), note_changed)
    }

    /// `spoken`, for a key's whole text (`text`): a name's character of
    /// more than one byte said as itself.
    pub fn spoken_text(&self, outcome: Outcome, text: Option<&[u8]>, note_changed: bool) -> String {
        let byte = text.and_then(|t| t.first().copied());
        let character = text.filter(|t| t.len() > 1).and_then(|t| core::str::from_utf8(t).ok());
        let field = match self.field {
            Field::Name => "Name",
            Field::Password => "Password",
        };
        let mut said = String::new();
        let mut add = |text: &str| {
            if !text.is_empty() {
                if said.ends_with(['.', '?', '!']) {
                    said.push(' ');
                } else if !said.is_empty() {
                    said.push_str(". ");
                }
                said.push_str(text);
            }
        };
        if let State::Confirming { power } = self.state {
            // The question came.
            if outcome == Outcome::Changed {
                add(power.question());
                add(&self.note);
                add(&alloc::format!("Enter: {}. Escape: cancel", power.name().to_ascii_lowercase()));
            }
            return said;
        }
        match outcome {
            Outcome::Nothing | Outcome::PowerAsked(_) => {}
            Outcome::PowerChosen(power) => add(power.busy()),
            Outcome::Moved if self.state == State::Asking && self.button.is_some() => {
                add(&alloc::format!("{} button", self.button.map_or("", Power::name)));
            }
            // Escape at the question: back at its button.
            Outcome::Changed if self.state == State::Asking && self.button.is_some() => {
                add("cancelled");
                add(&alloc::format!("{} button", self.button.map_or("", Power::name)));
            }
            Outcome::Shown => {
                add("Log in to TheTaaJ");
                if self.state == State::Asking {
                    add(field);
                }
            }
            Outcome::Gone => add("Logged in"),
            Outcome::Moved | Outcome::Name => add(field),
            Outcome::Password => add("Checking"),
            Outcome::NoAnswer => add(&self.note),
            Outcome::Changed => {
                if self.state == State::Asking && !note_changed {
                    match (self.field, byte) {
                        (_, Some(0x08 | 0x7F)) => add("deleted"),
                        (_, Some(0x1B)) => add("emptied"),
                        (Field::Password, Some(_)) => add("star"),
                        (Field::Name, Some(_)) if character.is_some() => add(character.unwrap_or("")),
                        (Field::Name, Some(byte)) if byte.is_ascii_graphic() => {
                            let mut one = [0u8; 4];
                            add(char::from(byte).encode_utf8(&mut one));
                        }
                        (Field::Name, Some(b' ')) => add("space"),
                        _ => {}
                    }
                } else if self.state == State::Asking {
                    add(field);
                }
            }
        }
        if note_changed && !matches!(outcome, Outcome::NoAnswer) {
            add(&self.note);
        }
        said
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each character as the display passes a key's text (`text`).
    fn typed(g: &mut Greeter, text: &str) {
        for c in text.chars() {
            let mut one = [0u8; 4];
            g.text(c.encode_utf8(&mut one).as_bytes(), 0);
        }
    }

    #[test]
    fn hidden_takes_nothing() {
        let mut g = Greeter::new();
        assert!(!g.shown());
        assert_eq!(g.key(b'a', 0), Outcome::Nothing);
        assert_eq!(g.key(b'\n', 0), Outcome::Nothing);
        assert!(g.lines(0).is_empty());
        assert_eq!(g.attention(), Outcome::Nothing);
    }

    #[test]
    fn a_name_then_a_password() {
        let mut g = Greeter::new();
        assert_eq!(g.ask(Field::Name, ""), Outcome::Shown);
        assert!(g.shown());
        typed(&mut g, "bob");
        assert_eq!(g.key(b'\r', 0), Outcome::Name);
        assert_eq!(g.take_name(), b"bob");
        assert_eq!(g.field(), Field::Password);
        // The log-in asks for it: the name kept.
        assert_eq!(g.ask(Field::Password, ""), Outcome::Changed);
        assert_eq!(g.name_shown(), "bob");
        typed(&mut g, "pw");
        assert_eq!(g.password_shown(), "**");
        assert_eq!(g.key(b'\n', 5), Outcome::Password);
        assert_eq!(g.take_name(), b"bob");
        assert_eq!(g.take_password(), b"pw");
        assert_eq!(g.password_shown(), "", "moved out, not copied");
        assert_eq!(g.state(), State::Busy { since: Some(5) });
        // Nothing typed while it is checked.
        assert_eq!(g.key(b'x', 6), Outcome::Nothing);
        assert_eq!(g.key(b'\n', 6), Outcome::Nothing);
        assert_eq!(g.hide(), Outcome::Gone);
        assert!(!g.shown());
        assert_eq!(g.name_shown(), "", "everything wiped at the session's start");
    }

    #[test]
    fn enter_on_empty_fields_sends_nothing() {
        let mut g = Greeter::new();
        g.ask(Field::Name, "");
        assert_eq!(g.key(b'\n', 0), Outcome::Nothing);
        g.key(b'\t', 0);
        assert_eq!(g.field(), Field::Password);
        typed(&mut g, "pw");
        // A password with no name: back to the name, nothing sent.
        assert_eq!(g.key(b'\n', 0), Outcome::Moved);
        assert_eq!(g.field(), Field::Name);
        typed(&mut g, "ann");
        g.key(b'\t', 0);
        assert_eq!(g.password_shown(), "**", "kept across the move");
        // Name typed, password field reached by Tab: Enter sends both.
        assert_eq!(g.key(b'\n', 0), Outcome::Password);
        assert_eq!(g.take_name(), b"ann");
        assert_eq!(g.take_password(), b"pw");
        let mut g = Greeter::new();
        g.ask(Field::Password, "");
        typed(&mut g, "x");
        g.key(b'\x08', 0);
        assert_eq!(g.key(b'\n', 0), Outcome::Moved, "no name: the name first");
    }

    #[test]
    fn a_wrong_one_waits_for_the_log_in() {
        let mut g = Greeter::new();
        g.ask(Field::Name, "");
        typed(&mut g, "bob\npw");
        assert_eq!(g.key(b'\n', 100), Outcome::Password);
        let _ = g.take_password();
        assert_eq!(g.wait(2000, "Wrong name or password.", 200), Outcome::Changed);
        assert_eq!(g.name_shown(), "", "a new try starts from the name");
        assert_eq!(g.waiting(200), Some(2000));
        assert_eq!(g.key(b'a', 300), Outcome::Nothing, "nothing typed during the wait is kept");
        assert!(g.lines(1300).iter().any(|l| l == "Try again in 1 s."));
        assert!(g.lines(1300).iter().any(|l| l == "Wrong name or password."));
        // The wait over, still waiting until the log-in asks.
        assert_eq!(g.tick(5000), Outcome::Nothing);
        assert_eq!(g.key(b'a', 5000), Outcome::Nothing);
        assert_eq!(g.ask(Field::Name, "Wrong name or password."), Outcome::Changed);
        assert_eq!(g.key(b'a', 5001), Outcome::Changed);
        // Asked again for the field being typed into: kept.
        assert_eq!(g.ask(Field::Name, ""), Outcome::Changed);
        assert_eq!(g.name_shown(), "a");
    }

    #[test]
    fn no_answer_gives_the_fields_back() {
        let mut g = Greeter::new();
        g.ask(Field::Name, "");
        typed(&mut g, "bob\npw");
        g.key(b'\n', 1000);
        assert_eq!(g.answer_due(), Some(1000 + ANSWER_PATIENCE_MS));
        assert_eq!(g.tick(1000 + ANSWER_PATIENCE_MS - 1), Outcome::Nothing);
        assert_eq!(g.tick(1000 + ANSWER_PATIENCE_MS), Outcome::NoAnswer);
        assert_eq!(g.state(), State::Asking);
        assert_eq!(g.field(), Field::Password);
        assert_eq!(g.name_shown(), "bob");
        assert_eq!(g.password_shown(), "");
        // The log-in's own busy is never given up on.
        g.busy("Logging off...");
        assert_eq!(g.answer_due(), None);
        assert_eq!(g.tick(u64::MAX), Outcome::Nothing);
    }

    #[test]
    fn escape_backspace_attention_wipe() {
        let mut g = Greeter::new();
        g.ask(Field::Name, "");
        typed(&mut g, "bo");
        assert_eq!(g.key(0x7F, 0), Outcome::Changed);
        assert_eq!(g.name_shown(), "b");
        assert_eq!(g.key(0x1B, 0), Outcome::Changed);
        assert_eq!(g.name_shown(), "");
        assert_eq!(g.key(0x1B, 0), Outcome::Nothing);
        assert_eq!(g.key(0x08, 0), Outcome::Nothing);
        typed(&mut g, "bob\tpw");
        assert_eq!(g.attention(), Outcome::Changed);
        assert_eq!((g.name_shown().as_str(), g.password_shown().as_str(), g.field()), ("", "", Field::Name));
        // A character of two bytes goes whole.
        typed(&mut g, "z\u{e9}");
        g.key(0x7F, 0);
        assert_eq!(g.name_shown(), "z");
        // An ASCII one after a two-byte one: only it goes.
        typed(&mut g, "\u{e9}a");
        g.key(0x7F, 0);
        assert_eq!(g.name_shown(), "z\u{e9}");
        g.key(0x7F, 0);
        g.key(0x7F, 0);
        assert_eq!(g.name_shown(), "");
        g.key(b'\t', 0);
        typed(&mut g, "\u{e9}\u{e9}");
        assert_eq!(g.password_shown(), "**", "a star a character");
    }

    #[test]
    fn a_character_of_any_script_is_typed_whole() {
        let mut g = Greeter::new();
        assert_eq!(g.text("\u{e9}".as_bytes(), 0), Outcome::Nothing, "hidden: nothing");
        g.ask(Field::Name, "");
        let o = g.text("\u{e9}".as_bytes(), 0);
        assert_eq!(g.spoken_text(o, Some("\u{e9}".as_bytes()), false), "\u{e9}");
        g.key(b'\n', 0);
        let o = g.text("\u{3b1}".as_bytes(), 0);
        assert_eq!(g.spoken_text(o, Some("\u{3b1}".as_bytes()), false), "star", "never the password's character");
        assert_eq!(g.password_shown(), "*");
        // A byte alone above ASCII is no character: refused, as is an
        // arrow's sequence or a control character.
        assert_eq!(g.key(0xC3, 0), Outcome::Nothing);
        assert_eq!(g.text(b"\x1b[A", 0), Outcome::Nothing);
        assert_eq!(g.text("\u{85}".as_bytes(), 0), Outcome::Nothing);
        // Never cut in two at TYPED_MAX.
        for _ in 0..TYPED_MAX - 3 {
            g.key(b'a', 0);
        }
        assert_eq!(g.text("\u{3b1}".as_bytes(), 0), Outcome::Nothing, "one byte of room left");
        assert_eq!(g.key(b'b', 0), Outcome::Changed);
        assert_eq!(g.key(b'c', 0), Outcome::Nothing);
        assert_eq!(g.take_password().len(), TYPED_MAX);
    }

    #[test]
    fn never_longer_than_typed_max() {
        let mut g = Greeter::new();
        g.ask(Field::Name, "");
        for _ in 0..TYPED_MAX + 10 {
            g.key(b'a', 0);
        }
        assert_eq!(g.take_name().len(), TYPED_MAX);
        assert_eq!(g.name.capacity(), TYPED_MAX, "the room never moved");
        g.key(b'\t', 0);
        for _ in 0..TYPED_MAX + 10 {
            g.key(b'p', 0);
        }
        assert_eq!(g.password.capacity(), TYPED_MAX, "the room never moved");
    }

    #[test]
    fn control_bytes_are_not_typed() {
        let mut g = Greeter::new();
        g.ask(Field::Name, "");
        for b in [0u8, 1, 3, 4, 0x1F] {
            assert_eq!(g.key(b, 0), Outcome::Nothing);
        }
        assert_eq!(g.name_shown(), "");
    }

    #[test]
    fn notes_are_one_short_line() {
        let mut g = Greeter::new();
        g.ask(Field::Name, "first\nsecond");
        assert_eq!(g.note(), "first");
        let long = "\u{e9}".repeat(NOTE_MAX);
        g.ask(Field::Name, &long);
        assert!(g.note().len() <= NOTE_MAX && g.note().chars().all(|c| c == '\u{e9}'));
    }

    #[test]
    fn busy_covers_and_hides_the_fields() {
        let mut g = Greeter::new();
        assert_eq!(g.busy("Logging off..."), Outcome::Shown);
        assert!(g.shown());
        let lines = g.lines(0);
        assert_eq!(lines, ["Log in to TheTaaJ", "Logging off..."]);
        assert_eq!(g.attention(), Outcome::Nothing);
    }

    #[test]
    fn the_reader_never_says_a_password() {
        let mut g = Greeter::new();
        let shown = g.ask(Field::Name, "");
        assert_eq!(g.spoken(shown, None, false), "Log in to TheTaaJ. Name");
        let o = g.key(b'b', 0);
        assert_eq!(g.spoken(o, Some(b'b'), false), "b");
        let o = g.key(b'\n', 0);
        assert_eq!(g.spoken(o, Some(b'\n'), false), "Password");
        for &b in b"s3cret" {
            let o = g.key(b, 0);
            let said = g.spoken(o, Some(b), false);
            assert_eq!(said, "star");
        }
        let o = g.key(0x7F, 0);
        assert_eq!(g.spoken(o, Some(0x7F), false), "deleted");
        let o = g.key(b'\n', 0);
        let said = g.spoken(o, Some(b'\n'), false);
        assert!(!said.contains("s3cre"), "{said}");
        let o = g.wait(1000, "Wrong name or password.", 0);
        assert_eq!(g.spoken(o, None, true), "Wrong name or password.");
    }

    #[test]
    fn lines_show_the_field_taking_keys() {
        let mut g = Greeter::new();
        g.ask(Field::Name, "");
        typed(&mut g, "ann");
        let lines = g.lines(0);
        assert_eq!(lines[1], "> Name:     ann_");
        assert_eq!(lines[2], "  Password: ");
        g.key(b'\t', 0);
        typed(&mut g, "xy");
        let lines = g.lines(0);
        assert_eq!(lines[1], "  Name:     ann");
        assert_eq!(lines[2], "> Password: **_");
    }

    #[test]
    fn tab_reaches_the_power_buttons_and_back() {
        let mut g = Greeter::new();
        g.ask(Field::Name, "");
        typed(&mut g, "bob");
        assert_eq!(g.tab(false), Outcome::Moved);
        assert_eq!((g.button(), g.field()), (None, Field::Password));
        assert_eq!(g.key(b'\t', 0), Outcome::Moved);
        assert_eq!(g.button(), Some(Power::Restart));
        assert_eq!(g.spoken(Outcome::Moved, None, false), "Restart button");
        assert_eq!(g.tab(false), Outcome::Moved);
        assert_eq!(g.button(), Some(Power::ShutDown));
        assert!(g.lines(0).iter().any(|l| l == "  Restart     [ Shut down ]"), "{:?}", g.lines(0));
        assert_eq!(g.tab(false), Outcome::Moved);
        assert_eq!((g.button(), g.field()), (None, Field::Name), "round to the name");
        assert_eq!(g.tab(true), Outcome::Moved);
        assert_eq!(g.button(), Some(Power::ShutDown), "Shift+Tab goes back");
        assert_eq!(g.tab(true), Outcome::Moved);
        assert_eq!(g.button(), Some(Power::Restart));
        // Nothing is typed into a button; what the fields hold stays.
        assert_eq!(g.key(b'x', 0), Outcome::Nothing);
        assert_eq!(g.text("\u{e9}".as_bytes(), 0), Outcome::Nothing);
        assert_eq!(g.key(0x7F, 0), Outcome::Nothing);
        assert_eq!(g.name_shown(), "bob");
        // The log-in asking for the field again keeps the focus there.
        assert_eq!(g.ask(Field::Name, ""), Outcome::Changed);
        assert_eq!(g.button(), Some(Power::Restart));
        assert_eq!(g.name_shown(), "bob");
    }

    #[test]
    fn a_power_button_asks_the_log_in_then_its_question() {
        let mut g = Greeter::new();
        g.ask(Field::Name, "");
        g.tab(true);
        assert_eq!(g.button(), Some(Power::ShutDown));
        assert_eq!(g.key(b'\n', 0), Outcome::PowerAsked(Power::ShutDown), "nothing done yet: the log-in asks first");
        assert_eq!(g.state(), State::Asking);
        // A question for the other button is not taken.
        assert_eq!(g.confirm(Power::Restart, "x", 0), Outcome::Nothing);
        let o = g.confirm(Power::ShutDown, "2 sessions over SSH are ended too.", 0);
        assert_eq!(o, Outcome::Changed);
        assert_eq!(g.state(), State::Confirming { power: Power::ShutDown });
        assert_eq!(g.lines(0), ["Log in to TheTaaJ", "Shut down the computer?", "2 sessions over SSH are ended too.", "Enter: shut down. Escape: cancel."]);
        assert_eq!(g.spoken(o, None, true), "Shut down the computer? 2 sessions over SSH are ended too. Enter: shut down. Escape: cancel");
        assert_eq!(g.key(b'a', 0), Outcome::Nothing);
        assert_eq!(g.tab(false), Outcome::Nothing);
        // Escape: back at the button, nothing done.
        let o = g.key(0x1B, 0);
        assert_eq!(o, Outcome::Changed);
        assert_eq!((g.state(), g.button(), g.note()), (State::Asking, Some(Power::ShutDown), ""));
        assert_eq!(g.spoken(o, Some(0x1B), true), "cancelled. Shut down button");
        // Asked again, and Enter: chosen, busy until the log-in says.
        g.key(b'\r', 0);
        g.confirm(Power::ShutDown, "", 1000);
        // The asking Enter held: its repeats are no answer.
        assert_eq!(g.key(b'\r', 1000), Outcome::Nothing, "a repeat at once");
        assert_eq!(g.key(b'\r', 1000 + CONFIRM_SETTLE_MS - 1), Outcome::Nothing, "a repeat before the settle");
        assert!(matches!(g.state(), State::Confirming { .. }));
        let t = 1000 + CONFIRM_SETTLE_MS;
        let o = g.key(b'\r', t);
        assert_eq!(o, Outcome::PowerChosen(Power::ShutDown));
        assert_eq!(g.state(), State::Busy { since: Some(t) });
        assert_eq!(g.spoken(o, None, false), "Shutting down...");
        assert_eq!(g.key(b'\r', t + 1), Outcome::Nothing, "once");
        // The log-in silent: the fields again.
        assert_eq!(g.tick(t + ANSWER_PATIENCE_MS), Outcome::NoAnswer);
        assert_eq!(g.button(), None);
    }

    #[test]
    fn the_question_goes_with_ctrl_alt_delete_and_a_new_ask() {
        let mut g = Greeter::new();
        g.ask(Field::Name, "");
        typed(&mut g, "ann");
        g.tab(false);
        g.tab(false);
        g.key(b'\n', 0);
        g.confirm(Power::Restart, "", 0);
        assert_eq!(g.attention(), Outcome::Changed);
        assert_eq!((g.state(), g.button(), g.field(), g.name_shown().as_str(), g.note()), (State::Asking, None, Field::Name, "", ""));
        g.tab(true);
        g.tab(true);
        g.key(b'\n', 0);
        g.confirm(Power::Restart, "", 0);
        // The log-in asks anew (a wait over, a display started again):
        // the question goes, the name field takes the keys.
        g.wait(1000, "The computer could not be restarted.", 0);
        assert_eq!(g.button(), None);
        g.ask(Field::Name, "");
        assert_eq!((g.state(), g.button()), (State::Asking, None));
    }
}
