//! Firmware that is odd, not broken: methods that are missing, that
//! answer with the wrong type or fail, devices with half of what the
//! specification asks for. Each reader must say "not known" and go on.
//! The tables are made here, byte by byte (ACPI 6.5, 20.2), as the
//! testdata's, from tools/fake-ssdt.py, are whole ones.

extern crate std;

use crate::{acpi_battery, acpi_cstate, acpi_ec, acpi_gpe, acpi_lid, acpi_power, acpi_pstate, acpi_thermal, hibernate};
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
    assert_eq!(acpi_battery::batteries(&mut aml, host), ["\\_SB_.BAT0", "\\_SB_.BAT1", "\\_SB_.BAT2", "\\_SB_.BAT3"]);

    let gone = acpi_battery::read(&mut aml, "\\_SB_.BAT0", host);
    assert_eq!((gone.present, gone.state_text()), (false, "not in its bay"));

    let silent = acpi_battery::read(&mut aml, "\\_SB_.BAT1", host);
    assert!(silent.present);
    assert_eq!((silent.design, silent.full, silent.remaining, silent.percent()), (None, None, None, None));
    assert_eq!(silent.state_text(), "full, or neither charging nor discharging");

    let mah = acpi_battery::read(&mut aml, "\\_SB_.BAT2", host);
    assert_eq!((mah.design, mah.full, mah.model.as_str()), (Some(60000), Some(48000), ""), "5000 and 4000 mAh at 12 V");

    let low = acpi_battery::read(&mut aml, "\\_SB_.BAT3", host);
    assert_eq!((low.design, low.full, low.rate, low.remaining), (Some(50000), None, Some(9000), Some(1000)));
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
    assert_eq!(acpi_thermal::set_fan(&mut aml, fan, true, host).as_deref(), Ok("\\_SB_.FAN0._PS0"));
    assert_eq!(acpi_thermal::set_fan(&mut aml, fan, false, host).as_deref(), Ok("\\_SB_.FAN0._PS3"));
    assert_eq!(acpi_thermal::fan_on(&mut aml, fan, host), None);
    assert_eq!(acpi_thermal::set_fan(&mut aml, "\\_SB_.FAN1", true, host).as_deref(), Ok("\\_SB_.RES0._ON_, \\_SB_.RES1._ON_"));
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
    // Version 2's words, under another magic.
    let mut bytes = std::vec![0u8; hibernate::HEADER];
    bytes[8..12].copy_from_slice(&2u32.to_le_bytes());
    assert_eq!(hibernate::Header::peek(&bytes), None);
    bytes[..8].copy_from_slice(&hibernate::MAGIC);
    assert!(hibernate::Header::peek(&bytes).is_some_and(|h| h.opens_with(hibernate::Source::Passphrase)));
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
