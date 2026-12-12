//! ACPI thermal zones (K243's rest): what the firmware says about the
//! machine's temperatures, and what to do about them - host-tested; the
//! `power` service runs it with the AML interpreter (`aml`).
//!
//! A thermal zone (`ThermalZone (TZ00)`) has a temperature (`_TMP`) and
//! trip points, each in tenths of a kelvin:
//!   - `_CRT`: critical - the machine must be switched off, now (cleanly
//!     if it can: through init);
//!   - `_HOT`: so hot that sleeping would be wise (treated as `_CRT`'s
//!     warning: logged);
//!   - `_PSV`: passive cooling - the CPU slowed (here: the power profile
//!     held at the saver, through the kernel's ENERGY_INFO, until it is
//!     cool again);
//!   - `_AC0` .. `_AC9`: active cooling - at or above `_ACx`, the
//!     devices in `_ALx` (fans) on: their `_PR0` power resources' `_ON`
//!     run (or, without `_PR0`, their `_PS0`); below, `_OFF` (`_PS3`).
//!     `_AC0` is the hottest, with the most cooling.
//!
//! Each trip has a hysteresis of `HYSTERESIS` (2 K) on the way down, so
//! a fan at its threshold does not switch on and off every reading.

use alloc::string::String;
use alloc::vec::Vec;

use aml::{Host, Interpreter, Object};

/// Tenths of a kelvin below a trip before what it started is undone.
pub const HYSTERESIS: u64 = 20;
/// The most active-cooling levels ACPI has.
pub const ACTIVE_LEVELS: usize = 10;

/// One thermal zone, as read.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Zone {
    pub path: String,
    /// Tenths of a kelvin; None if `_TMP` could not be read.
    pub temperature: Option<u64>,
    pub critical: Option<u64>,
    pub hot: Option<u64>,
    pub passive: Option<u64>,
    /// (`_ACx`'s trip, `_ALx`'s devices), x from 0.
    pub active: Vec<(u64, Vec<String>)>,
}

/// Every thermal zone's path in the namespace.
pub fn zones(aml: &Interpreter) -> Vec<String> {
    aml.names().filter(|(_, object)| matches!(object, Object::ThermalZone)).map(|(path, _)| path.clone()).collect()
}

fn integer(aml: &mut Interpreter, path: &str, host: &mut dyn Host) -> Option<u64> {
    match aml.evaluate(path, &[], host) {
        Ok(Object::Integer(v)) => Some(v),
        _ => None,
    }
}

/// A package of names (`_ALx`, `_PR0`): the paths in it.
fn names(aml: &mut Interpreter, path: &str, host: &mut dyn Host) -> Vec<String> {
    match aml.evaluate(path, &[], host) {
        Ok(Object::Package(items)) => items
            .into_iter()
            .filter_map(|item| match item {
                Object::Name(name) | Object::String(name) => Some(name),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Zone `path` read: its temperature and its trips. A trip the
/// firmware does not give (or gives as 0 or garbage over 1000 °C) is
/// None.
pub fn read(aml: &mut Interpreter, path: &str, host: &mut dyn Host) -> Zone {
    let sane = |v: Option<u64>| v.filter(|&dk| dk > 0 && dk < 12_732);
    let mut at = |name: &str| sane(integer(aml, &alloc::format!("{path}.{name}"), host));
    let temperature = at("_TMP");
    let critical = at("_CRT");
    let hot = at("_HOT");
    let passive = at("_PSV");
    let mut active = Vec::new();
    for x in 0..ACTIVE_LEVELS {
        let Some(trip) = sane(integer(aml, &alloc::format!("{path}._AC{x}"), host)) else { break };
        let fans = names(aml, &alloc::format!("{path}._AL{x}"), host);
        active.push((trip, fans));
    }
    Zone { path: path.into(), temperature, critical, hot, passive, active }
}

/// Tenths of a kelvin as degrees Celsius, to one decimal: "45.0".
pub fn celsius(dk: u64) -> String {
    let c = dk as i64 - 2732;
    alloc::format!("{}{}.{}", if c < 0 { "-" } else { "" }, c.abs() / 10, c.abs() % 10)
}

/// What a reading calls for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// At or above `_CRT`: switch off (cleanly, through init).
    SwitchOff,
    /// Passive cooling on (true) or off (false).
    Slow(bool),
    /// A cooling device on or off.
    Fan(String, bool),
}

/// What has been done so far, per zone: the policy's memory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    pub slowed: bool,
    /// Active levels on (index x: `_ACx`).
    pub active_on: Vec<bool>,
    pub switching_off: bool,
    /// Each cooling device as last set: only changes are acted on.
    pub fans: Vec<(String, bool)>,
}

impl Policy {
    /// The actions `zone`'s reading calls for, given what is on now
    /// (and the policy updated). Nothing without a temperature: a zone
    /// that cannot be read is left as it is.
    pub fn step(&mut self, zone: &Zone) -> Vec<Action> {
        let mut out = Vec::new();
        let Some(t) = zone.temperature else { return out };
        if zone.critical.is_some_and(|c| t >= c) && !self.switching_off {
            self.switching_off = true;
            out.push(Action::SwitchOff);
            return out;
        }
        if let Some(p) = zone.passive {
            if !self.slowed && t >= p {
                self.slowed = true;
                out.push(Action::Slow(true));
            } else if self.slowed && t + HYSTERESIS <= p {
                self.slowed = false;
                out.push(Action::Slow(false));
            }
        }
        self.active_on.resize(zone.active.len(), false);
        // From the coolest level (the last) to the hottest (_AC0): a
        // device in several levels' lists ends as the hottest one that
        // is on wants it.
        let mut wanted: Vec<(String, bool)> = Vec::new();
        for (x, (trip, fans)) in zone.active.iter().enumerate().rev() {
            let on = self.active_on[x];
            let now = if on { t + HYSTERESIS > *trip } else { t >= *trip };
            self.active_on[x] = now;
            for fan in fans {
                match wanted.iter_mut().find(|(f, _)| f == fan) {
                    Some(w) => w.1 |= now,
                    None => wanted.push((fan.clone(), now)),
                }
            }
        }
        for (fan, on) in wanted {
            match self.fans.iter_mut().find(|(f, _)| *f == fan) {
                Some(known) if known.1 == on => {}
                Some(known) => {
                    known.1 = on;
                    out.push(Action::Fan(fan, on));
                }
                None => {
                    self.fans.push((fan.clone(), on));
                    out.push(Action::Fan(fan, on));
                }
            }
        }
        out
    }
}

/// Switches cooling device `device` on or off: its `_PR0` power
/// resources' `_ON` or `_OFF`, or without them its `_PS0` / `_PS3`.
/// Ok(what was run), or the AML's error.
pub fn set_fan(aml: &mut Interpreter, device: &str, on: bool, host: &mut dyn Host) -> Result<String, aml::Error> {
    let resources = names(aml, &alloc::format!("{device}._PR0"), host);
    let method = if on { "_ON_" } else { "_OFF" };
    if resources.is_empty() {
        let state = alloc::format!("{device}.{}", if on { "_PS0" } else { "_PS3" });
        aml.evaluate(&state, &[], host)?;
        return Ok(state);
    }
    let mut ran = String::new();
    for resource in resources {
        let path = alloc::format!("{resource}.{method}");
        aml.evaluate(&path, &[], host)?;
        if !ran.is_empty() {
            ran.push_str(", ");
        }
        ran.push_str(&path);
    }
    Ok(ran)
}

/// Whether cooling device `device` is on, as its power resources' `_STA`
/// say (all of them on), or None if it does not say.
pub fn fan_on(aml: &mut Interpreter, device: &str, host: &mut dyn Host) -> Option<bool> {
    let resources = names(aml, &alloc::format!("{device}._PR0"), host);
    if resources.is_empty() {
        return None;
    }
    let mut all = true;
    for resource in resources {
        all &= integer(aml, &alloc::format!("{resource}._STA"), host)? & 1 != 0;
    }
    Some(all)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    /// No machine: the fake tables have no regions.
    struct Nothing;
    impl Host for Nothing {
        fn read(&mut self, space: u8, _: u64, _: u8) -> Result<u64, aml::Error> {
            Err(aml::Error::Host(space))
        }
        fn write(&mut self, space: u8, _: u64, _: u8, _: u64) -> Result<(), aml::Error> {
            Err(aml::Error::Host(space))
        }
    }

    fn loaded(table: &[u8]) -> Interpreter {
        let mut aml = Interpreter::new();
        aml.load(table, &mut Nothing).expect("the fake SSDT loads");
        aml
    }

    // Made by tools/fake-ssdt.py (see testdata/README.md).
    const WARM: &[u8] = include_bytes!("../testdata/ssdt-thermal-warm.aml");
    const HOT: &[u8] = include_bytes!("../testdata/ssdt-thermal-critical.aml");

    #[test]
    fn a_zone_is_found_and_read() {
        let mut aml = loaded(WARM);
        assert_eq!(zones(&aml), ["\\_TZ_.TZ00"]);
        let zone = read(&mut aml, "\\_TZ_.TZ00", &mut Nothing);
        assert_eq!(zone.temperature, Some(3432)); // 70.0 °C
        assert_eq!(zone.critical, Some(3732));
        assert_eq!(zone.passive, Some(3332));
        assert_eq!(zone.hot, None);
        assert_eq!(zone.active, [(3132, std::vec![String::from("\\_SB_.FAN0")])]);
        assert_eq!(celsius(3432), "70.0");
        assert_eq!(celsius(2700), "-3.2");
    }

    #[test]
    fn the_fan_is_switched_through_its_power_resource() {
        let mut aml = loaded(WARM);
        assert_eq!(fan_on(&mut aml, "\\_SB_.FAN0", &mut Nothing), Some(false));
        assert_eq!(set_fan(&mut aml, "\\_SB_.FAN0", true, &mut Nothing).as_deref(), Ok("\\_SB_.PFAN._ON_"));
        assert_eq!(fan_on(&mut aml, "\\_SB_.FAN0", &mut Nothing), Some(true));
        set_fan(&mut aml, "\\_SB_.FAN0", false, &mut Nothing).unwrap();
        assert_eq!(fan_on(&mut aml, "\\_SB_.FAN0", &mut Nothing), Some(false));
    }

    #[test]
    fn the_policy_cools_slows_and_switches_off() {
        let fan = String::from("\\_SB_.FAN0");
        let mut zone = Zone { path: "z".into(), temperature: Some(2932), critical: Some(3732), hot: None, passive: Some(3332), active: std::vec![(3132, std::vec![fan.clone()])] };
        let mut p = Policy::default();
        // 20 °C: the fan said off (the first reading says each device).
        assert_eq!(p.step(&zone), [Action::Fan(fan.clone(), false)]);
        zone.temperature = Some(3132); // 40 °C: the fan's trip
        assert_eq!(p.step(&zone), [Action::Fan(fan.clone(), true)]);
        zone.temperature = Some(3120); // under it, inside the hysteresis
        assert!(p.step(&zone).is_empty());
        zone.temperature = Some(3432); // 70 °C: passive too
        assert_eq!(p.step(&zone), [Action::Slow(true)]);
        zone.temperature = Some(3320); // under _PSV, inside the hysteresis
        assert!(p.step(&zone).is_empty());
        zone.temperature = Some(3300);
        assert_eq!(p.step(&zone), [Action::Slow(false)]);
        zone.temperature = Some(3100);
        assert_eq!(p.step(&zone), [Action::Fan(fan.clone(), false)]);
        zone.temperature = Some(3740); // over _CRT
        assert_eq!(p.step(&zone), [Action::SwitchOff]);
        assert_eq!(p.step(&zone), [Action::Slow(true), Action::Fan(fan.clone(), true)], "switching off once; then cooling while it goes");
        zone.temperature = None;
        assert!(p.step(&zone).is_empty());
    }

    #[test]
    fn a_critical_zone_reads_over_its_trip() {
        let mut aml = loaded(HOT);
        let zone = read(&mut aml, "\\_TZ_.TZ00", &mut Nothing);
        assert!(zone.temperature.unwrap() >= zone.critical.unwrap());
        assert_eq!(Policy::default().step(&zone), [Action::SwitchOff]);
    }
}
