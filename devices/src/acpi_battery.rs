//! ACPI batteries and the AC adapter (K17, K246's battery: battery-1) -
//! host-tested; the `power` service runs it with the AML interpreter.
//!
//! - A battery is a device whose `_HID` is PNP0C0A. `_STA` bit 4 says
//!   one is in its bay. `_BIX` (ACPI 4.0+) or `_BIF` says what it is:
//!   its design and last full capacity, in mWh (power unit 0) or mAh
//!   (1, turned into mWh with the design voltage). `_BST` says how it
//!   is now: charging or discharging (bits 1, 0; bit 2 critical), the
//!   rate, the remaining capacity, the voltage.
//! - The AC adapter is ACPI0003; `_PSR` is 1 when it is plugged in.
//!
//! The kernel is told the source (ENERGY_INFO's SOURCE_MAINS /
//! SOURCE_BATTERY) and, under `profile auto`, holds the saver on
//! battery.

use alloc::string::String;
use alloc::vec::Vec;

use aml::{Host, Interpreter, Object};

use crate::acpi_lid::Action;

/// `_BST`'s state bits.
pub const DISCHARGING: u64 = 1 << 0;
pub const CHARGING: u64 = 1 << 1;
pub const CRITICAL: u64 = 1 << 2;
/// ACPI's "not known" for a capacity, rate or voltage.
pub const UNKNOWN: u64 = 0xFFFF_FFFF;

/// One battery, as read.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Battery {
    pub path: String,
    pub present: bool,
    /// mWh; None if the firmware does not know.
    pub design: Option<u64>,
    pub full: Option<u64>,
    pub remaining: Option<u64>,
    /// mW.
    pub rate: Option<u64>,
    /// `_BST`'s state bits.
    pub state: u64,
    pub model: String,
    /// The design voltage (mV) where the battery counts in mAh (`_BIF`'s
    /// power unit 1): what turns mWh back into its own units, for
    /// `_BTP` (battery-trip-1). None: it counts in mWh.
    pub mah_voltage: Option<u64>,
}

impl Battery {
    /// Percent of the last full charge, if both are known.
    pub fn percent(&self) -> Option<u64> {
        let (r, f) = (self.remaining?, self.full?);
        // u128: a firmware's capacity is any 64-bit number.
        (f > 0).then(|| (u128::from(r) * 100 / u128::from(f)).min(100) as u64)
    }

    pub fn state_text(&self) -> &'static str {
        if !self.present {
            "not in its bay"
        } else if self.state & CHARGING != 0 {
            "charging"
        } else if self.state & DISCHARGING != 0 {
            if self.state & CRITICAL != 0 {
                "discharging, critical"
            } else {
                "discharging"
            }
        } else {
            "full, or neither charging nor discharging"
        }
    }
}

fn hid(aml: &mut Interpreter, device: &str, host: &mut dyn Host) -> Option<String> {
    match aml.evaluate(&alloc::format!("{device}._HID"), &[], host) {
        Ok(Object::Integer(v)) => Some(aml::eisa_id(v)),
        Ok(Object::String(s)) => Some(s),
        _ => None,
    }
}

/// Every device with one of these `_HID`s.
fn devices_with(aml: &mut Interpreter, wanted: &[&str], host: &mut dyn Host) -> Vec<String> {
    let devices: Vec<String> = aml.names().filter(|(_, o)| matches!(o, Object::Device)).map(|(p, _)| p.clone()).collect();
    devices.into_iter().filter(|d| hid(aml, d, host).is_some_and(|h| wanted.contains(&h.as_str()))).collect()
}

pub fn batteries(aml: &mut Interpreter, host: &mut dyn Host) -> Vec<String> {
    devices_with(aml, &["PNP0C0A"], host)
}

pub fn adapters(aml: &mut Interpreter, host: &mut dyn Host) -> Vec<String> {
    devices_with(aml, &["ACPI0003"], host)
}

fn package(aml: &mut Interpreter, path: &str, host: &mut dyn Host) -> Option<Vec<Object>> {
    match aml.evaluate(path, &[], host) {
        Ok(Object::Package(items)) => Some(items),
        _ => None,
    }
}

fn int(items: &[Object], i: usize) -> Option<u64> {
    match items.get(i)? {
        Object::Integer(v) if *v != UNKNOWN && *v != u64::MAX => Some(*v),
        _ => None,
    }
}

fn text(items: &[Object], i: usize) -> String {
    match items.get(i) {
        Some(Object::String(s)) => s.clone(),
        _ => String::new(),
    }
}

/// Battery `path` read: `_STA`, `_BIX` or `_BIF`, `_BST`.
pub fn read(aml: &mut Interpreter, path: &str, host: &mut dyn Host) -> Battery {
    let sta = match aml.evaluate(&alloc::format!("{path}._STA"), &[], host) {
        Ok(Object::Integer(v)) => v,
        _ => 0x1F,
    };
    let mut b = Battery { path: path.into(), present: sta & 0x10 != 0, ..Battery::default() };
    if !b.present {
        return b;
    }
    // _BIX: a revision first, then _BIF's fields from 1 (with a cycle
    // count and more after them). _BIF: unit, design, full, technology,
    // voltage, ..., the model at 9.
    let (unit, design, full, voltage, model) = if let Some(x) = package(aml, &alloc::format!("{path}._BIX"), host) {
        (int(&x, 1), int(&x, 2), int(&x, 3), int(&x, 5), text(&x, 16))
    } else if let Some(f) = package(aml, &alloc::format!("{path}._BIF"), host) {
        (int(&f, 0), int(&f, 1), int(&f, 2), int(&f, 4), text(&f, 9))
    } else {
        (None, None, None, None, String::new())
    };
    // mAh (and mA) into mWh (mW): times the design voltage (mV), / 1000.
    let to_mwh = |v: Option<u64>| match unit {
        Some(1) => Some(v? * voltage? / 1000),
        _ => v,
    };
    if unit == Some(1) {
        b.mah_voltage = voltage.filter(|v| *v > 0);
    }
    b.design = to_mwh(design);
    b.full = to_mwh(full);
    b.model = model;
    if let Some(st) = package(aml, &alloc::format!("{path}._BST"), host) {
        b.state = int(&st, 0).unwrap_or(0);
        b.rate = to_mwh(int(&st, 1));
        b.remaining = to_mwh(int(&st, 2));
    }
    b
}

/// The charge's next step (battery-trip-1, K17): the remaining capacity,
/// in mWh, at which the firmware should notify through `_BTP` - the
/// level where power's reading of the battery next changes (a 5 % step,
/// as `look_at_batteries` says a battery). Discharging: the level of
/// the step it is in, which the firmware tells when the charge falls
/// under it (the critical level, 5 %, is a step too). Charging: the
/// step above. None - `_BTP` cleared (0) - when
/// neither, when the charge is not known, or at the end (empty, full).
pub fn trip(b: &Battery) -> Option<u64> {
    let (remaining, full) = (b.remaining?, b.full?);
    if !b.present {
        return None;
    }
    // None for a last full charge of 0, too.
    let percent = b.percent()?;
    let at = |level: u64| (u128::from(full) * u128::from(level) / 100) as u64;
    if b.state & CHARGING != 0 {
        let level = (percent / STEP + 1) * STEP;
        (level <= 100 && at(level) > remaining).then(|| at(level))
    } else if b.state & DISCHARGING != 0 {
        // The reading moves when the charge falls under this step's
        // level (the percent is rounded down, so what remains is never
        // under it now).
        let level = percent / STEP * STEP;
        (level > 0).then(|| at(level))
    } else {
        None
    }
}

/// The 5 % steps a battery is said in.
pub const STEP: u64 = 5;

/// `mwh` in the battery's own units, as `_BTP` takes it: mAh where it
/// counts in mAh (times 1000, over its design voltage), else itself.
pub fn in_own_units(b: &Battery, mwh: u64) -> u64 {
    match b.mah_voltage {
        Some(v) => u64::try_from(u128::from(mwh) * 1000 / u128::from(v.max(1))).unwrap_or(u64::MAX),
        None => mwh,
    }
}

/// Sets battery `path`'s trip (`_BTP`, ACPI 6.5 10.2.2.8): `level` in
/// its own units, 0 to clear. None where it has no `_BTP` (optional);
/// Some(false) where the method failed.
pub fn set_trip(aml: &mut Interpreter, path: &str, level: u64, host: &mut dyn Host) -> Option<bool> {
    let method = alloc::format!("{path}._BTP");
    aml.get(&method)?;
    Some(aml.evaluate(&method, &[Object::Integer(level)], host).is_ok())
}

/// Whether adapter `path` says mains is there (`_PSR`).
pub fn online(aml: &mut Interpreter, path: &str, host: &mut dyn Host) -> Option<bool> {
    match aml.evaluate(&alloc::format!("{path}._PSR"), &[], host) {
        Ok(Object::Integer(v)) => Some(v != 0),
        _ => None,
    }
}

/// On battery? Some(false) when an adapter says mains (or a battery
/// charges); Some(true) when an adapter says no mains, or a battery
/// discharges; None when the machine says neither - a desktop, a VM.
pub fn on_battery(adapters_online: &[Option<bool>], batteries: &[Battery]) -> Option<bool> {
    if adapters_online.iter().any(|a| *a == Some(true)) || batteries.iter().any(|b| b.present && b.state & CHARGING != 0) {
        return Some(false);
    }
    if adapters_online.iter().any(|a| *a == Some(false)) || batteries.iter().any(|b| b.present && b.state & DISCHARGING != 0) {
        return Some(true);
    }
    None
}

/// What the shell's `battery` shows (battery-2): all the batteries as
/// one, and the source. abi::power::BATTERIES carries it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    /// 0 not known, 1 mains, 2 the battery.
    pub source: u8,
    /// Batteries in their bays.
    pub count: u8,
    /// Of all of them together; 255 if not known.
    pub percent: u8,
    /// `_BST`'s state bits of any of them.
    pub state: u8,
    /// mW, the sum; 0 if not known.
    pub rate_mw: u32,
    /// To empty (discharging) or to full (charging); NOT_KNOWN if not known.
    pub minutes: u32,
}

impl Summary {
    pub const NOT_KNOWN: u32 = u32::MAX;

    /// Whether the batteries charge (power-watch-1, EVENT_CHARGING): any
    /// of them says so in `_BST`. None while no charge is known - no
    /// battery, or none read yet.
    pub fn charging(&self) -> Option<bool> {
        (self.percent != 255).then_some(u64::from(self.state) & CHARGING != 0)
    }
}

pub fn summary(batteries: &[Battery], on_battery: Option<bool>) -> Summary {
    let present: Vec<&Battery> = batteries.iter().filter(|b| b.present).collect();
    let sum = |f: fn(&Battery) -> Option<u64>| present.iter().map(|b| f(b)).sum::<Option<u64>>();
    let (remaining, full, rate) = (sum(|b| b.remaining), sum(|b| b.full), sum(|b| b.rate));
    let state = present.iter().fold(0, |s, b| s | b.state) as u8;
    let percent = match (remaining, full) {
        (Some(r), Some(f)) if f > 0 => (r * 100 / f).min(100) as u8,
        _ => 255,
    };
    let minutes = match (remaining, full, rate) {
        (_, _, Some(0) | None) => Summary::NOT_KNOWN,
        (Some(r), _, Some(w)) if u64::from(state) & CHARGING == 0 && u64::from(state) & DISCHARGING != 0 => (r * 60 / w).min(u64::from(u32::MAX - 1)) as u32,
        (Some(r), Some(f), Some(w)) if u64::from(state) & CHARGING != 0 => (f.saturating_sub(r) * 60 / w).min(u64::from(u32::MAX - 1)) as u32,
        _ => Summary::NOT_KNOWN,
    };
    Summary {
        source: match on_battery {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        },
        count: present.len().min(255) as u8,
        percent,
        state,
        rate_mw: rate.unwrap_or(0).min(u64::from(u32::MAX)) as u32,
        minutes,
    }
}

/// What a new reading of the batteries is told to power's watchers as
/// (K159): (abi::power::EVENT_*, value), in that order. `before` is the
/// last reading told; None for the first, which is told as it is (what
/// is known of it) - a watcher that came before it learns the state
/// then.
/// - the power source, when it changes to one known;
/// - the charge, when it moves to another step of 5 (a draining battery
///   is not an event every 2 s - power reads every 2 s), or at once when
///   it falls to BATTERY_LOW or BATTERY_CRITICAL on battery: a desktop
///   warns at the first and should save at the second, and 10% is not a
///   step of 5 away from 11%;
/// - whether they charge (power-watch-1), after the charge, when it
///   changes - known only with a charge (`Summary::charging`).
pub fn changes(before: Option<&Summary>, now: &Summary) -> Vec<(u8, u32)> {
    use abi::power::{BATTERY_CRITICAL, BATTERY_LOW, EVENT_BATTERY, EVENT_CHARGING, EVENT_SOURCE};
    let mut told = Vec::new();
    let Some(before) = before else {
        if now.source != 0 {
            told.push((EVENT_SOURCE, u32::from(now.source)));
        }
        if now.percent != 255 {
            told.push((EVENT_BATTERY, u32::from(now.percent)));
        }
        if let Some(charging) = now.charging() {
            told.push((EVENT_CHARGING, u32::from(charging)));
        }
        return told;
    };
    if now.source != 0 && now.source != before.source {
        told.push((EVENT_SOURCE, u32::from(now.source)));
    }
    if now.percent != 255 {
        let fell_to = |level: u8| now.source == 2 && now.percent <= level && (before.percent == 255 || before.percent > level);
        let step = before.percent == 255 || now.percent / 5 != before.percent / 5;
        if step || fell_to(BATTERY_LOW) || fell_to(BATTERY_CRITICAL) {
            told.push((EVENT_BATTERY, u32::from(now.percent)));
        }
    }
    if let Some(charging) = now.charging().filter(|&c| before.charging() != Some(c)) {
        told.push((EVENT_CHARGING, u32::from(charging)));
    }
    told
}

/// What is done when the batteries run down (K17, K246): `power.critical`
/// in settingsd, one of the lid's four actions. Hibernate by default:
/// nothing is lost, and the machine wakes as it was once plugged in.
/// Where that cannot be done (no image written: `Critical::step`'s
/// `Escalate`), switched off cleanly - better than the battery dying under
/// a disk's write.
pub const CRITICAL_SETTING: &str = "power.critical";
pub const CRITICAL_DEFAULT: Action = Action::Hibernate;

/// A `name=value` line of `power.critical`, as `acpi_lid::from_setting`.
pub fn critical_from_setting(line: &str) -> Option<Option<Action>> {
    crate::acpi_lid::read_setting(line, CRITICAL_SETTING, CRITICAL_DEFAULT)
}

/// The battery-critical action's course (K17, K246), one per machine: the
/// batteries at or under `abi::power::BATTERY_CRITICAL` while on battery.
///
/// - First a warning: watchers were told the charge (`changes`, "save your
///   work"), and the action waits `grace` - time to plug in, or to save.
/// - Then the action. Plugged in, or charged over the level, before it:
///   called off.
/// - Still critical `grace` after the action (a suspend woke on a still
///   flat battery; a hibernation wrote no image and init stayed on, as it
///   does): switched off, the last thing that keeps the disks whole.
///   Switching off and "nothing" have no such step.
/// - Back on mains or over the level: armed again, for the next time.
///
/// Kept apart from power so its order is tested on the host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Critical {
    phase: Phase,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Armed,
    /// Warned at this tick.
    Warned(u64),
    /// Acted at this tick.
    Acted(u64),
    /// Nothing more to do until it is not critical.
    Over,
}

/// What `Critical::step` asks of power.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CriticalStep {
    /// Critical now: `action` in `grace` unless plugged in.
    Warn(Action),
    /// The grace is over: do it.
    Act(Action),
    /// Still critical after the action: switch off.
    Escalate,
    /// Plugged in (or charged) before the end: nothing will be done.
    CalledOff,
}

impl Critical {
    /// Whether `summary` is critical: on battery, the charge known and at
    /// or under the level.
    pub fn is_critical(summary: &Summary) -> bool {
        summary.source == 2 && summary.percent != 255 && summary.percent <= abi::power::BATTERY_CRITICAL
    }

    /// A new reading at `now` (ticks): what to do, if anything.
    pub fn step(&mut self, now: u64, summary: &Summary, action: Action, grace: u64) -> Option<CriticalStep> {
        if !Self::is_critical(summary) {
            let was = core::mem::take(&mut self.phase);
            return matches!(was, Phase::Warned(_) | Phase::Acted(_)).then_some(CriticalStep::CalledOff);
        }
        match self.phase {
            Phase::Armed => {
                self.phase = Phase::Warned(now);
                Some(CriticalStep::Warn(action))
            }
            Phase::Warned(at) if now.saturating_sub(at) >= grace => {
                self.phase = match action {
                    Action::Suspend | Action::Hibernate => Phase::Acted(now),
                    Action::SwitchOff | Action::Nothing => Phase::Over,
                };
                (action != Action::Nothing).then_some(CriticalStep::Act(action))
            }
            Phase::Acted(at) if now.saturating_sub(at) >= grace => {
                self.phase = Phase::Over;
                Some(CriticalStep::Escalate)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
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

    // Made by tools/fake-ssdt.py (testdata/README.md).
    const ON_BATTERY: &[u8] = include_bytes!("../testdata/ssdt-battery-discharging.aml");
    const ON_MAINS: &[u8] = include_bytes!("../testdata/ssdt-battery-charging.aml");

    fn loaded(table: &[u8]) -> Interpreter {
        let mut aml = Interpreter::new();
        aml.load(table, &mut Nothing).expect("the fake SSDT loads");
        aml
    }

    #[test]
    fn a_battery_and_an_adapter_are_found_and_read() {
        let mut aml = loaded(ON_BATTERY);
        assert_eq!(batteries(&mut aml, &mut Nothing), ["\\_SB_.BAT0"]);
        assert_eq!(adapters(&mut aml, &mut Nothing), ["\\_SB_.ADP0"]);
        let b = read(&mut aml, "\\_SB_.BAT0", &mut Nothing);
        assert!(b.present);
        assert_eq!((b.design, b.full, b.remaining, b.rate), (Some(50000), Some(45000), Some(30000), Some(10000)));
        assert_eq!(b.percent(), Some(66));
        assert_eq!(b.state_text(), "discharging");
        assert_eq!(b.model, "FAKE1");
        assert_eq!(online(&mut aml, "\\_SB_.ADP0", &mut Nothing), Some(false));
        assert_eq!(on_battery(&[Some(false)], &[b]), Some(true));
    }

    #[test]
    fn on_mains_and_charging() {
        let mut aml = loaded(ON_MAINS);
        let b = read(&mut aml, "\\_SB_.BAT0", &mut Nothing);
        assert_eq!(b.state_text(), "charging");
        assert_eq!(online(&mut aml, "\\_SB_.ADP0", &mut Nothing), Some(true));
        assert_eq!(on_battery(&[Some(true)], &[b]), Some(false));
    }

    #[test]
    fn the_source_from_what_there_is() {
        let discharging = Battery { present: true, state: DISCHARGING, ..Battery::default() };
        assert_eq!(on_battery(&[], &[]), None, "a desktop: neither");
        assert_eq!(on_battery(&[], &[discharging]), Some(true), "no adapter, discharging");
        assert_eq!(on_battery(&[None], &[]), None, "an adapter that does not say");
        let gone = Battery { present: false, state: DISCHARGING, ..Battery::default() };
        assert_eq!(on_battery(&[], &[gone]), None, "an empty bay says nothing");
        let mah = Battery { full: Some(4000), remaining: Some(1000), ..Battery::default() };
        assert_eq!(mah.percent(), Some(25));
    }

    #[test]
    fn the_trip_is_the_charges_next_step() {
        let b = |remaining, state| Battery { present: true, full: Some(45000), remaining: Some(remaining), state, ..Battery::default() };
        // 66 %: under 65 % (29250) is the next step down.
        assert_eq!(trip(&b(30000, DISCHARGING)), Some(29250));
        // At a step exactly (60 %): still under it - the reading moves
        // only when the charge falls under 27000; just under, 55 %.
        assert_eq!(trip(&b(27000, DISCHARGING)), Some(27000));
        assert_eq!(trip(&b(26999, DISCHARGING)), Some(24750));
        // The critical level is a step: 7 % trips under 5 %, and 5 %
        // under itself; under 5 %, nothing left to tell (0 is no trip).
        assert_eq!(trip(&b(3150, DISCHARGING)), Some(2250));
        assert_eq!(trip(&b(2250, DISCHARGING)), Some(2250));
        assert_eq!(trip(&b(2249, DISCHARGING)), None);
        assert_eq!(trip(&b(1000, DISCHARGING)), None);
        // Charging: the step above; full, none.
        assert_eq!(trip(&b(30000, CHARGING)), Some(31500));
        assert_eq!(trip(&b(29250, CHARGING)), Some(31500), "65 % exactly: 70 % next");
        assert_eq!(trip(&b(44999, CHARGING)), Some(45000));
        assert_eq!(trip(&b(45000, CHARGING)), None);
        // A tiny battery: 15 % of 10 is 1, no more than what remains -
        // no level the charge could climb to.
        assert_eq!(trip(&Battery { full: Some(10), ..b(1, CHARGING) }), None);
        // More than its last full charge: 100 %, nothing to climb to.
        let over = b(46000, CHARGING);
        assert_eq!((over.percent(), trip(&over)), (Some(100), None));
        // Neither, not known, not there.
        assert_eq!(trip(&b(30000, 0)), None);
        assert_eq!(trip(&Battery { remaining: None, ..b(30000, DISCHARGING) }), None);
        assert_eq!(trip(&Battery { full: Some(0), ..b(0, DISCHARGING) }), None);
        assert_eq!(trip(&Battery { present: false, ..b(30000, DISCHARGING) }), None);
        // In its own units: mAh at 11.1 V.
        let mah = Battery { mah_voltage: Some(11100), ..b(30000, DISCHARGING) };
        assert_eq!(in_own_units(&mah, 29250), 2635);
        assert_eq!(in_own_units(&b(0, 0), 29250), 29250);
        // A firmware's numbers past any battery's: no overflow.
        let huge = Battery { full: Some(u64::MAX - 2), remaining: Some(u64::MAX - 3), ..b(0, DISCHARGING) };
        assert_eq!(huge.percent(), Some(99));
        assert!(trip(&huge).is_some());
        assert_eq!(in_own_units(&Battery { mah_voltage: Some(1), ..huge }, u64::MAX), u64::MAX);
    }

    #[test]
    fn a_battery_that_notifies_at_its_trip() {
        let mut aml = loaded(include_bytes!("../testdata/ssdt-battery-trip.aml"));
        let path = "\\_SB_.BAT0";
        let b = read(&mut aml, path, &mut Nothing);
        assert_eq!((b.remaining, b.percent(), b.mah_voltage), (Some(29000), Some(64), None), "each read drains 1000");
        let level = trip(&b).unwrap();
        assert_eq!(level, 27000);
        assert_eq!(set_trip(&mut aml, path, level, &mut Nothing), Some(true));
        assert!(aml.notified.is_empty());
        // 28000: over the trip, quiet; 27000: not under it; 26000: under.
        for remaining in [28000, 27000] {
            assert_eq!(read(&mut aml, path, &mut Nothing).remaining, Some(remaining));
            assert!(aml.notified.is_empty(), "{remaining}");
        }
        assert_eq!(read(&mut aml, path, &mut Nothing).remaining, Some(26000));
        assert_eq!(aml.notified, [(String::from("\\_SB_.BAT0"), 0x80)]);
        // The floor: no more, and the trip the firmware cleared stays so.
        aml.notified.clear();
        assert_eq!(read(&mut aml, path, &mut Nothing).remaining, Some(26000));
        assert!(aml.notified.is_empty());
        // No _BTP: None, nothing evaluated.
        let mut plain = loaded(ON_BATTERY);
        assert_eq!(set_trip(&mut plain, path, 1, &mut Nothing), None);
    }

    #[test]
    fn the_summary_of_two_batteries() {
        let b = |remaining, full, rate, state| Battery { path: "\\_SB_.BAT0".into(), present: true, design: Some(50000), full: Some(full), remaining: Some(remaining), rate: Some(rate), state, model: String::new(), mah_voltage: None };
        // Two discharging: 30000 + 10000 of 40000 + 40000 at 8000 + 2000 mW.
        let s = summary(&[b(30000, 40000, 8000, DISCHARGING), b(10000, 40000, 2000, DISCHARGING)], Some(true));
        assert_eq!(s, Summary { source: 2, count: 2, percent: 50, state: 1, rate_mw: 10000, minutes: 240 });
        // Charging: (45000 - 30000) mWh at 15000 mW is an hour.
        let s = summary(&[b(30000, 45000, 15000, CHARGING)], Some(false));
        assert_eq!((s.source, s.percent, s.minutes), (1, 66, 60));
        // Full, or a rate not known: no time.
        assert_eq!(summary(&[b(45000, 45000, 0, 0)], Some(false)).minutes, Summary::NOT_KNOWN);
        let mut unknown = b(1, 2, 3, DISCHARGING);
        unknown.full = None;
        assert_eq!(summary(&[unknown], None).percent, 255);
        // None in the bay: a desktop.
        let mut out = b(0, 0, 0, 0);
        out.present = false;
        assert_eq!(summary(&[out], None), Summary { source: 0, count: 0, percent: 255, state: 0, rate_mw: 0, minutes: Summary::NOT_KNOWN });
    }

    #[test]
    fn critical_warns_then_acts_then_switches_off() {
        let mut c = Critical::default();
        let g = 30;
        assert_eq!(c.step(0, &at(2, 6), Action::Hibernate, g), None, "6% is over the level");
        assert_eq!(c.step(10, &at(2, 5), Action::Hibernate, g), Some(CriticalStep::Warn(Action::Hibernate)), "at 5%: warned");
        assert_eq!(c.step(20, &at(2, 5), Action::Hibernate, g), None, "within the grace");
        assert_eq!(c.step(40, &at(2, 4), Action::Hibernate, g), Some(CriticalStep::Act(Action::Hibernate)), "the grace over");
        assert_eq!(c.step(50, &at(2, 4), Action::Hibernate, g), None, "the action given its time");
        assert_eq!(c.step(70, &at(2, 3), Action::Hibernate, g), Some(CriticalStep::Escalate), "still on: off");
        assert_eq!(c.step(200, &at(2, 2), Action::Hibernate, g), None, "once");
    }

    #[test]
    fn critical_called_off_by_mains_and_armed_again() {
        let mut c = Critical::default();
        assert_eq!(c.step(0, &at(2, 3), Action::Suspend, 30), Some(CriticalStep::Warn(Action::Suspend)));
        assert_eq!(c.step(10, &at(1, 3), Action::Suspend, 30), Some(CriticalStep::CalledOff), "plugged in");
        assert_eq!(c.step(20, &at(1, 3), Action::Suspend, 30), None, "said once");
        assert_eq!(c.step(30, &at(2, 3), Action::Suspend, 30), Some(CriticalStep::Warn(Action::Suspend)), "unplugged: warned again, a new grace");
        assert_eq!(c.step(59, &at(2, 3), Action::Suspend, 30), None);
        assert_eq!(c.step(60, &at(2, 3), Action::Suspend, 30), Some(CriticalStep::Act(Action::Suspend)));
        assert_eq!(c.step(70, &at(2, 9), Action::Suspend, 30), Some(CriticalStep::CalledOff), "charged over the level after a suspend");
    }

    #[test]
    fn critical_off_and_nothing_have_no_second_step() {
        let mut c = Critical::default();
        assert_eq!(c.step(0, &at(2, 1), Action::SwitchOff, 5), Some(CriticalStep::Warn(Action::SwitchOff)));
        assert_eq!(c.step(5, &at(2, 1), Action::SwitchOff, 5), Some(CriticalStep::Act(Action::SwitchOff)));
        assert_eq!(c.step(99, &at(2, 1), Action::SwitchOff, 5), None);
        let mut c = Critical::default();
        assert_eq!(c.step(0, &at(2, 1), Action::Nothing, 5), Some(CriticalStep::Warn(Action::Nothing)), "said, so the user knows nothing will be done");
        assert_eq!(c.step(5, &at(2, 1), Action::Nothing, 5), None);
        assert_eq!(c.step(99, &at(2, 1), Action::Nothing, 5), None);
        assert_eq!(c.step(100, &at(1, 1), Action::Nothing, 5), None, "nothing to call off");
    }

    #[test]
    fn critical_needs_battery_and_a_known_charge() {
        let mut c = Critical::default();
        assert_eq!(c.step(0, &at(0, 2), Action::Hibernate, 5), None, "source not known");
        assert_eq!(c.step(0, &at(1, 2), Action::Hibernate, 5), None, "on mains");
        assert_eq!(c.step(0, &at(2, 255), Action::Hibernate, 5), None, "charge not known");
    }

    #[test]
    fn critical_setting() {
        assert_eq!(critical_from_setting("power.critical=off"), Some(Some(Action::SwitchOff)));
        assert_eq!(critical_from_setting("power.critical="), Some(Some(CRITICAL_DEFAULT)));
        assert_eq!(critical_from_setting("power.critical=sleep"), Some(None));
        assert_eq!(critical_from_setting("power.lid=off"), None);
    }

    fn at(source: u8, percent: u8) -> Summary {
        Summary { source, count: 1, percent, state: 0, rate_mw: 0, minutes: Summary::NOT_KNOWN }
    }

    #[test]
    fn changes_are_told_by_steps_and_at_the_low_levels() {
        use abi::power::{EVENT_BATTERY as B, EVENT_SOURCE as S};
        assert_eq!(changes(None, &at(2, 50)), [(S, 2), (B, 50), (abi::power::EVENT_CHARGING, 0)], "the first reading: what is known of it");
        assert_eq!(changes(None, &at(0, 255)), [], "nothing known: nothing");
        assert_eq!(changes(Some(&at(2, 50)), &at(2, 49)), [(B, 49)], "50 to 49 is another step of 5");
        assert_eq!(changes(Some(&at(2, 49)), &at(2, 46)), [], "within a step: nothing");
        assert_eq!(changes(Some(&at(2, 11)), &at(2, 10)), [(B, 10)], "at once at the low level");
        assert_eq!(changes(Some(&at(2, 12)), &at(2, 11)), []);
        assert_eq!(changes(Some(&at(2, 6)), &at(2, 5)), [(B, 5)], "and at the critical one");
        assert_eq!(changes(Some(&at(2, 9)), &at(2, 6)), [], "6 to 9 are one step, above critical");
        assert_eq!(changes(Some(&at(1, 11)), &at(1, 10)), [], "on mains 10 is no warning, and 11 to 10 is one step");
        assert_eq!(changes(Some(&at(1, 10)), &at(1, 9)), [(B, 9)], "on mains, steps only");
        assert_eq!(changes(Some(&at(1, 80)), &at(2, 80)), [(S, 2)], "unplugged");
        assert_eq!(changes(Some(&at(2, 80)), &at(1, 81)), [(S, 1)], "plugged in, and charging within the step");
        assert_eq!(changes(Some(&at(2, 80)), &at(0, 80)), [], "a source not known is not a change");
        assert_eq!(changes(Some(&at(2, 255)), &at(2, 40)), [(B, 40), (abi::power::EVENT_CHARGING, 0)], "known at last");
        assert_eq!(changes(Some(&at(2, 40)), &at(2, 255)), [], "not known now: nothing to tell");
    }

    /// power-watch-1: whether the batteries charge, told with the first
    /// charge known and then at each change - never without a charge.
    #[test]
    fn charging_is_told_with_the_charge_and_at_each_change() {
        use abi::power::{EVENT_BATTERY as B, EVENT_CHARGING as C, EVENT_SOURCE as S};
        let with = |source: u8, percent: u8, state: u64| Summary { state: state as u8, ..at(source, percent) };
        assert_eq!(at(2, 50).charging(), Some(false));
        assert_eq!(with(1, 50, CHARGING).charging(), Some(true));
        assert_eq!(with(1, 50, DISCHARGING | CRITICAL).charging(), Some(false), "only the charging bit");
        assert_eq!(with(1, 255, CHARGING).charging(), None, "no charge known: not known");
        assert_eq!(changes(None, &with(1, 60, CHARGING)), [(S, 1), (B, 60), (C, 1)], "the first reading: charging, last");
        assert_eq!(changes(None, &at(2, 50)), [(S, 2), (B, 50), (C, 0)]);
        assert_eq!(changes(None, &with(1, 255, CHARGING)), [(S, 1)], "no charge: nothing about charging");
        assert_eq!(changes(Some(&with(1, 60, CHARGING)), &with(1, 61, CHARGING)), [], "still charging, within a step");
        assert_eq!(changes(Some(&with(1, 74, CHARGING)), &with(1, 75, 0)), [(B, 75), (C, 0)], "held at a limit: no longer charging");
        assert_eq!(changes(Some(&with(1, 75, 0)), &with(2, 75, DISCHARGING)), [(S, 2)], "unplugged: it was not charging already");
        assert_eq!(changes(Some(&with(2, 75, DISCHARGING)), &with(1, 75, CHARGING)), [(S, 1), (C, 1)], "plugged in: charging");
        assert_eq!(changes(Some(&with(1, 255, CHARGING)), &with(1, 40, CHARGING)), [(B, 40), (C, 1)], "known at last: told");
        assert_eq!(changes(Some(&with(1, 40, CHARGING)), &with(1, 255, 0)), [], "not known now: nothing");
    }
}
