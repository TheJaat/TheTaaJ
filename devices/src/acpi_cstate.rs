//! The processors' idle states as the firmware gives them (K157's first
//! step, cst-1): each processor's `_CST` (ACPI 6.5, 8.4.1.1), read by
//! `power` and said. Which state an idle CPU enters is the scheduler's
//! (the kernel's idle loop: `sched`'s lane), so this step only reads them;
//! handing them to the kernel is the next, agreed with that lane.
//!
//! `_CST` is a package: a count, then a package per state - its register
//! (a buffer holding a Generic Register descriptor), its type (C1, C2,
//! C3), its worst-case latency to enter and leave (microseconds) and its
//! average power (milliwatts). The register says how to enter it:
//! - Functional Fixed Hardware (space 0x7F), Intel's (vendor 1): class 2
//!   is `mwait` with the address as its hint, the access size's bit 0
//!   "hardware coordinated" and bit 1 "bus master avoidance"; classes 0
//!   and 1 are a plain halt (C1).
//! - System I/O (space 1): a read of the port enters it (the chipset's
//!   P_LVLx).
//! Anything else is kept, said as unknown, and never to be entered.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use aml::{Host, Interpreter, Object};

/// How a state is entered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Halt,
    Mwait { hint: u32, coordinated: bool, bus_master_avoidance: bool },
    Io { port: u16 },
    /// A register this does not know how to use: its address space.
    Unknown { space: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CState {
    /// 1, 2 or 3.
    pub kind: u8,
    pub latency_us: u32,
    pub power_mw: u32,
    pub how: How,
}

const FIXED_HARDWARE: u8 = 0x7F;
const SYSTEM_IO: u8 = 1;
const INTEL: u8 = 1;
const GENERIC_REGISTER: u8 = 0x82;

/// A `_CST`'s value as its states, in its order; or why it is not one.
/// A state whose type is not 1-3 is left out (the specification allows
/// no other); a count that disagrees with the states that follow is not
/// trusted - the states are what is read.
pub fn parse(cst: &Object) -> Result<Vec<CState>, &'static str> {
    let Object::Package(items) = cst else { return Err("_CST is not a package") };
    let Some(Object::Integer(_count)) = items.first() else { return Err("_CST has no count") };
    let mut states = Vec::new();
    for item in &items[1..] {
        let Object::Package(fields) = item else { return Err("a C-state is not a package") };
        let [Object::Buffer(register), Object::Integer(kind), Object::Integer(latency), Object::Integer(power)] = &fields[..] else {
            return Err("a C-state is not (register, type, latency, power)");
        };
        if !(1..=3).contains(kind) {
            continue;
        }
        states.push(CState {
            kind: *kind as u8,
            latency_us: (*latency).min(u64::from(u32::MAX)) as u32,
            power_mw: (*power).min(u64::from(u32::MAX)) as u32,
            how: how(register)?,
        });
    }
    Ok(states)
}

/// A register buffer's Generic Register descriptor (ACPI 6.5, 6.4.3.7):
/// 0x82, length 12 (16 bits), space, bit width, bit offset, access size,
/// address (64 bits).
fn how(buffer: &[u8]) -> Result<How, &'static str> {
    if buffer.len() < 15 || buffer[0] != GENERIC_REGISTER || u16::from_le_bytes([buffer[1], buffer[2]]) < 12 {
        return Err("a C-state's register is not a Generic Register descriptor");
    }
    let (space, width, offset, access) = (buffer[3], buffer[4], buffer[5], buffer[6]);
    let address = u64::from_le_bytes(buffer[7..15].try_into().unwrap_or([0; 8]));
    Ok(match space {
        // Intel's: the bit width is the vendor, the bit offset the class.
        FIXED_HARDWARE if width == INTEL && offset == 2 => How::Mwait {
            hint: address as u32,
            coordinated: access & 1 != 0,
            bus_master_avoidance: access & 2 != 0,
        },
        FIXED_HARDWARE if width == INTEL && offset < 2 => How::Halt,
        SYSTEM_IO if address <= u64::from(u16::MAX) => How::Io { port: address as u16 },
        _ => How::Unknown { space },
    })
}

/// The processors in the namespace: `Processor` objects and devices of
/// `_HID` ACPI0007 (ACPI 6.5, 8.4: the old way and the new).
pub fn processors(aml: &mut Interpreter, host: &mut dyn Host) -> Vec<String> {
    let mut paths: Vec<String> = aml.names().filter(|(_, o)| matches!(o, Object::Processor { .. })).map(|(p, _)| p.clone()).collect();
    paths.extend(aml.devices(host).into_iter().filter(|d| d.hid.as_deref() == Some("ACPI0007")).map(|d| d.path));
    paths.sort();
    paths
}

/// Processor `path`'s states: None if it has no `_CST`.
pub fn read(aml: &mut Interpreter, path: &str, host: &mut dyn Host) -> Option<Result<Vec<CState>, String>> {
    let name = format!("{path}._CST");
    aml.get(&name)?;
    Some(match aml.evaluate(&name, &[], host) {
        Ok(value) => parse(&value).map_err(String::from),
        Err(error) => Err(format!("{error:?}")),
    })
}

/// What the kernel is handed (K157, idle-states-1): abi::idle's table,
/// from a processor's states in their order. Only a halt and Intel's
/// mwait go: a port read's state (System I/O), one whose register this
/// does not know, and one that needs bus-master avoidance (a chipset
/// port, ARB_DIS) are left out, each with why. The least stay worth a
/// state is three times its exit latency, as `_CST` gives none; at most
/// abi::idle::ENTRIES_MAX, the shallowest first.
/// The firmware's milliwatts of the states `kernel_table` takes, in its
/// order (K247, m7-power-1: what `devices::savings` weighs each state's
/// time by). The same choice: a halt and an mwait without bus-master
/// avoidance, at most abi::idle::ENTRIES_MAX.
pub fn kernel_powers(states: &[CState]) -> Vec<u32> {
    states
        .iter()
        .filter(|s| matches!(s.how, How::Halt | How::Mwait { bus_master_avoidance: false, .. }))
        .take(abi::idle::ENTRIES_MAX)
        .map(|s| s.power_mw)
        .collect()
}

pub fn kernel_table(states: &[CState]) -> (Vec<u8>, Vec<String>) {
    use abi::idle::{ENTRIES_MAX, KIND_HALT, KIND_MWAIT};
    let mut table = Vec::new();
    let mut dropped = Vec::new();
    let mut taken = 0;
    for s in states {
        let (kind, hint) = match s.how {
            How::Halt => (KIND_HALT, 0),
            How::Mwait { bus_master_avoidance: true, .. } => {
                dropped.push(format!("C{}: needs bus-master avoidance (a chipset port)", s.kind));
                continue;
            }
            How::Mwait { hint, .. } => (KIND_MWAIT, hint),
            How::Io { port } => {
                dropped.push(format!("C{}: entered by reading port {port:#x} - not the kernel's to do", s.kind));
                continue;
            }
            How::Unknown { space } => {
                dropped.push(format!("C{}: an unknown register (space {space:#x})", s.kind));
                continue;
            }
        };
        if taken == ENTRIES_MAX {
            dropped.push(format!("C{}: more than {ENTRIES_MAX} states", s.kind));
            continue;
        }
        for word in [kind, hint, s.latency_us, s.latency_us.saturating_mul(3)] {
            table.extend_from_slice(&word.to_le_bytes());
        }
        taken += 1;
    }
    (table, dropped)
}

/// One line, for the log: `C1 halt, 1 us, 1000 mW; C2 mwait 0x10 ...`.
pub fn describe(states: &[CState]) -> String {
    let mut line = String::new();
    for (n, s) in states.iter().enumerate() {
        if n > 0 {
            line.push_str("; ");
        }
        let how = match s.how {
            How::Halt => String::from("halt"),
            How::Mwait { hint, coordinated, bus_master_avoidance } => format!(
                "mwait {hint:#04x}{}{}",
                if coordinated { " coordinated" } else { "" },
                if bus_master_avoidance { " bus-master-avoidance" } else { "" }
            ),
            How::Io { port } => format!("I/O {port:#x}"),
            How::Unknown { space } => format!("unknown (space {space:#x})"),
        };
        line.push_str(&format!("C{} {how}, {} us, {} mW", s.kind, s.latency_us, s.power_mw));
    }
    line
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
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

    // testdata/README.md: a processor \_SB.CPX0 (ACPI0007) with three
    // states - C1 halt, C2 by mwait 0x10, C3 by a read of port 0x415.
    const CSTATES: &[u8] = include_bytes!("../testdata/ssdt-cstates.aml");

    fn register(space: u8, width: u8, offset: u8, access: u8, address: u64) -> Object {
        let mut b = vec![GENERIC_REGISTER, 12, 0, space, width, offset, access];
        b.extend_from_slice(&address.to_le_bytes());
        b.extend_from_slice(&[0x79, 0]);
        Object::Buffer(b)
    }

    fn state(register: Object, kind: u64, latency: u64, power: u64) -> Object {
        Object::Package(vec![register, Object::Integer(kind), Object::Integer(latency), Object::Integer(power)])
    }

    #[test]
    fn the_processor_and_its_states_are_read_from_the_table() {
        let mut aml = Interpreter::new();
        aml.load(CSTATES, &mut Nothing).unwrap();
        let cpus = processors(&mut aml, &mut Nothing);
        assert_eq!(cpus, ["\\_SB_.CPX0"]);
        let states = read(&mut aml, &cpus[0], &mut Nothing).unwrap().unwrap();
        assert_eq!(
            states,
            [
                CState { kind: 1, latency_us: 1, power_mw: 1000, how: How::Halt },
                CState { kind: 2, latency_us: 50, power_mw: 500, how: How::Mwait { hint: 0x10, coordinated: true, bus_master_avoidance: false } },
                CState { kind: 3, latency_us: 100, power_mw: 100, how: How::Io { port: 0x415 } },
            ]
        );
        assert_eq!(describe(&states), "C1 halt, 1 us, 1000 mW; C2 mwait 0x10 coordinated, 50 us, 500 mW; C3 I/O 0x415, 100 us, 100 mW");
    }

    #[test]
    fn a_processor_without_cst_and_a_machine_without_processors() {
        let mut aml = Interpreter::new();
        assert!(processors(&mut aml, &mut Nothing).is_empty());
        aml.load(include_bytes!("../testdata/ssdt-lid-closing.aml"), &mut Nothing).unwrap();
        assert!(read(&mut aml, "\\_SB_.LID0", &mut Nothing).is_none(), "no _CST: None, not an error");
    }

    #[test]
    fn the_kernels_table_has_no_port_reads() {
        let mut aml = Interpreter::new();
        aml.load(CSTATES, &mut Nothing).unwrap();
        let states = read(&mut aml, "\\_SB_.CPX0", &mut Nothing).unwrap().unwrap();
        let (table, dropped) = kernel_table(&states);
        let words: Vec<u32> = table.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
        assert_eq!(words, [abi::idle::KIND_HALT, 0, 1, 3, abi::idle::KIND_MWAIT, 0x10, 50, 150]);
        assert_eq!(dropped, ["C3: entered by reading port 0x415 - not the kernel's to do"]);
        // K247: the powers of the states taken, in the table's order.
        assert_eq!(kernel_powers(&states), [1000, 500]);
        let bm = CState { kind: 3, latency_us: 100, power_mw: 1, how: How::Mwait { hint: 0x20, coordinated: false, bus_master_avoidance: true } };
        let odd = CState { kind: 2, latency_us: 9, power_mw: 1, how: How::Unknown { space: 0 } };
        let (table, dropped) = kernel_table(&[states[0], states[0], states[0], states[0], states[0], bm, odd]);
        assert_eq!(table.len(), abi::idle::ENTRIES_MAX * abi::idle::ENTRY_BYTES);
        assert_eq!(dropped.len(), 3);
        assert!(dropped[0].contains("more than 4"));
        assert!(dropped[1].contains("bus-master"));
        assert!(dropped[2].contains("unknown register"));
        let mut many = [states[1]; 6];
        many[0].power_mw = 7;
        assert_eq!(kernel_powers(&[bm, odd, many[0], many[1], many[2], many[3], many[4]]), [7, 500, 500, 500]);
    }

    #[test]
    fn what_is_not_a_cst() {
        assert!(parse(&Object::Integer(3)).is_err());
        assert!(parse(&Object::Package(vec![])).is_err(), "no count");
        assert!(parse(&Object::Package(vec![Object::Integer(1), Object::Integer(2)])).is_err(), "a state not a package");
        let short = Object::Package(vec![Object::Integer(1), Object::Package(vec![Object::Integer(1)])]);
        assert!(parse(&short).is_err(), "a state of one field");
        let bad_register = Object::Package(vec![Object::Integer(1), state(Object::Buffer(vec![0x82, 12, 0]), 1, 1, 1)]);
        assert!(parse(&bad_register).is_err(), "a register cut short");
    }

    #[test]
    fn odd_states_are_kept_apart_or_left_out() {
        let cst = Object::Package(vec![
            Object::Integer(9), // the count is not trusted
            state(register(FIXED_HARDWARE, INTEL, 2, 3, 0x20), 3, 200, 50),
            state(register(FIXED_HARDWARE, 2, 2, 0, 0x20), 2, 80, 80), // not Intel's
            state(register(0, 8, 0, 1, 0x1000), 2, 80, 80), // memory: unknown
            state(register(SYSTEM_IO, 8, 0, 1, 0x1_0000), 2, 80, 80), // past the ports
            state(register(SYSTEM_IO, 8, 0, 1, 0x415), 4, 80, 80), // C4: no such type
            state(register(FIXED_HARDWARE, INTEL, 1, 0, 0), 1, u64::MAX, 0),
        ]);
        let states = parse(&cst).unwrap();
        assert_eq!(states.len(), 5, "the C4 left out");
        assert_eq!(states[0].how, How::Mwait { hint: 0x20, coordinated: true, bus_master_avoidance: true });
        assert_eq!(states[1].how, How::Unknown { space: FIXED_HARDWARE });
        assert_eq!(states[2].how, How::Unknown { space: 0 });
        assert_eq!(states[3].how, How::Unknown { space: SYSTEM_IO });
        assert_eq!(states[4], CState { kind: 1, latency_us: u32::MAX, power_mw: 0, how: How::Halt });
        assert!(describe(&states).contains("C2 unknown (space 0x7f), 80 us, 80 mW"));
    }
}
