//! The screen off when idle (K244): after so long without a key or the
//! pointer, the display blanks the screen; the first key or movement
//! after wakes it, and is not passed on - a key pressed to see the
//! screen must not also type, or click, into what is under it.
//!
//! The display (`user/src/bin/display.rs`) owns the screen and asks
//! this what to do: `key`, `pointer` for each input, `due` for when to
//! look next, `check` when that time comes. Time is in ticks (100 a
//! second, abi::TICKS_PER_SECOND), given by the caller, so that this is
//! tested on the host without a clock.

/// The default: 10 minutes. A screen left on shows the same picture for
/// hours (an OLED or plasma one keeps it) and draws power for nothing;
/// 10 minutes is what most systems use while on mains power, long
/// enough not to blank while someone reads.
pub const DEFAULT_MINUTES: u8 = 10;
/// The longest that may be asked for: 4 hours (the setting is a byte of
/// minutes).
pub const MOST_MINUTES: u8 = 240;

/// What a key or the pointer does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Input {
    /// The screen was on: passed on, as ever.
    Pass,
    /// The screen was off: it is woken - drawn again - and this input
    /// goes no further.
    Wake,
    /// Part of the key that woke it (its repeats, its release): no
    /// further either.
    Swallow,
}

#[derive(Debug)]
pub struct Blanker {
    /// Ticks without input before blanking; None: never.
    after: Option<u64>,
    /// When the last input came.
    last: u64,
    blank: bool,
    /// The key that woke the screen, while it is held.
    waking_key: Option<u16>,
}

/// Minutes (0: never) as ticks.
pub fn ticks(minutes: u8, ticks_per_second: u64) -> Option<u64> {
    (minutes > 0).then(|| u64::from(minutes.min(MOST_MINUTES)) * 60 * ticks_per_second)
}

impl Blanker {
    pub fn new(after: Option<u64>, now: u64) -> Blanker {
        Blanker { after, last: now, blank: false, waking_key: None }
    }

    /// A new time (None: never), counted from now.
    pub fn set(&mut self, after: Option<u64>, now: u64) {
        self.after = after;
        self.last = now;
    }

    pub fn after(&self) -> Option<u64> {
        self.after
    }

    pub fn blank(&self) -> bool {
        self.blank
    }

    /// A key went down (or repeated) or up.
    pub fn key(&mut self, code: u16, down: bool, now: u64) -> Input {
        self.last = now;
        if self.waking_key == Some(code) {
            if !down {
                self.waking_key = None;
            }
            return Input::Swallow;
        }
        if self.blank {
            self.blank = false;
            // Its release, and any repeat while it is held, are its too.
            // A release that wakes the screen (a key held down since
            // before it blanked) has nothing after it.
            self.waking_key = down.then_some(code);
            return Input::Wake;
        }
        Input::Pass
    }

    /// The pointer moved or a button changed.
    pub fn pointer(&mut self, now: u64) -> Input {
        self.last = now;
        if self.blank {
            self.blank = false;
            return Input::Wake;
        }
        Input::Pass
    }

    /// When the screen is to blank, if it is on and a time is set.
    pub fn due(&self) -> Option<u64> {
        if self.blank {
            return None;
        }
        self.after.map(|after| self.last.saturating_add(after))
    }

    /// True if the screen is to blank now (once: it then is blank).
    pub fn check(&mut self, now: u64) -> bool {
        if self.due().is_some_and(|due| now >= due) {
            self.blank = true;
            return true;
        }
        false
    }
}

/// The time kept in the machine's settings (settingsd, K150): minutes
/// as decimal digits, 0 never. The display reads it at its start and
/// watches it, and writes it when a window (`display blank N`, `profile`)
/// sets the time - so it lasts across a restart of the display and a
/// boot, as reduce motion does.
pub const SETTING: &str = "desktop.screen-off";

/// Why a kept value was refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refused {
    /// Not decimal digits only (the file is anyone's who may change
    /// settings: read untrusted).
    NotMinutes,
    /// Over MOST_MINUTES.
    TooLong,
    /// A word after the minutes that is not `lock` (lock-blank-1).
    NotLock,
}

/// What the setting says (lock-blank-1): the minutes, and whether the
/// screen locks as it goes off - "10", or "10 lock". Locking needs the
/// lock's passphrase chosen already (Ctrl+Alt+L, K125): going off never
/// asks for one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Off {
    pub minutes: u8,
    pub lock: bool,
}

impl Off {
    /// The value kept for it: "10" or "10 lock".
    pub fn value(&self) -> alloc::string::String {
        if self.lock { alloc::format!("{} lock", self.minutes) } else { alloc::format!("{}", self.minutes) }
    }
}

/// A kept value: the minutes, then `lock` or nothing, a space between.
pub fn read(value: &str) -> Result<Off, Refused> {
    let value = value.trim_matches(|c: char| c == ' ' || c == '\t' || c == '\r' || c == '\n');
    let (minutes, rest) = match value.split_once(' ') {
        Some((minutes, rest)) => (minutes, Some(rest.trim_start_matches(' '))),
        None => (value, None),
    };
    let minutes = read_minutes(minutes)?;
    match rest {
        None => Ok(Off { minutes, lock: false }),
        Some("lock") => Ok(Off { minutes, lock: true }),
        Some(_) => Err(Refused::NotLock),
    }
}

/// A watched change's `name=value`, read as `read` does - None for
/// another setting.
pub fn changed(text: &str) -> Option<Result<Off, Refused>> {
    let (name, value) = text.split_once('=')?;
    (name == SETTING).then(|| read(value))
}

/// A kept value: its minutes. Spaces and a line's end around it are
/// allowed (a hand-edited file); nothing else is.
pub fn read_minutes(value: &str) -> Result<u8, Refused> {
    let value = value.trim_matches(|c: char| c == ' ' || c == '\t' || c == '\r' || c == '\n');
    if value.is_empty() || value.len() > 3 || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Refused::NotMinutes);
    }
    let minutes: u16 = value.parse().map_err(|_| Refused::NotMinutes)?;
    u8::try_from(minutes).ok().filter(|m| *m <= MOST_MINUTES).ok_or(Refused::TooLong)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setting_says_the_minutes_and_whether_to_lock() {
        assert_eq!(read("10"), Ok(Off { minutes: 10, lock: false }));
        assert_eq!(read(" 5 lock\n"), Ok(Off { minutes: 5, lock: true }));
        assert_eq!(read("5  lock"), Ok(Off { minutes: 5, lock: true }), "spaces between allowed");
        assert_eq!(read("0 lock"), Ok(Off { minutes: 0, lock: true }), "never off: never locked by it either");
        assert_eq!(read("5 Lock"), Err(Refused::NotLock));
        assert_eq!(read("5 lock now"), Err(Refused::NotLock));
        assert_eq!(read("lock"), Err(Refused::NotMinutes));
        assert_eq!(read("300 lock"), Err(Refused::TooLong));
        assert_eq!(changed("desktop.screen-off=3 lock"), Some(Ok(Off { minutes: 3, lock: true })));
        assert_eq!(changed("desktop.theme=dark"), None);
        for off in [Off { minutes: 7, lock: true }, Off { minutes: 240, lock: false }] {
            assert_eq!(read(&off.value()), Ok(off), "kept as it is read");
        }
    }

    const MINUTE: u64 = 6000;

    #[test]
    fn minutes_are_ticks_and_zero_is_never() {
        assert_eq!(ticks(10, 100), Some(10 * MINUTE));
        assert_eq!(ticks(0, 100), None);
        assert_eq!(ticks(255, 100), Some(240 * MINUTE), "the most is 4 hours");
    }

    #[test]
    fn it_blanks_after_the_time_without_input_and_not_before() {
        let mut b = Blanker::new(Some(10 * MINUTE), 0);
        assert_eq!(b.due(), Some(10 * MINUTE));
        assert!(!b.check(10 * MINUTE - 1));
        // Input moves the time on.
        assert_eq!(b.key(30, true, 5 * MINUTE), Input::Pass);
        assert_eq!(b.key(30, false, 5 * MINUTE), Input::Pass);
        assert!(!b.check(10 * MINUTE));
        assert_eq!(b.pointer(8 * MINUTE), Input::Pass);
        assert!(!b.check(17 * MINUTE));
        assert!(b.check(18 * MINUTE));
        assert!(b.blank());
        assert!(!b.check(19 * MINUTE), "said once");
        assert_eq!(b.due(), None, "nothing more is due while it is off");
    }

    #[test]
    fn the_key_that_wakes_it_goes_no_further_its_repeats_and_release_neither() {
        let mut b = Blanker::new(Some(MINUTE), 0);
        assert!(b.check(MINUTE));
        assert_eq!(b.key(30, true, 2 * MINUTE), Input::Wake);
        assert!(!b.blank());
        assert_eq!(b.key(30, true, 2 * MINUTE + 50), Input::Swallow, "a repeat");
        // Another key while it is held is the user's: passed.
        assert_eq!(b.key(31, true, 2 * MINUTE + 60), Input::Pass);
        assert_eq!(b.key(30, false, 2 * MINUTE + 70), Input::Swallow, "its release");
        assert_eq!(b.key(30, true, 2 * MINUTE + 80), Input::Pass, "pressed again: the user's");
        assert_eq!(b.due(), Some(3 * MINUTE + 80), "counted from the last input");
    }

    #[test]
    fn a_release_or_the_pointer_wakes_it_too() {
        let mut b = Blanker::new(Some(MINUTE), 0);
        assert!(b.check(MINUTE));
        // A key held since before it blanked, let go: woken, and no key
        // is left to swallow.
        assert_eq!(b.key(42, false, MINUTE + 1), Input::Wake);
        assert_eq!(b.key(42, true, MINUTE + 2), Input::Pass);
        assert!(b.check(3 * MINUTE));
        assert_eq!(b.pointer(3 * MINUTE + 1), Input::Wake);
        assert_eq!(b.pointer(3 * MINUTE + 2), Input::Pass);
    }

    #[test]
    fn never_means_never_and_a_new_time_counts_from_now() {
        let mut b = Blanker::new(None, 0);
        assert_eq!(b.due(), None);
        assert!(!b.check(u64::MAX));
        b.set(Some(MINUTE), 1000);
        assert_eq!(b.due(), Some(1000 + MINUTE));
        assert!(b.check(1000 + MINUTE));
    }

    #[test]
    fn the_kept_time_is_read_untrusted() {
        assert_eq!(read_minutes("10"), Ok(10));
        assert_eq!(read_minutes("0"), Ok(0), "never");
        assert_eq!(read_minutes(" 240\r\n"), Ok(240), "a hand-edited line, the longest");
        assert_eq!(read_minutes("241"), Err(Refused::TooLong));
        assert_eq!(read_minutes("999"), Err(Refused::TooLong));
        for bad in ["", " ", "-1", "+5", "1.5", "5m", "ten", "0x10", "1000", "00010", "\u{1b}[2J5", "5\0", "\u{feff}5", "1 0"] {
            assert_eq!(read_minutes(bad), Err(Refused::NotMinutes), "{bad:?}");
        }
        assert_eq!(changed("desktop.screen-off=3"), Some(Ok(Off { minutes: 3, lock: false })));
        assert_eq!(changed("desktop.screen-off-x=3"), None, "another setting under the prefix");
        assert_eq!(changed("desktop.reduce-motion=on"), None);
        assert!(!SETTING.is_empty() && SETTING.len() <= 64 && SETTING.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')), "settingsd's rule for a name");
    }
}
