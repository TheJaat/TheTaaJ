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

use alloc::string::String;
use alloc::vec::Vec;

use aml::{Host, Interpreter, Object};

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
}

/// What a step did, for the log: (path, method, error if it failed).
pub type Done = Vec<(String, &'static str, Option<aml::Error>)>;

/// Every present device with `_PS0`, `_PS3` or `_PRW`.
pub fn devices(aml: &mut Interpreter, host: &mut dyn Host) -> Vec<Powered> {
    let found = aml.devices(host);
    let mut list = Vec::new();
    for d in found.into_iter().filter(|d| d.status & 1 != 0) {
        let has = |aml: &Interpreter, m: &str| aml.get(&alloc::format!("{}.{m}", d.path)).is_some();
        let (ps0, ps3, psw) = (has(aml, "_PS0"), has(aml, "_PS3"), has(aml, "_PSW"));
        let wake = match aml.evaluate(&alloc::format!("{}._PRW", d.path), &[], host) {
            Ok(Object::Package(items)) => match items.as_slice() {
                [Object::Integer(gpe), Object::Integer(deepest), ..] => Some((*gpe as u32, *deepest)),
                _ => None,
            },
            _ => None,
        };
        if ps0 || ps3 || wake.is_some() {
            list.push(Powered { path: d.path, adr: d.adr, ps0, ps3, psw, wake });
        }
    }
    list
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

/// Before sleep state `state`: each device that wakes from it told so
/// (`_PSW(1)`), then every `_PS3`, the deepest paths first.
pub fn to_sleep(aml: &mut Interpreter, host: &mut dyn Host, list: &[Powered], state: u64) -> Done {
    let mut done = Vec::new();
    for d in list.iter().filter(|d| d.psw && d.wake.is_some_and(|(_, deepest)| deepest >= state)) {
        let result = aml.evaluate(&alloc::format!("{}._PSW", d.path), &[Object::Integer(1)], host);
        done.push((d.path.clone(), "_PSW(1)", result.err()));
    }
    let mut order: Vec<&Powered> = list.iter().filter(|d| d.ps3).collect();
    order.sort_by_key(|d| core::cmp::Reverse(depth(&d.path)));
    for d in order {
        let result = aml.evaluate(&alloc::format!("{}._PS3", d.path), &[], host);
        done.push((d.path.clone(), "_PS3", result.err()));
    }
    done
}

/// After the wake: every `_PS0`, parents first, then `_PSW(0)`. The
/// devices in `kept` are left out of the `_PS0`s: another part of the
/// power service keeps their state and puts it back itself - the fans
/// it has switched (fan-shared-2), so a fan that was off before the
/// sleep is not started by the wake, nor its power resource taken from
/// under the count (`acpi_thermal::PowerHolders::restore`).
pub fn to_wake(aml: &mut Interpreter, host: &mut dyn Host, list: &[Powered], kept: &[&str]) -> Done {
    let mut done = Vec::new();
    let mut order: Vec<&Powered> = list.iter().filter(|d| d.ps0 && !kept.contains(&d.path.as_str())).collect();
    order.sort_by_key(|d| depth(&d.path));
    for d in order {
        let result = aml.evaluate(&alloc::format!("{}._PS0", d.path), &[], host);
        done.push((d.path.clone(), "_PS0", result.err()));
    }
    for d in list.iter().filter(|d| d.psw) {
        let result = aml.evaluate(&alloc::format!("{}._PSW", d.path), &[Object::Integer(0)], host);
        done.push((d.path.clone(), "_PSW(0)", result.err()));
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
                Powered { path: "\\_SB_.LID1".into(), adr: None, ps0: false, ps3: false, psw: false, wake: Some((0x0D, 4)) },
                Powered { path: "\\_SB_.PWR1".into(), adr: Some(0x0005_0000), ps0: true, ps3: true, psw: true, wake: Some((0x0E, 3)) },
            ]
        );
        assert_eq!(wake_gpes(&list, 3), [0x0D, 0x0E], "both wake from S3");
        assert_eq!(wake_gpes(&list, 4), [0x0D], "only the lid from S4");
        let done = to_sleep(&mut aml, &mut Nothing, &list, 3);
        assert!(done.iter().all(|(_, _, e)| e.is_none()), "{done:?}");
        assert_eq!(done.iter().map(|(_, m, _)| *m).collect::<Vec<_>>(), ["_PSW(1)", "_PS3"]);
        assert_eq!((int(&mut aml, "\\_SB_.PWR1.PSTA"), int(&mut aml, "\\_SB_.PWR1.WAKE")), (3, 1));
        let done = to_wake(&mut aml, &mut Nothing, &list, &[]);
        assert_eq!(done.iter().map(|(_, m, _)| *m).collect::<Vec<_>>(), ["_PS0", "_PSW(0)"]);
        assert_eq!((int(&mut aml, "\\_SB_.PWR1.PSTA"), int(&mut aml, "\\_SB_.PWR1.WAKE")), (0, 0));
        // To S4 the device does not wake: not told to.
        let done = to_sleep(&mut aml, &mut Nothing, &list, 4);
        assert_eq!(done.iter().map(|(_, m, _)| *m).collect::<Vec<_>>(), ["_PS3"]);
    }

    #[test]
    fn children_sleep_first_and_wake_last() {
        let d = |path: &str| Powered { path: path.into(), adr: None, ps0: true, ps3: true, psw: false, wake: None };
        let list = [d("\\_SB_.PCI0"), d("\\_SB_.PCI0.RP01.PXSX"), d("\\_SB_.PCI0.RP01")];
        let mut by_depth: Vec<&Powered> = list.iter().collect();
        by_depth.sort_by_key(|d| core::cmp::Reverse(depth(&d.path)));
        assert_eq!(by_depth.iter().map(|d| d.path.as_str()).collect::<Vec<_>>(), ["\\_SB_.PCI0.RP01.PXSX", "\\_SB_.PCI0.RP01", "\\_SB_.PCI0"]);
    }
}
