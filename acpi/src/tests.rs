//! `\_S5` read out of AML as firmware writes it, and the switching-off
//! sequence against a simulated chipset.

use super::*;
use std::vec::Vec;

/// A DSDT: its header (36 bytes, signature and length), then `body`.
fn dsdt(body: &[u8]) -> Vec<u8> {
    let mut bytes = std::vec![0u8; 36];
    bytes[0..4].copy_from_slice(b"DSDT");
    bytes.extend_from_slice(body);
    let length = bytes.len() as u32;
    bytes[4..8].copy_from_slice(&length.to_le_bytes());
    bytes
}

/// Some AML around the name, as a real DSDT has: a scope, a device, a
/// string that happens to hold the four bytes.
fn surrounded(s5: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&[0x10, 0x0B, b'\\', b'_', b'S', b'B', b'_', 0x5B, 0x82, 0x05, b'P', b'C', b'I', b'0']);
    body.extend_from_slice(&[0x0D, b'_', b'S', b'5', b'_', b'?', 0x00]); // a string "_S5_?"
    body.extend_from_slice(s5);
    body.extend_from_slice(&[0x14, 0x08, b'_', b'P', b'T', b'S', 0x01, 0xA3]); // Method (_PTS, 1) { Noop }
    body
}

#[test]
fn qemus_s5_is_read() {
    // QEMU (pc and q35): Name (\_S5, Package (4) { Zero, Zero, Zero, Zero })
    let s5 = [0x08, b'\\', b'_', b'S', b'5', b'_', 0x12, 0x06, 0x04, 0x00, 0x00, 0x00, 0x00];
    assert_eq!(sleep_type(&dsdt(&surrounded(&s5)), 5), Ok((0, 0)));
}

#[test]
fn every_encoding_of_a_number_is_read() {
    // Name (_S5, Package (4) { 0x07, 0x07, Zero, Zero }) - a typical
    // Intel chipset's, with BytePrefix.
    let s5 = [0x08, b'_', b'S', b'5', b'_', 0x12, 0x08, 0x04, 0x0A, 0x07, 0x0A, 0x07, 0x00, 0x00];
    assert_eq!(sleep_type(&dsdt(&surrounded(&s5)), 5), Ok((7, 7)));
    // One, a word, a double word, a quad word.
    let s5 = [0x08, b'_', b'S', b'5', b'_', 0x12, 0x09, 0x02, 0x01, 0x0B, 0x05, 0x00];
    assert_eq!(sleep_type(&dsdt(&s5), 5), Ok((1, 5)));
    let s5 = [0x08, b'_', b'S', b'5', b'_', 0x12, 0x10, 0x02, 0x0C, 0x06, 0, 0, 0, 0x0E, 0x03, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(sleep_type(&dsdt(&s5), 5), Ok((6, 3)));
    // A two-byte package length (lead byte 0x40 | low nibble, then a byte).
    let s5 = [0x08, b'_', b'S', b'5', b'_', 0x12, 0x46, 0x00, 0x02, 0x0A, 0x05, 0x00];
    assert_eq!(sleep_type(&dsdt(&s5), 5), Ok((5, 0)));
    // The old form: one element, a in the low byte, b in the next.
    let s5 = [0x08, b'_', b'S', b'5', b'_', 0x12, 0x05, 0x01, 0x0B, 0x07, 0x05];
    assert_eq!(sleep_type(&dsdt(&s5), 5), Ok((7, 5)));
    // Only three bits count.
    let s5 = [0x08, b'_', b'S', b'5', b'_', 0x12, 0x06, 0x02, 0x0A, 0x0F, 0x0A, 0x09];
    assert_eq!(sleep_type(&dsdt(&s5), 5), Ok((7, 1)));
}

#[test]
fn other_states_and_other_names_are_not_taken_for_s5() {
    let mut body = Vec::new();
    body.extend_from_slice(&[0x08, b'_', b'S', b'3', b'_', 0x12, 0x06, 0x02, 0x0A, 0x01, 0x0A, 0x01]);
    body.extend_from_slice(&[0x08, b'_', b'S', b'5', b'_', 0x12, 0x06, 0x02, 0x0A, 0x02, 0x0A, 0x03]);
    let table = dsdt(&body);
    assert_eq!(sleep_type(&table, 3), Ok((1, 1)));
    assert_eq!(sleep_type(&table, 5), Ok((2, 3)));
    assert_eq!(sleep_type(&table, 4), Err("no \\_S5 in the DSDT: the firmware says nothing about switching off"));
    assert!(sleep_type(&table, 6).is_err());
}

#[test]
fn what_is_not_a_constant_package_is_refused() {
    assert_eq!(
        sleep_type(&dsdt(&surrounded(&[])), 5),
        Err("no \\_S5 in the DSDT: the firmware says nothing about switching off"),
        "only in a string"
    );
    // Method (_S5, 0) { Return (Package () { 5, 5 }) }
    let method = [0x14, 0x0E, b'_', b'S', b'5', b'_', 0x00, 0xA4, 0x12, 0x06, 0x02, 0x0A, 0x05, 0x0A, 0x05];
    assert_eq!(sleep_type(&dsdt(&method), 5), Err("\\_S5 is a method, not a package: it needs an AML interpreter"));
    // Name (_S5, Zero) - not a package.
    assert_eq!(sleep_type(&dsdt(&[0x08, b'_', b'S', b'5', b'_', 0x00]), 5), Err("\\_S5 is not a package of numbers"));
    // A package whose element is a variable (Local0, 0x60), not a number.
    let s5 = [0x08, b'_', b'S', b'5', b'_', 0x12, 0x05, 0x02, 0x60, 0x0A, 0x05];
    assert_eq!(sleep_type(&dsdt(&s5), 5), Err("\\_S5 is not a package of numbers"));
    // Cut short.
    let s5 = [0x08, b'_', b'S', b'5', b'_', 0x12, 0x06, 0x02, 0x0A];
    assert_eq!(sleep_type(&dsdt(&s5), 5), Err("\\_S5 is not a package of numbers"));
    let s5 = [0x08, b'_', b'S', b'5', b'_', 0x12, 0x02, 0x00];
    assert_eq!(sleep_type(&dsdt(&s5), 5), Err("\\_S5 is not a package of numbers"), "no elements");
}

/// A chipset: PM1a and PM1b control registers, an SMI command port,
/// a reset port. ACPI mode comes `mode_delay` ticks after the SMI write
/// of the right value.
#[derive(Default)]
struct Chipset {
    pm1a: u16,
    pm1b: u16,
    time: u64,
    mode_at: Option<u64>,
    mode_delay: u64,
    /// Every write: (port, value).
    writes: Vec<(u16, u16)>,
    /// The sleep type entered, by PM1a (the register that acts).
    entered: Option<u16>,
    reset_with: Option<u8>,
    /// The SMI handler is broken: ACPI mode never comes.
    stuck: bool,
}

const PM1A: u16 = 0x604;
const PM1B: u16 = 0x704;
const SMI: u16 = 0xB2;
const RESET: u16 = 0xCF9;

fn controls() -> Controls {
    Controls { pm1a_control: PM1A, pm1b_control: 0, smi_command: SMI, acpi_enable: 0xF1, reset_port: RESET, reset_value: 0x06 }
}

impl Ports for Chipset {
    fn read16(&mut self, port: u16) -> u16 {
        if self.mode_at.is_some_and(|at| self.time >= at) {
            self.pm1a |= pm1::SCI_ENABLE;
            self.pm1b |= pm1::SCI_ENABLE;
        }
        match port {
            PM1A => self.pm1a,
            PM1B => self.pm1b,
            _ => panic!("a read of port {port:#x}"),
        }
    }

    fn write16(&mut self, port: u16, value: u16) {
        self.writes.push((port, value));
        // SLP_EN reads as 0: it is an action, not a state.
        let kept = value & !pm1::SLEEP_ENABLE;
        match port {
            PM1A => {
                self.pm1a = kept;
                if value & pm1::SLEEP_ENABLE != 0 {
                    assert!(self.pm1a & pm1::SCI_ENABLE != 0, "SLP_EN before ACPI mode");
                    self.entered = Some((value & pm1::SLEEP_TYPE_MASK) >> pm1::SLEEP_TYPE_SHIFT);
                }
            }
            PM1B => self.pm1b = kept,
            _ => panic!("a 16-bit write of port {port:#x}"),
        }
    }

    fn write8(&mut self, port: u16, value: u8) {
        self.writes.push((port, u16::from(value)));
        match port {
            SMI if value == 0xF1 && !self.stuck => self.mode_at = Some(self.time + self.mode_delay),
            SMI => {}
            RESET => self.reset_with = Some(value),
            _ => panic!("an 8-bit write of port {port:#x}"),
        }
    }

    fn pause(&mut self) {
        self.time += 1;
    }

    fn ticks(&mut self) -> u64 {
        self.time
    }
}

#[test]
fn switching_off_enters_acpi_mode_then_s5() {
    let mut chipset = Chipset { mode_delay: 5, pm1a: 0x0200, ..Chipset::default() }; // some other bit set
    let why = switch_off(&mut chipset, &controls(), (5, 0));
    assert_eq!(why, "the machine is still on after SLP_EN", "the simulator does not stop the program");
    assert_eq!(chipset.entered, Some(5));
    // ACPI_ENABLE to the SMI port; then SLP_TYP alone, then with SLP_EN -
    // the other bits kept, SCI_EN among them.
    assert_eq!(chipset.writes, std::vec![(SMI, 0xF1), (PM1A, 0x0200 | 1 | 5 << 10), (PM1A, 0x0200 | 1 | 5 << 10 | 1 << 13)]);
    assert!(chipset.time >= STOP_WAIT, "it waited before saying it did not work");
}

#[test]
fn a_machine_in_acpi_mode_is_not_switched_again() {
    let mut chipset = Chipset { pm1a: pm1::SCI_ENABLE, ..Chipset::default() };
    switch_off(&mut chipset, &Controls { smi_command: 0, ..controls() }, (0, 0));
    assert_eq!(chipset.entered, Some(0));
    assert!(chipset.writes.iter().all(|&(port, _)| port != SMI));
}

#[test]
fn both_pm1_registers_get_their_own_type() {
    let mut chipset = Chipset { pm1a: pm1::SCI_ENABLE, pm1b: pm1::SCI_ENABLE | 0x1C00, ..Chipset::default() };
    switch_off(&mut chipset, &Controls { pm1b_control: PM1B, ..controls() }, (7, 3));
    assert_eq!(chipset.entered, Some(7));
    assert_eq!(
        chipset.writes,
        std::vec![(PM1A, 1 | 7 << 10), (PM1B, 1 | 3 << 10), (PM1A, 1 | 7 << 10 | 1 << 13), (PM1B, 1 | 3 << 10 | 1 << 13)],
        "the old SLP_TYP in PM1b cleared, not ORed into"
    );
}

#[test]
fn a_chipset_that_stays_in_legacy_mode_is_reported() {
    let mut chipset = Chipset { stuck: true, ..Chipset::default() };
    assert_eq!(switch_off(&mut chipset, &controls(), (0, 0)), "the machine did not switch into ACPI mode");
    assert_eq!(chipset.entered, None, "SLP_EN never written");
    assert!(chipset.time >= ACPI_MODE_WAIT);
    let mut chipset = Chipset::default();
    assert_eq!(
        switch_off(&mut chipset, &Controls { smi_command: 0, ..controls() }, (0, 0)),
        "the machine is not in ACPI mode, and the FADT names no way to switch it"
    );
}

#[test]
fn reset_writes_the_reset_value() {
    let mut chipset = Chipset::default();
    assert_eq!(reset(&mut chipset, &controls()), "the machine is still running after the reset write");
    assert_eq!(chipset.reset_with, Some(0x06));
    assert_eq!(chipset.writes, std::vec![(RESET, 0x06)]);
}

/// PM1 event registers (K15): status at 0x600 (write 1 to clear), enable
/// at 0x602, a press from a button.
#[derive(Default)]
struct Button {
    status: u16,
    enable: u16,
    writes: Vec<(u16, u16)>,
}

impl Ports for Button {
    fn read16(&mut self, port: u16) -> u16 {
        match port {
            0x600 => self.status,
            0x602 => self.enable,
            _ => panic!("a read of port {port:#x}"),
        }
    }

    fn write16(&mut self, port: u16, value: u16) {
        self.writes.push((port, value));
        match port {
            0x600 => self.status &= !value,
            0x602 => self.enable = value,
            _ => panic!("a write of port {port:#x}"),
        }
    }

    fn write8(&mut self, port: u16, _value: u8) {
        panic!("an 8-bit write of port {port:#x}");
    }

    fn pause(&mut self) {}

    fn ticks(&mut self) -> u64 {
        0
    }
}

#[test]
fn the_power_button_is_armed_and_its_press_taken_alone() {
    let events = Events { pm1a: 0x600, pm1b: 0, length: 4 };
    // An old press, and the timer's enable (bit 0) already set.
    let mut b = Button { status: pm1::POWER_BUTTON | 1, enable: 1, ..Button::default() };
    arm_power_button(&mut b, &events);
    assert_eq!(b.enable, 1 | pm1::POWER_BUTTON, "its enable set, the other kept");
    assert_eq!(b.status, 1, "the old press forgotten, the timer's event left");
    assert!(!power_button_pressed(&mut b, &events));
    b.status |= pm1::POWER_BUTTON;
    assert!(power_button_pressed(&mut b, &events));
    assert_eq!(b.status, 1, "the press cleared, nothing else");
    assert_eq!(b.writes.last(), Some(&(0x600, pm1::POWER_BUTTON)));
    assert!(!power_button_pressed(&mut b, &events), "one press, one answer");
}

// ---- GPEs and the embedded controller (K17, K159) ----

/// A FADT of `length` bytes with GPE0 at `gpe0` (`gpe0_length` bytes)
/// and GPE1 at `gpe1` (its events from `gpe1_base`).
fn fadt(length: usize, gpe0: u32, gpe0_length: u8, gpe1: u32, gpe1_length: u8, gpe1_base: u8) -> Vec<u8> {
    let mut bytes = std::vec![0u8; length];
    bytes[0..4].copy_from_slice(b"FACP");
    bytes[80..84].copy_from_slice(&gpe0.to_le_bytes());
    bytes[84..88].copy_from_slice(&gpe1.to_le_bytes());
    bytes[92] = gpe0_length;
    bytes[93] = gpe1_length;
    bytes[94] = gpe1_base;
    bytes
}

#[test]
fn gpe_blocks_are_read_from_the_fadt() {
    use gpe::{blocks, Block};
    // QEMU's pc machine: GPE0 at 0xAFE0, 4 bytes; no GPE1.
    assert_eq!(blocks(&fadt(244, 0xAFE0, 4, 0, 0, 0)), std::vec![Block { port: 0xAFE0, length: 4, base: 0 }]);
    // Both blocks; GPE1's events from 0x20.
    assert_eq!(
        blocks(&fadt(132, 0x420, 8, 0x440, 4, 0x20)),
        std::vec![Block { port: 0x420, length: 8, base: 0 }, Block { port: 0x440, length: 4, base: 0x20 }]
    );
    // X_GPE0_BLK in I/O space wins over GPE0_BLK.
    let mut x = fadt(244, 0x420, 16, 0, 0, 0);
    x[220] = 1;
    x[224..232].copy_from_slice(&0x1820u64.to_le_bytes());
    assert_eq!(blocks(&x), std::vec![Block { port: 0x1820, length: 16, base: 0 }]);
    // In memory space: GPE0_BLK, the port, is used instead.
    x[220] = 0;
    assert_eq!(blocks(&x), std::vec![Block { port: 0x420, length: 16, base: 0 }]);
    // Refused: an odd length, past the ports' end, GPE1 overlapping
    // GPE0's ports or its numbers, a FADT too short to say.
    assert_eq!(blocks(&fadt(244, 0x420, 5, 0, 0, 0)), std::vec![]);
    assert_eq!(blocks(&fadt(244, 0xFFFE, 4, 0, 0, 0)), std::vec![]);
    assert_eq!(blocks(&fadt(244, 0x420, 8, 0x422, 4, 0x40)).len(), 1);
    assert_eq!(blocks(&fadt(244, 0x420, 8, 0x440, 4, 0x10)).len(), 1);
    assert_eq!(blocks(&[0u8; 60]), std::vec![]);
}

/// GPE ports, simulated: status bits are set by `raise` and cleared by
/// writing 1; enable bits are what was written.
#[derive(Default)]
struct GpePorts {
    bytes: std::collections::HashMap<u16, u8>,
    writes: Vec<(u16, u8)>,
}

const BLOCK: gpe::Block = gpe::Block { port: 0x600, length: 8, base: 0 };

impl GpePorts {
    fn raise(&mut self, gpe: u16) {
        *self.bytes.entry(BLOCK.port + gpe / 8).or_default() |= 1 << (gpe % 8);
    }
    fn status(&self, gpe: u16) -> bool {
        self.bytes.get(&(BLOCK.port + gpe / 8)).is_some_and(|b| b & (1 << (gpe % 8)) != 0)
    }
    fn enabled(&self, gpe: u16) -> bool {
        self.bytes.get(&(BLOCK.port + 4 + gpe / 8)).is_some_and(|b| b & (1 << (gpe % 8)) != 0)
    }
}

impl gpe::Io for GpePorts {
    fn read8(&mut self, port: u16) -> Result<u8, &'static str> {
        Ok(self.bytes.get(&port).copied().unwrap_or(0))
    }
    fn write8(&mut self, port: u16, value: u8) -> Result<(), &'static str> {
        self.writes.push((port, value));
        if port < BLOCK.port + 4 {
            *self.bytes.entry(port).or_default() &= !value; // status: write 1 to clear
        } else {
            self.bytes.insert(port, value);
        }
        Ok(())
    }
}

#[test]
fn gpes_start_with_only_their_methods_enabled() {
    use gpe::{Gpes, Trigger};
    let mut io = GpePorts::default();
    // The firmware left event 9 enabled and pending, and 3 pending.
    io.bytes.insert(0x605, 0x02);
    io.raise(9);
    io.raise(3);
    let (gpes, outside) = Gpes::start(&mut io, std::vec![BLOCK], &[(0x02, Trigger::Edge), (0x11, Trigger::Level), (0x40, Trigger::Level)]);
    assert_eq!((gpes.enabled(), outside), (2, 1), "0x40 is in no block");
    assert!(io.enabled(2) && io.enabled(0x11) && !io.enabled(9));
    assert!(!io.status(9) && !io.status(3), "old events cleared");
}

#[test]
fn gpes_are_dispatched_cleared_and_disabled_when_they_misbehave() {
    use gpe::{Gpes, Trigger, Work, STORM};
    let mut io = GpePorts::default();
    let (mut gpes, _) = Gpes::start(&mut io, std::vec![BLOCK], &[(0x02, Trigger::Edge), (0x0A, Trigger::Level)]);
    // Nothing pending: nothing to do.
    assert_eq!(gpes.pending(&mut io, 0), std::vec![]);
    // An edge event: cleared before its method runs.
    io.raise(2);
    assert_eq!(gpes.pending(&mut io, 1), std::vec![Work::Run(2, Trigger::Edge)]);
    assert!(!io.status(2));
    // A level one: left set until `done`.
    io.raise(0x0A);
    assert_eq!(gpes.pending(&mut io, 2), std::vec![Work::Run(0x0A, Trigger::Level)]);
    assert!(io.status(0x0A));
    gpes.done(&mut io, 0x0A, Trigger::Level);
    assert!(!io.status(0x0A));
    // Pending but not enabled: not ours, not touched.
    io.raise(5);
    assert_eq!(gpes.pending(&mut io, 3), std::vec![]);
    // Enabled behind our back, with no method: disabled.
    io.bytes.insert(0x604, io.bytes[&0x604] | 1 << 6);
    io.raise(6);
    assert_eq!(gpes.pending(&mut io, 4), std::vec![Work::Disabled(6, "pending, with no method to run")]);
    assert!(!io.enabled(6) && !io.status(6));
    // A level event whose method does not quieten it: after STORM
    // times in two seconds, disabled - the others stay.
    // (It ran once already, at tick 2: the STORM-th run more is the last.)
    let mut runs = 0;
    loop {
        io.raise(0x0A);
        match gpes.pending(&mut io, 10)[..] {
            [Work::Run(gpe, trigger)] => {
                gpes.done(&mut io, gpe, trigger);
                runs += 1;
            }
            [Work::Disabled(0x0A, _)] => break,
            ref other => panic!("{other:?}"),
        }
        assert!(runs < 10 * STORM);
    }
    assert_eq!(runs + 1, STORM);
    assert!(!io.enabled(0x0A) && io.enabled(2));
    assert_eq!(gpes.enabled(), 1);
}

#[test]
fn gpes_that_come_often_but_slowly_are_not_a_storm() {
    use gpe::{Gpes, Trigger, Work, STORM, STORM_TICKS};
    let mut io = GpePorts::default();
    let (mut gpes, _) = Gpes::start(&mut io, std::vec![BLOCK], &[(1, Trigger::Edge)]);
    for i in 0..u64::from(STORM) * 3 {
        io.raise(1);
        // STORM / 2 a window.
        let now = i * 2 * STORM_TICKS / u64::from(STORM) + i / 50;
        assert_eq!(gpes.pending(&mut io, now), std::vec![Work::Run(1, Trigger::Edge)]);
    }
}

#[test]
fn gpe_method_names_are_read() {
    use gpe::{method, Trigger};
    assert_eq!(method(*b"_L17"), Some((0x17, Trigger::Level)));
    assert_eq!(method(*b"_E0A"), Some((0x0A, Trigger::Edge)));
    assert_eq!(method(*b"_EFF"), Some((0xFF, Trigger::Edge)));
    assert_eq!(method(*b"_Q17"), None);
    assert_eq!(method(*b"_LXY"), None);
    assert_eq!(method(*b"L17_"), None);
}

/// An embedded controller, simulated: 256 bytes of RAM, the command
/// and data ports, events waiting to be queried.
#[derive(Default)]
struct SimulatedEc {
    ram: std::vec::Vec<u8>,
    phase: Phase,
    output: Option<u8>,
    events: Vec<u8>,
    /// Never takes a byte (IBF stays set): a controller that hangs.
    stuck: bool,
    pauses: u32,
}

#[derive(Default, Clone, Copy)]
enum Phase {
    #[default]
    Idle,
    ReadAddress,
    WriteAddress,
    WriteValue(u8),
}

const EC: ec::Ec = ec::Ec { data: 0x62, command: 0x66 };

impl gpe::Io for SimulatedEc {
    fn read8(&mut self, port: u16) -> Result<u8, &'static str> {
        if port == EC.command {
            let mut status = 0;
            if self.output.is_some() {
                status |= ec::status::OUTPUT_FULL;
            }
            if self.stuck {
                status |= ec::status::INPUT_FULL;
            }
            if !self.events.is_empty() {
                status |= ec::status::SCI_EVENT;
            }
            return Ok(status);
        }
        Ok(self.output.take().unwrap_or(0))
    }

    fn write8(&mut self, port: u16, value: u8) -> Result<(), &'static str> {
        if self.ram.is_empty() {
            self.ram = std::vec![0; 256];
        }
        if port == EC.command {
            self.phase = match value {
                ec::command::READ => Phase::ReadAddress,
                ec::command::WRITE => Phase::WriteAddress,
                ec::command::QUERY => {
                    self.output = Some(if self.events.is_empty() { 0 } else { self.events.remove(0) });
                    Phase::Idle
                }
                _ => Phase::Idle,
            };
            return Ok(());
        }
        self.phase = match self.phase {
            Phase::ReadAddress => {
                self.output = Some(self.ram[usize::from(value)]);
                Phase::Idle
            }
            Phase::WriteAddress => Phase::WriteValue(value),
            Phase::WriteValue(address) => {
                self.ram[usize::from(address)] = value;
                Phase::Idle
            }
            Phase::Idle => Phase::Idle,
        };
        Ok(())
    }
}

impl ec::Wait for SimulatedEc {
    fn pause(&mut self) {
        self.pauses += 1;
    }
}

#[test]
fn the_embedded_controller_is_read_written_and_queried() {
    let mut sim = SimulatedEc::default();
    EC.write(&mut sim, 0x10, 0xA5).unwrap();
    assert_eq!(EC.read(&mut sim, 0x10), Ok(0xA5));
    assert_eq!(EC.read(&mut sim, 0x11), Ok(0));
    assert_eq!(EC.has_event(&mut sim), Ok(false));
    sim.events = std::vec![0x20, 0x31];
    assert_eq!(EC.has_event(&mut sim), Ok(true));
    assert_eq!(EC.query(&mut sim), Ok(Some(0x20)));
    assert_eq!(EC.query(&mut sim), Ok(Some(0x31)));
    assert_eq!(EC.has_event(&mut sim), Ok(false));
    assert_eq!(EC.query(&mut sim), Ok(None));
    // A byte left in the data port by a cut-short transaction is not
    // taken for the next answer.
    sim.output = Some(0x77);
    assert_eq!(EC.read(&mut sim, 0x10), Ok(0xA5));
    assert_eq!(sim.pauses, 0, "a quick controller is never paused for");
}

#[test]
fn a_controller_that_hangs_is_an_error_not_a_hang() {
    let mut sim = SimulatedEc { stuck: true, ..SimulatedEc::default() };
    assert!(EC.read(&mut sim, 0x10).is_err());
    assert_eq!(sim.pauses, ec::WAIT_PAUSES);
    assert!(EC.write(&mut sim, 0x10, 1).is_err());
    assert!(EC.query(&mut sim).is_err());
}
