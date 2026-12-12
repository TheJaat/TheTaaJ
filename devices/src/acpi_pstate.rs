//! The processors' performance states as the firmware gives them (K157's
//! P-states, first step pss-1): each processor's `_PCT`, `_PSS` and
//! `_PPC` (ACPI 6.5, 8.4.5), read by `power` and said. Nothing is handed
//! to the kernel: which speed a CPU runs at is a policy to agree with
//! the scheduler's lane (Track A) first, as cst-1's idle states were.
//!
//! - `_PCT`: a package of two register buffers (Generic Register
//!   descriptors) - where a state is asked for (control) and where the
//!   current one is read (status). Intel's tables say Functional Fixed
//!   Hardware (space 0x7F): the MSRs IA32_PERF_CTL and IA32_PERF_STATUS.
//!   Older ones give System I/O ports.
//! - `_PSS`: a package per state, fastest first, each six integers - core
//!   frequency (MHz), power (mW), latency and bus-master latency (us),
//!   the control value to write and the status value that says it took.
//! - `_PPC`: the index of the fastest state allowed now (0: all); the
//!   firmware changes it (on battery, when hot) and says so with Notify
//!   0x80 on the processor. A method, or a name; absent means 0.
//!
//! Everything here comes from the firmware and is not trusted: a package
//! of the wrong shape is refused with why, numbers are clamped, and a
//! `_PPC` past the last state is said as such (Linux then ignores it).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use aml::{Host, Interpreter, Object};

/// The most states kept from one `_PSS`: ACPI sets no limit; real tables
/// have up to ~16 (and Linux's acpi-cpufreq none either). More is a
/// broken table, refused.
pub const STATES_MAX: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PState {
    pub mhz: u32,
    pub power_mw: u32,
    pub latency_us: u32,
    pub bus_master_latency_us: u32,
    pub control: u64,
    pub status: u64,
}

/// A `_PCT` register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Register {
    /// Functional Fixed Hardware: on x86 the performance MSRs.
    FixedHardware,
    Io { port: u16, bits: u8 },
    Unknown { space: u8 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PStates {
    pub control: Register,
    pub status: Register,
    pub states: Vec<PState>,
    /// `_PPC`: the fastest state allowed, an index into `states`.
    pub limit: u64,
}

const FIXED_HARDWARE: u8 = 0x7F;
const SYSTEM_IO: u8 = 1;
const GENERIC_REGISTER: u8 = 0x82;

fn register(object: &Object) -> Result<Register, &'static str> {
    let Object::Buffer(b) = object else { return Err("a _PCT register is not a buffer") };
    if b.len() < 15 || b[0] != GENERIC_REGISTER || u16::from_le_bytes([b[1], b[2]]) < 12 {
        return Err("a _PCT register is not a Generic Register descriptor");
    }
    let address = u64::from_le_bytes(b[7..15].try_into().unwrap_or([0; 8]));
    Ok(match b[3] {
        FIXED_HARDWARE => Register::FixedHardware,
        SYSTEM_IO if address <= u64::from(u16::MAX) => Register::Io { port: address as u16, bits: b[4] },
        space => Register::Unknown { space },
    })
}

/// `_PCT`'s value: (control, status).
pub fn parse_pct(pct: &Object) -> Result<(Register, Register), &'static str> {
    let Object::Package(items) = pct else { return Err("_PCT is not a package") };
    let [control, status] = &items[..] else { return Err("_PCT is not (control, status)") };
    Ok((register(control)?, register(status)?))
}

/// `_PSS`'s value: its states in its order.
pub fn parse_pss(pss: &Object) -> Result<Vec<PState>, &'static str> {
    let Object::Package(items) = pss else { return Err("_PSS is not a package") };
    if items.len() > STATES_MAX {
        return Err("_PSS has more states than any processor");
    }
    let clamp = |v: u64| v.min(u64::from(u32::MAX)) as u32;
    items
        .iter()
        .map(|item| {
            let Object::Package(fields) = item else { return Err("a P-state is not a package") };
            let [Object::Integer(mhz), Object::Integer(power), Object::Integer(latency), Object::Integer(bus), Object::Integer(control), Object::Integer(status)] = &fields[..]
            else {
                return Err("a P-state is not six integers");
            };
            Ok(PState { mhz: clamp(*mhz), power_mw: clamp(*power), latency_us: clamp(*latency), bus_master_latency_us: clamp(*bus), control: *control, status: *status })
        })
        .collect()
}

/// Processor `path`'s P-states: None if it has no `_PSS`. `_PCT` is
/// required with it (ACPI 6.5, 8.4.5); `_PPC` is 0 when absent.
pub fn read(aml: &mut Interpreter, path: &str, host: &mut dyn Host) -> Option<Result<PStates, String>> {
    let pss_name = format!("{path}._PSS");
    aml.get(&pss_name)?;
    let mut eval = |what: &str| -> Option<Result<Object, String>> {
        let name = format!("{path}.{what}");
        aml.get(&name)?;
        Some(aml.evaluate(&name, &[], host).map_err(|e| format!("{what}: {e:?}")))
    };
    let result = (|| {
        let states = parse_pss(&eval("_PSS").unwrap_or_else(|| Err(String::from("no _PSS")))?)?;
        let (control, status) = match eval("_PCT") {
            None => return Err(String::from("_PSS without _PCT")),
            Some(value) => parse_pct(&value?)?,
        };
        let limit = match eval("_PPC") {
            None => 0,
            Some(Ok(Object::Integer(n))) => n,
            Some(Ok(_)) => return Err(String::from("_PPC is not an integer")),
            Some(Err(e)) => return Err(e),
        };
        Ok(PStates { control, status, states, limit })
    })();
    Some(result)
}

fn register_name(r: Register) -> String {
    match r {
        Register::FixedHardware => String::from("the CPU's MSRs"),
        Register::Io { port, bits } => format!("I/O {port:#x} ({bits} bits)"),
        Register::Unknown { space } => format!("unknown (space {space:#x})"),
    }
}

/// `2400 MHz 35000 mW, 1800 MHz 20000 mW, 800 MHz 6000 mW (10 us);
/// control the CPU's MSRs; _PPC 1: up to 1800 MHz`.
pub fn describe(p: &PStates) -> String {
    let mut line = String::new();
    for (n, s) in p.states.iter().enumerate() {
        if n > 0 {
            line.push_str(", ");
        }
        line.push_str(&format!("{} MHz {} mW", s.mhz, s.power_mw));
    }
    let latency = p.states.iter().map(|s| s.latency_us).max().unwrap_or(0);
    line.push_str(&format!(" ({latency} us); control {}", register_name(p.control)));
    if p.status != p.control {
        line.push_str(&format!(", status {}", register_name(p.status)));
    }
    match (p.limit, p.states.get(p.limit as usize)) {
        (0, _) => line.push_str("; _PPC 0: all allowed"),
        (n, Some(s)) => line.push_str(&format!("; _PPC {n}: up to {} MHz", s.mhz)),
        (n, None) => line.push_str(&format!("; _PPC {n}: past the last state - ignored")),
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

    // testdata/README.md: \_SB.CPX0 with _PCT (fixed hardware), three
    // _PSS states and a _PPC method returning 1.
    const PSTATES: &[u8] = include_bytes!("../testdata/ssdt-pstates.aml");

    fn generic(space: u8, width: u8, address: u64) -> Object {
        let mut b = vec![GENERIC_REGISTER, 12, 0, space, width, 0, 0];
        b.extend_from_slice(&address.to_le_bytes());
        b.extend_from_slice(&[0x79, 0]);
        Object::Buffer(b)
    }

    fn state(mhz: u64) -> Object {
        Object::Package(vec![Object::Integer(mhz), Object::Integer(1000), Object::Integer(10), Object::Integer(10), Object::Integer(mhz / 100 << 8), Object::Integer(mhz / 100 << 8)])
    }

    #[test]
    fn the_states_are_read_from_the_table() {
        let mut aml = Interpreter::new();
        aml.load(PSTATES, &mut Nothing).unwrap();
        let cpus = crate::acpi_cstate::processors(&mut aml, &mut Nothing);
        assert_eq!(cpus, ["\\_SB_.CPX0"]);
        let p = read(&mut aml, &cpus[0], &mut Nothing).unwrap().unwrap();
        assert_eq!((p.control, p.status, p.limit), (Register::FixedHardware, Register::FixedHardware, 1));
        assert_eq!(p.states[0], PState { mhz: 2400, power_mw: 35000, latency_us: 10, bus_master_latency_us: 10, control: 0x1800, status: 0x1800 });
        assert_eq!(p.states.len(), 3);
        assert_eq!(describe(&p), "2400 MHz 35000 mW, 1800 MHz 20000 mW, 800 MHz 6000 mW (10 us); control the CPU's MSRs; _PPC 1: up to 1800 MHz");
        // No _PSS: None, not an error.
        assert!(read(&mut aml, "\\_SB_.CPX1", &mut Nothing).is_none());
    }

    #[test]
    fn what_is_not_a_pss_or_a_pct() {
        assert_eq!(parse_pss(&Object::Integer(1)), Err("_PSS is not a package"));
        assert_eq!(parse_pss(&Object::Package(vec![Object::Integer(1)])), Err("a P-state is not a package"));
        assert_eq!(parse_pss(&Object::Package(vec![Object::Package(vec![Object::Integer(1); 5])])), Err("a P-state is not six integers"));
        assert_eq!(parse_pss(&Object::Package(vec![state(800); STATES_MAX + 1])), Err("_PSS has more states than any processor"));
        assert_eq!(parse_pss(&Object::Package(vec![])), Ok(vec![]));
        // Huge numbers are clamped, not wrapped.
        let big = Object::Package(vec![Object::Package(vec![Object::Integer(u64::MAX); 6])]);
        assert_eq!(parse_pss(&big).unwrap()[0].mhz, u32::MAX);

        assert_eq!(parse_pct(&Object::Package(vec![generic(FIXED_HARDWARE, 0, 0)])), Err("_PCT is not (control, status)"));
        assert_eq!(parse_pct(&Object::Package(vec![Object::Integer(0), Object::Integer(0)])), Err("a _PCT register is not a buffer"));
        let short = Object::Buffer(vec![GENERIC_REGISTER, 12, 0]);
        assert_eq!(parse_pct(&Object::Package(vec![short.clone(), short])), Err("a _PCT register is not a Generic Register descriptor"));
        assert_eq!(
            parse_pct(&Object::Package(vec![generic(SYSTEM_IO, 16, 0xB2), generic(3, 8, 0)])),
            Ok((Register::Io { port: 0xB2, bits: 16 }, Register::Unknown { space: 3 }))
        );
    }

    #[test]
    fn the_limit_is_said_and_checked() {
        let p = |limit| PStates { control: Register::Io { port: 0xB2, bits: 8 }, status: Register::Io { port: 0xB3, bits: 8 }, states: vec![parse_pss(&Object::Package(vec![state(2000)])).unwrap()[0]], limit };
        assert_eq!(describe(&p(0)), "2000 MHz 1000 mW (10 us); control I/O 0xb2 (8 bits), status I/O 0xb3 (8 bits); _PPC 0: all allowed");
        assert!(describe(&p(5)).ends_with("; _PPC 5: past the last state - ignored"));
    }
}
