//! Devices' ACPI power and wake (devpower-2, K83 with K18): the
//! namespace's devices that the firmware powers (`_PS0`/`_PS3`) or that
//! can wake the machine (`_PRW`, `_PSW`), for the power service to use
//! around a sleep.
//!
//! ACPI 6.5, 7.3 and 7.4.7: before the sleep each device goes to D3 by
//! its `_PS3` - children before their parents - and a device that may
//! wake the machine is told so (`_PSW(1)`) and its wake GPE enabled,
//! if it can wake from that sleep state (`_PRW`'s second element, the
//! deepest it wakes from); then `\_PTS`. After `\_WAK`, the reverse:
//! `_PS0` parents first, `_PSW(0)`. A PCI function's own D-state is the
//! kernel's (PMCSR, devpower-1): its `_PS3` is what the board does
//! besides - a power rail, a clock.
//!
//! Power resources (devpower-3, ACPI 6.5 7.2, 7.3.8-7.3.11 and 2.3): a
//! device in D0 needs its `_PR0` resources on. In D3hot it needs its
//! `_PR3` ones; a device without `_PR3` goes to D3cold, needing none. A
//! device armed to wake the machine also needs the resources its `_PRW`
//! lists after the GPE and the sleep state (7.3.13), turned on before
//! it is told to wake. The order is the specification's: a state's
//! resources on before its `_PSx`, those it no longer needs off after.
//! Resources are shared, by devices and by the fans power drives, so
//! each hold is counted in one `acpi_thermal::PowerHolders`: an `_OFF`
//! runs only when the last holder lets go. A fan's resources are not
//! this module's: they are switched by power's fan policy through the
//! same count (`acpi_thermal::set_fan`), so a fan is listed here only
//! for its `_PS0`/`_PS3`/`_PRW`, as devpower-2 did.

use alloc::string::String;
use alloc::vec::Vec;

use aml::{Host, Interpreter, Object};

use crate::acpi_thermal::{self, PowerHolders};

/// A device with power methods or a wake GPE.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Powered {
    pub path: String,
    /// `_ADR`: a PCI function's (device << 16 | function), if it is one.
    pub adr: Option<u64>,
    pub ps0: bool,
    pub ps3: bool,
    pub psw: bool,
    /// `_PRW`: its wake GPE (in the FADT's blocks) and the deepest sleep
    /// state it wakes from. None without one, or with a GPE block
    /// device's (a package), which is not used.
    pub wake: Option<(u32, u64)>,
    /// `_PR0`'s power resources: held while the device is in D0
    /// (devpower-3). Empty for a fan: its resources are the fan policy's.
    pub pr0: Vec<String>,
    /// `_PR3`'s: held in D3hot. Empty: the device goes to D3cold.
    pub pr3: Vec<String>,
    /// `_PRW`'s power resources (its elements after the first two):
    /// held through a sleep the device is armed to wake from.
    pub wake_power: Vec<String>,
}

impl Powered {
    /// Whether it is armed for sleep state `state`: it wakes from it.
    fn wakes_from(&self, state: u64) -> bool {
        self.wake.is_some_and(|(_, deepest)| deepest >= state)
    }

    /// Whether it has power resources to switch.
    fn has_resources(&self) -> bool {
        !(self.pr0.is_empty() && self.pr3.is_empty() && self.wake_power.is_empty())
    }
}

/// What a step did, for the log: (path, method, error if it failed).
pub type Done = Vec<(String, &'static str, Option<aml::Error>)>;

/// Every present device with `_PS0`, `_PS3`, `_PRW`, or (devpower-3)
/// `_PR0`/`_PR3` power resources. A fan - an ACPI fan (`PNP0C0B`) or a
/// device some thermal zone lists in an `_ALx` - is listed only for its
/// methods and `_PRW`, its resources left out (the fan policy's).
pub fn devices(aml: &mut Interpreter, host: &mut dyn Host) -> Vec<Powered> {
    let found = aml.devices(host);
    let mut fans: Vec<String> = Vec::new();
    for zone in acpi_thermal::zones(aml) {
        for level in 0..10 {
            let path = alloc::format!("{zone}._AL{level}");
            if aml.get(&path).is_some() {
                fans.extend(acpi_thermal::names(aml, &path, host));
            }
        }
    }
    let mut list = Vec::new();
    for d in found.into_iter().filter(|d| d.status & 1 != 0) {
        let has = |aml: &Interpreter, m: &str| aml.get(&alloc::format!("{}.{m}", d.path)).is_some();
        let (ps0, ps3, psw) = (has(aml, "_PS0"), has(aml, "_PS3"), has(aml, "_PSW"));
        let (wake, prw_items) = match aml.evaluate(&alloc::format!("{}._PRW", d.path), &[], host) {
            Ok(Object::Package(items)) => match items.as_slice() {
                [Object::Integer(gpe), Object::Integer(deepest), ..] => (Some((*gpe as u32, *deepest)), items),
                _ => (None, Vec::new()),
            },
            _ => (None, Vec::new()),
        };
        let fan = d.hid.as_deref() == Some("PNP0C0B") || d.cids.iter().any(|c| c == "PNP0C0B") || fans.contains(&d.path);
        let resources = |aml: &mut Interpreter, host: &mut dyn Host, name: &str| {
            if fan || !has(aml, name) {
                return Vec::new();
            }
            acpi_thermal::names(aml, &alloc::format!("{}.{name}", d.path), host)
        };
        let pr0 = resources(aml, host, "_PR0");
        let pr3 = resources(aml, host, "_PR3");
        let wake_power: Vec<String> = if fan {
            Vec::new()
        } else {
            prw_items.into_iter().skip(2).filter_map(|item| match item {
                Object::Name(name) | Object::String(name) => Some(name),
                _ => None,
            }).collect()
        };
        let powered = Powered { path: d.path, adr: d.adr, ps0, ps3, psw, wake, pr0, pr3, wake_power };
        if ps0 || ps3 || powered.wake.is_some() || powered.has_resources() {
            list.push(powered);
        }
    }
    list
}

/// At the start (devpower-3): each device found in D0 - every one of
/// its `_PR0` resources on, as `_STA` says - holds them, so a fan or
/// another device switched off later does not take them from it. One
/// not in D0 holds nothing: the wake brings it to D0 (`to_wake`), as
/// devpower-2's `_PS0` does. Nothing is switched.
pub fn hold_at_start(aml: &mut Interpreter, host: &mut dyn Host, list: &[Powered], holders: &mut PowerHolders) {
    for d in list.iter().filter(|d| !d.pr0.is_empty()) {
        let all_on = d.pr0.iter().all(|r| is_on(aml, host, r));
        if all_on {
            for r in &d.pr0 {
                holders.hold(r, &d.path);
            }
        }
    }
}

/// Whether resource `resource`'s `_STA` says on (false if it cannot be
/// read: then its `_ON` is run, as `PowerHolders::restore` does).
fn is_on(aml: &mut Interpreter, host: &mut dyn Host, resource: &str) -> bool {
    acpi_thermal::integer(aml, &alloc::format!("{resource}._STA"), host).is_some_and(|s| s & 1 != 0)
}

/// `holder` takes `resource`: its `_ON` run first if `_STA` does not
/// say on - whoever else holds it (after S3 every resource is off,
/// whatever the count said). Held if on, or if its `_ON` ran well.
fn take(aml: &mut Interpreter, host: &mut dyn Host, holders: &mut PowerHolders, resource: &str, holder: &str, done: &mut Done) {
    if !is_on(aml, host, resource) {
        let result = aml.evaluate(&alloc::format!("{resource}._ON_"), &[], host);
        let failed = result.is_err();
        done.push((resource.into(), "_ON_", result.err()));
        if failed {
            return;
        }
    }
    holders.hold(resource, holder);
}

/// `holder` lets go of every resource it holds but those in `keep`;
/// each that nobody else holds now is turned off (`_OFF`).
fn release_all_but(aml: &mut Interpreter, host: &mut dyn Host, holders: &mut PowerHolders, holder: &str, keep: &[&String], done: &mut Done) {
    for resource in holders.held_by(holder) {
        if keep.contains(&&resource) {
            continue;
        }
        if holders.release(&resource, holder) {
            let result = aml.evaluate(&alloc::format!("{resource}._OFF"), &[], host);
            done.push((resource, "_OFF", result.err()));
        }
    }
}

/// Whether a step of `Done` switched a power resource, not a device's
/// method (devpower-3): for the log, which says them apart.
pub fn is_resource_step(method: &str) -> bool {
    matches!(method, "_ON_" | "_OFF")
}

/// How deep a path is: its dots.
fn depth(path: &str) -> usize {
    path.matches('.').count()
}

/// The wake GPEs for sleep state `state`: of the devices that wake from
/// it or deeper.
pub fn wake_gpes(list: &[Powered], state: u64) -> Vec<u32> {
    let mut gpes: Vec<u32> = list.iter().filter_map(|d| d.wake.filter(|&(_, deepest)| deepest >= state).map(|(gpe, _)| gpe)).collect();
    gpes.sort_unstable();
    gpes.dedup();
    gpes
}

/// Before sleep state `state`: each device that wakes from it gets the
/// power resources its `_PRW` lists (on if off) and is told so
/// (`_PSW(1)`); then, the deepest paths first, each device to D3: its
/// `_PR3` resources taken (D3hot), its `_PS3` run, then every other
/// resource it held let go - `_OFF` only where no other device or fan
/// holds it (devpower-3). A device with neither `_PR3` nor a wake goes
/// to D3cold: it keeps nothing.
pub fn to_sleep(aml: &mut Interpreter, host: &mut dyn Host, list: &[Powered], state: u64, holders: &mut PowerHolders) -> Done {
    let mut done = Vec::new();
    for d in list.iter().filter(|d| d.wakes_from(state)) {
        for r in &d.wake_power {
            take(aml, host, holders, r, &d.path, &mut done);
        }
        if d.psw {
            let result = aml.evaluate(&alloc::format!("{}._PSW", d.path), &[Object::Integer(1)], host);
            done.push((d.path.clone(), "_PSW(1)", result.err()));
        }
    }
    let mut order: Vec<&Powered> = list.iter().filter(|d| d.ps3 || d.has_resources()).collect();
    order.sort_by_key(|d| core::cmp::Reverse(depth(&d.path)));
    for d in order {
        for r in &d.pr3 {
            take(aml, host, holders, r, &d.path, &mut done);
        }
        if d.ps3 {
            let result = aml.evaluate(&alloc::format!("{}._PS3", d.path), &[], host);
            done.push((d.path.clone(), "_PS3", result.err()));
        }
        let mut keep: Vec<&String> = d.pr3.iter().collect();
        if d.wakes_from(state) {
            keep.extend(&d.wake_power);
        }
        release_all_but(aml, host, holders, &d.path, &keep, &mut done);
    }
    done
}

/// After the wake: parents first, each device's `_PR0` resources taken
/// again (`_ON` where `_STA` says off, devpower-3) and then its `_PS0`;
/// then `_PSW(0)`; then each lets go of what it kept for the sleep and
/// does not need in D0 (its `_PR3`, its `_PRW` resources) - `_OFF` only
/// where nobody else holds it. The devices in `kept` are left out of
/// the `_PS0`s: another part of the power service keeps their state and
/// puts it back itself - the fans it has switched (fan-shared-2), so a
/// fan that was off before the sleep is not started by the wake, nor
/// its power resource taken from under the count
/// (`acpi_thermal::PowerHolders::restore`).
pub fn to_wake(aml: &mut Interpreter, host: &mut dyn Host, list: &[Powered], kept: &[&str], holders: &mut PowerHolders) -> Done {
    let mut done = Vec::new();
    let mut order: Vec<&Powered> = list.iter().filter(|d| (d.ps0 && !kept.contains(&d.path.as_str())) || !d.pr0.is_empty()).collect();
    order.sort_by_key(|d| depth(&d.path));
    for d in order {
        for r in &d.pr0 {
            take(aml, host, holders, r, &d.path, &mut done);
        }
        if d.ps0 && !kept.contains(&d.path.as_str()) {
            let result = aml.evaluate(&alloc::format!("{}._PS0", d.path), &[], host);
            done.push((d.path.clone(), "_PS0", result.err()));
        }
    }
    for d in list.iter().filter(|d| d.psw) {
        let result = aml.evaluate(&alloc::format!("{}._PSW", d.path), &[Object::Integer(0)], host);
        done.push((d.path.clone(), "_PSW(0)", result.err()));
    }
    let mut extras: Vec<&Powered> = list.iter().filter(|d| !(d.pr3.is_empty() && d.wake_power.is_empty())).collect();
    extras.sort_by_key(|d| core::cmp::Reverse(depth(&d.path)));
    for d in extras {
        let keep: Vec<&String> = d.pr0.iter().collect();
        release_all_but(aml, host, holders, &d.path, &keep, &mut done);
    }
    done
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

    // testdata/README.md: \_SB.PWR1 (_ADR 5.0, _PS0/_PS3, _PRW GPE 0x0E
    // to S3, _PSW) and \_SB.LID1 (_PRW GPE 0x0D to S4).
    const POWER: &[u8] = include_bytes!("../testdata/ssdt-device-power.aml");

    fn int(aml: &mut Interpreter, path: &str) -> u64 {
        match aml.evaluate(path, &[], &mut Nothing) {
            Ok(Object::Integer(n)) => n,
            other => panic!("{path}: {other:?}"),
        }
    }

    #[test]
    fn the_devices_their_wake_gpes_and_a_sleep_and_wake() {
        let mut aml = Interpreter::new();
        aml.load(POWER, &mut Nothing).unwrap();
        let list = devices(&mut aml, &mut Nothing);
        assert_eq!(
            list,
            [
                Powered { path: "\\_SB_.LID1".into(), adr: None, ps0: false, ps3: false, psw: false, wake: Some((0x0D, 4)), pr0: Vec::new(), pr3: Vec::new(), wake_power: Vec::new() },
                Powered { path: "\\_SB_.PWR1".into(), adr: Some(0x0005_0000), ps0: true, ps3: true, psw: true, wake: Some((0x0E, 3)), pr0: Vec::new(), pr3: Vec::new(), wake_power: Vec::new() },
            ]
        );
        assert_eq!(wake_gpes(&list, 3), [0x0D, 0x0E], "both wake from S3");
        assert_eq!(wake_gpes(&list, 4), [0x0D], "only the lid from S4");
        let done = to_sleep(&mut aml, &mut Nothing, &list, 3, &mut PowerHolders::default());
        assert!(done.iter().all(|(_, _, e)| e.is_none()), "{done:?}");
        assert_eq!(done.iter().map(|(_, m, _)| *m).collect::<Vec<_>>(), ["_PSW(1)", "_PS3"]);
        assert_eq!((int(&mut aml, "\\_SB_.PWR1.PSTA"), int(&mut aml, "\\_SB_.PWR1.WAKE")), (3, 1));
        let done = to_wake(&mut aml, &mut Nothing, &list, &[], &mut PowerHolders::default());
        assert_eq!(done.iter().map(|(_, m, _)| *m).collect::<Vec<_>>(), ["_PS0", "_PSW(0)"]);
        assert_eq!((int(&mut aml, "\\_SB_.PWR1.PSTA"), int(&mut aml, "\\_SB_.PWR1.WAKE")), (0, 0));
        // To S4 the device does not wake: not told to.
        let done = to_sleep(&mut aml, &mut Nothing, &list, 4, &mut PowerHolders::default());
        assert_eq!(done.iter().map(|(_, m, _)| *m).collect::<Vec<_>>(), ["_PS3"]);
    }

    #[test]
    fn children_sleep_first_and_wake_last() {
        let d = |path: &str| Powered { path: path.into(), adr: None, ps0: true, ps3: true, psw: false, wake: None, pr0: Vec::new(), pr3: Vec::new(), wake_power: Vec::new() };
        let list = [d("\\_SB_.PCI0"), d("\\_SB_.PCI0.RP01.PXSX"), d("\\_SB_.PCI0.RP01")];
        let mut by_depth: Vec<&Powered> = list.iter().collect();
        by_depth.sort_by_key(|d| core::cmp::Reverse(depth(&d.path)));
        assert_eq!(by_depth.iter().map(|d| d.path.as_str()).collect::<Vec<_>>(), ["\\_SB_.PCI0.RP01.PXSX", "\\_SB_.PCI0.RP01", "\\_SB_.PCI0"]);
    }
}
