//! The lid switch (K17's rest, lid-1): a laptop's lid is an ACPI device
//! (`_HID` PNP0C0D) whose `_LID` is 0 when closed. The firmware tells of
//! a change with a Notify, from a GPE's method or the EC's `_Qxx` - by
//! the SCI - so `power` reads `_LID` after every SCI, and every 2 s.
//!
//! What a close does is a setting (and what the power button does,
//! `power.button`, power-setting-2): `power.lid` in settingsd (K150), which
//! lasts and is watched (lid-setting-1), or `lid ACTION` in the shell, until
//! the next start or the next change of `power.lid`. It is nothing,
//! suspend, hibernate, or switch off. The default is **suspend when the
//! machine can, else nothing** - never switching off, which would lose
//! what is not saved. Only a change acts: a machine started with its lid
//! closed (on a dock, with an outside screen) is left alone.

use alloc::string::String;
use alloc::vec::Vec;

use aml::{Host, Interpreter, Object};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Nothing,
    Suspend,
    Hibernate,
    SwitchOff,
}

impl Action {
    pub const DEFAULT: Action = Action::Suspend;

    pub fn parse(word: &str) -> Option<Action> {
        match word {
            "nothing" => Some(Action::Nothing),
            "suspend" => Some(Action::Suspend),
            "hibernate" => Some(Action::Hibernate),
            "off" => Some(Action::SwitchOff),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Action::Nothing => "nothing",
            Action::Suspend => "suspend",
            Action::Hibernate => "hibernate",
            Action::SwitchOff => "off",
        }
    }
}

/// The setting's name in settingsd.
pub const SETTING: &str = "power.lid";

/// What a press of the power button does (power-setting-2): the same
/// four actions, its default switching off - a press is asked for, unlike
/// a lid closed into a bag, and it is what the button has always done.
pub const BUTTON_SETTING: &str = "power.button";
pub const BUTTON_DEFAULT: Action = Action::SwitchOff;

/// What power watches in settingsd: both settings above, with one watch.
pub const PREFIX: &str = "power.";

/// What a setting's `name=value` line (settingsd's Changed, or `SETTING`
/// and a Get's value joined) says of the lid: None if it is another
/// setting; Some(None) for `power.lid` with a word that is no action -
/// kept as it was, and said, as a typo must not switch the machine off or
/// stop it suspending; Some(Some(action)) otherwise. An empty value is
/// the setting taken away: the default again.
pub fn from_setting(line: &str) -> Option<Option<Action>> {
    read_setting(line, SETTING, Action::DEFAULT)
}

/// The same for the power button's `power.button`.
pub fn button_from_setting(line: &str) -> Option<Option<Action>> {
    read_setting(line, BUTTON_SETTING, BUTTON_DEFAULT)
}

/// One of the action settings' lines read (the lid's, the button's, the
/// battery's `power.critical`, `acpi_battery`).
pub fn read_setting(line: &str, setting: &str, default: Action) -> Option<Option<Action>> {
    let (name, value) = line.split_once('=')?;
    if name != setting {
        return None;
    }
    Some(match value.trim() {
        "" => Some(default),
        word => Action::parse(word),
    })
}

/// Every lid device's path.
pub fn lids(aml: &mut Interpreter, host: &mut dyn Host) -> Vec<String> {
    aml.devices(host).into_iter().filter(|d| d.hid.as_deref() == Some("PNP0C0D")).map(|d| d.path).collect()
}

/// Lid `path`: open (true) or closed; None if `_LID` cannot be read.
pub fn open(aml: &mut Interpreter, path: &str, host: &mut dyn Host) -> Option<bool> {
    match aml.evaluate(&alloc::format!("{path}._LID"), &[], host) {
        Ok(Object::Integer(v)) => Some(v != 0),
        _ => None,
    }
}

/// One lid's state as last read, and what a change calls for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Watch {
    pub open: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Opened,
    /// Closed: do this.
    Closed(Action),
}

impl Watch {
    /// A new reading: a change since the last, if there was a last. The
    /// first reading only sets the state.
    pub fn step(&mut self, now: Option<bool>, action: Action) -> Option<Change> {
        let now = now?;
        let before = self.open.replace(now)?;
        match (before, now) {
            (true, false) => Some(Change::Closed(action)),
            (false, true) => Some(Change::Opened),
            _ => None,
        }
    }
}

/// When power looks for settingsd again after it has gone (init starts
/// it again; power-setting-2): `first` ticks on, then each failed look
/// doubles the gap, up to `most` - and back to `first` once watching.
/// Its arithmetic, kept here to be tested on the host (from
/// lid-setting-2, superseded by power-setting-2 but for this).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retry {
    first: u64,
    most: u64,
    gap: u64,
    /// The next look, or None: watching.
    at: Option<u64>,
}

impl Retry {
    pub const fn new(first: u64, most: u64) -> Retry {
        Retry { first, most, gap: first, at: None }
    }

    /// The gap before the next look, in ticks (said in the log).
    pub fn gap(&self) -> u64 {
        self.gap
    }

    /// The watch's channel went at `now`: look again a gap on.
    pub fn gone(&mut self, now: u64) {
        self.at = Some(now.saturating_add(self.gap));
    }

    /// Whether a look is due at `now`.
    pub fn due(&self, now: u64) -> bool {
        self.at.is_some_and(|at| now >= at)
    }

    /// Whether looks are still to come (settingsd away).
    pub fn waiting(&self) -> bool {
        self.at.is_some()
    }

    /// A look failed at `now`: the gap doubled (up to `most`), the next
    /// look that far on.
    pub fn failed(&mut self, now: u64) {
        self.gap = self.gap.saturating_mul(2).min(self.most);
        self.gone(now);
    }

    /// Watching again: no more looks, and the next loss starts at `first`.
    pub fn back(&mut self) {
        self.at = None;
        self.gap = self.first;
    }

    /// The loop's wait ends by `deadline`, or by the next look if sooner.
    pub fn wake(&self, deadline: u64) -> u64 {
        self.at.map_or(deadline, |at| at.min(deadline))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn settingsd_is_looked_for_again_with_a_doubling_gap_until_it_is_back() {
        use super::Retry;
        let mut retry = Retry::new(200, 6000);
        // Watching: nothing due, the loop's own deadline kept.
        assert!(!retry.waiting() && !retry.due(u64::MAX));
        assert_eq!(retry.wake(777), 777);
        // Gone at 1000: the first look at 1200, and the loop wakes for it.
        retry.gone(1000);
        assert!(retry.waiting() && !retry.due(1199) && retry.due(1200));
        assert_eq!(retry.wake(u64::MAX), 1200);
        assert_eq!(retry.wake(1100), 1100);
        // Each failure doubles the gap: 400, 800, ... up to 6000.
        let mut now = 1200;
        let mut gaps = Vec::new();
        for _ in 0..7 {
            retry.failed(now);
            gaps.push(retry.gap());
            now += retry.gap();
            assert!(retry.due(now) && !retry.due(now - 1));
        }
        assert_eq!(gaps, [400, 800, 1600, 3200, 6000, 6000, 6000]);
        // Back: nothing more due, and the next loss starts at 200 again.
        retry.back();
        assert!(!retry.waiting());
        retry.gone(50_000);
        assert!(retry.due(50_200) && !retry.due(50_199));
        // Near the end of time: no wrap.
        retry.gone(u64::MAX - 1);
        assert!(!retry.due(u64::MAX - 2) && retry.due(u64::MAX));
    }

    extern crate std;
    use super::*;

    struct Nothing;
    impl Host for Nothing {
        fn read(&mut self, space: u8, _: u64, _: u8) -> Result<u64, aml::Error> {
            Err(aml::Error::Host(space))
        }
        fn write(&mut self, space: u8, _: u64, _: u8, _: u64) -> Result<(), aml::Error> {
            Err(aml::Error::Host(space))
        }
    }

    // testdata/README.md: a lid open for its first 3 readings, closed
    // after.
    const CLOSING: &[u8] = include_bytes!("../testdata/ssdt-lid-closing.aml");

    #[test]
    fn the_lid_is_found_and_read_and_its_close_acted_on_once() {
        let mut aml = Interpreter::new();
        aml.load(CLOSING, &mut Nothing).unwrap();
        assert_eq!(lids(&mut aml, &mut Nothing), ["\\_SB_.LID0"]);
        let mut watch = Watch::default();
        let mut changes = std::vec::Vec::new();
        for _ in 0..6 {
            let now = open(&mut aml, "\\_SB_.LID0", &mut Nothing);
            changes.push(watch.step(now, Action::DEFAULT));
        }
        assert_eq!(changes, [None, None, None, Some(Change::Closed(Action::Suspend)), None, None]);
        assert_eq!(watch.open, Some(false));
    }

    #[test]
    fn closed_at_start_is_left_alone_and_opening_is_seen() {
        let mut w = Watch::default();
        assert_eq!(w.step(Some(false), Action::SwitchOff), None, "started closed: no action");
        assert_eq!(w.step(None, Action::SwitchOff), None, "unreadable: nothing changes");
        assert_eq!(w.open, Some(false));
        assert_eq!(w.step(Some(true), Action::SwitchOff), Some(Change::Opened));
        assert_eq!(w.step(Some(false), Action::SwitchOff), Some(Change::Closed(Action::SwitchOff)));
    }

    #[test]
    fn the_settings_and_the_default() {
        for a in [Action::Nothing, Action::Suspend, Action::Hibernate, Action::SwitchOff] {
            assert_eq!(Action::parse(a.word()), Some(a));
        }
        assert_eq!(Action::parse("sleep"), None);
        assert_ne!(Action::DEFAULT, Action::SwitchOff, "never switch off by default: unsaved work");
    }

    #[test]
    fn the_setting_in_settingsd() {
        assert_eq!(from_setting("power.lid=hibernate"), Some(Some(Action::Hibernate)));
        assert_eq!(from_setting("power.lid=off\n"), Some(Some(Action::SwitchOff)));
        assert_eq!(from_setting("power.lid="), Some(Some(Action::DEFAULT)), "taken away: the default");
        assert_eq!(from_setting("power.lid=sleep"), Some(None), "no such action: kept as it was");
        assert_eq!(from_setting("power.lidx=off"), None, "another setting");
        assert_eq!(from_setting("power.button=off"), None);
        assert_eq!(from_setting("power.lid"), None, "not name=value");
    }

    #[test]
    fn the_buttons_setting() {
        assert_eq!(button_from_setting("power.button=suspend"), Some(Some(Action::Suspend)));
        assert_eq!(button_from_setting("power.button="), Some(Some(Action::SwitchOff)), "taken away: off, as always");
        assert_eq!(button_from_setting("power.button=reboot"), Some(None));
        assert_eq!(button_from_setting("power.lid=off"), None);
        assert_eq!(from_setting("power.button=off"), None);
        assert!(SETTING.starts_with(PREFIX) && BUTTON_SETTING.starts_with(PREFIX), "one watch covers both");
    }
}
