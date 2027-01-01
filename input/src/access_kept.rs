//! Sticky keys, slow keys, bounce keys and mouse keys as the machine's
//! settings keep them (K127, k127-settings-1): one setting,
//! `desktop.access`, written by the display whenever the user turns one
//! of them on or off (the shell's `display sticky|slowkeys|bouncekeys|
//! mousekeys`, the settings window, or the keyboard's own shortcuts), and
//! read back when the display starts - so that someone who needs them
//! does not have to turn them on again after every boot.
//!
//! Before this they were off at every start (access-keys-1, entry 1077;
//! bounce-mouse-keys-1, entry 1079): a person who cannot press two keys
//! at once had to type `display sticky on` - Ctrl+Alt+T first - to get
//! back the one thing that let them type.
//!
//! **One setting, not four.** The display watches each kept setting with
//! a watch and a read, two waits in its one wait list (`FIXED`); one
//! name for the four costs two waits instead of eight, and the four are
//! always written together, so they can never be read half-changed.
//!
//! **The value:** `off` (none on), or the ones on, in this order, joined
//! by commas: `sticky`, `slow-MS`, `bounce-MS`, `mousekeys`,
//! `mousespeed-N` - for example `sticky,slow-300`. N is mouse keys' speed
//! (m8-small-1), a level of `mousekeys::SPEEDS` (0 to 4), written only
//! when it is not the default (2, X's acceleration) - kept with mouse keys
//! off too, for when it is turned on. MS is milliseconds, 10 to 2550: the range the
//! shell's `display slowkeys MS` takes, and what one byte of ticks (the
//! display's message, `abi::display::SLOW_KEYS`) can carry at 100 ticks a
//! second. Milliseconds, not ticks, so that the file means the same to a
//! person reading it and to a machine with another tick.
//!
//! **Read untrusted:** the file is anyone's who may change settings, or a
//! disk's after a crash. A value that does not read exactly is refused
//! whole - no half of it applied - and the display keeps what it has (as
//! for the theme: no choice here is the safe one for everyone; sticky
//! keys on would surprise a typist as much as off strands someone who
//! needs it).

use alloc::string::String;

/// The setting's name in settingsd.
pub const SETTING: &str = "desktop.access";

/// The shortest and longest delay kept, in milliseconds.
pub const MS_MIN: u16 = 10;
pub const MS_MAX: u16 = 2550;

/// Mouse keys' highest speed level kept.
pub const SPEED_MAX: u8 = crate::mousekeys::SPEEDS.len() as u8 - 1;

/// Each speed level in words, for the settings window and the screen
/// reader.
/// Marked for translation (K307): the settings window shows them through `intl::tr`.
pub const SPEED_WORDS: [&str; crate::mousekeys::SPEEDS.len()] = [intl::tr_noop!("slowest"), intl::tr_noop!("slow"), intl::tr_noop!("normal"), intl::tr_noop!("fast"), intl::tr_noop!("fastest")];

/// What is kept: which of the four are on, and the two delays.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Kept {
    pub sticky: bool,
    /// Slow keys' delay in milliseconds, None off.
    pub slow_ms: Option<u16>,
    /// Bounce keys' delay in milliseconds, None off.
    pub bounce_ms: Option<u16>,
    pub mouse_keys: bool,
    /// Mouse keys' speed (m8-small-1), a level of `mousekeys::SPEEDS`;
    /// None the default (`mousekeys::SPEED_DEFAULT`).
    pub mouse_speed: Option<u8>,
}

/// Why a kept value was refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refused {
    /// Nothing, or an empty item (`sticky,,slow-300`).
    Empty,
    /// A word that is none of the four (or `off` beside another).
    Unknown,
    /// The same one twice, or out of order.
    Order,
    /// A delay that is not a number of milliseconds from 10 to 2550, or
    /// a speed that is not one of the levels (the default never written).
    Delay,
}

impl Kept {
    /// The value written: `off`, or the ones on.
    pub fn value(&self) -> String {
        let mut out = String::new();
        let mut add = |item: &str| {
            if !out.is_empty() {
                out.push(',');
            }
            out.push_str(item);
        };
        if self.sticky {
            add("sticky");
        }
        if let Some(ms) = self.slow_ms {
            add(&alloc::format!("slow-{}", ms.clamp(MS_MIN, MS_MAX)));
        }
        if let Some(ms) = self.bounce_ms {
            add(&alloc::format!("bounce-{}", ms.clamp(MS_MIN, MS_MAX)));
        }
        if self.mouse_keys {
            add("mousekeys");
        }
        if let Some(level) = self.mouse_speed.filter(|&level| level != crate::mousekeys::SPEED_DEFAULT) {
            add(&alloc::format!("mousespeed-{}", level.min(SPEED_MAX)));
        }
        if out.is_empty() {
            out.push_str("off");
        }
        out
    }

    /// From the display's state: slow and bounce keys' delays in ticks
    /// (`Access::slow`, `Access::bounce`), at `ticks_per_second`.
    pub fn from_state(sticky: bool, slow_ticks: Option<u64>, bounce_ticks: Option<u64>, mouse_keys: bool, ticks_per_second: u64) -> Kept {
        let ms = |ticks: u64| (ticks.saturating_mul(1000) / ticks_per_second.max(1)).clamp(u64::from(MS_MIN), u64::from(MS_MAX)) as u16;
        Kept { sticky, slow_ms: slow_ticks.filter(|&t| t > 0).map(ms), bounce_ms: bounce_ticks.filter(|&t| t > 0).map(ms), mouse_keys, mouse_speed: None }
    }

    /// With mouse keys' speed `level` (`MouseKeys::speed`): None for
    /// the default, as `read` gives it.
    pub fn with_mouse_speed(self, level: u8) -> Kept {
        Kept { mouse_speed: (level != crate::mousekeys::SPEED_DEFAULT).then_some(level.min(SPEED_MAX)), ..self }
    }

    /// Mouse keys' speed as a level to set: the default for None.
    pub fn mouse_speed_level(&self) -> u8 {
        self.mouse_speed.unwrap_or(crate::mousekeys::SPEED_DEFAULT)
    }

    /// A delay in milliseconds as the display's ticks, at
    /// `ticks_per_second`: at least one tick, at most 255 (one byte of
    /// `abi::display::SLOW_KEYS`/`BOUNCE_KEYS`). 0 for None (off).
    pub fn ticks(ms: Option<u16>, ticks_per_second: u64) -> u8 {
        match ms {
            None => 0,
            Some(ms) => (u64::from(ms) * ticks_per_second / 1000).clamp(1, 255) as u8,
        }
    }

    /// In words, for the settings window and the log: "sticky keys on,
    /// slow keys 300 ms" - or "all off".
    pub fn describe(&self) -> String {
        let mut out = String::new();
        let mut add = |item: String| {
            if !out.is_empty() {
                out.push_str(", ");
            }
            out.push_str(&item);
        };
        if self.sticky {
            add(String::from("sticky keys on"));
        }
        if let Some(ms) = self.slow_ms {
            add(alloc::format!("slow keys {ms} ms"));
        }
        if let Some(ms) = self.bounce_ms {
            add(alloc::format!("bounce keys {ms} ms"));
        }
        if self.mouse_keys {
            add(String::from("mouse keys on"));
        }
        if let Some(level) = self.mouse_speed.filter(|&level| level != crate::mousekeys::SPEED_DEFAULT) {
            add(alloc::format!("mouse keys speed {}", SPEED_WORDS[usize::from(level.min(SPEED_MAX))]));
        }
        if out.is_empty() {
            out.push_str("all off");
        }
        out
    }
}

/// A delay item's milliseconds: digits only, no sign or leading zero,
/// MS_MIN to MS_MAX.
fn delay(digits: &str) -> Result<u16, Refused> {
    let ok = !digits.is_empty() && digits.len() <= 4 && digits.bytes().all(|b| b.is_ascii_digit()) && !digits.starts_with('0');
    let ms = if ok { digits.parse::<u16>().map_err(|_| Refused::Delay)? } else { return Err(Refused::Delay) };
    if (MS_MIN..=MS_MAX).contains(&ms) {
        Ok(ms)
    } else {
        Err(Refused::Delay)
    }
}

/// The kept value, read untrusted: exactly `off`, or the items in their
/// order, each once; spaces round the whole allowed (a file edited by
/// hand), none inside. Refused whole otherwise.
pub fn read(value: &str) -> Result<Kept, Refused> {
    let value = value.trim_matches(|c: char| c == ' ' || c == '\t' || c == '\r' || c == '\n');
    if value.is_empty() {
        return Err(Refused::Empty);
    }
    if value == "off" {
        return Ok(Kept::default());
    }
    let mut kept = Kept::default();
    // Each item's place in the order; the next must come later. A value
    // refused is refused whole: what was set here before is dropped.
    let mut last = 0;
    for item in value.split(',') {
        let place = if item.is_empty() {
            return Err(Refused::Empty);
        } else if item == "sticky" {
            kept.sticky = true;
            1
        } else if let Some(digits) = item.strip_prefix("slow-") {
            kept.slow_ms = Some(delay(digits)?);
            2
        } else if let Some(digits) = item.strip_prefix("bounce-") {
            kept.bounce_ms = Some(delay(digits)?);
            3
        } else if item == "mousekeys" {
            kept.mouse_keys = true;
            4
        } else if let Some(digit) = item.strip_prefix("mousespeed-") {
            // One digit, a level of SPEEDS; the default is never written,
            // so is not read either (one value for each state).
            match digit.as_bytes() {
                [d @ b'0'..=b'9'] if d - b'0' <= SPEED_MAX && d - b'0' != crate::mousekeys::SPEED_DEFAULT => kept.mouse_speed = Some(d - b'0'),
                _ => return Err(Refused::Delay),
            }
            5
        } else {
            return Err(Refused::Unknown);
        };
        if place <= last {
            return Err(Refused::Order);
        }
        last = place;
    }
    Ok(kept)
}

/// A watched change's text, `name=value` (`abi::settings::CHANGED`): the
/// value read, if it is this setting's - None for another (a watch is
/// by prefix: `desktop.access-x` is not this one).
pub fn changed(text: &str) -> Option<Result<Kept, Refused>> {
    let (name, value) = text.split_once('=')?;
    (name == SETTING).then(|| read(value))
}

/// The display's own writes not yet told back by the watch
/// (k127-settings-1). settingsd tells every watcher of every change, the
/// display's own included, in the order they were made. Applying the
/// display's own change again is harmless when it is the latest - but
/// two quick changes (sticky keys on, then mouse keys on) are told back
/// one after the other, and the first, applied when it comes, would turn
/// mouse keys off again for a moment, letting go a button it held. So a
/// change told back that is the oldest of the display's own still on its
/// way is taken as that echo and not applied; any other is someone
/// else's (the shell's `setting`, an administrator) and is applied, and
/// the display's writes before it are forgotten - settingsd may have
/// refused one, which is then never told back.
#[derive(Default)]
pub struct Echoes {
    written: alloc::vec::Vec<String>,
}

/// The display's writes remembered at most: past this, the oldest is
/// forgotten (and its echo, when it comes, applied - the state it says
/// is then put right by the later echoes).
pub const ECHOES_MAX: usize = 8;

impl Echoes {
    pub fn new() -> Echoes {
        Echoes::default()
    }

    /// The display wrote `value`.
    pub fn wrote(&mut self, value: String) {
        if self.written.len() == ECHOES_MAX {
            self.written.remove(0);
        }
        self.written.push(value);
    }

    /// A change told back with `value`: true if it is the display's own
    /// oldest write coming back (not to be applied), false if it is to
    /// be applied (and then the display's earlier writes are forgotten).
    pub fn echo(&mut self, value: &str) -> bool {
        if self.written.first().is_some_and(|first| first == value) {
            self.written.remove(0);
            return true;
        }
        self.written.clear();
        false
    }

    /// The display's writes still on their way.
    pub fn waiting(&self) -> usize {
        self.written.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TPS: u64 = 100;

    #[test]
    fn every_state_is_written_and_read_back_the_same() {
        let delays = [None, Some(MS_MIN), Some(300), Some(MS_MAX)];
        for sticky in [false, true] {
            for mouse_keys in [false, true] {
                for slow_ms in delays {
                    for bounce_ms in delays {
                        for mouse_speed in [None, Some(0), Some(1), Some(3), Some(SPEED_MAX)] {
                            let kept = Kept { sticky, slow_ms, bounce_ms, mouse_keys, mouse_speed };
                            let value = kept.value();
                            assert_eq!(read(&value), Ok(kept), "{value}");
                            assert_eq!(changed(&alloc::format!("{SETTING}={value}")), Some(Ok(kept)));
                            assert!(value.len() <= abi::settings::VALUE_MAX && !value.chars().any(char::is_control), "settingsd takes {value:?}");
                        }
                    }
                }
            }
        }
        assert_eq!(Kept::default().value(), "off");
        assert_eq!(Kept { sticky: true, slow_ms: Some(300), bounce_ms: None, mouse_keys: true, mouse_speed: None }.value(), "sticky,slow-300,mousekeys");
        assert_eq!(Kept { mouse_keys: true, mouse_speed: Some(4), ..Kept::default() }.value(), "mousekeys,mousespeed-4");
        assert_eq!(Kept { mouse_speed: Some(0), ..Kept::default() }.value(), "mousespeed-0", "kept with mouse keys off");
        assert_eq!(Kept { mouse_speed: Some(crate::mousekeys::SPEED_DEFAULT), ..Kept::default() }.value(), "off", "the default not written");
        assert_eq!(Kept::default().with_mouse_speed(2), Kept::default());
        assert_eq!(Kept::default().with_mouse_speed(3).mouse_speed_level(), 3);
        assert_eq!(Kept::default().mouse_speed_level(), crate::mousekeys::SPEED_DEFAULT);
        assert_eq!(read(" sticky,bounce-300 \r\n"), Ok(Kept { sticky: true, bounce_ms: Some(300), ..Kept::default() }), "a hand-edited line");
    }

    #[test]
    fn a_kept_value_that_does_not_read_exactly_is_refused_whole() {
        for (bad, why) in [
            ("", Refused::Empty),
            ("   ", Refused::Empty),
            ("sticky,", Refused::Empty),
            (",sticky", Refused::Empty),
            ("sticky,,mousekeys", Refused::Empty),
            ("on", Refused::Unknown),
            ("Sticky", Refused::Unknown),
            ("sticky ,mousekeys", Refused::Unknown),
            ("sticky, mousekeys", Refused::Unknown),
            ("off,sticky", Refused::Unknown),
            ("sticky,off", Refused::Unknown),
            ("slow", Refused::Unknown),
            ("slow300", Refused::Unknown),
            ("mousekeys,sticky", Refused::Order),
            ("mousespeed-3,mousekeys", Refused::Order),
            ("mousespeed-1,mousespeed-1", Refused::Order),
            ("mousespeed-2", Refused::Delay),
            ("mousespeed-5", Refused::Delay),
            ("mousespeed-", Refused::Delay),
            ("mousespeed-03", Refused::Delay),
            ("mousespeed--1", Refused::Delay),
            ("mousespeed-x", Refused::Delay),
            ("sticky,sticky", Refused::Order),
            ("slow-300,slow-400", Refused::Order),
            ("bounce-300,slow-300", Refused::Order),
            ("slow-", Refused::Delay),
            ("slow-9", Refused::Delay),
            ("slow-2551", Refused::Delay),
            ("slow-0", Refused::Delay),
            ("slow-0300", Refused::Delay),
            ("slow-+300", Refused::Delay),
            ("slow--300", Refused::Delay),
            ("slow-65536", Refused::Delay),
            ("slow-300ms", Refused::Delay),
            ("bounce-99999999999999999999", Refused::Delay),
            ("slow-\u{0663}00", Refused::Delay),
        ] {
            assert_eq!(read(bad), Err(why), "{bad:?}");
        }
        // Refused whole: the good part before the bad is not taken.
        assert!(read("sticky,slow-1").is_err());
        // A watched change: only this name, exactly.
        assert_eq!(changed("desktop.access=off"), Some(Ok(Kept::default())));
        assert_eq!(changed("desktop.access=maybe"), Some(Err(Refused::Unknown)));
        assert_eq!(changed("desktop.access-x=sticky"), None);
        assert_eq!(changed("desktop.accessx=sticky"), None);
        assert_eq!(changed("desktop.access"), None, "no value at all");
        assert_eq!(changed("desktop.access=sticky=on"), Some(Err(Refused::Unknown)), "only the first '=' splits");
        assert!(servicefile_name_ok(SETTING));
    }

    /// settingsd's rule for a name (servicefile::settings::valid_name),
    /// written out: this crate does not depend on servicefile.
    fn servicefile_name_ok(name: &str) -> bool {
        !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    }

    #[test]
    fn delays_go_between_ticks_and_milliseconds() {
        // The display's defaults: 30 ticks is 300 ms, and back.
        let kept = Kept::from_state(true, Some(crate::access::SLOW_DEFAULT), Some(crate::access::BOUNCE_DEFAULT), false, TPS);
        assert_eq!(kept, Kept { sticky: true, slow_ms: Some(300), bounce_ms: Some(300), mouse_keys: false, mouse_speed: None });
        assert_eq!(Kept::ticks(kept.slow_ms, TPS), 30);
        // Off is None either way; 0 ticks is off too.
        assert_eq!(Kept::from_state(false, None, Some(0), true, TPS), Kept { mouse_keys: true, ..Kept::default() });
        assert_eq!(Kept::ticks(None, TPS), 0);
        // The ends: one byte of ticks, never 0 for on.
        assert_eq!(Kept::ticks(Some(MS_MAX), TPS), 255);
        assert_eq!(Kept::ticks(Some(MS_MIN), TPS), 1);
        assert_eq!(Kept::ticks(Some(MS_MIN), 10), 1, "a slower tick still says on");
        assert_eq!(Kept::ticks(Some(MS_MAX), 1000), 255, "a faster tick is held to a byte");
        // Every byte of ticks the shell can send comes back the same.
        for ticks in 1..=255u64 {
            let kept = Kept::from_state(false, Some(ticks), None, false, TPS);
            assert_eq!(u64::from(Kept::ticks(kept.slow_ms, TPS)), ticks, "{ticks} ticks");
            assert_eq!(read(&kept.value()), Ok(kept));
        }
    }

    /// Two quick changes: their echoes are not applied, so mouse keys
    /// is never turned off for a moment by the first one's.
    #[test]
    fn the_displays_own_writes_told_back_are_not_applied_again() {
        let mut echoes = Echoes::new();
        echoes.wrote(String::from("sticky"));
        echoes.wrote(String::from("sticky,mousekeys"));
        assert!(echoes.echo("sticky"), "the first's echo");
        assert!(echoes.echo("sticky,mousekeys"), "the second's");
        assert_eq!(echoes.waiting(), 0);
        // Someone else's change is applied.
        assert!(!echoes.echo("off"));
        // A write settingsd refused never comes back: the next change,
        // someone else's, is applied, and the refused one forgotten.
        echoes.wrote(String::from("sticky"));
        assert!(!echoes.echo("mousekeys"));
        assert_eq!(echoes.waiting(), 0);
        assert!(!echoes.echo("sticky"), "the forgotten write is not taken for an echo later");
        // Out of order (another's change between): applied.
        echoes.wrote(String::from("sticky"));
        echoes.wrote(String::from("off"));
        assert!(!echoes.echo("off"), "not the oldest: applied");
        assert_eq!(echoes.waiting(), 0);
        // At most ECHOES_MAX remembered: the oldest forgotten.
        for n in 0..=ECHOES_MAX {
            echoes.wrote(alloc::format!("slow-{}", 100 + n));
        }
        assert_eq!(echoes.waiting(), ECHOES_MAX);
        assert!(echoes.echo("slow-101"), "slow-100 was forgotten");
    }

    #[test]
    fn said_in_words() {
        assert_eq!(Kept::default().describe(), "all off");
        assert_eq!(Kept { sticky: true, slow_ms: Some(300), bounce_ms: Some(500), mouse_keys: true, mouse_speed: None }.describe(), "sticky keys on, slow keys 300 ms, bounce keys 500 ms, mouse keys on");
        assert_eq!(Kept { mouse_speed: Some(4), ..Kept::default() }.describe(), "mouse keys speed fastest");
    }
}
