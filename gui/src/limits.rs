//! Limits on what programs do with windows (K125, k125-lock-1): how
//! many a program may have open, and whether it may cover the screen.
//!
//! **Telling programs apart.** The kernel does not say who sent a
//! message, and every program used to open its windows on one shared
//! channel ("windows"), so the display could not keep a limit per
//! program: a count kept by title or by a name in the request is the
//! program's own word. What a program cannot forge is which channel it
//! holds. So each program gets a door of its own:
//!
//!   - **a program's door**: init's shell (the log-in, the one shell the
//!     registry lets GIVE) makes a channel for each program it starts
//!     that asks for "windows", registers its receiving end with the
//!     display (PROGRAM on `windows.sessions`, which only it holds) with
//!     the program's permissions from its signed manifest, and gives the
//!     sending end to the program as its "windows". A program the shell
//!     starts again, or a helper it starts with its own names, shares
//!     that door - and its limit;
//!   - **a user's session's door** (K279) is shared by every program of
//!     the session: its limit is the session's (`session_cap`);
//!   - **the machine's door** - the terminal, init's services, an
//!     administrator's session, a terminal's own shells (which cannot
//!     GIVE) - is limited only by the display's room (WINDOWS_MAX).
//!
//! When the registry makes a channel per client by itself (TheJat-WSL's
//! design, `docs/design/per-client-channels.md`), those connections are
//! program doors too, and every namespace is reached, not only init's
//! shell's.
//!
//! **Covering the screen.** A window goes full screen - over the panel
//! too - only by the user's own gesture (Super+F, the display's key, no
//! program's) or, asked by its program, if its manifest says
//! `fullscreen`. Either way a notice says whose it is and how to leave,
//! over it, for its first seconds; Super+F and Ctrl+Alt+Delete always
//! leave (the trusted path, which no window ever sees). So a program
//! cannot quietly take the whole screen to draw a lock screen or a
//! log-in prompt of its own.

use alloc::vec::Vec;

use crate::desktop::{Id, WINDOWS_MAX};

/// The setting (settingsd, K150): the most windows one program may have
/// open, decimal. The display watches it.
pub const SETTING: &str = "desktop.window-limit";

/// Unless the setting says otherwise. Enough for any ordinary program -
/// an editor with a few documents, a browser with its windows - and
/// little enough that a program opening windows in a loop takes an
/// eighth of the display's room, not all of it.
pub const PROGRAM_DEFAULT: usize = 16;

/// The most the setting may say: half the display's room.
pub const PROGRAM_MOST: usize = WINDOWS_MAX / 2;

/// The program doors the display holds at once: one per program
/// started from init's shell and still running. Each is a wait in the
/// display's loop (`WAIT_HANDLES_MAX` bounds them all).
pub const PROGRAMS_MAX: usize = 32;

/// A user's session's limit, for a program limit of `program`: four
/// programs' worth, but never more than three quarters of the room - the
/// rest is the machine's (the terminal, the system's windows, other
/// sessions).
pub fn session_cap(program: usize) -> usize {
    (program * 4).min(WINDOWS_MAX * 3 / 4)
}

/// Why the setting was refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refused {
    /// Not decimal digits only (the file is anyone's who may change
    /// settings: read untrusted).
    NotNumber,
    /// 0, or over PROGRAM_MOST.
    OutOfRange,
}

/// A kept value: the limit. Spaces and a line's end around it are
/// allowed (a hand-edited file); nothing else is.
pub fn read(value: &str) -> Result<usize, Refused> {
    let value = value.trim_matches(|c: char| c == ' ' || c == '\t' || c == '\r' || c == '\n');
    if value.is_empty() || value.len() > 3 || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Refused::NotNumber);
    }
    let limit: usize = value.parse().map_err(|_| Refused::NotNumber)?;
    (1..=PROGRAM_MOST).contains(&limit).then_some(limit).ok_or(Refused::OutOfRange)
}

/// A watched change's `name=value`, read as `read` does - None for
/// another setting.
pub fn changed(text: &str) -> Option<Result<usize, Refused>> {
    let (name, value) = text.split_once('=')?;
    (name == SETTING).then(|| read(value))
}

/// Who asked for a window to cover the screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Asked {
    /// The user: Super+F on the window with the focus.
    Gesture,
    /// Its program (`Request::Fullscreen(true)`).
    Program,
}

/// Whether a window may go full screen: always by the user's gesture;
/// by its program only if its door's permissions say so.
pub fn may_cover(asked: Asked, permitted: bool) -> bool {
    asked == Asked::Gesture || permitted
}

/// A program's door, as the display keeps it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Door<H> {
    /// Its number, never given twice while the display lives (nor across
    /// its restarts: `resume`).
    pub id: u32,
    /// The receiving end, waited on.
    pub channel: H,
    /// Its windows may go full screen when it asks.
    pub fullscreen: bool,
    /// Its windows may ask the desk to open a file or folder
    /// (files-launch-1, `Request::OpenPath`).
    pub opens: bool,
    /// A publisher's app (publishers-1, `PERMIT_THIRD_PARTY`): its
    /// windows may not be the input method.
    pub third_party: bool,
    /// Its windows open now.
    windows: Vec<Id>,
}

impl<H> Door<H> {
    fn new(id: u32, channel: H, permits: u8) -> Door<H> {
        let fullscreen = permits & crate::protocol::PERMIT_FULLSCREEN != 0;
        let opens = permits & crate::protocol::PERMIT_OPENS != 0;
        let third_party = permits & crate::protocol::PERMIT_THIRD_PARTY != 0;
        Door { id, channel, fullscreen, opens, third_party, windows: Vec::new() }
    }
}

/// The program doors (k125-lock-1): each one's windows, so that its
/// limit is counted, and its permissions.
pub struct Programs<H> {
    doors: Vec<Door<H>>,
    next: u32,
}

/// Why a program door was not taken.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Full {
    /// PROGRAMS_MAX are held.
    Doors,
    /// The number is in use already (a kept door brought back twice).
    Taken,
}

impl<H: Copy + Eq> Default for Programs<H> {
    fn default() -> Self {
        Programs { doors: Vec::new(), next: 1 }
    }
}

impl<H: Copy + Eq> Programs<H> {
    /// A new door, with its number - or why not. `permits`: PROGRAM's
    /// (`protocol::PERMIT_FULLSCREEN`, `PERMIT_OPENS`).
    pub fn add(&mut self, channel: H, permits: u8) -> Result<u32, Full> {
        if self.doors.len() >= PROGRAMS_MAX {
            return Err(Full::Doors);
        }
        let id = self.next;
        self.next = self.next.wrapping_add(1).max(1);
        self.doors.push(Door::new(id, channel, permits));
        Ok(id)
    }

    /// A door a display before this one held, under its number; the
    /// numbering goes on above it.
    pub fn restore(&mut self, id: u32, channel: H, permits: u8) -> Result<(), Full> {
        if self.doors.len() >= PROGRAMS_MAX {
            return Err(Full::Doors);
        }
        if id == 0 || self.doors.iter().any(|door| door.id == id) {
            return Err(Full::Taken);
        }
        self.next = self.next.max(id.wrapping_add(1)).max(1);
        self.doors.push(Door::new(id, channel, permits));
        Ok(())
    }

    /// The doors held, to wait on.
    pub fn doors(&self) -> impl Iterator<Item = &Door<H>> {
        self.doors.iter()
    }

    pub fn get(&self, id: u32) -> Option<&Door<H>> {
        self.doors.iter().find(|door| door.id == id)
    }

    /// Every program that had door `id` let go of it: forgotten. Its
    /// windows are nobody's from now on (their channels are their own;
    /// they go when their program does).
    pub fn remove(&mut self, id: u32) -> Option<Door<H>> {
        let at = self.doors.iter().position(|door| door.id == id)?;
        Some(self.doors.remove(at))
    }

    /// How many windows door `id` has open.
    pub fn count(&self, id: u32) -> usize {
        self.get(id).map_or(0, |door| door.windows.len())
    }

    /// Whether door `id` may open another window, its limit `cap`: Err
    /// with the limit if not.
    pub fn may_open(&self, id: u32, cap: usize) -> Result<(), usize> {
        if self.count(id) < cap {
            Ok(())
        } else {
            Err(cap)
        }
    }

    /// Window `window` opened through door `id`.
    pub fn opened(&mut self, id: u32, window: Id) {
        if let Some(door) = self.doors.iter_mut().find(|door| door.id == id) {
            if !door.windows.contains(&window) {
                door.windows.push(window);
            }
        }
    }

    /// Window `window` closed: counted no more.
    pub fn closed(&mut self, window: Id) {
        for door in &mut self.doors {
            door.windows.retain(|&w| w != window);
        }
    }

    /// The door window `window` came through, if a program's.
    pub fn of(&self, window: Id) -> Option<u32> {
        self.doors.iter().find(|door| door.windows.contains(&window)).map(|door| door.id)
    }

    /// Whether window `window`'s program may make it full screen itself.
    pub fn may_fullscreen(&self, window: Id) -> bool {
        self.doors.iter().any(|door| door.fullscreen && door.windows.contains(&window))
    }

    /// Whether window `window`'s program may ask the desk to open a file
    /// or folder (files-launch-1): its manifest says `opens`.
    pub fn may_ask_open(&self, window: Id) -> bool {
        self.doors.iter().any(|door| door.opens && door.windows.contains(&window))
    }

    /// Whether window `window`'s program is a third party's
    /// (publishers-1): its windows may not be the input method.
    pub fn third_party(&self, window: Id) -> bool {
        self.doors.iter().any(|door| door.third_party && door.windows.contains(&window))
    }

    /// The next number (kept, so a display started again never gives one
    /// twice).
    pub fn next_number(&self) -> u32 {
        self.next
    }

    /// The numbering a display before this one reached.
    pub fn resume(&mut self, next: u32) {
        self.next = self.next.max(next).max(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setting_is_a_number_from_one_to_half_the_room() {
        assert_eq!(read("16"), Ok(16));
        assert_eq!(read(" 3\n"), Ok(3));
        assert_eq!(read("1"), Ok(1));
        assert_eq!(read(&alloc::format!("{PROGRAM_MOST}")), Ok(PROGRAM_MOST));
        assert_eq!(read(&alloc::format!("{}", PROGRAM_MOST + 1)), Err(Refused::OutOfRange));
        assert_eq!(read("0"), Err(Refused::OutOfRange));
        assert_eq!(read(""), Err(Refused::NotNumber));
        assert_eq!(read("-1"), Err(Refused::NotNumber));
        assert_eq!(read("1e3"), Err(Refused::NotNumber));
        assert_eq!(read("4000"), Err(Refused::NotNumber), "more than three digits");
        assert_eq!(read("8 windows"), Err(Refused::NotNumber));
        assert_eq!(changed("desktop.window-limit=3"), Some(Ok(3)));
        assert_eq!(changed("desktop.window-limits=3"), None, "another setting");
        assert_eq!(changed("desktop.window-limit=x"), Some(Err(Refused::NotNumber)));
        assert!(PROGRAM_DEFAULT <= PROGRAM_MOST);
    }

    #[test]
    fn a_sessions_limit_is_four_programs_but_never_most_of_the_room() {
        assert_eq!(session_cap(1), 4);
        assert_eq!(session_cap(PROGRAM_DEFAULT), 64);
        assert_eq!(session_cap(PROGRAM_MOST), WINDOWS_MAX * 3 / 4);
        assert!(session_cap(PROGRAM_MOST) < WINDOWS_MAX);
    }

    #[test]
    fn only_the_gesture_or_a_permission_covers_the_screen() {
        assert!(may_cover(Asked::Gesture, false));
        assert!(may_cover(Asked::Gesture, true));
        assert!(may_cover(Asked::Program, true));
        assert!(!may_cover(Asked::Program, false));
    }

    #[test]
    fn a_doors_windows_are_counted_up_to_its_limit_and_go_when_closed() {
        let mut programs: Programs<u64> = Programs::default();
        let a = programs.add(100, 0).unwrap();
        let b = programs.add(101, crate::protocol::PERMIT_FULLSCREEN).unwrap();
        assert_ne!(a, b);
        for window in 1..=3 {
            assert_eq!(programs.may_open(a, 3), Ok(()));
            programs.opened(a, window);
        }
        assert_eq!(programs.may_open(a, 3), Err(3), "the fourth refused");
        assert_eq!(programs.may_open(b, 3), Ok(()), "another program's own count");
        programs.opened(a, 2);
        assert_eq!(programs.count(a), 3, "one window counted once");
        programs.closed(2);
        assert_eq!(programs.may_open(a, 3), Ok(()), "a window closed: room again");
        assert_eq!(programs.of(1), Some(a));
        assert_eq!(programs.of(2), None);
        // Fullscreen by the door's permission, per window.
        programs.opened(b, 9);
        assert!(programs.may_fullscreen(9));
        assert!(!programs.may_fullscreen(1));
        assert!(!programs.may_fullscreen(77), "nobody's window");
        // Opening paths (files-launch-1) by its own permission.
        assert!(!programs.may_ask_open(9), "full screen is not opens");
        let c = programs.add(102, crate::protocol::PERMIT_OPENS).unwrap();
        programs.opened(c, 10);
        assert!(programs.may_ask_open(10) && !programs.may_fullscreen(10));
        assert!(!programs.may_ask_open(1) && !programs.may_ask_open(77));
        // A third party's (publishers-1): marked, per window, no power.
        let d = programs.add(103, crate::protocol::PERMIT_THIRD_PARTY).unwrap();
        programs.opened(d, 11);
        assert!(programs.third_party(11) && !programs.may_fullscreen(11) && !programs.may_ask_open(11));
        assert!(!programs.third_party(10) && !programs.third_party(77));
        // A door gone: forgotten, its windows nobody's.
        assert_eq!(programs.remove(a).map(|door| door.channel), Some(100));
        assert_eq!(programs.of(1), None);
        assert_eq!(programs.count(a), 0);
        assert!(programs.remove(a).is_none());
        // An unknown door counts nothing and refuses nothing it counts.
        programs.opened(55, 4);
        assert_eq!(programs.of(4), None);
    }

    #[test]
    fn doors_are_held_up_to_the_most_and_numbered_once_across_restarts() {
        let mut programs: Programs<u64> = Programs::default();
        let mut ids = Vec::new();
        for n in 0..PROGRAMS_MAX {
            ids.push(programs.add(n as u64, 0).unwrap());
        }
        assert_eq!(programs.add(999, 0), Err(Full::Doors));
        programs.remove(ids[0]);
        let again = programs.add(999, 0).unwrap();
        assert!(!ids.contains(&again), "a number is not given twice");
        // A display started again: the doors back under their numbers,
        // the numbering above them and above what was kept.
        let mut after: Programs<u64> = Programs::default();
        after.resume(programs.next_number());
        assert_eq!(after.restore(again, 5, crate::protocol::PERMIT_FULLSCREEN), Ok(()));
        assert_eq!(after.restore(again, 6, crate::protocol::PERMIT_FULLSCREEN), Err(Full::Taken));
        assert_eq!(after.restore(0, 6, crate::protocol::PERMIT_FULLSCREEN), Err(Full::Taken));
        assert!(after.get(again).is_some_and(|door| door.fullscreen && door.channel == 5));
        let new = after.add(7, 0).unwrap();
        assert!(new > again && new >= programs.next_number());
        let mut late: Programs<u64> = Programs::default();
        late.restore(40, 1, 0).unwrap();
        assert_eq!(late.add(2, 0), Ok(41), "numbered above a door brought back");
    }
}
