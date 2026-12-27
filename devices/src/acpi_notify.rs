//! The firmware's `Notify`s about processors (cpu-notify-1, K157): what
//! its methods - a GPE's, an EC query's `_Qxx` - say changed. The AML
//! interpreter records every Notify (`Interpreter::notified`); `power`
//! hands the list here after each SCI and each look, and it is emptied
//! every time: before this step nothing took it, and it grew with each
//! Notify for as long as power ran.
//!
//! For a processor (ACPI 6.5, 5.6.6, table 5.187):
//! - 0x80: its performance limit (`_PPC`) changed - read again;
//! - 0x81: its idle states (`_CST`) changed - read again, and handed to
//!   the kernel again;
//! - 0x82: its throttling limit (`_TPC`) changed - read again and said
//!   (tstates-1; acpi_pstate's T-states).
//! For a thermal zone (5.6.6, table 5.189; thermal-notify-1):
//! - 0x80: its temperature changed - read now (`_TMP`);
//! - 0x81: its trip points changed - read now (`_CRT`, `_PSV`, `_ACx`...);
//! - 0x82: its devices lists changed (`_ALx`) - read now.
//! `acpi_thermal::read` reads all of a zone each time, so the three are
//! the same here: the zone read at once instead of at its next poll.
//!
//! For a battery (table 5.190): 0x80 its status changed (`_BST`), 0x81
//! its information (`_BIF`/`_BIX`: another battery put in); for an AC
//! adapter (table 5.191) 0x80, its status (`_PSR`). `acpi_battery::read`
//! reads all of them each time: the batteries read at once.
//!
//! For a fan (ACPI 4.0's fan device, 11.3; k243-sensors-1): 0x80 its
//! state changed - `_FST` read again, and with `_FIF`'s low speed
//! notification it is how the firmware says the fan runs slower than
//! it should (`acpi_thermal::fan_notice`).
//!
//! Anything else is dropped (a lid's 0x80 is read by `look_at_lids`
//! after every SCI anyway).

use alloc::string::String;
use alloc::vec::Vec;

pub const PERFORMANCE_CHANGED: u64 = 0x80;
pub const POWER_CHANGED: u64 = 0x81;
/// A thermal zone's (thermal-notify-1).
pub const ZONE_TEMPERATURE: u64 = 0x80;
pub const ZONE_TRIPS: u64 = 0x81;
pub const ZONE_DEVICES: u64 = 0x82;
/// A battery's, an AC adapter's.
pub const STATUS_CHANGED: u64 = 0x80;
pub const INFORMATION_CHANGED: u64 = 0x81;
pub const THROTTLING_CHANGED: u64 = 0x82;
/// A fan's (k243-sensors-1).
pub const FAN_STATE_CHANGED: u64 = 0x80;

/// What the processors' Notifys asked for.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Processors {
    pub cstates: bool,
    pub pstates: bool,
    pub tstates: bool,
}

/// What is watched, by path: each kind's Notifys are matched against
/// its own list.
#[derive(Debug, Default, Clone, Copy)]
pub struct Watched<'a> {
    pub processors: &'a [String],
    pub zones: &'a [String],
    pub batteries: &'a [String],
    pub adapters: &'a [String],
    /// The fans power drives (k243-sensors-1).
    pub fans: &'a [String],
}

/// What all the Notifys asked for (thermal-notify-1).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Notices {
    pub processors: Processors,
    /// The zones to read now: indices into `Watched::zones`, each once,
    /// in the order first notified.
    pub zones: Vec<usize>,
    /// A battery's status or information, or an adapter's status,
    /// changed: the batteries and adapters to be read now.
    pub batteries: bool,
    /// The fans whose state changed (k243-sensors-1): indices into
    /// `Watched::fans`, each once, in the order first notified.
    pub fans: Vec<usize>,
}

/// Two namespace paths the same, whatever their segments' padding: the
/// interpreter's names are four characters (`_SB_`), a path in AML may
/// leave the underscores out (`\_SB.CPX0`).
pub fn same_path(a: &str, b: &str) -> bool {
    let segments = |p: &str| -> Vec<String> { p.trim_start_matches('\\').split('.').map(|s| String::from(s.trim_end_matches('_'))).collect() };
    segments(a) == segments(b)
}

/// Takes every recorded Notify out of `notified` (leaving it empty) and
/// says what the processors among `processors` asked for.
pub fn take(notified: &mut Vec<(String, u64)>, processors: &[String]) -> Processors {
    sort(notified, &Watched { processors, ..Watched::default() }).processors
}

/// Takes every recorded Notify out of `notified` (leaving it empty) and
/// says what each watched kind asked for. A path in no list, or a value
/// its kind has no meaning for, is dropped.
pub fn sort(notified: &mut Vec<(String, u64)>, watched: &Watched) -> Notices {
    let find = |list: &[String], path: &str| list.iter().position(|p| same_path(p, path));
    let mut asked = Notices::default();
    for (path, value) in notified.drain(..) {
        if find(watched.processors, &path).is_some() {
            match value {
                PERFORMANCE_CHANGED => asked.processors.pstates = true,
                POWER_CHANGED => asked.processors.cstates = true,
                THROTTLING_CHANGED => asked.processors.tstates = true,
                _ => {}
            }
        } else if let Some(zone) = find(watched.zones, &path) {
            if matches!(value, ZONE_TEMPERATURE | ZONE_TRIPS | ZONE_DEVICES) && !asked.zones.contains(&zone) {
                asked.zones.push(zone);
            }
        } else if find(watched.batteries, &path).is_some() {
            asked.batteries |= matches!(value, STATUS_CHANGED | INFORMATION_CHANGED);
        } else if find(watched.adapters, &path).is_some() {
            asked.batteries |= value == STATUS_CHANGED;
        } else if let Some(fan) = find(watched.fans, &path) {
            if value == FAN_STATE_CHANGED && !asked.fans.contains(&fan) {
                asked.fans.push(fan);
            }
        }
    }
    asked
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use aml::{Host, Interpreter, Object};
    use alloc::vec;

    struct Nothing;
    impl Host for Nothing {
        fn read(&mut self, space: u8, _: u64, _: u8) -> Result<u64, aml::Error> {
            Err(aml::Error::Host(space))
        }
        fn write(&mut self, space: u8, _: u64, _: u8, _: u64) -> Result<(), aml::Error> {
            Err(aml::Error::Host(space))
        }
    }

    #[test]
    fn a_processors_notifys_are_taken_from_what_the_firmware_ran() {
        let mut aml = Interpreter::new();
        aml.load(include_bytes!("../testdata/ssdt-pstates.aml"), &mut Nothing).unwrap();
        let cpus = crate::acpi_cstate::processors(&mut aml, &mut Nothing);
        aml.evaluate("\\_SB_.CPX0.NTFY", &[Object::Integer(POWER_CHANGED)], &mut Nothing).unwrap();
        assert_eq!(aml.notified.len(), 1);
        assert_eq!(take(&mut aml.notified, &cpus), Processors { cstates: true, ..Processors::default() });
        assert!(aml.notified.is_empty(), "taken, not left to grow");
        aml.evaluate("\\_SB_.CPX0.NTFY", &[Object::Integer(PERFORMANCE_CHANGED)], &mut Nothing).unwrap();
        aml.evaluate("\\_SB_.CPX0.NTFY", &[Object::Integer(PERFORMANCE_CHANGED)], &mut Nothing).unwrap();
        assert_eq!(take(&mut aml.notified, &cpus), Processors { pstates: true, ..Processors::default() });
        aml.evaluate("\\_SB_.CPX0.NTFY", &[Object::Integer(THROTTLING_CHANGED)], &mut Nothing).unwrap();
        assert_eq!(take(&mut aml.notified, &cpus), Processors { tstates: true, ..Processors::default() });
        assert_eq!(take(&mut aml.notified, &cpus), Processors::default());
    }

    #[test]
    fn other_notifys_are_dropped() {
        let cpus = vec![String::from("\\_SB_.CPX0")];
        let mut notified = vec![
            (String::from("\\_SB_.LID0"), 0x80),
            (String::from("\\_SB_.CPX0"), 0x83), // no processor's meaning
            (String::from("\\_SB_.CPX1"), 0x82), // not a processor power knows
            (String::from("\\_SB_.CPX1"), 0x81), // not a processor power knows
        ];
        assert_eq!(take(&mut notified, &cpus), Processors::default());
        assert!(notified.is_empty());
        assert!(same_path("\\_SB_.CPX0", "\\_SB.CPX0"));
        assert!(same_path("\\_PR_.CPU0", "\\_PR.CPU0"));
        assert!(!same_path("\\_SB_.CPX0", "\\_SB.CPX1"));
    }

    #[test]
    fn zones_batteries_and_adapters_are_sorted_by_kind() {
        let s = |p: &str| String::from(p);
        let processors = [s("\\_SB_.CPX0")];
        let zones = [s("\\_TZ_.TZ00"), s("\\_TZ_.TZ01")];
        let batteries = [s("\\_SB_.BAT0")];
        let adapters = [s("\\_SB_.ADP1")];
        let fans = [s("\\_SB_.FAN0"), s("\\_SB_.FAN1")];
        let watched = Watched { processors: &processors, zones: &zones, batteries: &batteries, adapters: &adapters, fans: &fans };
        let mut notified = vec![
            (s("\\_TZ.TZ01"), ZONE_TRIPS), // padding left out in the AML
            (s("\\_TZ_.TZ00"), ZONE_TEMPERATURE),
            (s("\\_TZ_.TZ01"), ZONE_TEMPERATURE), // once, however often
            (s("\\_TZ_.TZ00"), 0x83),             // no meaning for a zone
            (s("\\_SB_.CPX0"), POWER_CHANGED),
        ];
        let asked = sort(&mut notified, &watched);
        assert!(notified.is_empty(), "everything taken");
        assert_eq!(asked, Notices { processors: Processors { cstates: true, pstates: false, tstates: false }, zones: vec![1, 0], batteries: false, fans: vec![] });
        // A battery's information, an adapter's status.
        let mut notified = vec![(s("\\_SB_.BAT0"), INFORMATION_CHANGED)];
        assert!(sort(&mut notified, &watched).batteries);
        let mut notified = vec![(s("\\_SB_.ADP1"), STATUS_CHANGED)];
        assert!(sort(&mut notified, &watched).batteries);
        // An adapter has no information to change; a lid is nobody's here;
        // a zone's devices list counts.
        let mut notified = vec![(s("\\_SB_.ADP1"), INFORMATION_CHANGED), (s("\\_SB_.LID0"), 0x80), (s("\\_TZ_.TZ00"), ZONE_DEVICES)];
        assert_eq!(sort(&mut notified, &watched), Notices { zones: vec![0], ..Notices::default() });
        // k243-sensors-1: a fan's state change, once however often, the
        // padding left out; a value a fan has no meaning for dropped.
        let mut notified = vec![(s("\\_SB.FAN1"), FAN_STATE_CHANGED), (s("\\_SB_.FAN0"), 0x81), (s("\\_SB_.FAN1"), FAN_STATE_CHANGED), (s("\\_SB_.FAN0"), FAN_STATE_CHANGED)];
        assert_eq!(sort(&mut notified, &watched), Notices { fans: vec![1, 0], ..Notices::default() });
    }
}
