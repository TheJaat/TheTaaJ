//! Firmware that is odd, not broken: methods that are missing, that
//! answer with the wrong type or fail, devices with half of what the
//! specification asks for. Each reader must say "not known" and go on.
//! The tables are made here, byte by byte (ACPI 6.5, 20.2), as the
//! testdata's, from tools/fake-ssdt.py, are whole ones.

extern crate std;

use crate::{acpi_battery, acpi_cstate, acpi_ec, acpi_gpe, acpi_lid, acpi_power, acpi_pstate, acpi_thermal, hibernate, i2c_hid};
use alloc::string::String;
use alloc::vec::Vec;
use aml::{Host, Interpreter, Object};

/// No machine: these tables have no regions.
struct Nothing;
impl Host for Nothing {
    fn read(&mut self, space: u8, _: u64, _: u8) -> Result<u64, aml::Error> {
        Err(aml::Error::Host(space))
    }
    fn write(&mut self, space: u8, _: u64, _: u8, _: u64) -> Result<(), aml::Error> {
        Err(aml::Error::Host(space))
    }
}

fn joined(parts: &[Vec<u8>]) -> Vec<u8> {
    parts.concat()
}

/// PkgLength and what it counts, in its two-byte form.
fn sized(body: Vec<u8>) -> Vec<u8> {
    let n = body.len() + 2;
    assert!(n < 4096);
    let mut out = std::vec![0x40 | (n & 0xF) as u8, (n >> 4) as u8];
    out.extend(body);
    out
}

fn int(v: u64) -> Vec<u8> {
    let mut out = std::vec![0x0E];
    out.extend(v.to_le_bytes());
    out
}

fn string(s: &str) -> Vec<u8> {
    let mut out = std::vec![0x0D];
    out.extend(s.as_bytes());
    out.push(0);
    out
}

fn package(items: &[Vec<u8>]) -> Vec<u8> {
    let mut body = std::vec![items.len() as u8];
    body.extend(items.concat());
    let mut out = std::vec![0x12];
    out.extend(sized(body));
    out
}

fn name(n: &str, value: Vec<u8>) -> Vec<u8> {
    let mut out = std::vec![0x08];
    out.extend(n.as_bytes());
    out.extend(value);
    out
}

/// `Method (n) { Return (NONE) }`: a name nothing defines - it fails.
fn failing(n: &str) -> Vec<u8> {
    let mut out = std::vec![0x14];
    out.extend(sized([n.as_bytes(), &[0], &[0xA4], b"NONE"].concat()));
    out
}

/// `Method (n) {}`: nothing done, nothing returned.
fn empty(n: &str) -> Vec<u8> {
    let mut out = std::vec![0x14];
    out.extend(sized([n.as_bytes(), &[0]].concat()));
    out
}

fn device(n: &str, parts: &[Vec<u8>]) -> Vec<u8> {
    let mut out = std::vec![0x5B, 0x82];
    out.extend(sized([n.as_bytes(), &joined(parts)].concat()));
    out
}

fn zone(n: &str, parts: &[Vec<u8>]) -> Vec<u8> {
    let mut out = std::vec![0x5B, 0x85];
    out.extend(sized([n.as_bytes(), &joined(parts)].concat()));
    out
}

/// An SSDT with `parts` in `\_SB`, loaded.
fn firmware(parts: &[Vec<u8>]) -> Interpreter {
    let mut table = b"SSDT\0\0\0\0\x02\0TAAJ  ODDTABLE".to_vec();
    table.resize(36, 0);
    table.push(0x10);
    table.extend(sized([&b"\\_SB_"[..], &joined(parts)].concat()));
    let length = (table.len() as u32).to_le_bytes();
    table[4..8].copy_from_slice(&length);
    table[9] = 0u8.wrapping_sub(table.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)));
    let mut aml = Interpreter::new();
    aml.load(&table, &mut Nothing).expect("the made table loads");
    aml
}

#[test]
fn batteries_that_say_little() {
    let hid = || name("_HID", string("PNP0C0A"));
    let mut aml = firmware(&[
        // A battery by a string _HID, its bay empty.
        device("BAT0", &[hid(), name("_STA", int(0x0F))]),
        // No _STA (there, then), and nothing else.
        device("BAT1", &[hid()]),
        // In mAh (unit 1), by _BIF, its _BST not a package; the model
        // not a string.
        device(
            "BAT2",
            &[hid(), name("_BIF", package(&[int(1), int(5000), int(4000), int(1), int(12000), int(0), int(0), int(0), int(0), int(7)])), name("_BST", int(0))],
        ),
        // In mAh with a design voltage of 0 (battery-trip-1): its
        // capacities unknown, and nothing to turn a trip back with.
        device("BAT4", &[hid(), name("_BIF", package(&[int(1), int(5000), int(4000), int(1), int(0)]))]),
        // A power unit that is no number, with a voltage: counted as
        // mWh (`to_mwh`), so nothing turned into mAh either.
        device("BAT5", &[hid(), name("_BIF", package(&[string("?"), int(5000), int(4000), int(1), int(11000)]))]),
        // By _BIX (a revision first), in mWh; one field not a number.
        device(
            "BAT3",
            &[
                hid(),
                name("_BIX", package(&[int(0), int(0), int(50000), string("?"), int(1), int(11000)])),
                name("_BST", package(&[int(5), int(9000), int(1000)])),
            ],
        ),
        device("ADP0", &[name("_HID", string("ACPI0003")), name("_PSR", string("on"))]),
        // A device whose _HID cannot be read is no battery.
        device("DEV0", &[failing("_HID")]),
    ]);
    let host = &mut Nothing;
    assert_eq!(acpi_battery::batteries(&mut aml, host), ["\\_SB_.BAT0", "\\_SB_.BAT1", "\\_SB_.BAT2", "\\_SB_.BAT3", "\\_SB_.BAT4", "\\_SB_.BAT5"]);

    let gone = acpi_battery::read(&mut aml, "\\_SB_.BAT0", host);
    assert_eq!((gone.present, gone.state_text()), (false, "not in its bay"));

    let silent = acpi_battery::read(&mut aml, "\\_SB_.BAT1", host);
    assert!(silent.present);
    assert_eq!((silent.design, silent.full, silent.remaining, silent.percent()), (None, None, None, None));
    assert_eq!(silent.state_text(), "full, or neither charging nor discharging");

    let mah = acpi_battery::read(&mut aml, "\\_SB_.BAT2", host);
    assert_eq!((mah.design, mah.full, mah.model.as_str()), (Some(60000), Some(48000), ""), "5000 and 4000 mAh at 12 V");
    // battery-trip-1: its _BTP trip turned back into mAh at 12 V.
    assert_eq!(mah.mah_voltage, Some(12000));
    assert_eq!(acpi_battery::in_own_units(&mah, 24000), 2000);
    let no_volts = acpi_battery::read(&mut aml, "\\_SB_.BAT4", host);
    assert_eq!((no_volts.full, no_volts.mah_voltage), (Some(0), None), "0 V: no mAh to turn back into");
    let no_unit = acpi_battery::read(&mut aml, "\\_SB_.BAT5", host);
    assert_eq!((no_unit.full, no_unit.mah_voltage), (Some(4000), None));

    let low = acpi_battery::read(&mut aml, "\\_SB_.BAT3", host);
    assert_eq!((low.design, low.full, low.rate, low.remaining), (Some(50000), None, Some(9000), Some(1000)));
    assert_eq!(low.mah_voltage, None, "in mWh");
    assert_eq!(low.state_text(), "discharging, critical");

    assert_eq!(acpi_battery::online(&mut aml, "\\_SB_.ADP0", host), None, "a _PSR that is no number");
    // A rate, but neither charging nor discharging: no time to tell.
    let idle = acpi_battery::Battery { present: true, full: Some(10), remaining: Some(5), rate: Some(1), ..Default::default() };
    assert_eq!(acpi_battery::summary(&[idle], None).minutes, acpi_battery::Summary::NOT_KNOWN);
}

#[test]
fn p_states_without_what_goes_with_them() {
    let pss = || name("_PSS", package(&[package(&[int(800), int(1000), int(10), int(10), int(0x800), int(0x800)])]));
    // ResourceTemplate registers: the CPU's MSRs.
    let msr = || {
        let mut out = std::vec![0x11];
        out.extend(sized([&[0x0A, 17][..], &[0x82, 12, 0, 0x7F, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x79, 0]].concat()));
        out
    };
    let pct = || name("_PCT", package(&[msr(), msr()]));
    let psd = |words: &[u64]| name("_PSD", package(&[package(&words.iter().map(|w| int(*w)).collect::<Vec<_>>())]));
    let mut aml = firmware(&[
        device("CPU0", &[pss()]),
        device("CPU1", &[pss(), pct()]),
        device("CPU2", &[pss(), pct(), name("_PPC", string("1"))]),
        device("CPU3", &[pss(), pct(), failing("_PPC")]),
        device("CPU4", &[psd(&[5, 0, 2, acpi_pstate::HW_ALL, 4])]),
        device("CPU5", &[failing("_PSD")]),
        device("CPU6", &[name("_PSD", int(1))]),
        device("CPU7", &[failing("_CST")]),
    ]);
    let host = &mut Nothing;
    let mut read = |cpu: &str| acpi_pstate::read(&mut aml, cpu, host).expect("it has a _PSS");
    assert_eq!(read("\\_SB_.CPU0").unwrap_err(), "_PSS without _PCT");
    assert_eq!(read("\\_SB_.CPU1").unwrap().limit, 0, "no _PPC: all allowed");
    assert_eq!(read("\\_SB_.CPU2").unwrap_err(), "_PPC is not an integer");
    assert!(read("\\_SB_.CPU3").unwrap_err().starts_with("_PPC: "));

    let mut read = |cpu: &str| acpi_pstate::read_psd(&mut aml, cpu, host);
    assert_eq!(read("\\_SB_.CPU0"), None, "no _PSD: each CPU its own");
    assert_eq!(read("\\_SB_.CPU4"), Some(Ok(acpi_pstate::Dependency { domain: 2, coordination: acpi_pstate::HW_ALL, processors: 4 })));
    assert!(read("\\_SB_.CPU5").unwrap().unwrap_err().starts_with("_PSD: "));
    assert_eq!(read("\\_SB_.CPU6").unwrap().unwrap_err(), "_PSD is not a package");

    assert!(acpi_cstate::read(&mut aml, "\\_SB_.CPU7", host).unwrap().is_err(), "a _CST that fails");

    // A control register in no space the kernel knows: said, and refused.
    let p = acpi_pstate::PStates { control: acpi_pstate::Register::Unknown { space: 3 }, status: acpi_pstate::Register::FixedHardware, states: Vec::new(), limit: 0 };
    assert_eq!(acpi_pstate::kernel_table(&p).unwrap_err(), "control unknown (space 0x3) - not the kernel's to write");
}

#[test]
fn fans_by_device_state_and_by_two_resources() {
    let fan = "\\_SB_.FAN0";
    let mut aml = firmware(&[
        // No _PR0: _PS0 and _PS3 switch it, and it does not say its state.
        device("FAN0", &[empty("_PS0"), empty("_PS3")]),
        // Two power resources (devices here: only their methods count),
        // and one thing in the list that is no name.
        device("RES0", &[empty("_ON_"), empty("_OFF"), name("_STA", int(1))]),
        device("RES1", &[empty("_ON_"), empty("_OFF"), name("_STA", int(0))]),
        device("FAN1", &[name("_PR0", package(&[string("\\_SB_.RES0"), int(9), string("\\_SB_.RES1")]))]),
        zone("TZ00", &[name("_TMP", int(3000)), name("_CRT", string("hot")), name("_AC0", int(3100))]),
    ]);
    let host = &mut Nothing;
    let holders = &mut acpi_thermal::PowerHolders::default();
    assert_eq!(acpi_thermal::set_fan(&mut aml, fan, true, holders, host).as_deref(), Ok("\\_SB_.FAN0._PS0"));
    assert_eq!(acpi_thermal::set_fan(&mut aml, fan, false, holders, host).as_deref(), Ok("\\_SB_.FAN0._PS3"));
    assert_eq!(acpi_thermal::fan_on(&mut aml, fan, host), None);
    assert_eq!(acpi_thermal::set_fan(&mut aml, "\\_SB_.FAN1", true, holders, host).as_deref(), Ok("\\_SB_.RES0._ON_, \\_SB_.RES1._ON_"));
    assert_eq!(acpi_thermal::fan_on(&mut aml, "\\_SB_.FAN1", host), Some(false), "one of its two resources is off");
    let zone = acpi_thermal::read(&mut aml, "\\_SB_.TZ00", host);
    assert_eq!((zone.temperature, zone.critical, &zone.active[..]), (Some(3000), None, &[(3100, Vec::new())][..]), "a trip with no _AL0: no fans");
}

#[test]
fn a_zones_polling_and_passive_constants() {
    let mut aml = firmware(&[
        zone("TZ00", &[name("_TMP", int(3000)), name("_TZP", int(150)), name("_TC1", int(4)), name("_TC2", int(3)), name("_TSP", int(20)), name("_PSV", int(3632))]),
        // _TZP 0 (notified); a _TC1 that is no number, a _TSP that fails.
        zone("TZ01", &[name("_TMP", int(3000)), name("_TZP", int(0)), name("_TC1", string("4")), failing("_TSP")]),
        // None of them.
        zone("TZ02", &[name("_TMP", int(3000))]),
    ]);
    let host = &mut Nothing;
    let z0 = acpi_thermal::read(&mut aml, "\\_SB_.TZ00", host);
    assert_eq!((z0.polling, z0.tc1, z0.tc2, z0.sample, z0.passive), (Some(150), Some(4), Some(3), Some(20), Some(3632)));
    assert_eq!((z0.period(false, 100), z0.period(true, 100)), (1500, 200), "15 s; every 2 s while slowed");
    let z1 = acpi_thermal::read(&mut aml, "\\_SB_.TZ01", host);
    assert_eq!((z1.polling, z1.tc1, z1.tc2, z1.sample), (Some(0), None, None, None));
    assert_eq!(z1.period(true, 100), acpi_thermal::POLL_SAFETY_S * 100, "notified: the safety poll; no formula without its constants");
    let z2 = acpi_thermal::read(&mut aml, "\\_SB_.TZ02", host);
    assert_eq!((z2.polling, z2.period(false, 100)), (None, acpi_thermal::POLL_DEFAULT_S * 100));
}

#[test]
fn a_fan_in_two_levels_is_on_if_either_wants_it() {
    let fan = || String::from("\\_SB_.FAN0");
    let zone = |t, passive| acpi_thermal::Zone { path: "z".into(), temperature: Some(t), passive, active: std::vec![(3300, std::vec![fan()]), (3100, std::vec![fan()])], ..Default::default() };
    let mut p = acpi_thermal::Policy::default();
    use acpi_thermal::Action::Fan;
    assert_eq!(p.step(&zone(3000, None)), [Fan(fan(), false)]);
    assert_eq!(p.step(&zone(3150, None)), [Fan(fan(), true)], "over the cooler trip only");
    assert!(p.step(&zone(3350, None)).is_empty(), "over both: on already");
    assert_eq!(p.step(&zone(2900, None)), [Fan(fan(), false)]);
}

#[test]
fn a_fan_two_zones_list_runs_as_the_hotter_asks() {
    // fan-shared-1: zones A and B both list FAN0 (on/off). Each policy
    // keeps its own hysteresis; the fan is on while either wants it.
    let fan = || String::from("\\_SB_.FAN0");
    let zone = |path: &str, t| acpi_thermal::Zone { path: path.into(), temperature: Some(t), active: std::vec![(3300, std::vec![fan()])], ..Default::default() };
    let (mut a, mut b) = (acpi_thermal::Policy::default(), acpi_thermal::Policy::default());
    let mut demands = acpi_thermal::Demands::default();
    // A look: each zone due read, its changes told, then the result.
    let mut look = |ta: u64, tb: u64| {
        for (policy, path, t) in [(&mut a, "A", ta), (&mut b, "B", tb)] {
            for action in policy.step(&zone(path, t)) {
                let acpi_thermal::Action::Fan(_, on) = action else { panic!("{action:?}") };
                demands.set(path, on.then_some(0), t);
            }
        }
        demands.result("B").map(|(want, by, t)| (want.is_some(), String::from(by), t))
    };
    assert_eq!(look(3000, 3000), Some((false, "B".into(), 3000)), "both cool: off, said by the zone just read");
    assert_eq!(look(3400, 3000), Some((true, "A".into(), 3400)), "A hot, B cool: on, A named - B's off does not win by being read last");
    assert_eq!(look(3400, 3000), Some((true, "A".into(), 3400)), "the same next look: no flapping");
    assert_eq!(look(3290, 3000), Some((true, "A".into(), 3400)), "A within its hysteresis: says nothing, still holds it on");
    assert_eq!(look(3270, 3350), Some((true, "B".into(), 3350)), "A cooled as B heated in one look: on throughout, now B's");
    assert_eq!(look(3270, 3000), Some((false, "B".into(), 3000)), "both cool: off");
}

#[test]
fn a_variable_fan_two_zones_list_runs_at_the_fastest_asked() {
    // fan-shared-1: zone A lists FAN0 in one level, zone B in three; the
    // speeds compared as FanSpeeds::speed, not as each zone's rank.
    let state = |control: u64, rpm: u64| package(&[int(control), int(0xFFFF_FFFF), int(rpm), int(300), int(rpm / 2)]);
    let mut aml = firmware(&[device("FAN0", &[name("_FPS", package(&[int(0), state(0, 0), state(1, 1800), state(2, 3600), state(3, 5400)])), name("LVL_", int(0)), fsl_storing()])]);
    let speeds = acpi_thermal::read_fan_speeds(&mut aml, "\\_SB_.FAN0", &mut Nothing).unwrap().unwrap();
    let mut demands = acpi_thermal::Demands::default();
    let level = |d: &acpi_thermal::Demands, current| d.result(current).map(|(want, by, _)| (speeds.control(want), String::from(by)));
    demands.set("B", speeds.speed(Some((2, 3))), 3150); // B's coolest level: state 1
    assert_eq!(level(&demands, "B"), Some((1, "B".into())));
    demands.set("A", speeds.speed(Some((0, 1))), 3600); // A's only level: the fastest
    assert_eq!(level(&demands, "A"), Some((3, "A".into())));
    assert_eq!(level(&demands, "B"), Some((3, "A".into())), "B read after: A still sets it");
    demands.set("B", speeds.speed(Some((0, 3))), 3600); // B at its hottest too: a tie
    assert_eq!(level(&demands, "B"), Some((3, "B".into())), "a tie names the zone just read");
    demands.set("A", speeds.speed(None), 3000);
    demands.set("B", speeds.speed(Some((1, 3))), 3350);
    assert_eq!(level(&demands, "A"), Some((2, "B".into())), "A off: B's middle level");
    demands.set("B", speeds.speed(None), 3000);
    assert_eq!(demands.result("B"), Some((None, "B", 3000)), "none on: the slowest, then off");
    assert_eq!(speeds.control(None), 0);
}

#[test]
fn one_zone_alone_is_driven_as_before() {
    // fan-shared-1: a fan listed by one zone (every QEMU boot) - the
    // result is that zone's own demand, the zone named, at every step;
    // and FanSpeeds::level is control(speed) for every demand.
    let fan = || String::from("\\_SB_.FAN0");
    let zone = |t| acpi_thermal::Zone { path: "\\_TZ_.TZ00".into(), temperature: Some(t), active: std::vec![(3300, std::vec![fan()]), (3100, std::vec![fan()])], ..Default::default() };
    let mut p = acpi_thermal::Policy::default();
    let mut demands = acpi_thermal::Demands::default();
    for t in [3000, 3150, 3350, 3320, 2900, 3700] {
        for action in p.step(&zone(t)) {
            let acpi_thermal::Action::Fan(_, on) = action else { panic!("{action:?}") };
            demands.set("\\_TZ_.TZ00", on.then_some(0), t);
            assert_eq!(demands.result("\\_TZ_.TZ00"), Some((on.then_some(0), "\\_TZ_.TZ00", t)));
        }
    }
    let state = |control: u64, rpm: u64| acpi_thermal::FanState { control, trip: 0xFFFF_FFFF, rpm, noise: 0, milliwatts: 0 };
    for speeds in [
        acpi_thermal::FanSpeeds { fine_grain: false, step: 1, states: std::vec![state(5, 0), state(7, 900), state(6, 1800), state(9, 2700)], low_speed_notify: false },
        acpi_thermal::FanSpeeds { fine_grain: false, step: 1, states: std::vec![state(4, 1000)], low_speed_notify: false },
        acpi_thermal::FanSpeeds { fine_grain: true, step: 3, states: Vec::new(), low_speed_notify: false },
    ] {
        for n in 1..=4 {
            for r in 0..=n {
                let d = Some((r, n));
                assert_eq!(speeds.level(d), speeds.control(speeds.speed(d)));
            }
        }
        assert_eq!(speeds.level(None), speeds.control(speeds.speed(None)));
    }
    assert_eq!([None, Some((2, 3)), Some((1, 3)), Some((0, 3))].map(|d| acpi_thermal::FanSpeeds { fine_grain: false, step: 1, states: std::vec![state(5, 0), state(7, 900), state(6, 1800), state(9, 2700)], low_speed_notify: false }.level(d)), [5, 7, 6, 9], "states by speed, not by control");
}

/// `Method (NAME) { Store (One/Zero, _STA) }`: a power resource that
/// remembers whether it is on.
fn sets_sta(method: &str, on: bool) -> Vec<u8> {
    let mut out = std::vec![0x14];
    out.extend(sized([method.as_bytes(), &[0x00, 0x70, u8::from(on)], b"_STA"].concat()));
    out
}

#[test]
fn a_power_resource_two_fans_share_stays_on_while_either_needs_it() {
    // fan-shared-1: FAN0 and FAN1 both name PFAN in _PR0. Switching one
    // off must not run PFAN._OFF while the other is on.
    let pr0 = || name("_PR0", package(&[string("\\_SB_.PFAN")]));
    let mut aml = firmware(&[device("PFAN", &[name("_STA", int(0)), sets_sta("_ON_", true), sets_sta("_OFF", false)]), device("FAN0", &[pr0()]), device("FAN1", &[pr0()])]);
    let host = &mut Nothing;
    let holders = &mut acpi_thermal::PowerHolders::default();
    let mut set = |aml: &mut Interpreter, fan: &str, on| acpi_thermal::set_fan(aml, fan, on, holders, host).unwrap();
    // The first readings: both off, nobody holds it - _OFF run for each, as before.
    assert_eq!(set(&mut aml, "\\_SB_.FAN0", false), "\\_SB_.PFAN._OFF");
    assert_eq!(set(&mut aml, "\\_SB_.FAN1", false), "\\_SB_.PFAN._OFF");
    assert_eq!(set(&mut aml, "\\_SB_.FAN0", true), "\\_SB_.PFAN._ON_");
    assert_eq!(set(&mut aml, "\\_SB_.FAN1", true), "\\_SB_.PFAN on already, for \\_SB_.FAN0");
    assert_eq!(set(&mut aml, "\\_SB_.FAN0", false), "\\_SB_.PFAN kept on, for \\_SB_.FAN1");
    assert_eq!(acpi_thermal::fan_on(&mut aml, "\\_SB_.FAN1", &mut Nothing), Some(true), "FAN1 still running");
    assert_eq!(set(&mut aml, "\\_SB_.FAN0", true), "\\_SB_.PFAN on already, for \\_SB_.FAN1");
    assert_eq!(set(&mut aml, "\\_SB_.FAN1", false), "\\_SB_.PFAN kept on, for \\_SB_.FAN0");
    assert_eq!(set(&mut aml, "\\_SB_.FAN0", false), "\\_SB_.PFAN._OFF", "the last one off");
    assert_eq!(acpi_thermal::fan_on(&mut aml, "\\_SB_.FAN1", &mut Nothing), Some(false));
    assert_eq!(set(&mut aml, "\\_SB_.FAN0", true), "\\_SB_.PFAN._ON_", "on again from nobody");
}

/// `Method (NAME) { Store (One/Zero, TARGET) }`.
fn stores(method: &str, on: bool, target: &str) -> Vec<u8> {
    let mut out = std::vec![0x14];
    out.extend(sized([method.as_bytes(), &[0x00, 0x70, u8::from(on)], target.as_bytes()].concat()));
    out
}

#[test]
fn a_wake_puts_back_exactly_the_resources_fans_hold() {
    // fan-shared-2: FAN0 and FAN1 share PFAN, FAN2 alone has PFN2, and
    // FAN3 has no resources but _PS0/_PS3 (so devpower-2 lists it;
    // PSTA 0 in D0, 1 in D3).
    // ACPI fans (PNP0C0B): since devpower-3 acpi_power lists devices
    // with _PR0 too, but never a fan's resources (the fan policy's).
    let pr0 = |r: &str| name("_PR0", package(&[string(r)]));
    let fan = || name("_HID", string("PNP0C0B"));
    let resource = |n: &str| device(n, &[name("_STA", int(0)), sets_sta("_ON_", true), sets_sta("_OFF", false)]);
    let mut aml = firmware(&[
        resource("PFAN"),
        resource("PFN2"),
        device("FAN0", &[fan(), pr0("\\_SB_.PFAN")]),
        device("FAN1", &[fan(), pr0("\\_SB_.PFAN")]),
        device("FAN2", &[fan(), pr0("\\_SB_.PFN2")]),
        device("FAN3", &[name("PSTA", int(1)), stores("_PS0", false, "PSTA"), stores("_PS3", true, "PSTA")]),
    ]);
    let host = &mut Nothing;
    let holders = &mut acpi_thermal::PowerHolders::default();
    let sta = |aml: &mut Interpreter, path: &str| match aml.evaluate(path, &[], &mut Nothing) {
        Ok(Object::Integer(n)) => n,
        other => panic!("{path}: {other:?}"),
    };
    // Before the sleep: FAN0 and FAN1 on (PFAN held twice), FAN2 off.
    acpi_thermal::set_fan(&mut aml, "\\_SB_.FAN2", false, holders, host).unwrap();
    acpi_thermal::set_fan(&mut aml, "\\_SB_.FAN0", true, holders, host).unwrap();
    acpi_thermal::set_fan(&mut aml, "\\_SB_.FAN1", true, holders, host).unwrap();
    assert!(holders.holds("\\_SB_.FAN0") && holders.holds("\\_SB_.FAN1") && !holders.holds("\\_SB_.FAN2"));
    assert!(holders.restore(&mut aml, host).is_empty(), "awake, all as held: nothing to do");
    // FAN3 switched off by power (by its _PS3), then the sleep: S3 takes the power from every resource.
    acpi_thermal::set_fan(&mut aml, "\\_SB_.FAN3", false, holders, host).unwrap();
    let list = acpi_power::devices(&mut aml, host);
    assert_eq!(list.iter().map(|d| d.path.as_str()).collect::<Vec<_>>(), ["\\_SB_.FAN3"]);
    acpi_power::to_sleep(&mut aml, host, &list, 3, holders);
    aml.evaluate("\\_SB_.PFAN._OFF", &[], host).unwrap();
    assert_eq!((sta(&mut aml, "\\_SB_.PFAN._STA"), sta(&mut aml, "\\_SB_.PFN2._STA")), (0, 0));
    // The wake: devpower-2's _PS0s leave the fan power keeps, and the
    // count puts back what it held - PFAN, not PFN2 (FAN2 was off).
    let done = acpi_power::to_wake(&mut aml, host, &list, &["\\_SB_.FAN3"], holders);
    assert!(done.is_empty(), "FAN3 was off: not started by the wake ({done:?})");
    assert_eq!(sta(&mut aml, "\\_SB_.FAN3.PSTA"), 1, "still in D3");
    let ran = holders.restore(&mut aml, host);
    assert_eq!(ran, [(String::from("\\_SB_.PFAN._ON_"), None)], "once, for both fans");
    assert_eq!((sta(&mut aml, "\\_SB_.PFAN._STA"), sta(&mut aml, "\\_SB_.PFN2._STA")), (1, 0));
    assert!(holders.restore(&mut aml, host).is_empty(), "on again: not run twice");
    // The count is as before the sleep: FAN0 off keeps it on for FAN1.
    assert_eq!(acpi_thermal::set_fan(&mut aml, "\\_SB_.FAN0", false, holders, host).unwrap(), "\\_SB_.PFAN kept on, for \\_SB_.FAN1");
    // Without `kept`, as devpower-2 did: the off fan started by the wake.
    let done = acpi_power::to_wake(&mut aml, host, &list, &[], holders);
    assert_eq!(done.iter().map(|(p, m, _)| (p.as_str(), *m)).collect::<Vec<_>>(), [("\\_SB_.FAN3", "_PS0")]);
    assert_eq!(sta(&mut aml, "\\_SB_.FAN3.PSTA"), 0);
}

#[test]
fn devices_power_resources_shared_with_a_fan_and_each_other_across_a_sleep() {
    // devpower-3: DEVA has _PR0 (PSHR) and _PR3 (PA3R); DEVB has
    // _PR0 (PSHR, PBR_), no _PR3 (D3cold), and wakes the machine from S3
    // (_PRW GPE 0x0E with PWKR, _PSW); DEVB.DEVC has only _PR0 (PBR_);
    // FAN0, an ACPI fan, also names PSHR. PSHR and PBR_ are on at the
    // start (the firmware left the devices in D0), PA3R and PWKR off.
    // Since devpower-4 DEVA, which does not wake, goes to D3cold - the
    // deepest it may (it has no _S3D) - so PA3R is not taken; the D3hot
    // and D2 cases are `a_sleep_state_by_s3d_and_s3w`.
    let resource = |n: &str, on: bool| device(n, &[name("_STA", int(u64::from(on))), sets_sta("_ON_", true), sets_sta("_OFF", false)]);
    let names = |items: &[&str]| package(&items.iter().map(|r| string(r)).collect::<Vec<_>>());
    // Method (_PSW, 1) { Store (Arg0, WAKE) }
    let psw = [&[0x14u8][..], &sized([&b"_PSW"[..], &[0x01, 0x70, 0x68], b"WAKE"].concat())].concat();
    let d_state = || [name("PSTA", int(0)), stores("_PS0", false, "PSTA"), stores("_PS3", true, "PSTA")];
    let mut deva = std::vec![name("_HID", string("ODD0A00")), name("_PR0", names(&["\\_SB_.PSHR"])), name("_PR3", names(&["\\_SB_.PA3R"]))];
    deva.extend(d_state());
    let devc = device("DEVC", &[name("_ADR", int(0)), name("_PR0", names(&["\\_SB_.PBR_"]))]);
    let mut devb = std::vec![name("_HID", string("ODD0B00")), name("_PR0", names(&["\\_SB_.PSHR", "\\_SB_.PBR_"])), name("WAKE", int(0)), psw];
    devb.push(name("_PRW", package(&[int(0x0E), int(3), string("\\_SB_.PWKR")])));
    devb.extend(d_state());
    devb.push(devc);
    let mut aml = firmware(&[
        resource("PSHR", true),
        resource("PBR_", true),
        resource("PA3R", false),
        resource("PWKR", false),
        device("DEVA", &deva),
        device("DEVB", &devb),
        device("FAN0", &[name("_HID", string("PNP0C0B")), name("_PR0", names(&["\\_SB_.PSHR"]))]),
    ]);
    let host = &mut Nothing;
    let int_at = |aml: &mut Interpreter, path: &str| match aml.evaluate(path, &[], &mut Nothing) {
        Ok(Object::Integer(n)) => n,
        other => panic!("{path}: {other:?}"),
    };
    let on = |aml: &mut Interpreter| ["PSHR", "PBR_", "PA3R", "PWKR"].map(|r| int_at(aml, &std::format!("\\_SB_.{r}._STA")));
    let steps = |done: &acpi_power::Done| done.iter().map(|(p, m, e)| {
        assert!(e.is_none(), "{p}.{m}: {e:?}");
        std::format!("{p}.{m}")
    }).collect::<Vec<_>>();

    let list = acpi_power::devices(&mut aml, host);
    let found: Vec<_> = list.iter().map(|d| (d.path.as_str(), d.pr0.len(), d.pr3.len(), d.wake_power.as_slice())).collect();
    assert_eq!(
        found,
        [
            ("\\_SB_.DEVA", 1, 1, &[][..]),
            ("\\_SB_.DEVB", 2, 0, &[String::from("\\_SB_.PWKR")][..]),
            ("\\_SB_.DEVB.DEVC", 1, 0, &[][..]),
        ],
        "the fan's _PR0 is the fan policy's: a fan without methods is not listed at all"
    );
    let holders = &mut acpi_thermal::PowerHolders::default();
    acpi_power::hold_at_start(&mut aml, host, &list, holders);
    assert_eq!(holders.held_by("\\_SB_.DEVB"), ["\\_SB_.PSHR", "\\_SB_.PBR_"]);
    assert_eq!(holders.held_by("\\_SB_.DEVB.DEVC"), ["\\_SB_.PBR_"]);
    assert_eq!(on(&mut aml), [1, 1, 0, 0], "holding switches nothing");
    // The fan on: PSHR is on already, for a device - counted with the fan's.
    assert_eq!(acpi_thermal::set_fan(&mut aml, "\\_SB_.FAN0", true, holders, host).unwrap(), "\\_SB_.PSHR on already, for \\_SB_.DEVA");

    // To S3 with the fan on. The wake device's _PRW resource on before
    // its _PSW(1); children first; each _PS3, the rest let go after;
    // PSHR kept for the fan, PBR_ off when DEVB (its last holder after
    // DEVC) lets go.
    let done = acpi_power::to_sleep(&mut aml, host, &list, 3, holders);
    assert_eq!(steps(&done), ["\\_SB_.PWKR._ON_", "\\_SB_.DEVB._PSW(1)", "\\_SB_.DEVA._PS3", "\\_SB_.DEVB._PS3", "\\_SB_.PBR_._OFF"]);
    assert_eq!(on(&mut aml), [1, 0, 0, 1], "PSHR for the fan, PWKR for the wake; DEVA in D3cold");
    assert_eq!((int_at(&mut aml, "\\_SB_.DEVA.PSTA"), int_at(&mut aml, "\\_SB_.DEVB.PSTA"), int_at(&mut aml, "\\_SB_.DEVB.WAKE")), (1, 1, 1));
    assert!(holders.held_by("\\_SB_.DEVA").is_empty());
    assert_eq!(holders.held_by("\\_SB_.DEVB"), ["\\_SB_.PWKR"]);
    assert!(holders.held_by("\\_SB_.DEVB.DEVC").is_empty());

    // S3 takes the power from every resource.
    for r in ["PSHR", "PA3R", "PWKR"] {
        aml.evaluate(&std::format!("\\_SB_.{r}._OFF"), &[], host).unwrap();
    }
    // The wake: parents first, each _PR0 on (where _STA says off) before
    // its _PS0; then _PSW(0); then what was kept for the sleep let go.
    let done = acpi_power::to_wake(&mut aml, host, &list, &["\\_SB_.FAN0"], holders);
    assert_eq!(
        steps(&done),
        ["\\_SB_.PSHR._ON_", "\\_SB_.DEVA._PS0", "\\_SB_.PBR_._ON_", "\\_SB_.DEVB._PS0", "\\_SB_.DEVB._PSW(0)", "\\_SB_.PWKR._OFF"]
    );
    assert_eq!(on(&mut aml), [1, 1, 0, 0], "as at the start");
    assert_eq!((int_at(&mut aml, "\\_SB_.DEVA.PSTA"), int_at(&mut aml, "\\_SB_.DEVB.PSTA"), int_at(&mut aml, "\\_SB_.DEVB.WAKE")), (0, 0, 0));
    assert_eq!(holders.held_by("\\_SB_.DEVB.DEVC"), ["\\_SB_.PBR_"]);
    assert!(holders.restore(&mut aml, host).is_empty(), "every held resource on: nothing for the fans' restore");
    // The fan off: PSHR kept, for a device (fan-shared-2's missing item).
    assert_eq!(acpi_thermal::set_fan(&mut aml, "\\_SB_.FAN0", false, holders, host).unwrap(), "\\_SB_.PSHR kept on, for \\_SB_.DEVA");

    // To S3 with the fan off: PSHR goes off with its last device.
    let done = acpi_power::to_sleep(&mut aml, host, &list, 3, holders);
    assert_eq!(
        steps(&done),
        ["\\_SB_.PWKR._ON_", "\\_SB_.DEVB._PSW(1)", "\\_SB_.DEVA._PS3", "\\_SB_.DEVB._PS3", "\\_SB_.PSHR._OFF", "\\_SB_.PBR_._OFF"]
    );
    assert_eq!(on(&mut aml), [0, 0, 0, 1]);
    let done = acpi_power::to_wake(&mut aml, host, &list, &[], holders);
    assert_eq!(on(&mut aml), [1, 1, 0, 0], "{:?}", steps(&done));

    // To S4, which DEVB does not wake from: not armed, so PWKR is not
    // taken, and DEVB (no _PR3) keeps nothing - D3cold.
    let done = acpi_power::to_sleep(&mut aml, host, &list, 4, holders);
    assert_eq!(steps(&done), ["\\_SB_.DEVA._PS3", "\\_SB_.DEVB._PS3", "\\_SB_.PSHR._OFF", "\\_SB_.PBR_._OFF"]);
    assert_eq!(on(&mut aml), [0, 0, 0, 0]);
    assert!(holders.held_by("\\_SB_.DEVB").is_empty());
}

/// `Method (NAME) { Store (value, TARGET) }`, any byte value.
fn stores_byte(method: &str, value: u8, target: &str) -> Vec<u8> {
    let mut out = std::vec![0x14];
    out.extend(sized([method.as_bytes(), &[0x00, 0x70, 0x0A, value], target.as_bytes()].concat()));
    out
}

#[test]
fn a_sleep_state_by_s3d_and_s3w() {
    // devpower-4 (ACPI 6.5 7.3, _SxD/_SxW): all three wake from S3
    // (_PRW GPE 0x0E to S3, with PWKR) and record their D-state in PSTA.
    // DEVD: _S3D 2, no _S3W - exactly D2: PDR2 (its _PR2) on before
    // _PS2, PD0R (its _PR0) let go. DEVE: _S3D 2, _S3W 3, _PR3 PE3R -
    // D2 or D3: D3hot, PE3R kept. DEVF: _S3W 2 and no D2 or D1 at all -
    // D0, D1 or D2: stays in D0, nothing run, PF0R kept.
    let resource = |n: &str, on: bool| device(n, &[name("_STA", int(u64::from(on))), sets_sta("_ON_", true), sets_sta("_OFF", false)]);
    let names = |items: &[&str]| package(&items.iter().map(|r| string(r)).collect::<Vec<_>>());
    let prw = || name("_PRW", package(&[int(0x0E), int(3), string("\\_SB_.PWKR")]));
    let d_states = || [name("PSTA", int(0)), stores_byte("_PS0", 0, "PSTA"), stores_byte("_PS2", 2, "PSTA"), stores_byte("_PS3", 3, "PSTA")];
    let mut devd = std::vec![name("_HID", string("ODD0D00")), name("_PR0", names(&["\\_SB_.PD0R"])), name("_PR2", names(&["\\_SB_.PDR2"])), name("_S3D", int(2)), prw()];
    devd.extend(d_states());
    let mut deve = std::vec![name("_HID", string("ODD0E00")), name("_PR3", names(&["\\_SB_.PE3R"])), name("_S3D", int(2)), name("_S3W", int(3)), prw()];
    deve.extend(d_states());
    let devf = [name("_HID", string("ODD0F00")), name("_PR0", names(&["\\_SB_.PF0R"])), name("_S3W", int(2)), prw(), name("PSTA", int(0)), stores_byte("_PS3", 3, "PSTA")];
    let mut aml = firmware(&[
        resource("PD0R", true),
        resource("PDR2", false),
        resource("PE3R", false),
        resource("PF0R", true),
        resource("PWKR", false),
        device("DEVD", &devd),
        device("DEVE", &deve),
        device("DEVF", &devf),
    ]);
    let host = &mut Nothing;
    let int_at = |aml: &mut Interpreter, path: &str| match aml.evaluate(path, &[], &mut Nothing) {
        Ok(Object::Integer(n)) => n,
        other => panic!("{path}: {other:?}"),
    };
    let on = |aml: &mut Interpreter| ["PD0R", "PDR2", "PE3R", "PF0R", "PWKR"].map(|r| int_at(aml, &std::format!("\\_SB_.{r}._STA")));
    let psta = |aml: &mut Interpreter| ["DEVD", "DEVE", "DEVF"].map(|d| int_at(aml, &std::format!("\\_SB_.{d}.PSTA")));
    let steps = |done: &acpi_power::Done| done.iter().map(|(p, m, e)| {
        assert!(e.is_none(), "{p}.{m}: {e:?}");
        std::format!("{p}.{m}")
    }).collect::<Vec<_>>();
    let list = acpi_power::devices(&mut aml, host);
    assert_eq!(list.iter().map(|d| (d.path.as_str(), d.supports())).collect::<Vec<_>>(), [
        ("\\_SB_.DEVD", acpi_power::Supports { d1: false, d2: true, d3hot: false }),
        ("\\_SB_.DEVE", acpi_power::Supports { d1: false, d2: true, d3hot: true }),
        ("\\_SB_.DEVF", acpi_power::Supports::default()),
    ]);
    let holders = &mut acpi_thermal::PowerHolders::default();
    acpi_power::hold_at_start(&mut aml, host, &list, holders);

    let done = acpi_power::to_sleep(&mut aml, host, &list, 3, holders);
    assert_eq!(steps(&done), [
        "\\_SB_.PWKR._ON_",
        "\\_SB_.PDR2._ON_", "\\_SB_.DEVD._PS2", "\\_SB_.PD0R._OFF",
        "\\_SB_.PE3R._ON_", "\\_SB_.DEVE._PS3",
    ], "DEVF in D0: nothing run, nothing let go");
    assert_eq!(psta(&mut aml), [2, 3, 0]);
    assert_eq!(on(&mut aml), [0, 1, 1, 1, 1]);
    assert_eq!(holders.held_by("\\_SB_.DEVD"), ["\\_SB_.PWKR", "\\_SB_.PDR2"]);

    // The wake: each to D0 and its _PR0 again; what the sleep's state needed let go.
    let done = acpi_power::to_wake(&mut aml, host, &list, &[], holders);
    assert_eq!(steps(&done), [
        "\\_SB_.PD0R._ON_", "\\_SB_.DEVD._PS0", "\\_SB_.DEVE._PS0",
        "\\_SB_.PDR2._OFF", "\\_SB_.PE3R._OFF", "\\_SB_.PWKR._OFF",
    ]);
    assert_eq!(psta(&mut aml), [0, 0, 0]);
    assert_eq!(on(&mut aml), [1, 0, 0, 1, 0], "as at the start");

    // To S4, which none wakes from: _S4D/_S4W absent - each to D3cold.
    let done = acpi_power::to_sleep(&mut aml, host, &list, 4, holders);
    assert_eq!(steps(&done), ["\\_SB_.DEVD._PS3", "\\_SB_.PD0R._OFF", "\\_SB_.DEVE._PS3", "\\_SB_.DEVF._PS3", "\\_SB_.PF0R._OFF"]);
    assert_eq!(on(&mut aml), [0, 0, 0, 0, 0]);
}

#[test]
fn a_device_put_in_d1_for_a_sleep() {
    // devices-cover-1: devpower-4's D1 (ACPI 6.5 7.3) - DEVJ wakes from
    // S3 and has _S3D 1 without _S3W, so it goes to exactly D1: its _PR1
    // (PJ1R) on before _PS1, its _PR0 (PJ0R) let go after. Its _PRW has
    // a number among the resources after the GPE and the sleep state:
    // not a resource, left out.
    let resource = |n: &str, on: bool| device(n, &[name("_STA", int(u64::from(on))), sets_sta("_ON_", true), sets_sta("_OFF", false)]);
    let names = |items: &[&str]| package(&items.iter().map(|r| string(r)).collect::<Vec<_>>());
    let mut aml = firmware(&[
        resource("PJ0R", true),
        resource("PJ1R", false),
        device("DEVJ", &[
            name("_HID", string("ODD0J00")),
            name("_PR0", names(&["\\_SB_.PJ0R"])),
            name("_PR1", names(&["\\_SB_.PJ1R"])),
            name("_S3D", int(1)),
            name("_PRW", package(&[int(0x0E), int(3), int(7)])),
            name("PSTA", int(0)),
            stores_byte("_PS0", 0, "PSTA"),
            stores_byte("_PS1", 1, "PSTA"),
            stores_byte("_PS3", 3, "PSTA"),
        ]),
    ]);
    let host = &mut Nothing;
    let int_at = |aml: &mut Interpreter, path: &str| match aml.evaluate(path, &[], &mut Nothing) {
        Ok(Object::Integer(n)) => n,
        other => panic!("{path}: {other:?}"),
    };
    let state = |aml: &mut Interpreter| ["\\_SB_.PJ0R._STA", "\\_SB_.PJ1R._STA", "\\_SB_.DEVJ.PSTA"].map(|p| int_at(aml, p));
    let steps = |done: &acpi_power::Done| done.iter().map(|(p, m, e)| {
        assert!(e.is_none(), "{p}.{m}: {e:?}");
        std::format!("{p}.{m}")
    }).collect::<Vec<_>>();
    let list = acpi_power::devices(&mut aml, host);
    assert_eq!(list.len(), 1);
    assert_eq!((list[0].wake, list[0].wake_power.len(), list[0].pr1.len()), (Some((0x0E, 3)), 0, 1), "the 7 is no resource");
    assert_eq!(list[0].supports(), acpi_power::Supports { d1: true, d2: false, d3hot: false });
    let holders = &mut acpi_thermal::PowerHolders::default();
    acpi_power::hold_at_start(&mut aml, host, &list, holders);
    let done = acpi_power::to_sleep(&mut aml, host, &list, 3, holders);
    assert_eq!(steps(&done), ["\\_SB_.PJ1R._ON_", "\\_SB_.DEVJ._PS1", "\\_SB_.PJ0R._OFF"]);
    assert_eq!(state(&mut aml), [0, 1, 1], "in D1, on D1's power only");
    assert_eq!(holders.held_by("\\_SB_.DEVJ"), ["\\_SB_.PJ1R"]);
    let done = acpi_power::to_wake(&mut aml, host, &list, &[], holders);
    assert_eq!(steps(&done), ["\\_SB_.PJ0R._ON_", "\\_SB_.DEVJ._PS0", "\\_SB_.PJ1R._OFF"]);
    assert_eq!(state(&mut aml), [1, 0, 0], "as at the start");
}

#[test]
fn a_resource_that_will_not_turn_on_and_one_off_at_the_start() {
    // devices-cover-1. DEVK wakes from S3 and has _PR3 (PKR_), so it
    // goes to D3hot - but PKR_'s _ON_ fails: the failure is in the
    // steps, DEVK does not hold PKR_ (so nothing turns it off later),
    // and its _PS3 still runs. DEVL's _PR0 is half off at the start
    // (PL1R on, PL2R off): it is not in D0, so it holds nothing - and
    // its sleep turns off neither, which nobody holds.
    let resource = |n: &str, on: bool| device(n, &[name("_STA", int(u64::from(on))), sets_sta("_ON_", true), sets_sta("_OFF", false)]);
    let names = |items: &[&str]| package(&items.iter().map(|r| string(r)).collect::<Vec<_>>());
    let d_state = || [name("PSTA", int(0)), stores_byte("_PS0", 0, "PSTA"), stores_byte("_PS3", 3, "PSTA")];
    let mut devk = std::vec![name("_HID", string("ODD0K00")), name("_PR3", names(&["\\_SB_.PKR_"])), name("_PRW", package(&[int(0x0D), int(3)]))];
    devk.extend(d_state());
    let mut devl = std::vec![name("_HID", string("ODD0L00")), name("_PR0", names(&["\\_SB_.PL1R", "\\_SB_.PL2R"]))];
    devl.extend(d_state());
    let mut aml = firmware(&[
        device("PKR_", &[name("_STA", int(0)), failing("_ON_"), sets_sta("_OFF", false)]),
        resource("PL1R", true),
        resource("PL2R", false),
        device("DEVK", &devk),
        device("DEVL", &devl),
    ]);
    let host = &mut Nothing;
    let int_at = |aml: &mut Interpreter, path: &str| match aml.evaluate(path, &[], &mut Nothing) {
        Ok(Object::Integer(n)) => n,
        other => panic!("{path}: {other:?}"),
    };
    let list = acpi_power::devices(&mut aml, host);
    assert_eq!(list.iter().map(|d| d.path.as_str()).collect::<Vec<_>>(), ["\\_SB_.DEVK", "\\_SB_.DEVL"]);
    let holders = &mut acpi_thermal::PowerHolders::default();
    acpi_power::hold_at_start(&mut aml, host, &list, holders);
    assert!(holders.held_by("\\_SB_.DEVL").is_empty(), "half its _PR0 off: not in D0, nothing held");
    let done = acpi_power::to_sleep(&mut aml, host, &list, 3, holders);
    let said: Vec<_> = done.iter().map(|(p, m, e)| (p.as_str(), *m, e.is_some())).collect();
    assert_eq!(said, [("\\_SB_.PKR_", "_ON_", true), ("\\_SB_.DEVK", "_PS3", false), ("\\_SB_.DEVL", "_PS3", false)]);
    assert!(holders.held_by("\\_SB_.DEVK").is_empty(), "a resource that did not turn on is not held");
    assert_eq!(["PKR_", "PL1R", "PL2R"].map(|r| int_at(&mut aml, &std::format!("\\_SB_.{r}._STA"))), [0, 1, 0], "nothing turned off");
    assert_eq!((int_at(&mut aml, "\\_SB_.DEVK.PSTA"), int_at(&mut aml, "\\_SB_.DEVL.PSTA")), (3, 3));
    // The power service's log says resources apart from the devices' methods.
    let (switched, methods): (Vec<_>, Vec<_>) = done.iter().map(|(_, m, _)| *m).partition(|m| acpi_power::is_resource_step(m));
    assert_eq!((switched, methods), (std::vec!["_ON_"], std::vec!["_PS3", "_PS3"]));
    assert!(acpi_power::is_resource_step("_OFF") && !acpi_power::is_resource_step("_PSW(1)") && !acpi_power::is_resource_step("_PS0"));
}

#[test]
fn a_fan_only_a_thermal_zone_names_keeps_its_resources_out() {
    // devices-cover-1: devpower-3 - a device some zone lists in an _ALx
    // is a fan even without the fan's _HID (PNP0C0B): listed for its
    // _PS0/_PS3, its _PR0 left to the fan policy. FANX is in _AL0, FANY
    // in _AL2 (no _AL1: every level is looked at); DEVM, with the same
    // _PR0 and no zone naming it, keeps its resources.
    let pr0 = || name("_PR0", package(&[string("\\_SB_.PFXR")]));
    let methods = || [empty("_PS0"), empty("_PS3")];
    let with = |first: Vec<u8>| {
        let mut parts = std::vec![first];
        parts.extend(methods());
        parts
    };
    let mut aml = firmware(&[
        device("PFXR", &[name("_STA", int(1)), sets_sta("_ON_", true), sets_sta("_OFF", false)]),
        device("FANX", &with(pr0())),
        device("FANY", &with(pr0())),
        device("DEVM", &with(pr0())),
        zone("TZ00", &[name("_AL0", package(&[string("\\_SB_.FANX")])), name("_AL2", package(&[string("\\_SB_.FANY")]))]),
    ]);
    let list = acpi_power::devices(&mut aml, &mut Nothing);
    let found: Vec<_> = list.iter().map(|d| (d.path.as_str(), d.ps0, d.ps3, d.pr0.len())).collect();
    assert_eq!(found, [("\\_SB_.DEVM", true, true, 1), ("\\_SB_.FANX", true, true, 0), ("\\_SB_.FANY", true, true, 0)]);
}

#[test]
fn fan_speeds_whose_methods_fail_or_answer_wrong() {
    // devices-cover-1: fan-speed-1's _FIF and _FPS that cannot be read,
    // and an _FPS that is no package - each a reason, and the fan
    // switched on and off.
    let fan = |extra: Vec<u8>| device("FAN0", &[name("LVL_", int(0)), fsl_storing(), extra]);
    let host = &mut Nothing;
    let mut aml = firmware(&[fan(failing("_FIF"))]);
    let fif = acpi_thermal::read_fan_speeds(&mut aml, "\\_SB_.FAN0", host);
    let mut aml = firmware(&[fan(failing("_FPS"))]);
    let fps = acpi_thermal::read_fan_speeds(&mut aml, "\\_SB_.FAN0", host);
    let mut aml = firmware(&[fan(name("_FPS", int(5)))]);
    let not_package = acpi_thermal::read_fan_speeds(&mut aml, "\\_SB_.FAN0", host);
    assert_eq!(fif, Some(Err("_FIF: NotFound(\"NONE\")".into())), "the error said");
    assert_eq!(fps, Some(Err("_FPS: NotFound(\"NONE\")".into())));
    assert_eq!(not_package, Some(Err("_FPS is not a package".into())));
}

#[test]
fn a_zone_without_a_temperature_keeps_its_fans_and_is_said_once() {
    use acpi_thermal::{Stale, Staleness, STALE_READS};
    // fan-shared-2: a zone that never answered is said by thermal-1's line, not here.
    let mut never = Staleness::default();
    assert!((0..10).all(|_| never.read(false).is_none()) && !never.is_stale());
    // One that answered, then stops: said at the third failure in a row, once.
    let mut zone = Staleness::default();
    assert_eq!(zone.read(true), None);
    assert_eq!((zone.read(false), zone.read(true)), (None, None), "one failure: nothing");
    let said: Vec<Option<Stale>> = (0..6).map(|_| zone.read(false)).collect();
    assert_eq!(said, [None, None, Some(Stale::Gone(STALE_READS)), None, None, None]);
    assert!(zone.is_stale());
    assert_eq!((zone.read(true), zone.read(true)), (Some(Stale::Back), None), "back, said once");
    assert!(!zone.is_stale());
    // While it is stale its demand stays: zone A held the shared fan on
    // when it last answered, B is cool - the fan stays on, A named.
    let mut demands = acpi_thermal::Demands::default();
    demands.set("\\_TZ_.TZA", Some(0), 3332);
    demands.set("\\_TZ_.TZB", None, 3082);
    for _ in 0..STALE_READS {
        demands.set("\\_TZ_.TZB", None, 3072);
        assert_eq!(demands.result("\\_TZ_.TZB"), Some((Some(0), "\\_TZ_.TZA", 3332)));
    }
}

#[test]
fn devices_with_half_a_wake() {
    let mut aml = firmware(&[
        // Its GPE in a GPE block device (a package): not used.
        device("DEV0", &[name("_HID", string("ODD0000")), name("_PRW", package(&[package(&[string("x"), int(1)]), int(3)]))]),
        // Nothing to switch and nothing to wake by.
        device("DEV1", &[name("_HID", string("ODD0001"))]),
        device("DEV2", &[name("_HID", string("ODD0002")), empty("_PS0")]),
        device("LID0", &[name("_HID", string("PNP0C0D")), failing("_LID")]),
    ]);
    let found = acpi_power::devices(&mut aml, &mut Nothing);
    assert_eq!(found.iter().map(|d| (d.path.as_str(), d.ps0, d.wake)).collect::<Vec<_>>(), [("\\_SB_.DEV2", true, None)]);
    assert_eq!(acpi_lid::open(&mut aml, "\\_SB_.LID0", &mut Nothing), None);
}

/// Ports that hold bytes: an EC that is always ready, with one byte to give.
struct Quiet(Vec<(u16, u8)>);
impl acpi_ec::Ports for Quiet {
    fn inb(&mut self, _: u16) -> u8 {
        0
    }
    fn outb(&mut self, port: u16, value: u8) {
        self.0.push((port, value));
    }
}

#[test]
fn an_ec_written_by_aml_and_one_without_reg() {
    let mut ec = acpi_ec::Ec::new(0x62, 0x66);
    assert_eq!(ec.probe(&mut Quiet(Vec::new())), Ok(0), "a status that is one");
    let mut board = acpi_ec::Board { ec: None, ports: Quiet(Vec::new()) };
    let space = aml::space::EMBEDDED_CONTROL;
    assert_eq!(board.write(space, 4, 8, 7), Err(aml::Error::Host(space)), "no EC");
    board.ec = Some(ec);
    assert_eq!(board.write(space, 4, 8, 7), Ok(()));
    assert_eq!(board.ports.0, [(0x66, 0x81), (0x62, 4), (0x62, 7)], "the write command, the address, the byte");
    assert_eq!(board.write(0, 4, 8, 7), Err(aml::Error::Host(0)), "memory is not the EC's");

    let mut aml = firmware(&[device("EC0_", &[name("_HID", string("PNP0C09"))])]);
    assert_eq!(acpi_ec::connect(&mut aml, "\\_SB_.EC0_", &mut Nothing), Ok(false));

    use aml::resource::Resource;
    let crs = [Resource::Other(1), Resource::FixedIo { base: 0x62, length: 1 }, Resource::FixedIo { base: 0x66, length: 1 }];
    assert_eq!(acpi_ec::ports_from_resources(&crs), Some((0x62, 0x66)));
}

#[test]
fn a_gpe_no_block_has() {
    let mut gpes = acpi_gpe::Gpes::new(std::vec![acpi_gpe::Block { port: 0xAFE0, length: 4, base: 0 }]);
    let mut ports = GpePorts(0);
    gpes.clear(&mut ports, 99);
    assert!(!gpes.install(&mut ports, 99, acpi_gpe::Handler::Method("\\_GPE._L63".into(), acpi_gpe::Kind::Level)));
    assert_eq!((ports.0, gpes.handlers.len()), (0, 0), "no port written, no handler kept");
}

/// Counts writes.
struct GpePorts(usize);
impl acpi_ec::Ports for GpePorts {
    fn inb(&mut self, _: u16) -> u8 {
        0
    }
    fn outb(&mut self, _: u16, _: u8) {
        self.0 += 1;
    }
}

#[test]
fn an_image_header_of_another_kind() {
    // A passphrase image's words (version 5 since salt2), under another
    // magic.
    let mut bytes = std::vec![0u8; hibernate::HEADER];
    bytes[8..12].copy_from_slice(&hibernate::VERSION.to_le_bytes());
    assert_eq!(hibernate::Header::peek(&bytes), None);
    bytes[..8].copy_from_slice(&hibernate::MAGIC);
    assert!(hibernate::Header::peek(&bytes).is_some_and(|h| h.opens_with(hibernate::Source::Passphrase)));
    // Version 2, before salt2: not read, only said to be an old image.
    bytes[8..12].copy_from_slice(&2u32.to_le_bytes());
    assert_eq!(hibernate::Header::peek(&bytes), None);
    assert_eq!(hibernate::old_version(&bytes), Some(2));
}

#[test]
fn options_need_room_for_their_name() {
    assert_eq!(crate::driver_options("nvme.apst=off", "nvme", "", &mut [0; 3]), 0);
}

#[test]
fn objects_compare() {
    // The builder's numbers come back as they went in.
    let mut aml = firmware(&[name("ODD0", package(&[int(u64::from(u32::MAX) + 1), string("s")]))]);
    assert_eq!(aml.evaluate("\\_SB_.ODD0", &[], &mut Nothing), Ok(Object::Package(std::vec![Object::Integer(1 << 32), Object::String("s".into())])));
}

#[test]
fn t_states_with_and_without_what_goes_with_them() {
    // tstates-1: _TSS, _PTC, _TPC and _TSD as firmware writes them, and
    // as it gets them wrong.
    let state = |percent: u64| package(&[int(percent), int(percent * 30), int(5), int(percent), int(0)]);
    let tss = || name("_TSS", package(&[state(100), state(75), state(50)]));
    let msr = || {
        let mut out = std::vec![0x11];
        out.extend(sized([&[0x0A, 17][..], &[0x82, 12, 0, 0x7F, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x79, 0]].concat()));
        out
    };
    let ptc = || name("_PTC", package(&[msr(), msr()]));
    let tsd = |words: &[u64]| name("_TSD", package(&[package(&words.iter().map(|w| int(*w)).collect::<Vec<_>>())]));
    let mut aml = firmware(&[
        device("CPU0", &[tss(), ptc(), name("_TPC", int(1)), tsd(&[5, 0, 0, acpi_pstate::SW_ANY, 2])]),
        device("CPU1", &[tss()]),
        device("CPU2", &[tss(), ptc(), name("_TPC", string("1"))]),
        device("CPU3", &[tss(), ptc(), failing("_TPC")]),
        device("CPU4", &[name("_TSS", package(&[state(50), state(100)])), ptc()]),
        device("CPU5", &[name("_TSS", package(&[state(0)]))]),
        device("CPU6", &[tss(), name("_PTC", int(0))]),
        device("CPU7", &[failing("_TSS")]),
        device("CPU8", &[ptc(), failing("_TSD")]),
    ]);
    let host = &mut Nothing;
    let mut read = |cpu: &str| acpi_pstate::read_tstates(&mut aml, cpu, host);
    let t = read("\\_SB_.CPU0").unwrap().unwrap();
    assert_eq!(t.states.iter().map(|s| s.percent).collect::<Vec<_>>(), [100, 75, 50]);
    assert_eq!(t.registers, Some((acpi_pstate::Register::FixedHardware, acpi_pstate::Register::FixedHardware)));
    assert_eq!(acpi_pstate::describe_tstates(&t), "100% 3000 mW, 75% 2250 mW, 50% 1500 mW (5 us); control the CPU's MSRs; _TPC 1: at most 75%");
    let bare = read("\\_SB_.CPU1").unwrap().unwrap();
    assert_eq!((bare.registers, bare.limit), (None, 0), "no _PTC: the processor block's register; no _TPC: all allowed");
    assert_eq!(read("\\_SB_.CPU2").unwrap().unwrap_err(), "_TPC is not an integer");
    assert!(read("\\_SB_.CPU3").unwrap().unwrap_err().starts_with("_TPC: "));
    assert_eq!(read("\\_SB_.CPU4").unwrap().unwrap_err(), "_TSS's states are not each slower than the one before");
    assert_eq!(read("\\_SB_.CPU5").unwrap().unwrap_err(), "a T-state's share of the clock is not 1-100 percent");
    assert_eq!(read("\\_SB_.CPU6").unwrap().unwrap_err(), "_PTC is not a package");
    assert!(read("\\_SB_.CPU7").unwrap().unwrap_err().starts_with("_TSS: "), "a _TSS that fails");
    assert_eq!(read("\\_SB_.CPU8"), None, "no _TSS: no T-states, whatever else is there");

    let mut read = |cpu: &str| acpi_pstate::read_tsd(&mut aml, cpu, host);
    assert_eq!(read("\\_SB_.CPU0"), Some(Ok(acpi_pstate::Dependency { domain: 0, coordination: acpi_pstate::SW_ANY, processors: 2 })));
    assert_eq!(read("\\_SB_.CPU1"), None, "no _TSD: each CPU its own");
    assert!(read("\\_SB_.CPU8").unwrap().unwrap_err().starts_with("_TSD: "));
}

/// `Method (_FSL, 1) { Store (Arg0, LVL_) }`: the level set kept where a
/// test can read it.
fn fsl_storing() -> Vec<u8> {
    let mut out = std::vec![0x14];
    out.extend(sized([&b"_FSL"[..], &[0x01, 0x70, 0x68], b"LVL_"].concat()));
    out
}

#[test]
fn variable_speed_fans_by_their_states_and_by_percent() {
    // fan-speed-1: ACPI 4.0's fan - _FPS's states (listed out of order,
    // as firmware may), _FIF's fine grain control, _FST, _FSL.
    let state = |control: u64, rpm: u64| package(&[int(control), int(0xFFFF_FFFF), int(rpm), int(300), int(rpm / 2)]);
    let mut aml = firmware(&[
        device(
            "FAN0",
            &[
                name("_FIF", package(&[int(0), int(0), int(0), int(0)])),
                name("_FPS", package(&[int(0), state(30, 3000), state(0, 0), state(20, 2000), state(10, 1000)])),
                name("LVL_", int(0)),
                fsl_storing(),
                name("_FST", package(&[int(0), int(20), int(1980)])),
            ],
        ),
        // Fine grain, a step of 5; no _FPS; _FST that does not know its speed.
        device("FAN1", &[name("_FIF", package(&[int(0), int(1), int(5), int(0)])), name("LVL_", int(0)), fsl_storing(), name("_FST", package(&[int(0), int(50), int(0xFFFF_FFFF)]))]),
        // No _FSL: on and off, as before, whatever else it has.
        device("FAN2", &[empty("_PS0"), empty("_PS3"), name("_FPS", package(&[int(0), state(1, 100)]))]),
        // _FSL with nothing to say what to give it; and states that are no states.
        device("FAN3", &[name("LVL_", int(0)), fsl_storing()]),
        device("FAN4", &[name("LVL_", int(0)), fsl_storing(), name("_FPS", package(&[int(0), package(&[int(1), int(2)])]))]),
        // Malformed: a revision not known, no revision, a state of six
        // items, _FIF of a revision not known, _FIF of three items.
        device("FAN5", &[name("LVL_", int(0)), fsl_storing(), name("_FPS", package(&[int(1), state(10, 1000)]))]),
        device("FAN6", &[name("LVL_", int(0)), fsl_storing(), name("_FPS", package(&[state(10, 1000), state(20, 2000)]))]),
        device("FAN7", &[name("LVL_", int(0)), fsl_storing(), name("_FPS", package(&[int(0), package(&[int(10), int(0xFFFF_FFFF), int(1000), int(300), int(500), int(7)])]))]),
        device("FAN8", &[name("LVL_", int(0)), fsl_storing(), name("_FIF", package(&[int(2), int(1), int(5), int(0)]))]),
        device("FAN9", &[name("LVL_", int(0)), fsl_storing(), name("_FIF", package(&[int(0), int(1), int(5)]))]),
    ]);
    let host = &mut Nothing;
    let fan0 = acpi_thermal::read_fan_speeds(&mut aml, "\\_SB_.FAN0", host).unwrap().unwrap();
    assert_eq!((fan0.fine_grain, fan0.states.iter().map(|s| (s.control, s.rpm)).collect::<Vec<_>>()), (false, std::vec![(0, 0), (10, 1000), (20, 2000), (30, 3000)]), "sorted slowest first");
    assert_eq!(fan0.rpm(20), Some(2000));
    // Four states over three levels: off the slowest, the coolest level
    // the slowest above it, the hottest the fastest.
    assert_eq!([None, Some((2, 3)), Some((1, 3)), Some((0, 3))].map(|d| fan0.level(d)), [0, 10, 20, 30]);
    assert_eq!([Some((1, 2)), Some((0, 2)), Some((0, 1))].map(|d| fan0.level(d)), [20, 30, 30]);
    let fan1 = acpi_thermal::read_fan_speeds(&mut aml, "\\_SB_.FAN1", host).unwrap().unwrap();
    assert_eq!((fan1.fine_grain, fan1.step), (true, 5));
    assert_eq!([None, Some((2, 3)), Some((1, 3)), Some((0, 3))].map(|d| fan1.level(d)), [0, 35, 70, 100], "34 and 67 rounded up to the step of 5");
    assert_eq!(acpi_thermal::read_fan_speeds(&mut aml, "\\_SB_.FAN2", host), None, "no _FSL");
    assert!(acpi_thermal::read_fan_speeds(&mut aml, "\\_SB_.FAN3", host).unwrap().is_err(), "_FSL alone");
    assert_eq!(acpi_thermal::read_fan_speeds(&mut aml, "\\_SB_.FAN4", host), Some(Err("an _FPS state is not five integers".into())));
    assert_eq!(acpi_thermal::read_fan_speeds(&mut aml, "\\_SB_.FAN5", host), Some(Err("_FPS revision 1 unknown".into())));
    assert_eq!(acpi_thermal::read_fan_speeds(&mut aml, "\\_SB_.FAN6", host), Some(Err("_FPS has no revision".into())));
    assert_eq!(acpi_thermal::read_fan_speeds(&mut aml, "\\_SB_.FAN7", host), Some(Err("an _FPS state is not five integers".into())), "six items");
    assert_eq!(acpi_thermal::read_fan_speeds(&mut aml, "\\_SB_.FAN8", host), Some(Err("_FIF revision 2 unknown".into())));
    assert_eq!(acpi_thermal::read_fan_speeds(&mut aml, "\\_SB_.FAN9", host), Some(Err("_FIF is not a package of four integers".into())));

    acpi_thermal::set_fan_level(&mut aml, "\\_SB_.FAN0", 20, host).unwrap();
    assert!(matches!(aml.evaluate("\\_SB_.FAN0.LVL_", &[], host), Ok(Object::Integer(20))), "_FSL given the level");
    assert_eq!(acpi_thermal::fan_status(&mut aml, "\\_SB_.FAN0", host), Some((20, Some(1980))));
    assert_eq!(acpi_thermal::fan_status(&mut aml, "\\_SB_.FAN1", host), Some((50, None)), "0xFFFFFFFF: the speed not known");
    assert_eq!(acpi_thermal::fan_status(&mut aml, "\\_SB_.FAN2", host), None);
    assert!(acpi_thermal::fan_powered(&aml, "\\_SB_.FAN2") && !acpi_thermal::fan_powered(&aml, "\\_SB_.FAN0"));
}

#[test]
fn the_policy_drives_a_variable_fan_by_its_hottest_level() {
    // fan-speed-1: three levels list the fan; the policy says which is the
    // hottest on, once per change, with each level's hysteresis.
    let fan = || String::from("\\_SB_.FAN0");
    let other = || String::from("\\_SB_.FAN9");
    let zone = |t| acpi_thermal::Zone { path: "z".into(), temperature: Some(t), active: std::vec![(3500, std::vec![fan()]), (3300, std::vec![fan(), other()]), (3100, std::vec![fan()])], ..Default::default() };
    let mut p = acpi_thermal::Policy { variable: std::vec![fan()], ..Default::default() };
    use acpi_thermal::Action::{Fan, FanSpeed};
    assert_eq!(p.step(&zone(3000)), [FanSpeed(fan(), None), Fan(other(), false)], "the first reading says each");
    assert_eq!(p.step(&zone(3150)), [FanSpeed(fan(), Some((2, 3)))]);
    assert_eq!(p.step(&zone(3350)), [FanSpeed(fan(), Some((1, 3))), Fan(other(), true)], "the fixed fan switched as before");
    assert!(p.step(&zone(3340)).is_empty(), "no change, nothing said");
    assert_eq!(p.step(&zone(3600)), [FanSpeed(fan(), Some((0, 3)))]);
    assert!(p.step(&zone(3490)).is_empty(), "within _AC0's hysteresis");
    assert_eq!(p.step(&zone(3470)), [FanSpeed(fan(), Some((1, 3)))]);
    assert_eq!(p.step(&zone(2900)), [FanSpeed(fan(), None), Fan(other(), false)]);
}

#[test]
fn four_fan_states_across_three_active_levels() {
    // fan-speed-1, end to end: the policy's demands through FanSpeeds::level
    // into _FSL, and _FST read back - warming through _AC2, _AC1, _AC0 and
    // cooling back down.
    let state = |control: u64, rpm: u64| package(&[int(control), int(0xFFFF_FFFF), int(rpm), int(300), int(rpm / 2)]);
    let mut aml = firmware(&[device(
        "FAN0",
        &[name("_FPS", package(&[int(0), state(0, 0), state(1, 1800), state(2, 3600), state(3, 5400)])), name("LVL_", int(0)), fsl_storing()],
    )]);
    let host = &mut Nothing;
    let speeds = acpi_thermal::read_fan_speeds(&mut aml, "\\_SB_.FAN0", host).unwrap().unwrap();
    let fan = || String::from("\\_SB_.FAN0");
    let zone = |t| acpi_thermal::Zone { path: "z".into(), temperature: Some(t), active: std::vec![(3500, std::vec![fan()]), (3300, std::vec![fan()]), (3100, std::vec![fan()])], ..Default::default() };
    let mut p = acpi_thermal::Policy { variable: std::vec![fan()], ..Default::default() };
    let mut levels = Vec::new();
    for t in [3000, 3150, 3350, 3600, 3400, 3200, 3000] {
        for action in p.step(&zone(t)) {
            let acpi_thermal::Action::FanSpeed(_, demand) = action else { panic!("{action:?}") };
            let level = speeds.level(demand);
            acpi_thermal::set_fan_level(&mut aml, "\\_SB_.FAN0", level, host).unwrap();
            let Ok(Object::Integer(set)) = aml.evaluate("\\_SB_.FAN0.LVL_", &[], host) else { panic!() };
            levels.push((set, speeds.rpm(set)));
        }
    }
    assert_eq!(levels, [(0, Some(0)), (1, Some(1800)), (2, Some(3600)), (3, Some(5400)), (2, Some(3600)), (1, Some(1800)), (0, Some(0))]);
    // Fine grain over the same three levels: 100 x (levels - index) / levels.
    let fine = acpi_thermal::FanSpeeds { fine_grain: true, step: 1, states: Vec::new(), low_speed_notify: false };
    assert_eq!([None, Some((2, 3)), Some((1, 3)), Some((0, 3))].map(|d| fine.level(d)), [0, 34, 67, 100]);
}

/// `Method (_FSL, 1) { Store (Arg0, LVL_) Notify (\_SB_.FAN1, 0x80) }`:
/// a fan whose firmware says each change of state (k243-sensors-1).
fn fsl_notifying() -> Vec<u8> {
    let mut out = std::vec![0x14];
    out.extend(sized([&b"_FSL"[..], &[0x01, 0x70, 0x68], b"LVL_", &[0x86, b'\\', 0x2E], b"_SB_FAN1", &[0x0A, 0x80]].concat()));
    out
}

#[test]
fn a_fan_whose_fps_names_its_levels_and_that_notifies() {
    // k243-sensors-1: _FPS's trip point field and _FIF's low speed
    // notification, end to end - the zone's _AC1 on runs the fan at the
    // state naming _AC1 (1200 RPM), not the proportional guess (2400);
    // _FSL's Notify 0x80 is sorted to the fan, _FST read again, and a
    // speed under the state's said.
    let state = |control: u64, trip: u64, rpm: u64| package(&[int(control), int(trip), int(rpm), int(300), int(rpm / 2)]);
    let mut aml = firmware(&[device(
        "FAN1",
        &[
            name("_HID", string("PNP0C0B")),
            name("_FIF", package(&[int(0), int(0), int(1), int(1)])),
            name("_FPS", package(&[int(0), state(3, 0, 4800), state(0, 0xFFFF_FFFF, 0), state(2, 0xFFFF_FFFF, 2400), state(1, 1, 1200)])),
            name("LVL_", int(0)),
            fsl_notifying(),
            name("_FST", package(&[int(0), int(1), int(600)])),
        ],
    )]);
    let host = &mut Nothing;
    let speeds = acpi_thermal::read_fan_speeds(&mut aml, "\\_SB_.FAN1", host).unwrap().unwrap();
    assert!(speeds.low_speed_notify && !speeds.fine_grain);
    assert_eq!(speeds.states.iter().map(|s| s.trip).collect::<Vec<_>>(), [acpi_thermal::NO_TRIP, 1, acpi_thermal::NO_TRIP, 0], "the trips kept with their states, slowest first");
    let fan = || String::from("\\_SB_.FAN1");
    let zone = |t| acpi_thermal::Zone { path: "\\_TZ_.TZ00".into(), temperature: Some(t), active: std::vec![(3332, std::vec![fan()]), (3182, std::vec![fan()])], ..Default::default() };
    let mut p = acpi_thermal::Policy { variable: std::vec![fan()], ..Default::default() };
    let mut set = Vec::new();
    for t in [3000, 3232, 3432, 3232, 3000] {
        let z = zone(t);
        for action in p.step(&z) {
            let acpi_thermal::Action::FanSpeed(device, demand) = action else { panic!("{action:?}") };
            let level = speeds.control(speeds.speed_at(demand, acpi_thermal::level_of(&z.active, &device, demand)));
            acpi_thermal::set_fan_level(&mut aml, &device, level, host).unwrap();
            set.push(level);
        }
    }
    // 27 °C none on: the slowest; 50 °C _AC1: control 1 (the guess, rank
    // 1 of 2 over four states, would be control 2); 70 °C _AC0: 3; back.
    assert_eq!(set, [0, 1, 3, 1, 0]);
    // Each _FSL notified the fan; sorted to it once.
    assert_eq!(aml.notified.len(), 5);
    let fans = [fan()];
    let notices = crate::acpi_notify::sort(&mut aml.notified, &crate::acpi_notify::Watched { fans: &fans, ..Default::default() });
    assert_eq!(notices.fans, [0]);
    assert!(aml.notified.is_empty());
    let status = acpi_thermal::fan_status(&mut aml, "\\_SB_.FAN1", host);
    assert_eq!(status, Some((1, Some(600))));
    assert_eq!(
        acpi_thermal::fan_notice(Some(&speeds), Some(1), status).as_deref(),
        Some("level 1, 600 RPM - slower than its state's 1200 RPM (the firmware's low speed notification, _FIF)")
    );
}

fn buffer(bytes: &[u8]) -> Vec<u8> {
    let mut out = std::vec![0x11];
    out.extend(sized([int(bytes.len() as u64).as_slice(), bytes].concat()));
    out
}

/// `Method (n, args) { Return (value) }`.
fn returning(n: &str, args: u8, value: Vec<u8>) -> Vec<u8> {
    let mut out = std::vec![0x14];
    out.extend(sized([n.as_bytes(), &[args], &[0xA4], &value].concat()));
    out
}

/// I2cSerialBusV2 (ADDRESS, ControllerInitiated, 400 kHz, 7- or 10-bit,
/// CONTROLLER) as the resource template's bytes (ACPI 6.5, 6.4.3.8.2.1).
fn i2c_bus(address: u16, ten_bit: bool, controller: &str) -> Vec<u8> {
    let mut d = std::vec![0x8E, 0, 0, 2, 0, 1, 0x02, u8::from(ten_bit), 0, 1, 6, 0];
    d.extend(400_000u32.to_le_bytes());
    d.extend(address.to_le_bytes());
    d.extend(controller.as_bytes());
    d.push(0);
    let length = (d.len() - 3) as u16;
    d[1..3].copy_from_slice(&length.to_le_bytes());
    d
}

#[test]
fn touchpads_the_firmware_describes_by_halves() {
    // devices-cover-1 (round 4): i2c-hid-1's reasons for leaving a
    // HID-over-I2C device out, and the _DSM and SSCN answers the fake
    // SSDT's one good touchpad never gives.
    let end = [0x79, 0x00];
    let crs = |parts: &[&[u8]]| name("_CRS", buffer(&[parts.concat().as_slice(), &end].concat()));
    let pad = |n: &str, resources: Vec<u8>, dsm: Vec<u8>| device(n, &[name("_HID", string("PNP0C50")), resources, returning("_DSM", 4, dsm)]);
    let seven_bit = i2c_bus(0x2C, false, "\\_SB.I2C2");
    // An I/O port, no I2cSerialBus.
    let port = [0x47, 0x01, 0x60, 0x00, 0x60, 0x00, 0x01, 0x01];
    let mut aml = firmware(&[
        // The controller: not on PCI (no _ADR), its SSCN holding a string
        // where a count goes, its FMCN good.
        device(
            "I2C2",
            &[
                returning("SSCN", 0, package(&[int(1), string("2"), int(3)])),
                returning("FMCN", 0, package(&[int(0x6E), int(0xD0), int(0x3E)])),
            ],
        ),
        pad("PADA", crs(&[&port]), int(0x20)),
        pad("PADB", crs(&[&i2c_bus(0x2C, true, "\\_SB.I2C2")]), int(0x20)),
        // The register as a buffer of two bytes, as some firmware has it.
        pad("PADC", crs(&[&port, &seven_bit]), buffer(&[0x20, 0x01])),
        pad("PADD", crs(&[&seven_bit]), string("0x20")),
        pad("PADE", crs(&[&seven_bit]), package(&[int(0x20)])),
        // One byte, but 0: no register.
        pad("PADF", crs(&[&seven_bit]), buffer(&[0])),
        // A reference to the controller: neither a number nor data.
        pad("PADG", crs(&[&seven_bit]), [&[0x71][..], b"I2C2"].concat()),
    ]);
    let (found, mut problems) = i2c_hid::find(&mut aml, &mut Nothing);
    assert_eq!(
        found,
        [i2c_hid::Touchpad {
            path: "\\_SB_.PADC".into(),
            pci: None,
            address: 0x2C,
            speed: 400_000,
            descriptor_register: 0x120,
            gpio: None,
            standard: None,
            fast: Some((0x6E, 0xD0, 0x3E)),
        }]
    );
    problems.sort();
    assert_eq!(
        problems,
        [
            "\\_SB_.PADA: no I2cSerialBus in its _CRS",
            "\\_SB_.PADB: a 10-bit address (0x2c) - not driven",
            "\\_SB_.PADD: its _DSM gave no HID descriptor register (it answered a string)",
            "\\_SB_.PADE: its _DSM gave no HID descriptor register (it answered a package)",
            "\\_SB_.PADF: its _DSM gave no HID descriptor register (it answered a buffer)",
            "\\_SB_.PADG: its _DSM gave no HID descriptor register (it answered something else)",
        ]
    );
}
