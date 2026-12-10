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
}

impl Battery {
    /// Percent of the last full charge, if both are known.
    pub fn percent(&self) -> Option<u64> {
        let (r, f) = (self.remaining?, self.full?);
        (f > 0).then(|| (r * 100 / f).min(100))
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
}
