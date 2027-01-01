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
//!
//! Which D-state for the sleep (devpower-4, ACPI 6.5 7.3, `_S1D`-`_S4D`
//! and `_S0W`-`_S4W`): `_SxD` is the highest-powered (shallowest) state
//! the device may be in during Sx - the OS may choose a deeper one; for
//! a device armed to wake, `_SxW` is the deepest it can wake from, and
//! without `_SxW` it must stay in `_SxD`'s state. `target_state` picks
//! the deepest allowed state the device supports; a D1/D2 target runs
//! `_PS1`/`_PS2` and keeps `_PR1`/`_PR2`, D3hot keeps `_PR3`, D3cold
//! nothing (each `_PRx` lists what Dx needs).

use alloc::string::String;
use alloc::vec::Vec;

use aml::{Host, Interpreter, Object};

use crate::acpi_thermal::{self, PowerHolders};

/// A device with power methods or a wake GPE.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Powered {
    pub path: String,
    /// `_ADR`: a PCI function's (device << 16 | function), if it is one.
    pub adr: Option<u64>,
    pub ps0: bool,
    pub ps3: bool,
    /// `_PS1`/`_PS2` (devpower-4): run for a sleep in D1/D2.
    pub ps1: bool,
    pub ps2: bool,
    pub psw: bool,
    /// `_PRW`: its wake GPE (in the FADT's blocks) and the deepest sleep
    /// state it wakes from. None without one, or with a GPE block
    /// device's (a package), which is not used.
    pub wake: Option<(u32, u64)>,
    /// `_PR0`'s power resources: held while the device is in D0
    /// (devpower-3). Empty for a fan: its resources are the fan policy's.
    pub pr0: Vec<String>,
    /// `_PR1`'s and `_PR2`'s (devpower-4): held in D1 / D2. Empty for a
    /// fan, like `pr0`.
    pub pr1: Vec<String>,
    pub pr2: Vec<String>,
    /// `_PR3`'s: held in D3hot. Empty: the device has no D3hot - its D3
    /// is D3cold.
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

    /// Whether it has power resources to switch. Never a fan (its
    /// resources are left out), so a fan's holds - its path in the same
    /// count, the fan policy's - are never let go here.
    fn has_resources(&self) -> bool {
        !(self.pr0.is_empty() && self.pr1.is_empty() && self.pr2.is_empty() && self.pr3.is_empty() && self.wake_power.is_empty())
    }

    /// The D-states it can be put in (ACPI 6.5 2.3, 7.3): D1/D2 with
    /// their `_PSx` or `_PRx`, D3hot with `_PR3`.
    pub fn supports(&self) -> Supports {
        Supports { d1: self.ps1 || !self.pr1.is_empty(), d2: self.ps2 || !self.pr2.is_empty(), d3hot: !self.pr3.is_empty() }
    }

    /// The power resources state `state` needs (`_PRx`; none in D3cold).
    fn resources_for(&self, state: DState) -> &[String] {
        match state {
            DState::D0 => &self.pr0,
            DState::D1 => &self.pr1,
            DState::D2 => &self.pr2,
            DState::D3Hot => &self.pr3,
            DState::D3Cold => &[],
        }
    }
}

/// A device power state (ACPI 6.5 2.3), the highest-powered first: a
/// "deeper" state compares greater.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DState {
    D0,
    D1,
    D2,
    D3Hot,
    D3Cold,
}

impl DState {
    const ALL: [DState; 5] = [DState::D0, DState::D1, DState::D2, DState::D3Hot, DState::D3Cold];

    /// `_SxD`'s or `_SxW`'s value: 0-3, and 4 for D3cold (`_SxW` only -
    /// as a shallowest bound `_SxD`'s 3 is D3hot, D3cold being deeper).
    /// None for anything else: taken as not given.
    fn from_value(value: u64) -> Option<DState> {
        Self::ALL.get(usize::try_from(value).ok()?).copied()
    }
}

/// The D-states a device can be put in besides D0 and D3cold, which
/// every device has (ACPI 6.5 2.3: D3cold is the power taken away).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Supports {
    pub d1: bool,
    pub d2: bool,
    pub d3hot: bool,
}

impl Supports {
    fn has(self, state: DState) -> bool {
        match state {
            DState::D0 | DState::D3Cold => true,
            DState::D1 => self.d1,
            DState::D2 => self.d2,
            DState::D3Hot => self.d3hot,
        }
    }
}

/// The D-state a device goes to for a sleep state Sx (devpower-4, ACPI
/// 6.5 7.3: `_SxD`, `_SxW` and their table of resulting states).
///
/// - `sxd`, `_SxD`: the highest-powered state allowed in Sx. The OS may
///   choose a deeper one, so it is the shallowest bound; without it, D0.
/// - Not armed to wake: the deepest bound is D3cold. "Enter Sx" with
///   `_SxD` 2 is "D2 or D3"; the deepest the device supports is chosen.
/// - Armed (`armed`: `_PRW` says it wakes from Sx, and it is told to):
///   with `sxw`, `_SxW`, the deepest state it can wake from, the bound
///   is `_SxW` ("`_SxD` 2, `_SxW` 3: D2 or D3"; "no `_SxD`, `_SxW` 2:
///   D0, D1 or D2"). With `_SxD` and no `_SxW` it is exactly `_SxD`'s
///   state ("OSPM cannot assume wake ... in any deeper D-state unless
///   specified by a corresponding `_SxW`"). With neither, "OSPM
///   decides": D3hot, devpower-3's choice for a device that wakes -
///   it keeps `_PR3`'s power, D3cold where it has none.
/// - `_SxW` shallower than `_SxD` (firmware contradicting itself): the
///   device must wake from `_SxD`'s state (`_SxD`: "the device must
///   support wake in the D-state returned by this object"), so `_SxD`
///   wins - as Linux does (`acpi_dev_pm_get_state`).
/// - The deepest state in the range the device supports (`supports`)
///   is the target. None in it (an armed device's exact `_SxD` state
///   without its `_PSx` or `_PRx`): the nearest deeper state it
///   supports - shallower than `_SxD` is never allowed, and D3cold
///   always exists.
pub fn target_state(sxd: Option<u64>, sxw: Option<u64>, armed: bool, supports: Supports) -> DState {
    let sxd = sxd.and_then(|v| if v <= 3 { DState::from_value(v) } else { None });
    let sxw = sxw.and_then(DState::from_value);
    let (shallowest, deepest) = match (armed, sxw, sxd) {
        (false, _, _) => (sxd.unwrap_or(DState::D0), DState::D3Cold),
        (true, Some(w), _) => (sxd.unwrap_or(DState::D0), w.max(sxd.unwrap_or(DState::D0))),
        (true, None, Some(d)) => (d, d),
        // D3hot, or D3cold by the fallback below where it has no `_PR3`.
        (true, None, None) => (DState::D3Hot, DState::D3Hot),
    };
    let in_range = DState::ALL.iter().rev().find(|&&s| s >= shallowest && s <= deepest && supports.has(s));
    let deeper = || DState::ALL.iter().find(|&&s| s > deepest && supports.has(s));
    *in_range.or_else(deeper).unwrap_or(&DState::D3Cold)
}

/// `_SxD` and `_SxW` for sleep state `state` (devpower-4): each None
/// where the device has none, or it does not give an integer.
fn sleep_limits(aml: &mut Interpreter, host: &mut dyn Host, path: &str, state: u64) -> (Option<u64>, Option<u64>) {
    let mut read = |kind: char| {
        let method = alloc::format!("{path}._S{state}{kind}");
        if aml.get(&method).is_none() {
            return None;
        }
        acpi_thermal::integer(aml, &method, host)
    };
    let sxd = read('D');
    (sxd, read('W'))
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
        let (ps1, ps2) = (has(aml, "_PS1"), has(aml, "_PS2"));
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
        let pr1 = resources(aml, host, "_PR1");
        let pr2 = resources(aml, host, "_PR2");
        let pr3 = resources(aml, host, "_PR3");
        let wake_power: Vec<String> = if fan {
            Vec::new()
        } else {
            prw_items.into_iter().skip(2).filter_map(|item| match item {
                Object::Name(name) | Object::String(name) => Some(name),
                _ => None,
            }).collect()
        };
        let powered = Powered { path: d.path, adr: d.adr, ps0, ps3, psw, ps1, ps2, wake, pr0, pr1, pr2, pr3, wake_power };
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
/// (`_PSW(1)`); then, the deepest paths first, each device to the
/// D-state `target_state` picks from its `_SxD`/`_SxW` (devpower-4):
/// that state's resources taken (`_PR1`, `_PR2`, `_PR3`; for D0 its
/// `_PR0`, held already), its `_PS1`/`_PS2`/`_PS3` run, then every other
/// resource it held let go - `_OFF` only where no other device or fan
/// holds it (devpower-3). A device armed keeps its `_PRW` resources too;
/// one in D3cold keeps nothing else. Without `_SxD`/`_SxW` a device
/// that does not wake goes to D3cold, one that wakes to D3hot (D3cold
/// without `_PR3`).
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
    let mut order: Vec<&Powered> = list.iter().filter(|d| d.ps1 || d.ps2 || d.ps3 || d.has_resources()).collect();
    order.sort_by_key(|d| core::cmp::Reverse(depth(&d.path)));
    for d in order {
        let (sxd, sxw) = sleep_limits(aml, host, &d.path, state);
        let target = target_state(sxd, sxw, d.wakes_from(state), d.supports());
        if target != DState::D0 {
            for r in d.resources_for(target) {
                take(aml, host, holders, r, &d.path, &mut done);
            }
        }
        let method = match target {
            DState::D0 => None,
            DState::D1 => d.ps1.then_some("_PS1"),
            DState::D2 => d.ps2.then_some("_PS2"),
            DState::D3Hot | DState::D3Cold => d.ps3.then_some("_PS3"),
        };
        if let Some(method) = method {
            let result = aml.evaluate(&alloc::format!("{}.{method}", d.path), &[], host);
            done.push((d.path.clone(), method, result.err()));
        }
        // A fan has no resources here: its holds are the fan policy's.
        if d.has_resources() {
            let mut keep: Vec<&String> = d.resources_for(target).iter().collect();
            if d.wakes_from(state) {
                keep.extend(&d.wake_power);
            }
            release_all_but(aml, host, holders, &d.path, &keep, &mut done);
        }
    }
    done
}

/// After the wake: parents first, each device's `_PR0` resources taken
/// again (`_ON` where `_STA` says off, devpower-3) and then its `_PS0`;
/// then `_PSW(0)`; then each lets go of what it kept for the sleep and
/// does not need in D0 (its `_PR1`/`_PR2`/`_PR3`, its `_PRW` resources,
/// devpower-4) - `_OFF` only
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
    let mut extras: Vec<&Powered> = list.iter().filter(|d| d.has_resources()).collect();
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
                Powered { path: "\\_SB_.LID1".into(), adr: None, ps0: false, ps3: false, psw: false, wake: Some((0x0D, 4)), ..Default::default() },
                Powered { path: "\\_SB_.PWR1".into(), adr: Some(0x0005_0000), ps0: true, ps3: true, psw: true, wake: Some((0x0E, 3)), ..Default::default() },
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
        let d = |path: &str| Powered { path: path.into(), ps0: true, ps3: true, ..Default::default() };
        let list = [d("\\_SB_.PCI0"), d("\\_SB_.PCI0.RP01.PXSX"), d("\\_SB_.PCI0.RP01")];
        let mut by_depth: Vec<&Powered> = list.iter().collect();
        by_depth.sort_by_key(|d| core::cmp::Reverse(depth(&d.path)));
        assert_eq!(by_depth.iter().map(|d| d.path.as_str()).collect::<Vec<_>>(), ["\\_SB_.PCI0.RP01.PXSX", "\\_SB_.PCI0.RP01", "\\_SB_.PCI0"]);
    }

    #[test]
    fn the_d_state_for_a_sleep_by_sxd_and_sxw() {
        use DState::*;
        let none = Supports::default();
        let all = Supports { d1: true, d2: true, d3hot: true };
        let d2 = Supports { d2: true, ..none };
        let d3hot = Supports { d3hot: true, ..none };
        // Not armed: as deep as it goes, whatever _SxD (the highest-powered allowed) says.
        assert_eq!(target_state(None, None, false, none), D3Cold, "no _SxD: D3");
        assert_eq!(target_state(None, None, false, all), D3Cold);
        assert_eq!(target_state(Some(2), None, false, d2), D3Cold, "_S3D 2: D2 or D3 - the deeper");
        assert_eq!(target_state(Some(2), Some(2), false, all), D3Cold, "_SxW only bounds a device armed to wake");
        // Armed, neither: OSPM decides - D3hot where it has _PR3, else D3cold (devpower-3's).
        assert_eq!(target_state(None, None, true, d3hot), D3Hot);
        assert_eq!(target_state(None, None, true, none), D3Cold);
        // Armed, _SxD and no _SxW: exactly _SxD's state.
        assert_eq!(target_state(Some(2), None, true, all), D2);
        assert_eq!(target_state(Some(0), None, true, all), D0, "_SxD 0 without _SxW: it wakes only from D0 (Linux takes 0 as no bound; the specification does not)");
        assert_eq!(target_state(Some(1), None, true, all), D1);
        // Armed, _SxW 2: up to D2, the deepest it supports.
        assert_eq!(target_state(None, Some(2), true, all), D2);
        assert_eq!(target_state(None, Some(2), true, Supports { d1: true, ..none }), D1);
        assert_eq!(target_state(None, Some(2), true, d3hot), D0, "D0, D1 or D2: only D0 it has");
        // _SxD 2, _SxW 3: D2 or D3 - D3hot if it has it, else (D3cold too deep) D2.
        assert_eq!(target_state(Some(2), Some(3), true, all), D3Hot);
        assert_eq!(target_state(Some(2), Some(3), true, d2), D2);
        assert_eq!(target_state(Some(2), Some(4), true, d2), D3Cold, "_SxW 4: it wakes from D3cold");
        // _SxW shallower than _SxD: it must wake from _SxD's state - _SxD wins.
        assert_eq!(target_state(Some(2), Some(1), true, all), D2);
        // Methods missing: the nearest deeper state it has, never shallower than _SxD.
        assert_eq!(target_state(Some(2), None, true, d3hot), D3Hot, "no D2: D3hot");
        assert_eq!(target_state(Some(2), None, true, none), D3Cold, "no D2, no D3hot: D3cold");
        assert_eq!(target_state(Some(1), Some(2), true, d3hot), D3Hot, "nothing in D1..D2: the next deeper");
        assert_eq!(target_state(Some(3), None, true, none), D3Cold, "_SxD 3 without _PR3");
        // Values out of range are not taken.
        assert_eq!(target_state(Some(4), None, true, d3hot), D3Hot, "_SxD has no 4");
        assert_eq!(target_state(None, Some(9), true, all), D3Hot);
    }

    #[test]
    fn a_fans_holds_are_not_let_go_by_its_ps3() {
        // devpower-3 let go every hold of each device it put to D3 - a
        // fan with _PS3 too, whose holds (its path in the same count)
        // are the fan policy's: PFAN would have been turned off before
        // the sleep and not put back by the restore after the wake.
        let fan = Powered { path: "\\_SB_.FAN0".into(), ps0: true, ps3: true, ..Default::default() };
        let mut holders = PowerHolders::default();
        holders.hold("\\_SB_.PFAN", "\\_SB_.FAN0");
        let mut aml = Interpreter::new();
        let done = to_sleep(&mut aml, &mut Nothing, &[fan], 3, &mut holders);
        assert_eq!(done.iter().map(|(_, m, _)| *m).collect::<Vec<_>>(), ["_PS3"], "no _OFF");
        assert_eq!(holders.held_by("\\_SB_.FAN0"), ["\\_SB_.PFAN"]);
    }
}
