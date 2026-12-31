//! The window protocol: what programs and the window server say to each
//! other, as bytes.
//!
//! A program opens a window by sending OPEN on the window server's
//! channel (the registry's "windows"), with two handles:
//!
//!   1. one end of a new channel - the window's own, from then on;
//!   2. a memory object of at least width x height pixels (4 bytes
//!      each): the window's contents, which the program draws in and
//!      the server reads.
//!
//! Everything after that is on the window's channel, both ways:
//!
//! ```text
//!   program                                server
//!      │── OPEN (on "windows") ──────────────▶│
//!      │◀──────────── OPENED id, format ───────│   or REFUSED, why
//!      │   draws into the memory               │
//!      │── DAMAGE x, y, w, h ────────────────▶│   copies that part to the screen
//!      │◀──────── POINTER x, y, buttons ───────│   a click in the window
//!      │◀──────── KEY bytes ───────────────────│   typed while it has the focus
//!      │◀──────── FOCUS yes/no ────────────────│
//!      │◀──────── CLOSE ───────────────────────│   its close box was clicked
//!      │◀──────── COPY ────────────────────────│   the user pressed Ctrl+Shift+C
//!      │── COPIED length, + memory ──────────▶│   what is selected, if anything
//!      │◀──────── CUT ─────────────────────────│   Ctrl+Shift+X: as COPY, and the
//!      │── COPIED length, + memory ──────────▶│   program takes the selection out
//!      │◀──────── PASTE length, + memory ──────│   the user pressed Ctrl+Shift+V
//!      │◀──────── RESIZE width, height ────────│   its corner was dragged (K40)
//!      │── RESIZED width, height, + memory ──▶│   drawn at that size, or near it
//!      │── (closes its end) ─────────────────▶│   the window goes
//! ```
//!
//! Resizing (K40): the user drags a window's corner; the server asks its
//! program to draw at the size the window manager chose (RESIZE). The
//! program makes a new memory object of the size it will draw at - that
//! one, or one near it that suits it better (a terminal, whole cells) -
//! draws, and hands it over (RESIZED); from then on the window is that
//! size and those pixels. A program that does not answer keeps its size.
//!
//! Copy and paste (K120, K41): the server holds the clipboard, and moves
//! text only on the user's keys - Ctrl+Shift+C asks the window with the
//! focus for what is selected in it (a COPIED answers only a COPY just
//! asked), Ctrl+Shift+X the same but the program takes it out of its
//! text too (CUT, J49), Ctrl+Shift+V hands that window a read-only copy
//! of it. The
//! text travels as a memory object, never through the messages, so it
//! can be longer than one.
//!
//! The pixels never travel in messages: they are shared memory, and a
//! DAMAGE message only says which part changed. A window is closed by
//! closing the channel - so a program that crashes closes its windows
//! without saying anything, because the kernel closes its handles.
//!
//! Numbers are little-endian, as everywhere else in TheTaaJ.

use gfx::{Format, Rect};

/// The longest title, in bytes.
pub const TITLE_MAX: usize = 32;
/// The longest `Event::Launch`: a program's name (32), or a path an
/// entry opens (desktop-basics-1: `apps::OPEN_MAX`) - what the terminal
/// passes on after abi::stream::LAUNCH in its 64-byte message.
pub const LAUNCH_MAX: usize = 56;
/// The largest window, either way, in pixels.
pub const SIZE_MAX: u32 = 2048;

/// On the server's channel: open a window.
pub const OPEN: u8 = 1;

/// A request to open a window: its size (the part the program draws -
/// the frame around it is the server's) and its title.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Open<'a> {
    pub width: u32,
    pub height: u32,
    pub title: &'a [u8],
}

impl<'a> Open<'a> {
    /// OPEN, width and height (u16 each), then the title. None if the
    /// title is too long, the size out of range, or `out` too small.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        if !valid_size(self.width, self.height) || self.title.len() > TITLE_MAX {
            return None;
        }
        let length = 5 + self.title.len();
        let out = out.get_mut(..length)?;
        out[0] = OPEN;
        out[1..3].copy_from_slice(&(self.width as u16).to_le_bytes());
        out[3..5].copy_from_slice(&(self.height as u16).to_le_bytes());
        out[5..].copy_from_slice(self.title);
        Some(length)
    }

    pub fn decode(bytes: &'a [u8]) -> Option<Open<'a>> {
        if bytes.len() < 5 || bytes[0] != OPEN || bytes.len() - 5 > TITLE_MAX {
            return None;
        }
        let width = u32::from(u16::from_le_bytes([bytes[1], bytes[2]]));
        let height = u32::from(u16::from_le_bytes([bytes[3], bytes[4]]));
        valid_size(width, height).then_some(Open { width, height, title: &bytes[5..] })
    }

    /// The bytes the window's memory must hold at least.
    pub fn bytes(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height) * 4
    }
}

/// On the server's channel: a notification (K126) - a line of text the
/// server shows for a while at the screen's top right, over everything,
/// from any program that may open windows, with a window or not.
pub const NOTIFY: u8 = 2;
/// The longest notification, in bytes of UTF-8.
pub const NOTICE_MAX: usize = 120;

/// A notification: NOTIFY, then its text - 1 to NOTICE_MAX bytes of
/// UTF-8.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Notice<'a> {
    pub text: &'a str,
}

impl<'a> Notice<'a> {
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let text = self.text.as_bytes();
        if text.is_empty() || text.len() > NOTICE_MAX {
            return None;
        }
        let out = out.get_mut(..1 + text.len())?;
        out[0] = NOTIFY;
        out[1..].copy_from_slice(text);
        Some(1 + text.len())
    }

    pub fn decode(bytes: &'a [u8]) -> Option<Notice<'a>> {
        let (&NOTIFY, text) = bytes.split_first()? else { return None };
        if text.is_empty() || text.len() > NOTICE_MAX {
            return None;
        }
        core::str::from_utf8(text).ok().map(|text| Notice { text })
    }
}

/// On the display's session door (K279, chooser-session-2; its own door
/// since k279-door-1: the registry's `windows.sessions`, which only the
/// log-in is given): a user's session registered by the log-in - one
/// byte, SESSION, and exactly three handles, in this order: the
/// session's door (a channel's receiving end: its programs' `windows`),
/// its own chooser's requests (a channel's sending end), and its hold
/// (one end of a channel; the log-in keeps the other, and closes it when
/// the session ends). Taken only there: on the machine's `windows`
/// (`SESSION_NOT_REGISTRATION`), on a session's door
/// (`SESSION_FROM_SESSION`), or with other handles, all three are closed
/// and nothing is registered. Answered on the hold (`SessionAnswer`).
pub const SESSION: u8 = 3;

/// On a session's hold, from the log-in (K279, k279-restart-1): the
/// session's file chooser started again after it crashed - one byte,
/// SESSION_CHOOSER, and exactly one handle: the new chooser's requests
/// (a channel's sending end). The display puts it in place of the one
/// that ended, so the session's windows choose again; a choice the old
/// one had open is answered Cancelled. Answered on the hold, as SESSION
/// is (`SessionAnswer`: `Registered` with the session's own number, or
/// `Refused`). Only the log-in holds the hold, so only the log-in can
/// send it; any other message there is dropped, its handles closed.
pub const SESSION_CHOOSER: u8 = 4;

/// The display's answer to SESSION, on the session's hold: `[1, id u32
/// LE]` registered, or `[2, why u8]` refused (`SESSION_FROM_SESSION`,
/// `SESSION_FULL`, `SESSION_SHARED`). Anything else - the hold closed, or
/// no answer in time - the log-in takes as refused. SESSION_CHOOSER is
/// answered the same way (`SESSION_UNKNOWN` for a session not live).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SessionAnswer {
    Registered(u32),
    Refused(u8),
}

/// SESSION came through a session's door.
pub const SESSION_FROM_SESSION: u8 = 1;
/// SESSIONS_MAX sessions are registered already (`gui::choosers`).
pub const SESSION_FULL: u8 = 2;
/// One of its handles is another session's, or the machine's, already.
pub const SESSION_SHARED: u8 = 3;
/// SESSION_CHOOSER for a session the display does not hold (ended, or
/// never registered).
pub const SESSION_UNKNOWN: u8 = 4;
/// SESSION came on the machine's `windows`, not the session door
/// (k279-door-1): a program holding `windows` - init's, an
/// administrator's - can no longer register sessions.
pub const SESSION_NOT_REGISTRATION: u8 = 5;

impl SessionAnswer {
    pub fn encode(&self, out: &mut [u8; 5]) -> usize {
        match *self {
            SessionAnswer::Registered(id) => {
                out[0] = 1;
                out[1..5].copy_from_slice(&id.to_le_bytes());
                5
            }
            SessionAnswer::Refused(why) => {
                out[0] = 2;
                out[1] = why;
                2
            }
        }
    }

    pub fn decode(bytes: &[u8]) -> Option<SessionAnswer> {
        match bytes {
            [1, a, b, c, d] => Some(SessionAnswer::Registered(u32::from_le_bytes([*a, *b, *c, *d]))),
            [2, why] => Some(SessionAnswer::Refused(*why)),
            _ => None,
        }
    }

    /// Why, in words for a person.
    pub fn why(why: u8) -> &'static str {
        match why {
            SESSION_FROM_SESSION => "it came through a session's door",
            SESSION_FULL => "the display has as many sessions as it can hold",
            SESSION_SHARED => "a handle of it is another session's",
            SESSION_UNKNOWN => "its session is not the display's",
            SESSION_NOT_REGISTRATION => "it was not asked on the display's session door",
            _ => "refused",
        }
    }
}

/// True for a SESSION message: the one byte, nothing after it.
pub fn is_session(bytes: &[u8]) -> bool {
    bytes == [SESSION]
}

/// True for a SESSION_CHOOSER message: the one byte, nothing after it.
pub fn is_session_chooser(bytes: &[u8]) -> bool {
    bytes == [SESSION_CHOOSER]
}

/// On the display's session door (`windows.sessions`, the log-in's
/// alone - init's shell), k125-lock-1: a program's own door. Two bytes,
/// PROGRAM and its permissions (`PERMIT_FULLSCREEN`), and exactly one
/// handle: the receiving end of a channel whose sending end the shell
/// gives the program as its `windows` (the registry's GIVE). Windows
/// opened through it count against one program's limit
/// (`limits::Programs`), and it may go full screen on its own only if
/// its permissions say. Not answered: refused (anywhere else, other
/// bytes, other handles, the display's table full), the handle is
/// closed, and the program finds its `windows` closed - it opens no
/// window, rather than one counted as nobody's.
pub const PROGRAM: u8 = 5;
/// PROGRAM's permission: its windows may cover the whole screen when the
/// program asks (`Request::Fullscreen`) - its manifest says `fullscreen`.
pub const PERMIT_FULLSCREEN: u8 = 1;

/// PROGRAM's permissions, if `bytes` is a PROGRAM message - none other
/// than those known.
pub fn program_door(bytes: &[u8]) -> Option<u8> {
    match bytes {
        [PROGRAM, permits] if permits & !PERMIT_FULLSCREEN == 0 => Some(*permits),
        _ => None,
    }
}

/// On the display's session door (k125-lock-1): the log-in's channel for
/// checking the session's password at the screen lock - one byte,
/// CHECKER, and exactly one handle, one end of a channel; the log-in
/// keeps the other, and closes it when the session ends. Sent when a
/// session starts (an administrator's too). The display sends `CheckAsk`
/// on it, and the log-in answers `CheckAnswer`. A newer one takes the
/// place of the one before.
pub const CHECKER: u8 = 6;

/// True for a CHECKER message: the one byte, nothing after it.
pub fn is_checker(bytes: &[u8]) -> bool {
    bytes == [CHECKER]
}

/// On the server's channel - wherever a window may be opened: the
/// machine's `windows`, a session's door, a program's own door - the
/// desktop's picture without a window (desktop-basics-1): what
/// `wallpaper` sends at boot and when the setting changes, so that no
/// window opens and closes on the screen for it. DESK_PICTURE, the
/// picture's width and height (u32 each, both 0 for none: the drawn
/// wallpaper again) and how it is laid (`wallpaper::Fit::code`), and
/// exactly one handle: a sealed memory object of width x height pixels
/// in XRGB8888 whatever the screen's format (the display converts where
/// it differs), which the display maps read-only, as
/// `Request::Wallpaper`'s. Anything a window may ask for, so it gives no
/// right a window does not have. Not answered.
pub const DESK_PICTURE: u8 = 7;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DeskPicture {
    pub width: u32,
    pub height: u32,
    pub fit: crate::wallpaper::Fit,
}

impl DeskPicture {
    /// The message's length.
    pub const LENGTH: usize = 10;

    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        if !wallpaper_sides(self.width, self.height) {
            return None;
        }
        let out = out.get_mut(..Self::LENGTH)?;
        out[0] = DESK_PICTURE;
        out[1..5].copy_from_slice(&self.width.to_le_bytes());
        out[5..9].copy_from_slice(&self.height.to_le_bytes());
        out[9] = self.fit.code();
        Some(Self::LENGTH)
    }

    pub fn decode(bytes: &[u8]) -> Option<DeskPicture> {
        let &[DESK_PICTURE, a, b, c, d, e, f, g, h, fit] = bytes else { return None };
        let (width, height) = (u32::from_le_bytes([a, b, c, d]), u32::from_le_bytes([e, f, g, h]));
        let fit = crate::wallpaper::Fit::from_code(fit)?;
        wallpaper_sides(width, height).then_some(DeskPicture { width, height, fit })
    }

    /// The bytes its memory must hold at least.
    pub fn bytes(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height) * 4
    }
}

/// On the checker, from the display: is this the session's user's
/// password? 1 to `trusted::PASSPHRASE_MAX` bytes after the byte 1.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CheckAsk<'a> {
    pub password: &'a [u8],
}

impl<'a> CheckAsk<'a> {
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        if self.password.is_empty() || self.password.len() > crate::trusted::PASSPHRASE_MAX {
            return None;
        }
        let out = out.get_mut(..1 + self.password.len())?;
        out[0] = 1;
        out[1..].copy_from_slice(self.password);
        Some(out.len())
    }

    pub fn decode(bytes: &'a [u8]) -> Option<CheckAsk<'a>> {
        match bytes.split_first()? {
            (1, password) if (1..=crate::trusted::PASSPHRASE_MAX).contains(&password.len()) => Some(CheckAsk { password }),
            _ => None,
        }
    }
}

/// On the checker, from the display (keyd-lock-1): kind 2, the screen is
/// locked - nothing after the byte, not answered. The log-in locks the
/// session's user's key ring (keyd) and opens it again with the password
/// that next opens the lock (`trusted::RingLock`). Sent at each lock, and
/// by a display started again locked; the log-in takes a second one for
/// a ring it locked already as nothing.
pub const CHECK_LOCKED: u8 = 2;

/// True for CHECK_LOCKED: the one byte.
pub fn is_check_locked(bytes: &[u8]) -> bool {
    bytes == [CHECK_LOCKED]
}

/// On the checker, from the log-in: `[1]` right, `[2, wait u32 LE]` not
/// it - and how long, in ms, before it checks again for that name.
pub fn check_answer_encode(answer: crate::trusted::Check, out: &mut [u8; 5]) -> usize {
    match answer {
        crate::trusted::Check::Right => {
            out[0] = 1;
            1
        }
        crate::trusted::Check::Wrong { wait_ms } => {
            out[0] = 2;
            out[1..5].copy_from_slice(&(wait_ms.min(u64::from(u32::MAX)) as u32).to_le_bytes());
            5
        }
    }
}

/// The log-in's answer read: None for anything else (the display then
/// takes it as no answer).
pub fn check_answer_decode(bytes: &[u8]) -> Option<crate::trusted::Check> {
    match bytes {
        [1] => Some(crate::trusted::Check::Right),
        [2, a, b, c, d] => Some(crate::trusted::Check::Wrong { wait_ms: u64::from(u32::from_le_bytes([*a, *b, *c, *d])) }),
        _ => None,
    }
}

/// On the checker, from the display (login-screen-1): kind 3, the user
/// chose Log off - the panel's menu, after its question, or O on the
/// system's screen (Ctrl+Alt+Delete). Nothing after the byte; not
/// answered: the log-in ends the session, and asks for a name again.
/// Only the display and the log-in hold the checker, so no program can
/// log a user off, nor keep one on.
pub const LOG_OFF: u8 = 3;

/// True for LOG_OFF: the one byte.
pub fn is_log_off(bytes: &[u8]) -> bool {
    bytes == [LOG_OFF]
}

/// On the checker, from the display (login-followups-1): kind 4, the
/// user chose Shut down, or kind 5 Restart - the panel's menu, after its
/// question. Nothing after the byte; not answered. The log-in logs the
/// session off as for LOG_OFF (its windows asked to close first, the
/// grace for unsaved work), then asks init to switch the machine off or
/// restart it - with its own init.power, which no session holds.
pub const SHUT_DOWN: u8 = 4;
pub const RESTART: u8 = 5;

/// What SHUT_DOWN or RESTART asks: `Some(true)` switched off,
/// `Some(false)` restarted; None for anything else.
pub fn power_asked(bytes: &[u8]) -> Option<bool> {
    match bytes {
        [SHUT_DOWN] => Some(true),
        [RESTART] => Some(false),
        _ => None,
    }
}

/// On the checker, from the display (login-followups-1): kind 6, how
/// many sessions over SSH are open - asked before the menu's question
/// for Restart or Shut down, which ends them too. Nothing after the
/// byte. Answered `[3, count u32 LE]` (`others_answer_encode`), u32::MAX
/// if the log-in could not find out.
pub const OTHERS: u8 = 6;

/// True for OTHERS: the one byte.
pub fn is_others(bytes: &[u8]) -> bool {
    bytes == [OTHERS]
}

/// The log-in's answer to OTHERS: `[3, count u32 LE]`.
pub fn others_answer_encode(count: u32, out: &mut [u8; 5]) -> usize {
    out[0] = 3;
    out[1..5].copy_from_slice(&count.to_le_bytes());
    5
}

/// The answer to OTHERS read: None for anything else.
pub fn others_answer_decode(bytes: &[u8]) -> Option<u32> {
    match bytes {
        [3, a, b, c, d] => Some(u32::from_le_bytes([*a, *b, *c, *d])),
        _ => None,
    }
}

/// On a session's hold, from the log-in (login-screen-1): the session is
/// being logged off - every window opened through its door is asked to
/// close, as its close box would (`Event::Close`), so that a program with
/// unsaved work can ask first. Nothing after the byte. Answered with
/// SESSION_WINDOWS_GONE once the session has no window left.
pub const SESSION_CLOSE_WINDOWS: u8 = 9;
/// On a session's hold, from the display: after SESSION_CLOSE_WINDOWS,
/// the session has no window left. One byte (`SessionAnswer` is 1 or 2).
pub const SESSION_WINDOWS_GONE: u8 = 3;

/// On the display's session door (`windows.sessions`, the log-in's
/// alone), login-screen-1: the log-in's channel for the log-in screen -
/// one byte, GREETER, and exactly one handle, one end of a channel; the
/// log-in keeps the other. The log-in sends `GreetOut` on it, the display
/// `GreetIn`. The display answers at once with `GreetIn::Hello`, so that
/// a log-in whose display does not know GREETER (and dropped it) asks on
/// its terminal instead. A newer one takes the place of the one before.
/// Kept in the display's hold: a display started again takes it back and
/// says Hello again.
pub const GREETER: u8 = 8;

/// True for a GREETER message: the one byte, nothing after it.
pub fn is_greeter(bytes: &[u8]) -> bool {
    bytes == [GREETER]
}

/// From the log-in to the log-in screen, on the GREETER channel: what to
/// show. Each note is one line of at most `greeter::NOTE_MAX` bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GreetOut<'a> {
    /// `[1, field (1 name, 2 password), note...]`: the fields, `field`
    /// taking keys.
    Ask { field: crate::greeter::Field, note: &'a str },
    /// `[2, ms u32 LE, note...]`: nothing taken for `ms`; the log-in asks
    /// again when its wait is over.
    Wait { ms: u32, note: &'a str },
    /// `[3, note...]`: busy (checking, logging off), nothing taken.
    Busy { note: &'a str },
    /// `[4]`: the session is on - the log-in screen goes.
    Hide,
    /// `[5, power (1 restart, 2 shut down), note...]` (login-followups-1):
    /// the question before Restart or Shut down, the answer to POWER not
    /// confirmed; `note` says what else it ends (sessions over SSH).
    Confirm { power: crate::greeter::Power, note: &'a str },
}

impl<'a> GreetOut<'a> {
    /// The longest message.
    pub const MAX: usize = 5 + crate::greeter::NOTE_MAX;

    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let (head, note): (&[u8], &str) = match *self {
            GreetOut::Ask { field, note } => (&[1, if field == crate::greeter::Field::Name { 1 } else { 2 }], note),
            GreetOut::Wait { ms, note } => {
                let b = ms.to_le_bytes();
                let n = 5 + note.len();
                if note.len() > crate::greeter::NOTE_MAX || note.contains(['\n', '\r']) {
                    return None;
                }
                let out = out.get_mut(..n)?;
                out[0] = 2;
                out[1..5].copy_from_slice(&b);
                out[5..].copy_from_slice(note.as_bytes());
                return Some(n);
            }
            GreetOut::Busy { note } => (&[3], note),
            GreetOut::Hide => (&[4], ""),
            GreetOut::Confirm { power, note } => (if power == crate::greeter::Power::Restart { &[5, 1] } else { &[5, 2] }, note),
        };
        if note.len() > crate::greeter::NOTE_MAX || note.contains(['\n', '\r']) {
            return None;
        }
        let n = head.len() + note.len();
        let out = out.get_mut(..n)?;
        out[..head.len()].copy_from_slice(head);
        out[head.len()..].copy_from_slice(note.as_bytes());
        Some(n)
    }

    pub fn decode(bytes: &'a [u8]) -> Option<GreetOut<'a>> {
        let note = |text: &'a [u8]| core::str::from_utf8(text).ok().filter(|t| t.len() <= crate::greeter::NOTE_MAX && !t.contains(['\n', '\r']));
        match bytes {
            [1, 1, rest @ ..] => Some(GreetOut::Ask { field: crate::greeter::Field::Name, note: note(rest)? }),
            [1, 2, rest @ ..] => Some(GreetOut::Ask { field: crate::greeter::Field::Password, note: note(rest)? }),
            [2, a, b, c, d, rest @ ..] => Some(GreetOut::Wait { ms: u32::from_le_bytes([*a, *b, *c, *d]), note: note(rest)? }),
            [3, rest @ ..] => Some(GreetOut::Busy { note: note(rest)? }),
            [4] => Some(GreetOut::Hide),
            [5, power, rest @ ..] => Some(GreetOut::Confirm { power: crate::greeter::Power::from_code(*power)?, note: note(rest)? }),
            _ => None,
        }
    }
}

/// From the log-in screen to the log-in, on the GREETER channel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GreetIn<'a> {
    /// `[1, name...]`: Enter in the name field, 1 to `greeter::TYPED_MAX`
    /// bytes.
    Name(&'a [u8]),
    /// `[2, password...]`: Enter in the password field, 1 to
    /// `greeter::TYPED_MAX` bytes. Wiped by both sides once sent and read.
    Password(&'a [u8]),
    /// `[3]`: the log-in screen is there (GREETER taken, or a display
    /// started again): say what to ask.
    Hello,
    /// `[4]`: an ASK is on the screen and takes keys. Sent once per
    /// ASK, after it is drawn; the log-in says it is ready only then.
    Shown,
    /// `[5, power (1 restart, 2 shut down), confirmed (0 or 1)]`
    /// (login-followups-1): a power button chosen - not confirmed, the
    /// log-in answers with its question (`GreetOut::Confirm`); confirmed,
    /// it does it. Taken only while no session is on.
    Power { power: crate::greeter::Power, confirmed: bool },
}

impl<'a> GreetIn<'a> {
    /// The longest message.
    pub const MAX: usize = 1 + crate::greeter::TYPED_MAX;

    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let (kind, typed): (u8, &[u8]) = match *self {
            GreetIn::Name(name) => (1, name),
            GreetIn::Password(password) => (2, password),
            GreetIn::Hello | GreetIn::Shown => {
                *out.first_mut()? = if *self == GreetIn::Hello { 3 } else { 4 };
                return Some(1);
            }
            GreetIn::Power { power, confirmed } => {
                let out = out.get_mut(..3)?;
                out.copy_from_slice(&[5, power.code(), u8::from(confirmed)]);
                return Some(3);
            }
        };
        if typed.is_empty() || typed.len() > crate::greeter::TYPED_MAX {
            return None;
        }
        let out = out.get_mut(..1 + typed.len())?;
        out[0] = kind;
        out[1..].copy_from_slice(typed);
        Some(out.len())
    }

    pub fn decode(bytes: &'a [u8]) -> Option<GreetIn<'a>> {
        let fits = |typed: &[u8]| (1..=crate::greeter::TYPED_MAX).contains(&typed.len());
        match bytes {
            [1, typed @ ..] if fits(typed) => Some(GreetIn::Name(typed)),
            [2, typed @ ..] if fits(typed) => Some(GreetIn::Password(typed)),
            [3] => Some(GreetIn::Hello),
            [4] => Some(GreetIn::Shown),
            [5, power, confirmed @ (0 | 1)] => Some(GreetIn::Power { power: crate::greeter::Power::from_code(*power)?, confirmed: *confirmed == 1 }),
            _ => None,
        }
    }
}

fn valid_size(width: u32, height: u32) -> bool {
    (1..=SIZE_MAX).contains(&width) && (1..=SIZE_MAX).contains(&height)
}

// What the server sends on a window's channel.
const OPENED: u8 = 1;
const REFUSED: u8 = 2;
const KEY: u8 = 3;
const POINTER: u8 = 4;
const FOCUS: u8 = 5;
const CLOSE: u8 = 6;
const KEY_CODE: u8 = 7;
const WHEEL: u8 = 8;
const COPY: u8 = 9;
const PASTE: u8 = 10;
const RESIZE: u8 = 11;
const CUT: u8 = 12;
const LAUNCH: u8 = 13;
const CONTRAST: u8 = 14;
const READER: u8 = 15;
const SPEAK: u8 = 16;
const LIGHT: u8 = 17;
const INPUT_METHOD_ON: u8 = 18;
const SPEAK_AFTER: u8 = 19;
const REDRAW: u8 = 20;
const CHOSEN: u8 = 21;
const SHOWN: u8 = 22;
const SCALE: u8 = 23;
const DROPPED: u8 = 24;
// m8-small-1 (K231), TheJat-WSL's in the numbers agreed.
const SUBPIXEL: u8 = 25;
// k229-compose-1's, after the numbers agreed with TheJat-WSL (22-24
// MaK-WSL's, 25 TheJat-WSL's SUBPIXEL): it had taken 23 too.
const BUFFERED: u8 = 26;
const FULLSCREEN_STATE: u8 = 27;
// k233-popup-1 (K233, mail 543).
const POPUP_DONE: u8 = 28;
const PLACED: u8 = 29;

/// `Event::Fullscreen`'s values (k125-lock-1).
pub const FULL_OFF: u8 = 0;
pub const FULL_ON: u8 = 1;
/// Asked by the program, and not allowed: its manifest does not say
/// `fullscreen` (only the user's Super+F makes it full screen then).
pub const FULL_REFUSED: u8 = 2;

/// The most text the clipboard holds, in bytes (K120).
pub const CLIPBOARD_MAX: u32 = 64 * 1024;

/// The modifier keys held, in `Event::KeyCode` (K42).
pub const SHIFT: u8 = 1;
pub const CONTROL: u8 = 2;
pub const ALT: u8 = 4;
/// Either Super (Windows) key (K233): the display's own with the arrows,
/// and alone it opens the panel's menu; passed on held with other keys.
pub const SUPER: u8 = 8;

/// What the server tells a program about its window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event<'a> {
    /// The window is open: its number, and how the program must lay out
    /// its pixels - the screen's own format, so the server copies them
    /// as they are.
    Opened { id: u32, format: Format },
    /// It was not opened, and why (words for a person).
    Refused(&'a [u8]),
    /// Keys typed while the window has the focus: the bytes a terminal
    /// sends ("a", "\r", "\x1b[A" for Up).
    Key(&'a [u8]),
    /// A button went down or up inside the window, or the pointer moved
    /// while a button that went down inside it is held. Where, from the
    /// top-left corner of what the program draws - it may be outside
    /// the window, while a button is held - and the buttons held then
    /// (1 left, 2 right, 4 middle).
    Pointer { x: i32, y: i32, buttons: u8 },
    /// The window got the focus (true) or lost it.
    Focus(bool),
    /// Its close box was clicked: the program is asked to close it. It
    /// decides - a program with unsaved work may ask first.
    Close,
    /// A key went down or up while the window has the focus (K42): which
    /// key - Linux's key codes, which name keys, not characters (42 left
    /// Shift, 30 the A key) - and the modifiers held after it (SHIFT,
    /// CONTROL, ALT). Besides `Key`'s bytes, not instead: a key that
    /// makes no byte - Shift alone, any key going up - is seen only here.
    KeyCode { code: u16, down: bool, modifiers: u8 },
    /// The scroll wheel turned while the pointer was over the window
    /// (K46) - over it, not with the focus, as desktops do: where, as
    /// for `Pointer`, and by how many clicks, positive away from the
    /// user (scrolling up).
    Wheel { x: i32, y: i32, clicks: i8 },
    /// The user asked to copy (Ctrl+Shift+C) while the window has the
    /// focus: the program answers `Request::Copied` with what is
    /// selected, or not at all if nothing is (K120).
    Copy,
    /// The user asked to cut (Ctrl+Shift+X): as `Copy`, and the program
    /// takes what it gave out of its text (J49).
    Cut,
    /// To the terminal only (K119): the panel's menu asked to start this
    /// program - the terminal passes it on to its shell, which may start
    /// programs (`abi::stream::LAUNCH`). Its name, at most TITLE_MAX.
    Launch(&'a [u8]),
    /// The user asked to paste (Ctrl+Shift+V): `length` bytes of text,
    /// in the memory object that comes with this message - read-only,
    /// the program's to close (K120).
    Paste(u32),
    /// The window was dragged to this size by its corner (K40): draw at
    /// it - or near it - and answer `Request::Resized`.
    Resize { width: u32, height: u32 },
    /// High contrast turned on or off (K127, `display contrast`): the
    /// program draws in black, white and yellow (`Theme::high_contrast`),
    /// or in its usual colours. Sent to every window when it changes,
    /// and to a new one after `Opened` while it is on.
    Contrast(bool),
    /// The screen reader turned on or off (K127, Ctrl+Alt+S): while it
    /// is on, a window may ask for its new text to be said
    /// (`Request::Say`). Sent as `Contrast` is: to every window when it
    /// changes, and to a new one after `Opened` while it is on.
    Reader(bool),
    /// The light theme turned on or off (K231, desktop-4): the program
    /// draws in `Theme::light`'s colours, or the usual dark ones - high
    /// contrast, when on, still wins (`Theme::chosen`). Sent as
    /// `Contrast` is: to every window when it changes, and to a new one
    /// after `Opened` while it is on. A program that does not know it
    /// stays dark.
    Light(bool),
    /// Subpixel text (K231, m8-small-1): the program draws its text in
    /// grey, or for an LCD's RGB or BGR stripes (`subpixel::Subpixel`,
    /// `glyphs::Glyphs::set_render`). Sent as `Light` is: to every
    /// window when it changes, and to a new one after `Opened` while it
    /// is not grey. A program that does not know it draws grey. Window
    /// event 25 (22-24 are MaK-WSL's Shown, Scale and Dropped).
    Subpixel(crate::subpixel::Subpixel),
    /// To the input method's window only (K234, `Request::InputMethod`):
    /// it was turned on (Ctrl+Space) - the keys meant for the window
    /// with the focus come to it now - or off.
    InputMethod(bool),
    /// Draw the whole window again and send its damage (K204's rest,
    /// desktop-19): a display started again after a crash showed the
    /// window from what it kept, which is only right until the program
    /// draws next - its pixels may have been half drawn when the old
    /// display ended. Sent to every window it took back from its hold,
    /// after any `Contrast`, `Light` or `Reader` it is to be told. A
    /// program that does not know it shows what it kept until it draws
    /// next, as before. Window event 20 (19 is `SpeakAfter`'s).
    Redraw,
    /// To the terminal only (K127): text for the screen reader's voice,
    /// at most SAY_MAX bytes - empty to stop what is being said. The
    /// terminal has the voice (`taaj::speaker`), as it has the shell:
    /// the display has no room for another start-up handle, and the
    /// synthesis is better outside the process that draws the screen.
    /// The display decides what is said - its own words, and the
    /// window with the focus's `Request::Say` - and the terminal says
    /// it, its own text too only once the display has passed it back.
    Speak(&'a [u8]),
    /// To the terminal only (K127): a window's own text for the voice
    /// (the focused window's `Request::Say`), said once the display's
    /// words (`Speak`) are said - it never cuts them off, and they drop
    /// it if it still waits (`taaj::speaker::say_after`). At most
    /// SAY_MAX bytes, never empty.
    SpeakAfter(&'a [u8]),
    /// The file chooser's answer to `Request::Choose` (K279, chooser-1):
    /// a `chooser::Status` and, when picked, the file's name (a plain
    /// name, never a path). A picked one brings one handle: the file,
    /// open to read (an open) or to write (a save) - nothing more.
    /// Window event 21.
    Chosen { status: crate::chooser::Status, name: &'a str },
    /// The answer to `Request::Frame` (window-frames-1): what became of
    /// the frame asked about by `serial` (`frames::Outcome`); `time`, the
    /// monotonic clock's nanoseconds when it was flushed to the screen
    /// (or answered, if not shown); `refresh`, nanoseconds from one of
    /// the display's frames to the next. Window event 22.
    Shown { serial: u32, outcome: crate::frames::Outcome, time: u64, refresh: u32 },
    /// The answer to `Request::Buffer` (k229-compose-1), and said again
    /// when the GPU's pixels stop being shown: 0 composed from the GPU
    /// resource; 1 the window's memory is shown (no GPU composition, or
    /// share 0 asked); 2 refused; 3 gone (the resource destroyed, or the
    /// GPU's driver started again). Window event 26.
    Buffered(u8),
    /// Draw at this scale (desktop-k232-1): 1 to `screen::MAX` of the
    /// window's pixels to each of the desktop's - that of the monitor
    /// holding most of the window. Sent only to a window that said it
    /// can (`Request::Scaled`), when it does and whenever the scale
    /// changes; followed by a `Resize` to its size at that scale, as the
    /// user's own resizes are. The program answers `Request::Scaled`
    /// with the scale, then `Resized` as ever: everything it says stays
    /// in its own pixels. Window event 23.
    Scale(u8),
    /// A file dropped on the window (desktop-k232-1, K233): the user
    /// dragged it from another window and let go over this one's content.
    /// Its plain name (`chooser::plain_name`, never a path) and whether
    /// the source let it be written (`writable`); the one handle that
    /// comes with it is the file - that file only, opened by the source,
    /// read-only unless `writable`. Sent only to a window that takes
    /// drops (`Request::Drops`). Window event 24.
    Dropped { writable: bool, name: &'a str },
    /// The window covers the whole screen now (`FULL_ON`), or not any
    /// more (`FULL_OFF`), or the program's `Request::Fullscreen(true)`
    /// was refused (`FULL_REFUSED`) - k125-lock-1. It is asked to resize
    /// (`Resize`) as well, to the screen's size or back.
    Fullscreen(u8),
    /// The popup ended (k233-popup-1, K233): `popup::OUTSIDE` a press
    /// outside its chain, `PARENT` its parent changed, `REPLACED` another
    /// took its place. It is off the screen already and takes no input;
    /// the server closes its end of the channel next. Window event 28.
    PopupDone(u8),
    /// Where a menu or tool tip went (k233-popup-1): its content's
    /// top-left, in its parent's pixels from the parent's content's
    /// top-left - after flipping and sliding to stay on the screen. Sent
    /// once, after `Opened`. Window event 29.
    Placed { x: i32, y: i32 },
}

/// `Event::PopupDone`'s reasons, 1 to 3.
fn popup_why(why: u8) -> bool {
    (crate::popup::OUTSIDE..=crate::popup::REPLACED).contains(&why)
}

impl<'a> Event<'a> {
    /// The message, in `out`. None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut writer = Writer { out, length: 0 };
        match *self {
            Event::Opened { id, format } => {
                writer.byte(OPENED)?;
                writer.bytes(&id.to_le_bytes())?;
                writer.bytes(&[format.red_size, format.red_shift, format.green_size, format.green_shift, format.blue_size, format.blue_shift])?;
            }
            Event::Refused(why) => {
                writer.byte(REFUSED)?;
                writer.bytes(why)?;
            }
            Event::Key(bytes) => {
                writer.byte(KEY)?;
                writer.bytes(bytes)?;
            }
            Event::Pointer { x, y, buttons } => {
                writer.byte(POINTER)?;
                writer.bytes(&x.to_le_bytes())?;
                writer.bytes(&y.to_le_bytes())?;
                writer.byte(buttons)?;
            }
            Event::Focus(focused) => {
                writer.byte(FOCUS)?;
                writer.byte(u8::from(focused))?;
            }
            Event::Close => writer.byte(CLOSE)?,
            Event::KeyCode { code, down, modifiers } => {
                writer.byte(KEY_CODE)?;
                writer.bytes(&code.to_le_bytes())?;
                writer.byte(u8::from(down))?;
                writer.byte(modifiers)?;
            }
            Event::Wheel { x, y, clicks } => {
                writer.byte(WHEEL)?;
                writer.bytes(&x.to_le_bytes())?;
                writer.bytes(&y.to_le_bytes())?;
                writer.byte(clicks as u8)?;
            }
            Event::Copy => writer.byte(COPY)?,
            Event::Cut => writer.byte(CUT)?,
            Event::Launch(name) => {
                if name.is_empty() || name.len() > LAUNCH_MAX {
                    return None;
                }
                writer.byte(LAUNCH)?;
                writer.bytes(name)?;
            }
            Event::Paste(length) => {
                writer.byte(PASTE)?;
                writer.bytes(&length.to_le_bytes())?;
            }
            Event::Resize { width, height } => {
                writer.byte(RESIZE)?;
                writer.bytes(&width.to_le_bytes())?;
                writer.bytes(&height.to_le_bytes())?;
            }
            Event::Contrast(on) => {
                writer.byte(CONTRAST)?;
                writer.byte(u8::from(on))?;
            }
            Event::Reader(on) => {
                writer.byte(READER)?;
                writer.byte(u8::from(on))?;
            }
            Event::Light(on) => {
                writer.byte(LIGHT)?;
                writer.byte(u8::from(on))?;
            }
            Event::Subpixel(way) => {
                writer.byte(SUBPIXEL)?;
                writer.byte(way.byte())?;
            }
            Event::InputMethod(on) => {
                writer.byte(INPUT_METHOD_ON)?;
                writer.byte(u8::from(on))?;
            }
            Event::Redraw => writer.byte(REDRAW)?,
            Event::Speak(text) => {
                if text.len() > SAY_MAX {
                    return None;
                }
                writer.byte(SPEAK)?;
                writer.bytes(text)?;
            }
            Event::SpeakAfter(text) => {
                if text.is_empty() || text.len() > SAY_MAX {
                    return None;
                }
                writer.byte(SPEAK_AFTER)?;
                writer.bytes(text)?;
            }
            Event::Fullscreen(state) => {
                if state > FULL_REFUSED {
                    return None;
                }
                writer.byte(FULLSCREEN_STATE)?;
                writer.byte(state)?;
            }
            Event::Chosen { status, name } => {
                let mut bytes = [0u8; 2 + crate::chooser::NAME_MAX];
                let n = crate::chooser::Chosen { status, name }.encode(&mut bytes)?;
                writer.byte(CHOSEN)?;
                writer.bytes(&bytes[1..n])?;
            }
            Event::Buffered(status) => {
                writer.byte(BUFFERED)?;
                writer.byte(status)?;
            }
            Event::PopupDone(why) => {
                if !popup_why(why) {
                    return None;
                }
                writer.byte(POPUP_DONE)?;
                writer.byte(why)?;
            }
            Event::Placed { x, y } => {
                writer.byte(PLACED)?;
                writer.bytes(&x.to_le_bytes())?;
                writer.bytes(&y.to_le_bytes())?;
            }
            Event::Shown { serial, outcome, time, refresh } => {
                writer.byte(SHOWN)?;
                writer.bytes(&serial.to_le_bytes())?;
                writer.byte(outcome as u8)?;
                writer.bytes(&time.to_le_bytes())?;
                writer.bytes(&refresh.to_le_bytes())?;
            }
            Event::Scale(scale) => {
                if !scale_valid(scale) {
                    return None;
                }
                writer.byte(SCALE)?;
                writer.byte(scale)?;
            }
            Event::Dropped { writable, name } => {
                if !crate::chooser::plain_name(name) {
                    return None;
                }
                writer.byte(DROPPED)?;
                writer.byte(u8::from(writable))?;
                writer.bytes(name.as_bytes())?;
            }
        }
        Some(writer.length)
    }

    pub fn decode(bytes: &'a [u8]) -> Option<Event<'a>> {
        let (&kind, rest) = bytes.split_first()?;
        match (kind, rest.len()) {
            (OPENED, 10) => {
                let id = u32::from_le_bytes(rest[0..4].try_into().ok()?);
                let f = &rest[4..10];
                let format = Format { red_size: f[0], red_shift: f[1], green_size: f[2], green_shift: f[3], blue_size: f[4], blue_shift: f[5] };
                Some(Event::Opened { id, format })
            }
            (REFUSED, _) => Some(Event::Refused(rest)),
            (KEY, 1..) => Some(Event::Key(rest)),
            (POINTER, 9) => Some(Event::Pointer {
                x: i32::from_le_bytes(rest[0..4].try_into().ok()?),
                y: i32::from_le_bytes(rest[4..8].try_into().ok()?),
                buttons: rest[8],
            }),
            (FOCUS, 1) if rest[0] <= 1 => Some(Event::Focus(rest[0] == 1)),
            (CLOSE, 0) => Some(Event::Close),
            (WHEEL, 9) => Some(Event::Wheel {
                x: i32::from_le_bytes(rest[0..4].try_into().ok()?),
                y: i32::from_le_bytes(rest[4..8].try_into().ok()?),
                clicks: rest[8] as i8,
            }),
            (KEY_CODE, 4) if rest[2] <= 1 => Some(Event::KeyCode {
                code: u16::from_le_bytes([rest[0], rest[1]]),
                down: rest[2] == 1,
                modifiers: rest[3],
            }),
            (COPY, 0) => Some(Event::Copy),
            (CUT, 0) => Some(Event::Cut),
            (LAUNCH, 1..=LAUNCH_MAX) => Some(Event::Launch(rest)),
            (CONTRAST, 1) if rest[0] <= 1 => Some(Event::Contrast(rest[0] == 1)),
            (READER, 1) if rest[0] <= 1 => Some(Event::Reader(rest[0] == 1)),
            (LIGHT, 1) if rest[0] <= 1 => Some(Event::Light(rest[0] == 1)),
            (SUBPIXEL, 1) => crate::subpixel::Subpixel::from_byte(rest[0]).ok().map(Event::Subpixel),
            (INPUT_METHOD_ON, 1) if rest[0] <= 1 => Some(Event::InputMethod(rest[0] == 1)),
            (REDRAW, 0) => Some(Event::Redraw),
            (BUFFERED, 1) if rest[0] <= 3 => Some(Event::Buffered(rest[0])),
            (SCALE, 1) if scale_valid(rest[0]) => Some(Event::Scale(rest[0])),
            (DROPPED, 2..) if rest[0] <= 1 => {
                let name = core::str::from_utf8(&rest[1..]).ok()?;
                crate::chooser::plain_name(name).then_some(Event::Dropped { writable: rest[0] == 1, name })
            }
            (SHOWN, 17) => Some(Event::Shown {
                serial: u32::from_le_bytes(rest[0..4].try_into().ok()?),
                outcome: crate::frames::Outcome::from_byte(rest[4])?,
                time: u64::from_le_bytes(rest[5..13].try_into().ok()?),
                refresh: u32::from_le_bytes(rest[13..17].try_into().ok()?),
            }),
            (FULLSCREEN_STATE, 1) if rest[0] <= FULL_REFUSED => Some(Event::Fullscreen(rest[0])),
            (POPUP_DONE, 1) if popup_why(rest[0]) => Some(Event::PopupDone(rest[0])),
            (PLACED, 8) => Some(Event::Placed { x: i32::from_le_bytes(rest[0..4].try_into().ok()?), y: i32::from_le_bytes(rest[4..8].try_into().ok()?) }),
            (CHOSEN, 1..) => {
                // The same checks as the chooser's own message's: a name,
                // plain, only with a pick.
                let status = crate::chooser::Status::from_byte(rest[0])?;
                let name = core::str::from_utf8(&rest[1..]).ok()?;
                let fits = if status == crate::chooser::Status::Picked { crate::chooser::plain_name(name) } else { name.is_empty() };
                fits.then_some(Event::Chosen { status, name })
            }
            (SPEAK, 0..=SAY_MAX) => Some(Event::Speak(rest)),
            (SPEAK_AFTER, 1..=SAY_MAX) => Some(Event::SpeakAfter(rest)),
            (PASTE, 4) => Some(Event::Paste(u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]))),
            (RESIZE, 8) => Some(Event::Resize {
                width: u32::from_le_bytes(rest[0..4].try_into().ok()?),
                height: u32::from_le_bytes(rest[4..8].try_into().ok()?),
            }),
            _ => None,
        }
    }
}

// What a program sends on its window's channel.
const DAMAGE: u8 = 1;
const TITLE: u8 = 2;
const WROTE: u8 = 3;
const COPIED: u8 = 4;
const RESIZED: u8 = 5;
const ATTENTION: u8 = 6;
pub(crate) const SETTING: u8 = 7;
const SAY: u8 = 8;
const INPUT_METHOD: u8 = 9;
const COMMIT: u8 = 10;
const CARET: u8 = 11;
const MOTION: u8 = 12;
pub(crate) const WALLPAPER: u8 = 13;
const DRAG: u8 = 14;
const OPACITY: u8 = 15;
pub(crate) const CHOOSE: u8 = 16;
const DONE: u8 = 17;
const FRAME: u8 = 18;
const SCALED: u8 = 19;
const DRAG_FILE: u8 = 20;
const DROPS: u8 = 21;
// k229-compose-1's, after desktop-k232-1's 19-21 (agreed with
// TheJat-WSL): it had taken 19 too.
const BUFFER: u8 = 22;

/// A scale the window protocol carries (desktop-k232-1): 1 to
/// `screen::MAX`.
fn scale_valid(scale: u8) -> bool {
    (1..=crate::screen::MAX as u8).contains(&scale)
}
const FULLSCREEN: u8 = 23;
// K279's extension rules (small-power-1): 30, not 24, leaving 24-29
// for K233's popups (k233-popup-1, not pushed when this was written).
pub(crate) const CHOOSE_KINDS: u8 = 30;
// k233-popup-1 (K233, mail 543).
const POPUP: u8 = 24;
// login-screen-1: after CHOOSE_KINDS (30), 25-29 being K233's; 32, not
// 31, which stack-batch-2's OPEN_PATH takes (login-followups-1).
const UNSAVED: u8 = 32;

/// The most text one `Request::Say` carries (K127's screen reader): a
/// line or two - what is said is the latest, and a long text would only
/// be cut off by the next.
pub const SAY_MAX: usize = 240;

/// What a program asks of the server about its window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Request<'a> {
    /// This part of the window has new pixels: show them. In the
    /// window's own coordinates; the server cuts it to the window.
    Damage(Rect),
    /// A new title.
    Title(&'a [u8]),
    /// The next damage shows this many new characters of text - what a
    /// terminal says before the damage that draws them (K44). The
    /// desktop benchmark's key to screen (K114) counts a key's echo as
    /// shown when the damage after it is: the terminal draws in a
    /// process of its own, so only it knows what its damage holds.
    Wrote(u32),
    /// The answer to `Event::Copy`: `length` bytes of text, in the memory
    /// object that comes with this message - with READ, DUPLICATE and
    /// TRANSFER, so that the server can hand out read-only copies of it
    /// (K120).
    Copied(u32),
    /// The answer to `Event::Resize` (K40): the window is now `width` x
    /// `height`, its pixels in the memory object that comes with this
    /// message - READ and TRANSFER, as at OPEN. Each side at most
    /// SIZE_MAX.
    Resized { width: u32, height: u32 },
    /// The window asks for the user's attention (K126) without taking
    /// the focus: its task bar button is marked until it has the focus.
    Attention,
    /// One of the user's settings (K121's `settings`): `kind` is the
    /// display's message for it (`abi::display::ACCEL`, `CONTRAST`,
    /// `ZOOM`, `LAYOUT`) and `value` its value - for LAYOUT, the place
    /// in `input::Layout::ALL`. What the shell's `display` commands do,
    /// from a window: preferences, not powers - any window may ask.
    Setting { kind: u8, value: u8 },
    /// Text for the screen reader to say (K127), at most SAY_MAX bytes:
    /// what the window has just shown - a terminal's new lines, the
    /// characters typed as they are echoed. Said only while the reader
    /// is on and the window has the focus, so that a window behind
    /// cannot talk over the one being used; a newer text cuts off what
    /// is being said.
    Say(&'a [u8]),
    /// This window is an input method's (K234): its program turns keys
    /// into text a keyboard has no keys for, and shows what it is
    /// composing in it. It never takes the focus. While it is on
    /// (Ctrl+Space, `Event::InputMethod`), the keys meant for the window
    /// with the focus come to it instead, and the server keeps it by
    /// that window's caret. One at a time: a second is refused.
    InputMethod,
    /// From the input method's window: text, 1 to TITLE_MAX bytes of
    /// UTF-8, typed into the window the keys were meant for - as if its
    /// keys had been pressed (`Event::Key`).
    Commit(&'a [u8]),
    /// Where the window's caret is, in its pixels: an input method's
    /// window is put under it (K234). Each side at most SIZE_MAX.
    Caret { x: u16, y: u16, height: u16 },
    /// true: send this window every move of the pointer over its content
    /// as `Event::Pointer` with the buttons held, 0 when none are - not
    /// only the moves from a press to its release; false: only those
    /// again (as every window starts). For a terminal whose program asked
    /// for xterm's any-motion mode (1003), a drawing program's hover.
    /// The moves are sent at most one a frame: the last.
    Motion(bool),
    /// The desktop's picture (K231): `width` x `height` pixels in the
    /// screen's format, in the memory object sent with it, stretched by
    /// the server to cover the desk under the panel's band. 0 x 0: none,
    /// the theme's background again. Each side 1 to SIZE_MAX, or both 0.
    Wallpaper { width: u32, height: u32 },
    /// A drag (K233): `length` bytes of text, 1 to CLIPBOARD_MAX, in the
    /// memory object sent with it - taken only while the user's press in
    /// this window is held. Let go over another window's content, that
    /// window gets the text as `Event::Paste`.
    Drag(u32),
    /// How opaque the window's content is to be (K231): 255 solid, as
    /// every window starts; less, the windows and desk behind show
    /// through. The server takes the nearest of its steps
    /// (`desktop::opacity`), never below a little over half; the title
    /// bar and border stay solid. Any value is a request - none is
    /// refused.
    Opacity(u8),
    /// Ask the user for a file (K279, chooser-1): in the chooser's window,
    /// to open or to save, under `title`; for a save, `name` suggested -
    /// a plain name (`chooser::plain_name`), never a path. Where the
    /// chooser starts is its choice, not the application's. Answered by
    /// `Event::Chosen`. One at a time per window. Window request 16.
    /// With `kinds` (K279's extension rules, small-power-1:
    /// `chooser::kinds_valid`, e.g. `png,jpg`) only files of those kinds
    /// are shown, and a save's name gets the first kind's extension when
    /// it has none of them: window request 30 (CHOOSE_KINDS), the name's
    /// length before the name and the kinds after it. Empty kinds: any
    /// file, sent as request 16.
    Choose { save: bool, title: &'a str, name: &'a str, kinds: &'a str },
    /// A save's file is written (true) or given up (false): the chooser
    /// then puts it in place, or removes it. Window request 17.
    Done(bool),
    /// Tell me when what this window has damaged so far is on the
    /// screen (window-frames-1, `frames`): answered once by
    /// `Event::Shown` with this serial. Send it after the frame's
    /// damage. One waits a window; a second answers the first at once,
    /// discarded. Window request 18.
    Frame(u32),
    /// This window's pixels are a GPU resource the program shares
    /// (k229-compose-1): the share's number, and with the message its
    /// proof (one handle) - from the GPU's driver (gpu3d's Share). 0,
    /// with no handle: the window's memory again. Answered by
    /// `Event::Buffered`. Window request 22.
    Buffer(u32),
    /// The window's pixels are drawn at this scale from the next
    /// `Resized` on (desktop-k232-1): 1 to `screen::MAX`. The first says
    /// the program can draw at any scale it is told (`Event::Scale`);
    /// until it is sent the window is drawn at 1 and enlarged by the
    /// display, as every window was. After that, each `Event::Scale` is
    /// answered with this, then the `Resized` that answers its `Resize`.
    /// Window request 19.
    Scaled(u8),
    /// A file joins the drag the user's held press in this window started
    /// (desktop-k232-1, K233), or starts one: its plain name, and whether
    /// the window it is dropped on may write it; the one handle with it
    /// is the file, opened by this program (read-only, unless
    /// `writable`). Let go over a window that takes drops, that window
    /// gets the file (`Event::Dropped`); over one that does not, the
    /// drag's text, if it has one, is pasted as before, and the file is
    /// given to no one. Window request 20.
    DragFile { writable: bool, name: &'a str },
    /// Files may (true) or may not be dropped on this window
    /// (desktop-k232-1): every window starts not taking them. Window
    /// request 21.
    Drops(bool),
    /// The window holds work not saved (true), or none now (false) -
    /// login-screen-1, as macOS's "document edited" mark: the display
    /// counts such windows in the question before Log off ("3 windows are
    /// open: 1 with unsaved work"). Every window starts with none. Only
    /// what is said: Log off asks every window to close first, as its
    /// close box would, so a program asks about its work itself. Window
    /// request 32.
    Unsaved(bool),
    /// Cover the whole screen (true), panel and all, or not any more
    /// (k125-lock-1). Allowed only if the program's manifest says
    /// `fullscreen` (`PERMIT_FULLSCREEN`); else answered
    /// `Event::Fullscreen(FULL_REFUSED)` - the user's Super+F is the
    /// other way. Leaving is always allowed. Window request 23.
    Fullscreen(bool),
    /// A popup or dialog of this window (k233-popup-1, K233): asked on the
    /// parent's own channel, so only its owner can. Two handles come with
    /// it, as with OPEN: the new window's channel and its memory; the
    /// answer, `Event::Opened` or `Refused`, comes on the new channel.
    /// Window request 24.
    Popup(PopupAsk<'a>),
}

/// What `Request::Popup` asks (k233-popup-1): what kind
/// (`popup::Kind`), which side of the anchor (`popup::Edge`; a dialog's
/// 0), the anchor in the parent's pixels from its content's top-left
/// (its sides 0 to SIZE_MAX), the new window's size in the parent's
/// pixels (1 to SIZE_MAX each) and its title (at most TITLE_MAX).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PopupAsk<'a> {
    pub kind: crate::popup::Kind,
    pub edge: crate::popup::Edge,
    pub x: i32,
    pub y: i32,
    pub anchor_width: u32,
    pub anchor_height: u32,
    pub width: u32,
    pub height: u32,
    pub title: &'a [u8],
}

impl PopupAsk<'_> {
    fn valid(&self) -> bool {
        let dialog_edge = self.kind != crate::popup::Kind::Dialog || self.edge == crate::popup::Edge::Below;
        dialog_edge && self.anchor_width <= SIZE_MAX && self.anchor_height <= SIZE_MAX && valid_size(self.width, self.height) && self.title.len() <= TITLE_MAX
    }

    /// The bytes the new window's memory must hold at least.
    pub fn bytes(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height) * 4
    }
}

/// A `Request::Choose` the display passes on: a title of at most
/// `chooser::TITLE_MAX` bytes; for a save a plain name, for an open none.
fn choose_valid(save: bool, title: &str, name: &str) -> bool {
    title.len() <= crate::chooser::TITLE_MAX && if save { crate::chooser::plain_name(name) } else { name.is_empty() }
}

/// A wallpaper's sides as `Request::Wallpaper` takes them: both 0 (none),
/// or both 1 to SIZE_MAX.
fn wallpaper_sides(width: u32, height: u32) -> bool {
    (width, height) == (0, 0) || ((1..=SIZE_MAX).contains(&width) && (1..=SIZE_MAX).contains(&height))
}

impl<'a> Request<'a> {
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut writer = Writer { out, length: 0 };
        match *self {
            Request::Damage(rect) => {
                // Only a rectangle inside a window of the largest size can
                // be said: negative corners or sizes past u16 are the
                // program's mistake, caught here rather than wrapped.
                let fields = [rect.x, rect.y, rect.width as i32, rect.height as i32];
                if fields.iter().any(|&f| !(0..=SIZE_MAX as i32).contains(&f)) || rect.width > SIZE_MAX || rect.height > SIZE_MAX {
                    return None;
                }
                writer.byte(DAMAGE)?;
                for field in fields {
                    writer.bytes(&(field as u16).to_le_bytes())?;
                }
            }
            Request::Title(title) => {
                if title.len() > TITLE_MAX {
                    return None;
                }
                writer.byte(TITLE)?;
                writer.bytes(title)?;
            }
            Request::Wrote(count) => {
                writer.byte(WROTE)?;
                writer.bytes(&count.to_le_bytes())?;
            }
            Request::Copied(length) => {
                writer.byte(COPIED)?;
                writer.bytes(&length.to_le_bytes())?;
            }
            Request::Resized { width, height } => {
                if !(1..=SIZE_MAX).contains(&width) || !(1..=SIZE_MAX).contains(&height) {
                    return None;
                }
                writer.byte(RESIZED)?;
                writer.bytes(&width.to_le_bytes())?;
                writer.bytes(&height.to_le_bytes())?;
            }
            Request::Attention => writer.byte(ATTENTION)?,
            Request::Setting { kind, value } => {
                writer.byte(SETTING)?;
                writer.byte(kind)?;
                writer.byte(value)?;
            }
            Request::Say(text) => {
                if text.is_empty() || text.len() > SAY_MAX {
                    return None;
                }
                writer.byte(SAY)?;
                writer.bytes(text)?;
            }
            Request::InputMethod => writer.byte(INPUT_METHOD)?,
            Request::Commit(text) => {
                if text.is_empty() || text.len() > TITLE_MAX {
                    return None;
                }
                writer.byte(COMMIT)?;
                writer.bytes(text)?;
            }
            Request::Caret { x, y, height } => {
                writer.byte(CARET)?;
                for field in [x, y, height] {
                    writer.bytes(&field.to_le_bytes())?;
                }
            }
            Request::Motion(on) => {
                writer.byte(MOTION)?;
                writer.byte(u8::from(on))?;
            }
            Request::Wallpaper { width, height } => {
                if !wallpaper_sides(width, height) {
                    return None;
                }
                writer.byte(WALLPAPER)?;
                writer.bytes(&width.to_le_bytes())?;
                writer.bytes(&height.to_le_bytes())?;
            }
            Request::Drag(length) => {
                if !(1..=CLIPBOARD_MAX).contains(&length) {
                    return None;
                }
                writer.byte(DRAG)?;
                writer.bytes(&length.to_le_bytes())?;
            }
            Request::Opacity(opacity) => {
                writer.byte(OPACITY)?;
                writer.byte(opacity)?;
            }
            Request::Choose { save, title, name, kinds } => {
                if !choose_valid(save, title, name) || !crate::chooser::kinds_valid(kinds) {
                    return None;
                }
                writer.byte(if kinds.is_empty() { CHOOSE } else { CHOOSE_KINDS })?;
                writer.byte(u8::from(save))?;
                writer.byte(title.len() as u8)?;
                writer.bytes(title.as_bytes())?;
                if !kinds.is_empty() {
                    writer.byte(name.len() as u8)?;
                }
                writer.bytes(name.as_bytes())?;
                writer.bytes(kinds.as_bytes())?;
            }
            Request::Fullscreen(on) => {
                writer.byte(FULLSCREEN)?;
                writer.byte(u8::from(on))?;
            }
            Request::Done(kept) => {
                writer.byte(DONE)?;
                writer.byte(u8::from(kept))?;
            }
            Request::Frame(serial) => {
                writer.byte(FRAME)?;
                writer.bytes(&serial.to_le_bytes())?;
            }
            Request::Buffer(share) => {
                writer.byte(BUFFER)?;
                writer.bytes(&share.to_le_bytes())?;
            }
            Request::Scaled(scale) => {
                if !scale_valid(scale) {
                    return None;
                }
                writer.byte(SCALED)?;
                writer.byte(scale)?;
            }
            Request::DragFile { writable, name } => {
                if !crate::chooser::plain_name(name) {
                    return None;
                }
                writer.byte(DRAG_FILE)?;
                writer.byte(u8::from(writable))?;
                writer.bytes(name.as_bytes())?;
            }
            Request::Drops(on) => {
                writer.byte(DROPS)?;
                writer.byte(u8::from(on))?;
            }
            Request::Unsaved(on) => {
                writer.byte(UNSAVED)?;
                writer.byte(u8::from(on))?;
            }
            Request::Popup(ask) => {
                if !ask.valid() {
                    return None;
                }
                writer.byte(POPUP)?;
                writer.byte(ask.kind.byte())?;
                writer.byte(ask.edge.byte())?;
                writer.bytes(&ask.x.to_le_bytes())?;
                writer.bytes(&ask.y.to_le_bytes())?;
                for side in [ask.anchor_width, ask.anchor_height, ask.width, ask.height] {
                    writer.bytes(&(side as u16).to_le_bytes())?;
                }
                writer.bytes(ask.title)?;
            }
        }
        Some(writer.length)
    }

    pub fn decode(bytes: &'a [u8]) -> Option<Request<'a>> {
        let (&kind, rest) = bytes.split_first()?;
        match (kind, rest.len()) {
            (DAMAGE, 8) => {
                let field = |n: usize| u16::from_le_bytes([rest[2 * n], rest[2 * n + 1]]);
                Some(Request::Damage(Rect::new(i32::from(field(0)), i32::from(field(1)), u32::from(field(2)), u32::from(field(3)))))
            }
            (TITLE, 0..=TITLE_MAX) => Some(Request::Title(rest)),
            (WROTE, 4) => Some(Request::Wrote(u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]))),
            (COPIED, 4) => Some(Request::Copied(u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]))),
            (RESIZED, 8) => {
                let width = u32::from_le_bytes(rest[0..4].try_into().ok()?);
                let height = u32::from_le_bytes(rest[4..8].try_into().ok()?);
                ((1..=SIZE_MAX).contains(&width) && (1..=SIZE_MAX).contains(&height)).then_some(Request::Resized { width, height })
            }
            (ATTENTION, 0) => Some(Request::Attention),
            (SETTING, 2) => Some(Request::Setting { kind: rest[0], value: rest[1] }),
            (SAY, 1..=SAY_MAX) => Some(Request::Say(rest)),
            (INPUT_METHOD, 0) => Some(Request::InputMethod),
            (COMMIT, 1..=TITLE_MAX) => Some(Request::Commit(rest)),
            (CARET, 6) => {
                let field = |n: usize| u16::from_le_bytes([rest[2 * n], rest[2 * n + 1]]);
                Some(Request::Caret { x: field(0), y: field(1), height: field(2) })
            }
            (MOTION, 1) if rest[0] <= 1 => Some(Request::Motion(rest[0] == 1)),
            (WALLPAPER, 8) => {
                let width = u32::from_le_bytes(rest[0..4].try_into().ok()?);
                let height = u32::from_le_bytes(rest[4..8].try_into().ok()?);
                wallpaper_sides(width, height).then_some(Request::Wallpaper { width, height })
            }
            (DRAG, 4) => {
                let length = u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]);
                (1..=CLIPBOARD_MAX).contains(&length).then_some(Request::Drag(length))
            }
            (OPACITY, 1) => Some(Request::Opacity(rest[0])),
            (CHOOSE, 2..) => {
                let (&[save, title_length], rest) = rest.split_first_chunk::<2>()?;
                let (title, name) = rest.split_at_checked(usize::from(title_length))?;
                let (title, name) = (core::str::from_utf8(title).ok()?, core::str::from_utf8(name).ok()?);
                (save <= 1 && choose_valid(save == 1, title, name)).then_some(Request::Choose { save: save == 1, title, name, kinds: "" })
            }
            (CHOOSE_KINDS, 3..) => {
                let (&[save, title_length], rest) = rest.split_first_chunk::<2>()?;
                let (title, rest) = rest.split_at_checked(usize::from(title_length))?;
                let (&name_length, rest) = rest.split_first()?;
                let (name, kinds) = rest.split_at_checked(usize::from(name_length))?;
                let (title, name, kinds) = (core::str::from_utf8(title).ok()?, core::str::from_utf8(name).ok()?, core::str::from_utf8(kinds).ok()?);
                (save <= 1 && !kinds.is_empty() && crate::chooser::kinds_valid(kinds) && choose_valid(save == 1, title, name)).then_some(Request::Choose { save: save == 1, title, name, kinds })
            }
            (DONE, 1) if rest[0] <= 1 => Some(Request::Done(rest[0] == 1)),
            (FRAME, 4) => Some(Request::Frame(u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]))),
            (BUFFER, 4) => Some(Request::Buffer(u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]))),
            (SCALED, 1) if scale_valid(rest[0]) => Some(Request::Scaled(rest[0])),
            (DRAG_FILE, 2..) if rest[0] <= 1 => {
                let name = core::str::from_utf8(&rest[1..]).ok()?;
                crate::chooser::plain_name(name).then_some(Request::DragFile { writable: rest[0] == 1, name })
            }
            (DROPS, 1) if rest[0] <= 1 => Some(Request::Drops(rest[0] == 1)),
            (UNSAVED, 1) if rest[0] <= 1 => Some(Request::Unsaved(rest[0] == 1)),
            (FULLSCREEN, 1) if rest[0] <= 1 => Some(Request::Fullscreen(rest[0] == 1)),
            (POPUP, 18..) => {
                let side = |at: usize| u32::from(u16::from_le_bytes([rest[at], rest[at + 1]]));
                let ask = PopupAsk {
                    kind: crate::popup::Kind::from_byte(rest[0])?,
                    edge: crate::popup::Edge::from_byte(rest[1])?,
                    x: i32::from_le_bytes(rest[2..6].try_into().ok()?),
                    y: i32::from_le_bytes(rest[6..10].try_into().ok()?),
                    anchor_width: side(10),
                    anchor_height: side(12),
                    width: side(14),
                    height: side(16),
                    title: &rest[18..],
                };
                ask.valid().then_some(Request::Popup(ask))
            }
            _ => None,
        }
    }
}

/// Bytes appended to a buffer, failing - not panicking - at its end.
struct Writer<'o> {
    out: &'o mut [u8],
    length: usize,
}

impl Writer<'_> {
    fn bytes(&mut self, bytes: &[u8]) -> Option<()> {
        let end = self.length.checked_add(bytes.len())?;
        self.out.get_mut(self.length..end)?.copy_from_slice(bytes);
        self.length = end;
        Some(())
    }

    fn byte(&mut self, byte: u8) -> Option<()> {
        self.bytes(&[byte])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_doors_checkers_and_their_answers_go_there_and_back() {
        // PROGRAM: its permissions, none unknown.
        assert_eq!(program_door(&[PROGRAM, 0]), Some(0));
        assert_eq!(program_door(&[PROGRAM, PERMIT_FULLSCREEN]), Some(PERMIT_FULLSCREEN));
        assert_eq!(program_door(&[PROGRAM, 2]), None, "a permission nobody knows");
        assert_eq!(program_door(&[PROGRAM]), None);
        assert_eq!(program_door(&[PROGRAM, 0, 0]), None);
        assert_eq!(program_door(&[SESSION, 0]), None);
        assert!(is_checker(&[CHECKER]));
        assert!(!is_checker(&[CHECKER, 0]) && !is_checker(&[SESSION]));
        // A password asked about: 1 to PASSPHRASE_MAX bytes.
        let mut out = [0u8; 80];
        let n = CheckAsk { password: b"hunter2" }.encode(&mut out).unwrap();
        assert_eq!(&out[..n], b"\x01hunter2");
        assert_eq!(CheckAsk::decode(&out[..n]), Some(CheckAsk { password: b"hunter2" }));
        assert_eq!(CheckAsk { password: b"" }.encode(&mut out), None);
        let long = [b'a'; crate::trusted::PASSPHRASE_MAX + 1];
        assert_eq!(CheckAsk { password: &long }.encode(&mut out), None);
        assert_eq!(CheckAsk::decode(&[1]), None);
        assert_eq!(CheckAsk::decode(b"\x02pw"), None);
        let mut too_long = vec![1u8];
        too_long.extend_from_slice(&long);
        assert_eq!(CheckAsk::decode(&too_long), None);
        // The screen locked (keyd-lock-1): the one byte, never a question.
        assert!(is_check_locked(&[CHECK_LOCKED]));
        assert!(!is_check_locked(&[CHECK_LOCKED, 0]) && !is_check_locked(&[]) && !is_check_locked(&[1]));
        assert_eq!(CheckAsk::decode(&[CHECK_LOCKED]), None);
        // Its answers.
        let mut answer = [0u8; 5];
        for check in [crate::trusted::Check::Right, crate::trusted::Check::Wrong { wait_ms: 0 }, crate::trusted::Check::Wrong { wait_ms: 60_000 }] {
            let n = check_answer_encode(check, &mut answer);
            assert_eq!(check_answer_decode(&answer[..n]), Some(check));
        }
        assert_eq!(check_answer_decode(&[]), None);
        assert_eq!(check_answer_decode(&[1, 0]), None);
        assert_eq!(check_answer_decode(&[2, 1, 2, 3]), None);
        assert_eq!(check_answer_decode(&[3]), None);
        // A wait past u32's ms is the most a u32 says, not wrapped.
        let n = check_answer_encode(crate::trusted::Check::Wrong { wait_ms: u64::MAX }, &mut answer);
        assert_eq!(check_answer_decode(&answer[..n]), Some(crate::trusted::Check::Wrong { wait_ms: u64::from(u32::MAX) }));
        // The fullscreen event: its three values, no fourth.
        assert_eq!(Event::Fullscreen(3).encode(&mut out), None);
        assert_eq!(Event::decode(&[FULLSCREEN_STATE, 3]), None);
    }

    #[test]
    fn an_open_request_goes_there_and_back() {
        let open = Open { width: 240, height: 120, title: b"counter" };
        let mut out = [0u8; 64];
        let n = open.encode(&mut out).unwrap();
        assert_eq!(&out[..n], b"\x01\xF0\x00\x78\x00counter");
        assert_eq!(Open::decode(&out[..n]), Some(open));
        assert_eq!(open.bytes(), 240 * 120 * 4);
        // An empty title is a title.
        let n = Open { title: b"", ..open }.encode(&mut out).unwrap();
        assert_eq!(Open::decode(&out[..n]).unwrap().title, b"");
    }

    #[test]
    fn an_open_request_out_of_range_is_refused_both_ways() {
        let mut out = [0u8; 64];
        let long = [b'x'; TITLE_MAX + 1];
        assert_eq!(Open { width: 10, height: 10, title: &long }.encode(&mut out), None);
        assert_eq!(Open { width: 0, height: 10, title: b"" }.encode(&mut out), None);
        assert_eq!(Open { width: 10, height: SIZE_MAX + 1, title: b"" }.encode(&mut out), None);
        assert_eq!(Open { width: 10, height: 10, title: b"too small" }.encode(&mut out[..6]), None);
        // As received: a zero size, a size past the largest, a long title,
        // cut short, another kind of message.
        assert_eq!(Open::decode(b"\x01\x00\x00\x05\x00"), None);
        assert_eq!(Open::decode(b"\x01\x01\x08\x05\x00"), None); // 2049 wide
        let mut long_message = vec![1, 10, 0, 10, 0];
        long_message.extend_from_slice(&long);
        assert_eq!(Open::decode(&long_message), None);
        assert_eq!(Open::decode(b"\x01\x0A\x00"), None);
        assert_eq!(Open::decode(b"\x02\x0A\x00\x0A\x00"), None);
    }

    #[test]
    fn text_to_say_and_the_reader_go_there_and_back() {
        let mut out = [0u8; SAY_MAX + 8];
        let n = Request::Say(b"ls\nbin  docs").encode(&mut out).unwrap();
        assert_eq!(Request::decode(&out[..n]), Some(Request::Say(b"ls\nbin  docs")));
        // Nothing to say, or more than the most: not sent, not read.
        assert_eq!(Request::Say(b"").encode(&mut out), None);
        assert_eq!(Request::Say(&[b'a'; SAY_MAX + 1]).encode(&mut out), None);
        assert_eq!(Request::decode(&[SAY]), None);
        let mut long = vec![SAY];
        long.extend_from_slice(&[b'a'; SAY_MAX + 1]);
        assert_eq!(Request::decode(&long), None);
        for on in [false, true] {
            let n = Event::Reader(on).encode(&mut out).unwrap();
            assert_eq!(Event::decode(&out[..n]), Some(Event::Reader(on)));
        }
        assert_eq!(Event::decode(&[READER, 2]), None);
        // What the terminal is to say; empty, to stop.
        for text in [&b"terminal, window"[..], b""] {
            let n = Event::Speak(text).encode(&mut out).unwrap();
            assert_eq!(Event::decode(&out[..n]), Some(Event::Speak(text)));
        }
        assert_eq!(Event::Speak(&[b'a'; SAY_MAX + 1]).encode(&mut out), None);
        // A window's text, after the display's words: never empty (a
        // hush is the display's alone).
        let n = Event::SpeakAfter(b"line 3").encode(&mut out).unwrap();
        assert_eq!(out[0], SPEAK_AFTER);
        assert_eq!(Event::decode(&out[..n]), Some(Event::SpeakAfter(b"line 3")));
        assert_eq!(Event::SpeakAfter(b"").encode(&mut out), None);
        assert_eq!(Event::decode(&[SPEAK_AFTER]), None);
        assert_eq!(Event::SpeakAfter(&[b'a'; SAY_MAX + 1]).encode(&mut out), None);
    }

    #[test]
    fn a_resized_window_has_a_size() {
        let mut out = [0u8; 16];
        // Nothing, or more than the largest window: not said, not read.
        assert_eq!(Request::Resized { width: 0, height: 10 }.encode(&mut out), None);
        assert_eq!(Request::Resized { width: 10, height: SIZE_MAX + 1 }.encode(&mut out), None);
        let mut bytes = [RESIZED, 0, 0, 0, 0, 10, 0, 0, 0];
        assert_eq!(Request::decode(&bytes), None);
        bytes[1] = 7;
        assert_eq!(Request::decode(&bytes), Some(Request::Resized { width: 7, height: 10 }));
    }

    #[test]
    fn every_event_goes_there_and_back() {
        let events = [
            Event::Opened { id: 7, format: Format::XRGB8888 },
            Event::Refused(b"no room for another window"),
            Event::Key(b"\x1b[A"),
            Event::Pointer { x: -3, y: 70_000, buttons: 5 },
            Event::Focus(true),
            Event::Focus(false),
            Event::Close,
            Event::KeyCode { code: 42, down: true, modifiers: SHIFT },
            Event::KeyCode { code: 30, down: false, modifiers: CONTROL },
            Event::Wheel { x: -5, y: 300, clicks: -2 },
            Event::Wheel { x: 0, y: 0, clicks: 127 },
            Event::Copy,
            Event::Cut,
            Event::Launch(b"terminal"),
            Event::Paste(0),
            Event::Paste(CLIPBOARD_MAX),
            Event::Resize { width: 480, height: 312 },
            Event::Contrast(true),
            Event::Contrast(false),
            Event::Light(true),
            Event::Light(false),
            Event::Subpixel(crate::subpixel::Subpixel::Grey),
            Event::Subpixel(crate::subpixel::Subpixel::Rgb),
            Event::Subpixel(crate::subpixel::Subpixel::Bgr),
            Event::InputMethod(true),
            Event::InputMethod(false),
            Event::Redraw,
            Event::SpeakAfter(b"after"),
            Event::Chosen { status: crate::chooser::Status::Picked, name: "pic.png" },
            Event::Chosen { status: crate::chooser::Status::Refused, name: "" },
            Event::Shown { serial: 0x1234_5678, outcome: crate::frames::Outcome::Shown, time: 0x0102_0304_0506_0708, refresh: 10_000_000 },
            Event::Shown { serial: u32::MAX, outcome: crate::frames::Outcome::Discarded, time: u64::MAX, refresh: 0 },
            Event::Shown { serial: 1, outcome: crate::frames::Outcome::Throttled, time: 0, refresh: 1 },
            Event::Buffered(0),
            Event::Buffered(3),
            Event::Scale(1),
            Event::Scale(3),
            Event::Dropped { writable: false, name: "notes.txt" },
            Event::Dropped { writable: true, name: "日记" },
            Event::Fullscreen(FULL_OFF),
            Event::Fullscreen(FULL_ON),
            Event::Fullscreen(FULL_REFUSED),
        ];
        let mut out = [0u8; 64];
        for event in events {
            let n = event.encode(&mut out).unwrap();
            assert_eq!(Event::decode(&out[..n]), Some(event), "{event:?}");
        }
        // Too small a buffer: None, not a panic. Only CLOSE, COPY, CUT
        // and REDRAW fit in one byte.
        for event in events {
            let fits = event.encode(&mut out[..1]).is_some();
            assert_eq!(fits, matches!(event, Event::Close | Event::Copy | Event::Cut | Event::Redraw), "{event:?}");
        }
    }

    #[test]
    fn a_broken_event_is_none() {
        for bytes in [
            &b""[..],
            b"\x01\x07\x00\x00",                 // OPENED cut short
            b"\x03",                             // a key with no bytes
            b"\x04\x00\x00\x00\x00\x00\x00\x00", // POINTER cut short
            b"\x05\x02",                         // focus neither yes nor no
            b"\x06\x00",                         // CLOSE with something after it
            b"\x07\x2a\x00\x01",                 // KEY_CODE cut short
            b"\x07\x2a\x00\x02\x00",             // a key neither down nor up
            b"\x08\x00\x00\x00\x00\x00\x00\x00\x00",     // WHEEL cut short
            b"\x09\x00",                         // COPY with something after it
            b"\x0a\x05\x00",                     // PASTE cut short
            b"\x0e\x02",                         // contrast neither on nor off
            b"\x0e",                             // CONTRAST cut short
            b"\x0b",                             // no such event
            b"\x14\x00",                         // REDRAW with something after it
            b"\x13",                             // SPEAK_AFTER with no words
            b"\x15\x00",                         // CHOSEN: picked, with no name
            b"\x15\x00a/b",                      // CHOSEN: a path
            b"\x15\x01x",                        // CHOSEN: cancelled, with a name
            b"\x16\x01\x00\x00\x00\x01\x00\x00\x00\x00\x00\x00\x00\x00\x80\x96\x98", // SHOWN cut short
            b"\x16\x01\x00\x00\x00\x03\x00\x00\x00\x00\x00\x00\x00\x00\x80\x96\x98\x00", // SHOWN: no such outcome
            b"\x16\x01\x00\x00\x00\x01\x00\x00\x00\x00\x00\x00\x00\x00\x80\x96\x98\x00\x00", // SHOWN with something after it
            b"\x17",                             // SCALE with no scale
            b"\x17\x00",                         // SCALE 0
            b"\x17\x04",                         // SCALE past screen::MAX
            b"\x17\x02\x00",                     // SCALE with something after it
            b"\x18\x00",                         // DROPPED with no name
            b"\x18\x02a",                        // DROPPED neither writable nor not
            b"\x18\x00a/b",                      // DROPPED: a path
            b"\x18\x00..",                       // DROPPED: the folder above
            b"\x18\x00a\nb",                     // DROPPED: a control character
            b"\x19\x03",                         // SUBPIXEL: no such way
            b"\x19",                             // SUBPIXEL cut short
            b"\x19\x01\x01",                     // SUBPIXEL with more after it
        ] {
            assert_eq!(Event::decode(bytes), None, "{bytes:?}");
        }
    }

    #[test]
    fn requests_go_there_and_back_and_out_of_range_ones_do_not() {
        let mut out = [0u8; 64];
        for request in [Request::Damage(Rect::new(4, 5, 100, 30)), Request::Title(b"counter: 3"), Request::Title(b""), Request::Wrote(0), Request::Wrote(u32::MAX), Request::Copied(12), Request::Resized { width: 480, height: 312 }, Request::Attention, Request::Setting { kind: 15, value: 2 }, Request::InputMethod, Request::Commit("你好".as_bytes()), Request::Caret { x: 40, y: 300, height: 16 }, Request::Motion(true), Request::Motion(false), Request::Wallpaper { width: 1920, height: 1080 }, Request::Wallpaper { width: 0, height: 0 }, Request::Drag(1), Request::Drag(CLIPBOARD_MAX), Request::Opacity(0), Request::Opacity(200), Request::Opacity(255), Request::Choose { save: true, title: "Save the picture", name: "pic.png", kinds: "" }, Request::Choose { save: false, title: "", name: "", kinds: "" }, Request::Choose { save: true, title: "Save", name: "pic", kinds: "png" }, Request::Choose { save: false, title: "Open a picture", name: "", kinds: "png,jpg,jpeg" }, Request::Done(true), Request::Done(false), Request::Frame(0), Request::Frame(u32::MAX), Request::Buffer(0), Request::Buffer(7), Request::Scaled(1), Request::Scaled(3), Request::DragFile { writable: false, name: "notes.txt" }, Request::DragFile { writable: true, name: "a b" }, Request::Drops(true), Request::Drops(false), Request::Fullscreen(true), Request::Fullscreen(false), Request::Unsaved(true), Request::Unsaved(false)] {
            let n = request.encode(&mut out).unwrap();
            assert_eq!(Request::decode(&out[..n]), Some(request));
        }
        // Motion is 0 or 1, nothing else; so is Unsaved (login-screen-1).
        assert_eq!(Request::decode(&[MOTION, 2]), None);
        // Its number on the wire: 32 (31 is OPEN_PATH's).
        assert_eq!(UNSAVED, 32);
        assert_eq!(Request::decode(&[32, 1]), Some(Request::Unsaved(true)));
        assert_eq!(Request::decode(&[32, 0]), Some(Request::Unsaved(false)));
        let mut wire = [0u8; 4];
        assert_eq!(Request::Unsaved(true).encode(&mut wire).map(|n| &wire[..n]), Some(&[32u8, 1][..]));
        assert_eq!(Request::decode(&[UNSAVED, 2]), None);
        assert_eq!(Request::decode(&[UNSAVED]), None);
        assert_eq!(Request::decode(&[UNSAVED, 1, 0]), None);
        // A choice (K279): an application's suggestion is a plain name,
        // never a path; an open has none; too long a title is refused.
        let mut out = [0u8; 200];
        assert_eq!(Request::Choose { save: true, title: "t", name: "../etc/passwd", kinds: "" }.encode(&mut out), None);
        assert_eq!(Request::Choose { save: true, title: "t", name: "", kinds: "" }.encode(&mut out), None);
        assert_eq!(Request::Choose { save: false, title: "t", name: "a", kinds: "" }.encode(&mut out), None);
        assert_eq!(Request::Choose { save: false, title: &"t".repeat(crate::chooser::TITLE_MAX + 1), name: "", kinds: "" }.encode(&mut out), None);
        // K279's kinds (small-power-1): only valid ones, never a path in
        // the name, no CHOOSE_KINDS without kinds.
        assert_eq!(Request::Choose { save: false, title: "t", name: "", kinds: "PNG" }.encode(&mut out), None);
        assert_eq!(Request::Choose { save: true, title: "t", name: "a/b", kinds: "png" }.encode(&mut out), None);
        assert_eq!(Request::decode(&[CHOOSE_KINDS, 0, 0, 0]), None);
        assert_eq!(Request::decode(&[CHOOSE_KINDS, 0, 0, 0, b'p', b'n', b'g']), Some(Request::Choose { save: false, title: "", name: "", kinds: "png" }));
        assert_eq!(Request::decode(&[CHOOSE_KINDS, 0, 0, 0, b'p', b'/', b'g']), None);
        assert_eq!(Request::decode(&[CHOOSE_KINDS, 1, 0, 3, b'a', b'/', b'b', b'p', b'n', b'g']), None);
        assert_eq!(Request::decode(&[CHOOSE_KINDS, 0, 0, 9, b'p', b'n', b'g']), None);
        assert_eq!(Request::decode(&[CHOOSE, 1, 0, b'a', b'/', b'b']), None);
        assert_eq!(Request::decode(&[CHOOSE, 2, 0]), None);
        assert_eq!(Request::decode(&[CHOOSE, 0, 5, b'a']), None);
        assert_eq!(Request::decode(&[DONE, 2]), None);
        // A frame's serial is four bytes, no more, no less.
        assert_eq!(Request::decode(&[FRAME, 1, 0, 0]), None);
        assert_eq!(Request::decode(&[FRAME, 1, 0, 0, 0, 0]), None);
        let n = Request::Frame(0x0403_0201).encode(&mut out).unwrap();
        assert_eq!(&out[..n], &[FRAME, 1, 2, 3, 4]);
        // A share's number is four bytes; a Buffered status one of four.
        assert_eq!(Request::decode(&[BUFFER, 1, 0, 0]), None);
        assert_eq!(Request::decode(&[BUFFER, 1, 0, 0, 0, 0]), None);
        assert_eq!(Event::decode(&[BUFFERED, 4]), None);
        assert_eq!(Event::decode(&[BUFFERED, 0, 0]), None);
        assert_eq!(Request::decode(&[FULLSCREEN, 2]), None);
        assert_eq!(Request::decode(&[FULLSCREEN]), None);
        assert_eq!(Request::decode(&[MOTION]), None);
        // desktop-k232-1: a scale is 1 to screen::MAX; a dragged file's
        // name is plain, never a path; Drops is 0 or 1.
        assert_eq!(Request::Scaled(0).encode(&mut out), None);
        assert_eq!(Request::Scaled(4).encode(&mut out), None);
        assert_eq!(Request::decode(&[SCALED, 0]), None);
        assert_eq!(Request::decode(&[SCALED, 4]), None);
        assert_eq!(Request::decode(&[SCALED, 2, 0]), None);
        assert_eq!(Request::DragFile { writable: false, name: "/etc/passwd" }.encode(&mut out), None);
        assert_eq!(Request::DragFile { writable: false, name: "" }.encode(&mut out), None);
        assert_eq!(Request::decode(&[DRAG_FILE, 0, b'.', b'.']), None);
        assert_eq!(Request::decode(&[DRAG_FILE, 2, b'a']), None);
        assert_eq!(Request::decode(&[DRAG_FILE, 0]), None);
        assert_eq!(Request::decode(&[DROPS, 2]), None);
        assert_eq!(Request::decode(&[DROPS]), None);
        let n = Request::DragFile { writable: true, name: "x" }.encode(&mut out).unwrap();
        assert_eq!(&out[..n], &[DRAG_FILE, 1, b'x']);
        // A wallpaper is both sides or neither, each at most SIZE_MAX.
        assert_eq!(Request::Wallpaper { width: 0, height: 10 }.encode(&mut out), None);
        assert_eq!(Request::Wallpaper { width: SIZE_MAX + 1, height: 10 }.encode(&mut out), None);
        let mut bytes = [WALLPAPER, 0, 0, 0, 0, 5, 0, 0, 0];
        assert_eq!(Request::decode(&bytes), None);
        bytes[1] = 7;
        assert_eq!(Request::decode(&bytes), Some(Request::Wallpaper { width: 7, height: 5 }));
        // The desktop's picture without a window (desktop-basics-1): the
        // same sides, a known fit, exactly ten bytes.
        use crate::wallpaper::Fit;
        for picture in [DeskPicture { width: 1920, height: 1080, fit: Fit::Fill }, DeskPicture { width: 0, height: 0, fit: Fit::Fill }, DeskPicture { width: 1, height: SIZE_MAX, fit: Fit::Centre }, DeskPicture { width: 640, height: 480, fit: Fit::Fit }] {
            let n = picture.encode(&mut out).unwrap();
            assert_eq!(n, DeskPicture::LENGTH);
            assert_eq!(DeskPicture::decode(&out[..n]), Some(picture));
            assert_eq!(DeskPicture::decode(&out[..n - 1]), None);
            let mut longer = out[..n].to_vec();
            longer.push(0);
            assert_eq!(DeskPicture::decode(&longer), None);
        }
        assert_eq!(DeskPicture { width: 0, height: 5, fit: Fit::Fill }.encode(&mut out), None);
        assert_eq!(DeskPicture { width: SIZE_MAX + 1, height: 5, fit: Fit::Fill }.encode(&mut out), None);
        assert_eq!(DeskPicture { width: 5, height: 5, fit: Fit::Fill }.encode(&mut [0u8; 9]), None);
        assert_eq!(DeskPicture::decode(&[DESK_PICTURE, 5, 0, 0, 0, 5, 0, 0, 0, 3]), None);
        assert_eq!(DeskPicture::decode(&[DESK_PICTURE, 0, 0, 0, 0, 5, 0, 0, 0, 0]), None);
        assert_eq!(DeskPicture::decode(&[OPEN, 5, 0, 0, 0, 5, 0, 0, 0, 0]), None);
        assert_eq!(DeskPicture { width: 3, height: 2, fit: Fit::Fit }.bytes(), 24);
        // Never taken for another message on the server's channel.
        assert!(Open::decode(&[DESK_PICTURE, 5, 0, 0, 0, 5, 0, 0, 0, 0]).is_none());
        assert!(!is_session(&[DESK_PICTURE]) && program_door(&[DESK_PICTURE, 0]).is_none());
        // A drag carries 1 to CLIPBOARD_MAX bytes.
        assert_eq!(Request::Drag(0).encode(&mut out), None);
        assert_eq!(Request::Drag(CLIPBOARD_MAX + 1).encode(&mut out), None);
        assert_eq!(Request::decode(&[DRAG, 0, 0, 0, 0]), None);
        assert_eq!(Request::decode(&[DRAG, 9, 0, 0]), None);
        // An opacity is one byte.
        assert_eq!(Request::decode(&[OPACITY]), None);
        assert_eq!(Request::decode(&[OPACITY, 1, 2]), None);
        assert_eq!(Request::Damage(Rect::new(-1, 0, 5, 5)).encode(&mut out), None);
        assert_eq!(Request::Damage(Rect::new(0, 0, SIZE_MAX + 1, 5)).encode(&mut out), None);
        assert_eq!(Request::Damage(Rect::new(0, 0, u32::MAX, 5)).encode(&mut out), None);
        assert_eq!(Request::Title(&[b'x'; TITLE_MAX + 1]).encode(&mut out), None);
        assert_eq!(Request::decode(b"\x01\x00\x00"), None);
        let mut long = vec![TITLE];
        long.extend_from_slice(&[b'x'; TITLE_MAX + 1]);
        assert_eq!(Request::decode(&long), None);
        assert_eq!(Request::decode(b"\x03"), None);
        assert_eq!(Request::Commit(b"").encode(&mut out), None, "nothing to commit");
        assert_eq!(Request::decode(b"\x0b\x01\x00"), None, "a caret cut short");
    }

    /// login-screen-1: the log-in screen's messages, both ways, and what
    /// the checker and a session's hold carry for Log off.
    #[test]
    fn the_greeter_s_messages() {
        use crate::greeter::{Field, NOTE_MAX, TYPED_MAX};
        assert!(is_greeter(&[GREETER]));
        assert!(!is_greeter(&[GREETER, 0]) && !is_greeter(&[CHECKER]) && !is_greeter(&[]));
        // Its own byte on the session door: not SESSION, PROGRAM, CHECKER.
        assert!(![SESSION, PROGRAM, CHECKER, DESK_PICTURE].contains(&GREETER));
        assert!(program_door(&[GREETER]).is_none() && !is_session(&[GREETER]) && !is_checker(&[GREETER]));
        let mut out = [0u8; GreetOut::MAX];
        let note = "Wrong name or password.";
        for message in [
            GreetOut::Ask { field: Field::Name, note: "" },
            GreetOut::Ask { field: Field::Password, note },
            GreetOut::Wait { ms: 60_000, note },
            GreetOut::Wait { ms: 0, note: "" },
            GreetOut::Busy { note: "Checking..." },
            GreetOut::Hide,
            GreetOut::Confirm { power: crate::greeter::Power::ShutDown, note: "1 session over SSH is ended too." },
            GreetOut::Confirm { power: crate::greeter::Power::Restart, note: "" },
        ] {
            let n = message.encode(&mut out).expect("fits");
            assert_eq!(GreetOut::decode(&out[..n]), Some(message), "{message:?}");
        }
        let long = "x".repeat(NOTE_MAX + 1);
        assert_eq!(GreetOut::Busy { note: &long }.encode(&mut out), None, "a note too long is not sent");
        assert_eq!(GreetOut::Wait { ms: 1, note: &long }.encode(&mut out), None);
        assert_eq!(GreetOut::Ask { field: Field::Name, note: "two\nlines" }.encode(&mut out), None);
        let longest = "x".repeat(NOTE_MAX);
        assert!(GreetOut::Wait { ms: 1, note: &longest }.encode(&mut out).is_some(), "MAX holds the longest");
        assert_eq!(GreetOut::decode(&[1, 3]), None, "no such field");
        assert_eq!(GreetOut::decode(&[1]), None);
        assert_eq!(GreetOut::decode(&[2, 1, 0, 0]), None, "a wait cut short");
        assert_eq!(GreetOut::decode(&[4, 0]), None, "nothing after Hide");
        assert_eq!(GreetOut::decode(&[3, 0xFF]), None, "a note that is not UTF-8");
        assert_eq!(GreetOut::decode(&[3, b'a', b'\n']), None, "one line");
        assert_eq!(GreetOut::decode(&[]), None);
        let mut out = [0u8; GreetIn::MAX];
        assert_eq!(GreetOut::decode(&[5, 3]), None, "no such power button");
        assert_eq!(GreetOut::decode(&[5]), None);
        use crate::greeter::Power;
        for message in [
            GreetIn::Name(b"bob"),
            GreetIn::Password(b"pw"),
            GreetIn::Hello,
            GreetIn::Shown,
            GreetIn::Password(&[b'p'; TYPED_MAX]),
            GreetIn::Power { power: Power::Restart, confirmed: false },
            GreetIn::Power { power: Power::ShutDown, confirmed: true },
        ] {
            let n = message.encode(&mut out).expect("fits");
            assert_eq!(GreetIn::decode(&out[..n]), Some(message));
        }
        assert_eq!(GreetIn::Name(b"").encode(&mut out), None, "nothing typed is not sent");
        assert_eq!(GreetIn::Password(&[b'p'; TYPED_MAX + 1]).encode(&mut out), None);
        assert_eq!(GreetIn::decode(&[1]), None);
        assert_eq!(GreetIn::decode(&[5, 2, 2]), None, "confirmed is 0 or 1");
        assert_eq!(GreetIn::decode(&[5, 0, 1]), None, "no such power button");
        assert_eq!(GreetIn::decode(&[5, 2]), None);
        assert_eq!(GreetIn::decode(&[5, 2, 1, 0]), None);
        // On the checker (login-followups-1): Shut down, Restart, OTHERS
        // and its answer - each apart from the lock's messages.
        assert_eq!((power_asked(&[SHUT_DOWN]), power_asked(&[RESTART]), power_asked(&[LOG_OFF]), power_asked(&[SHUT_DOWN, 0])), (Some(true), Some(false), None, None));
        assert!(is_others(&[OTHERS]) && !is_others(&[OTHERS, 0]));
        assert!(![1, CHECK_LOCKED, LOG_OFF].contains(&SHUT_DOWN) && ![1, CHECK_LOCKED, LOG_OFF, SHUT_DOWN].contains(&RESTART) && ![1, CHECK_LOCKED, LOG_OFF, SHUT_DOWN, RESTART].contains(&OTHERS));
        let mut five = [0u8; 5];
        let n = others_answer_encode(7, &mut five);
        assert_eq!(others_answer_decode(&five[..n]), Some(7));
        assert_eq!(check_answer_decode(&five[..n]), None, "never taken for a check's answer");
        assert_eq!(others_answer_decode(&[3, 0, 0]), None);
        assert_eq!(GreetIn::decode(&[2]), None);
        assert_eq!(GreetIn::decode(&[3, 0]), None);
        assert_eq!(GreetIn::decode(&[4, 0]), None);
        assert_eq!(GreetIn::decode(&[5]), None);
        assert_eq!(GreetIn::decode(&[[2u8].as_slice(), &[b'p'; TYPED_MAX + 1]].concat()), None);
        // Log off on the checker: not a question, not CHECK_LOCKED.
        assert!(is_log_off(&[LOG_OFF]) && !is_log_off(&[LOG_OFF, 0]));
        assert!(!is_check_locked(&[LOG_OFF]) && CheckAsk::decode(&[LOG_OFF]).is_none());
        // On a session's hold: neither the log-in's SESSION_CHOOSER nor an
        // answer to it.
        assert_ne!(SESSION_CLOSE_WINDOWS, SESSION_CHOOSER);
        assert_eq!(SessionAnswer::decode(&[SESSION_WINDOWS_GONE]), None);
    }

    #[test]
    fn a_session_and_its_answers() {
        assert!(is_session(&[SESSION]));
        assert!(!is_session(&[SESSION, 0]), "nothing after it");
        assert!(!is_session(&[OPEN]));
        assert!(!is_session(&[]));
        // Not an OPEN, nor a notice.
        assert_eq!(Open::decode(&[SESSION]), None);
        assert_eq!(Notice::decode(&[SESSION]), None);
        let mut out = [0u8; 5];
        for answer in [SessionAnswer::Registered(7), SessionAnswer::Registered(u32::MAX), SessionAnswer::Refused(SESSION_FULL)] {
            let n = answer.encode(&mut out);
            assert_eq!(SessionAnswer::decode(&out[..n]), Some(answer));
        }
        assert_eq!(&out[..2], &[2, SESSION_FULL]);
        assert_eq!(SessionAnswer::decode(&[1, 7, 0, 0]), None, "cut short");
        assert_eq!(SessionAnswer::decode(&[2]), None);
        assert_eq!(SessionAnswer::decode(&[2, 1, 0]), None);
        assert_eq!(SessionAnswer::decode(&[3, 1]), None);
        assert_eq!(SessionAnswer::decode(&[]), None);
        assert_eq!(SessionAnswer::why(SESSION_UNKNOWN), "its session is not the display's");
        // Every refusal has its own words (k279-door-1).
        let all = [SESSION_FROM_SESSION, SESSION_FULL, SESSION_SHARED, SESSION_UNKNOWN, SESSION_NOT_REGISTRATION];
        for (at, a) in all.iter().enumerate() {
            assert_ne!(SessionAnswer::why(*a), "refused", "{a}");
            for b in &all[..at] {
                assert_ne!(a, b);
                assert_ne!(SessionAnswer::why(*a), SessionAnswer::why(*b));
            }
        }
    }

    /// k279-restart-1: the log-in's word that the session's chooser was
    /// started again - one byte, never confused with SESSION.
    #[test]
    fn a_sessions_chooser_started_again() {
        assert!(is_session_chooser(&[SESSION_CHOOSER]));
        assert!(!is_session_chooser(&[SESSION_CHOOSER, 0]), "nothing after it");
        assert!(!is_session_chooser(&[SESSION]));
        assert!(!is_session(&[SESSION_CHOOSER]));
        assert!(!is_session_chooser(&[]));
    }

    #[test]
    fn a_notice_is_a_line_of_utf8() {
        let mut out = [0u8; 200];
        let n = Notice { text: "Grüße: the build is done" }.encode(&mut out).unwrap();
        assert_eq!(out[0], NOTIFY);
        assert_eq!(Notice::decode(&out[..n]), Some(Notice { text: "Grüße: the build is done" }));
        // Empty, too long, too small a buffer, not UTF-8, not a notice.
        assert_eq!(Notice { text: "" }.encode(&mut out), None);
        assert_eq!(Notice { text: &"x".repeat(NOTICE_MAX + 1) }.encode(&mut out), None);
        assert_eq!(Notice { text: "hello" }.encode(&mut out[..3]), None);
        assert_eq!(Notice::decode(&[NOTIFY]), None);
        assert_eq!(Notice::decode(&[NOTIFY, 0xFF]), None);
        assert_eq!(Notice::decode(b"\x01hello"), None);
        assert_eq!(Notice::decode(&[]), None);
        let mut long = vec![NOTIFY];
        long.extend_from_slice(&[b'x'; NOTICE_MAX + 1]);
        assert_eq!(Notice::decode(&long), None);
        // Not an OPEN either.
        assert_eq!(Open::decode(&out[..n]), None);
        assert_eq!(Request::decode(&[ATTENTION, 0]), None, "Attention has nothing after it");
    }

    #[test]
    fn popups_go_there_and_back_and_out_of_range_ones_do_not() {
        use crate::popup::{Edge, Kind};
        let menu = PopupAsk { kind: Kind::Menu, edge: Edge::Below, x: -4, y: 20, anchor_width: 100, anchor_height: 0, width: 120, height: 80, title: b"File" };
        let mut out = [0u8; 64];
        let n = Request::Popup(menu).encode(&mut out).unwrap();
        assert_eq!(&out[..n], b"\x18\x01\x00\xfc\xff\xff\xff\x14\x00\x00\x00\x64\x00\x00\x00\x78\x00\x50\x00File");
        assert_eq!(Request::decode(&out[..n]), Some(Request::Popup(menu)));
        assert_eq!(menu.bytes(), 120 * 80 * 4);
        let tip = PopupAsk { kind: Kind::Tooltip, edge: Edge::Right, title: b"", anchor_width: SIZE_MAX, ..menu };
        let dialog = PopupAsk { kind: Kind::Dialog, width: SIZE_MAX, height: 1, title: &[b'x'; TITLE_MAX], ..menu };
        for ask in [tip, dialog] {
            let n = Request::Popup(ask).encode(&mut out).unwrap();
            assert_eq!(Request::decode(&out[..n]), Some(Request::Popup(ask)));
        }
        // Out of range: refused to write and to read.
        for bad in [
            PopupAsk { width: 0, ..menu },
            PopupAsk { height: SIZE_MAX + 1, ..menu },
            PopupAsk { anchor_height: SIZE_MAX + 1, ..menu },
            PopupAsk { title: &[b'x'; TITLE_MAX + 1], ..menu },
            PopupAsk { kind: Kind::Dialog, edge: Edge::Right, ..menu },
        ] {
            assert_eq!(Request::Popup(bad).encode(&mut out), None, "{bad:?}");
        }
        let n = Request::Popup(menu).encode(&mut out).unwrap();
        let mut bytes = out[..n].to_vec();
        bytes[1] = 4; // no such kind
        assert_eq!(Request::decode(&bytes), None);
        bytes[1] = 1;
        bytes[2] = 2; // no such edge
        assert_eq!(Request::decode(&bytes), None);
        bytes[2] = 0;
        bytes[15] = 0; // width 0
        bytes[16] = 0;
        assert_eq!(Request::decode(&bytes), None);
        assert_eq!(Request::decode(&out[..18]), None, "cut short");
        assert_eq!(Request::decode(&[POPUP, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0]), Some(Request::Popup(PopupAsk { kind: Kind::Dialog, edge: Edge::Below, x: 0, y: 0, anchor_width: 0, anchor_height: 0, width: 1, height: 1, title: b"" })));
        // The events: why it ended (1 to 3), where it went.
        for event in [Event::PopupDone(crate::popup::OUTSIDE), Event::PopupDone(crate::popup::PARENT), Event::PopupDone(crate::popup::REPLACED), Event::Placed { x: -12, y: 300 }] {
            let n = event.encode(&mut out).unwrap();
            assert_eq!(Event::decode(&out[..n]), Some(event));
        }
        assert_eq!(Event::PopupDone(0).encode(&mut out), None);
        assert_eq!(Event::PopupDone(4).encode(&mut out), None);
        assert_eq!(Event::decode(&[POPUP_DONE, 4]), None);
        assert_eq!(Event::decode(&[POPUP_DONE]), None);
        assert_eq!(Event::decode(&[PLACED, 0, 0, 0, 0, 0, 0, 0]), None);
        let n = Event::Placed { x: -1, y: 2 }.encode(&mut out).unwrap();
        assert_eq!(&out[..n], &[29, 0xff, 0xff, 0xff, 0xff, 2, 0, 0, 0]);
    }
    #[test]
    fn a_launch_carries_a_path_an_entry_opens() {
        let mut out = [0u8; 128];
        let path = [b'/'].iter().chain([b'a'; LAUNCH_MAX - 1].iter()).copied().collect::<alloc::vec::Vec<u8>>();
        let n = Event::Launch(&path).encode(&mut out).unwrap();
        assert_eq!(Event::decode(&out[..n]), Some(Event::Launch(&path)));
        let long = [b'a'; LAUNCH_MAX + 1];
        assert_eq!(Event::Launch(&long).encode(&mut out), None);
        out[0] = LAUNCH;
        out[1..=LAUNCH_MAX + 1].copy_from_slice(&long);
        assert_eq!(Event::decode(&out[..LAUNCH_MAX + 2]), None);
        assert_eq!(LAUNCH_MAX, crate::apps::OPEN_MAX);
        assert!(crate::apps::PROGRAM_MAX + 1 <= LAUNCH_MAX, "a program, and the terminal's '+' before it");
    }
}
