//! Collaborative Processor Performance Control (K157, m7-power-1): a
//! processor's `_CPC` (ACPI 6.5, 8.4.6.1) - the firmware's description
//! of a CPU's speed on an abstract, unitless performance scale instead
//! of `_PSS`'s table of fixed states. ARM servers and laptops give it
//! (there is no `_PSS` on AArch64: CPPC is the P-state table there), and
//! so do x86 machines whose CPUs choose their own speed (Intel's HWP,
//! AMD's CPPC), where its registers are the CPU's MSRs.
//!
//! `_CPC` is a package: its entry count, its revision (2: 21 entries,
//! 3: 23), then each field an integer or a register (a Generic Register
//! descriptor - the space says where: system memory, PCC (a mailbox
//! shared with a platform controller), or 0x7F, the CPU's own
//! registers). The four capabilities (highest, nominal, lowest
//! nonlinear, lowest performance) are usually integers; the controls
//! (desired, minimum, maximum performance, the energy preference) are
//! registers. A register whose address is 0 in system memory is ACPI's
//! "not supported" for the optional fields.
//!
//! What power does with it here: read, checked and said - the scale,
//! its frequencies where revision 3 gives them (`mhz`, as Linux's
//! cppc_perf_to_khz), and where each control is written. Nothing is
//! handed to the kernel yet: on x86 the CPU's HWP already uses these
//! MSRs (energies.rs); on AArch64 a write of the desired performance
//! through PCC or system memory is a kernel or driver step to come.
//!
//! Everything here comes from the firmware and is not trusted: a
//! package of the wrong shape or a scale out of order is refused with
//! why.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use aml::{Host, Interpreter, Object};

/// A `_CPC` field: an integer, a register, or not supported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Integer(u64),
    Register { space: u8, width: u8, offset: u8, address: u64 },
    /// A register in system memory at address 0: not supported (ACPI
    /// 6.5, 8.4.6.1's note for the optional fields).
    Absent,
}

/// Generic Register spaces seen in `_CPC`s.
pub const SYSTEM_MEMORY: u8 = 0;
pub const SYSTEM_IO: u8 = 1;
pub const PCC: u8 = 0x0A;
pub const FIXED_HARDWARE: u8 = 0x7F;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cppc {
    pub revision: u64,
    /// The scale (integers; a register here is said as such and the
    /// scale left unknown): highest, nominal (the speed sustained),
    /// lowest nonlinear (below it the saving per step falls), lowest.
    pub highest: Option<u64>,
    pub nominal: Option<u64>,
    pub lowest_nonlinear: Option<u64>,
    pub lowest: Option<u64>,
    pub desired: Field,
    pub minimum: Field,
    pub maximum: Field,
    pub reference_counter: Field,
    pub delivered_counter: Field,
    pub enable: Field,
    pub autonomous: Field,
    pub energy_preference: Field,
    /// Revision 3: the frequencies of the lowest and nominal
    /// performance, in MHz (0 or absent: not given).
    pub lowest_mhz: Option<u64>,
    pub nominal_mhz: Option<u64>,
}

const GENERIC_REGISTER: u8 = 0x82;

fn field(object: &Object) -> Result<Field, &'static str> {
    match object {
        Object::Integer(v) => Ok(Field::Integer(*v)),
        Object::Buffer(b) => {
            if b.len() < 15 || b[0] != GENERIC_REGISTER || u16::from_le_bytes([b[1], b[2]]) < 12 {
                return Err("a _CPC register is not a Generic Register descriptor");
            }
            let address = u64::from_le_bytes(b[7..15].try_into().unwrap_or([0; 8]));
            if b[3] == SYSTEM_MEMORY && address == 0 {
                return Ok(Field::Absent);
            }
            Ok(Field::Register { space: b[3], width: b[4], offset: b[5], address })
        }
        _ => Err("a _CPC field is neither an integer nor a register"),
    }
}

/// `_CPC`'s value.
pub fn parse_cpc(cpc: &Object) -> Result<Cppc, &'static str> {
    let Object::Package(items) = cpc else { return Err("_CPC is not a package") };
    let (Some(Object::Integer(count)), Some(Object::Integer(revision))) = (items.first(), items.get(1)) else {
        return Err("_CPC does not start with its count and revision");
    };
    let wanted = match revision {
        2 => 21,
        3 => 23,
        _ => return Err("_CPC's revision is neither 2 nor 3"),
    };
    if *count != wanted || items.len() != wanted as usize {
        return Err("_CPC's entry count is not its revision's");
    }
    let fields: Vec<Field> = items[2..].iter().map(field).collect::<Result<_, _>>()?;
    let integer = |n: usize| match fields.get(n) {
        Some(Field::Integer(v)) => Some(*v),
        _ => None,
    };
    let at = |n: usize| fields.get(n).copied().unwrap_or(Field::Absent);
    // Field n of the package is fields[n - 2].
    let cppc = Cppc {
        revision: *revision,
        highest: integer(0),
        nominal: integer(1),
        lowest_nonlinear: integer(2),
        lowest: integer(3),
        desired: at(5),
        minimum: at(6),
        maximum: at(7),
        reference_counter: at(11),
        delivered_counter: at(12),
        enable: at(14),
        autonomous: at(15),
        energy_preference: at(17),
        lowest_mhz: integer(19).filter(|v| *v > 0),
        nominal_mhz: integer(20).filter(|v| *v > 0),
    };
    // The scale in order, where given: highest >= nominal >= lowest
    // nonlinear >= lowest, and the highest not 0.
    let scale = [cppc.highest, cppc.nominal, cppc.lowest_nonlinear, cppc.lowest];
    let given: Vec<u64> = scale.iter().flatten().copied().collect();
    if given.windows(2).any(|w| w[0] < w[1]) {
        return Err("_CPC's performance scale is out of order");
    }
    if cppc.highest == Some(0) {
        return Err("_CPC's highest performance is 0");
    }
    if matches!(cppc.desired, Field::Absent) {
        return Err("_CPC has no desired performance register");
    }
    if let (Some(low), Some(nominal)) = (cppc.lowest_mhz, cppc.nominal_mhz) {
        if low > nominal {
            return Err("_CPC's lowest frequency is over its nominal");
        }
    }
    Ok(cppc)
}

impl Cppc {
    /// Performance `perf` in MHz, where revision 3 gives the two
    /// frequencies and the scale has them: linear through (lowest,
    /// lowest MHz) and (nominal, nominal MHz) up to nominal, and in
    /// nominal's proportion above it - Linux's cppc_perf_to_khz.
    pub fn mhz(&self, perf: u64) -> Option<u64> {
        let (low, nominal, low_mhz, nominal_mhz) = (self.lowest?, self.nominal?, self.lowest_mhz?, self.nominal_mhz?);
        if nominal == 0 {
            return None;
        }
        let wide = |v: u64| u128::from(v);
        let mhz = if perf <= nominal && nominal > low {
            wide(low_mhz) + wide(perf.saturating_sub(low)) * wide(nominal_mhz - low_mhz) / wide(nominal - low)
        } else {
            wide(perf) * wide(nominal_mhz) / wide(nominal)
        };
        u64::try_from(mhz).ok()
    }

    /// A P-state-like table of the scale's points (highest, nominal,
    /// lowest nonlinear, lowest), fastest first, each once, with its
    /// frequency where known - what a governor on AArch64 would choose
    /// among (K157's "a P-state table on AArch64").
    pub fn levels(&self) -> Vec<(u64, Option<u64>)> {
        let mut out: Vec<(u64, Option<u64>)> = Vec::new();
        for perf in [self.highest, self.nominal, self.lowest_nonlinear, self.lowest].into_iter().flatten() {
            if !out.iter().any(|(p, _)| *p == perf) {
                out.push((perf, self.mhz(perf)));
            }
        }
        out
    }
}

fn where_written(f: &Field) -> String {
    match f {
        Field::Integer(v) => format!("fixed at {v}"),
        Field::Absent => String::from("not supported"),
        Field::Register { space: FIXED_HARDWARE, .. } => String::from("the CPU's MSRs"),
        Field::Register { space: PCC, .. } => String::from("the platform's mailbox (PCC)"),
        Field::Register { space: SYSTEM_MEMORY, address, .. } => format!("memory at {address:#x}"),
        Field::Register { space: SYSTEM_IO, address, .. } => format!("port {address:#x}"),
        Field::Register { space, .. } => format!("space {space:#x}"),
    }
}

/// What power says of a `_CPC`: "performance 8-40 (nominal 30, lowest
/// nonlinear 12), 800-4000 MHz (nominal 3000 MHz); desired, minimum and
/// maximum through the CPU's MSRs; autonomous selection on".
pub fn describe(c: &Cppc) -> String {
    let n = |v: Option<u64>| v.map_or(String::from("a register"), |v| format!("{v}"));
    let mut out = format!("performance {}-{} (nominal {}, lowest nonlinear {})", n(c.lowest), n(c.highest), n(c.nominal), n(c.lowest_nonlinear));
    if let (Some(low), Some(high), Some(nominal)) = (c.lowest.and_then(|p| c.mhz(p)), c.highest.and_then(|p| c.mhz(p)), c.nominal_mhz) {
        out.push_str(&format!(", {low}-{high} MHz (nominal {nominal} MHz)"));
    }
    let (d, mi, ma) = (where_written(&c.desired), where_written(&c.minimum), where_written(&c.maximum));
    if d == mi && d == ma {
        out.push_str(&format!("; desired, minimum and maximum through {d}"));
    } else {
        out.push_str(&format!("; desired through {d}, minimum {mi}, maximum {ma}"));
    }
    match c.autonomous {
        Field::Integer(0) => out.push_str("; autonomous selection off"),
        Field::Integer(_) => out.push_str("; autonomous selection on"),
        Field::Absent => {}
        reg => out.push_str(&format!("; autonomous selection through {}", where_written(&reg))),
    }
    out
}

/// Processor `path`'s `_CPC`: None if it has none.
pub fn read(aml: &mut Interpreter, path: &str, host: &mut dyn Host) -> Option<Result<Cppc, String>> {
    let name = format!("{path}._CPC");
    aml.get(&name)?;
    Some(aml.evaluate(&name, &[], host).map_err(|e| format!("_CPC: {e:?}")).and_then(|v| parse_cpc(&v).map_err(String::from)))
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

    fn reg(space: u8, address: u64) -> Object {
        let mut b = vec![GENERIC_REGISTER, 12, 0, space, 64, 0, 4];
        b.extend_from_slice(&address.to_le_bytes());
        b.extend_from_slice(&[0x79, 0]);
        Object::Buffer(b)
    }

    /// A revision 3 `_CPC` as tools/fake-ssdt.py's --cpc 1 makes it.
    fn cpc3(scale: [u64; 4], low_mhz: u64, nominal_mhz: u64) -> Object {
        let i = Object::Integer;
        let ffh = |msr| reg(FIXED_HARDWARE, msr);
        let none = || reg(SYSTEM_MEMORY, 0);
        Object::Package(vec![
            i(23), i(3), i(scale[0]), i(scale[1]), i(scale[2]), i(scale[3]),
            ffh(0x771), ffh(0x774), ffh(0x774), ffh(0x774), none(), none(), i(0),
            ffh(0xE7), ffh(0xE8), ffh(0x777), none(), i(1), none(), ffh(0x774), i(scale[1]), i(low_mhz), i(nominal_mhz),
        ])
    }

    #[test]
    fn a_revision_3_cpc_is_read_and_said() {
        let c = parse_cpc(&cpc3([40, 30, 12, 8], 800, 3000)).unwrap();
        assert_eq!((c.highest, c.nominal, c.lowest_nonlinear, c.lowest), (Some(40), Some(30), Some(12), Some(8)));
        assert_eq!(c.desired, Field::Register { space: FIXED_HARDWARE, width: 64, offset: 0, address: 0x774 });
        assert_eq!(c.enable, Field::Absent);
        assert_eq!(c.autonomous, Field::Integer(1));
        // 8 -> 800, 30 -> 3000: 100 MHz a step up to nominal; 40 is 4/3
        // of nominal: 4000.
        assert_eq!(c.mhz(8), Some(800));
        assert_eq!(c.mhz(12), Some(1200));
        assert_eq!(c.mhz(30), Some(3000));
        assert_eq!(c.mhz(40), Some(4000));
        assert_eq!(c.levels(), [(40, Some(4000)), (30, Some(3000)), (12, Some(1200)), (8, Some(800))]);
        assert_eq!(
            describe(&c),
            "performance 8-40 (nominal 30, lowest nonlinear 12), 800-4000 MHz (nominal 3000 MHz); desired, minimum and maximum through the CPU's MSRs; autonomous selection on"
        );
    }

    #[test]
    fn revision_2_has_no_frequencies() {
        let Object::Package(mut items) = cpc3([255, 200, 50, 1], 0, 0) else { unreachable!() };
        items.truncate(21);
        items[0] = Object::Integer(21);
        items[1] = Object::Integer(2);
        items[7] = reg(PCC, 0x10);
        let c = parse_cpc(&Object::Package(items)).unwrap();
        assert_eq!((c.lowest_mhz, c.nominal_mhz, c.mhz(200)), (None, None, None));
        assert_eq!(c.levels(), [(255, None), (200, None), (50, None), (1, None)]);
        // A level the scale names twice (highest = nominal): once.
        let Object::Package(items) = cpc3([30, 30, 12, 8], 0, 0) else { unreachable!() };
        assert_eq!(parse_cpc(&Object::Package(items)).unwrap().levels().len(), 3);
        assert!(describe(&c).ends_with("; desired through the platform's mailbox (PCC), minimum the CPU's MSRs, maximum the CPU's MSRs; autonomous selection on"), "{}", describe(&c));
    }

    #[test]
    fn broken_cpcs_are_refused_with_why() {
        assert_eq!(parse_cpc(&Object::Integer(1)), Err("_CPC is not a package"));
        assert_eq!(parse_cpc(&Object::Package(vec![])), Err("_CPC does not start with its count and revision"));
        let Object::Package(good) = cpc3([40, 30, 12, 8], 800, 3000) else { unreachable!() };
        let with = |n: usize, o: Object| {
            let mut items = good.clone();
            items[n] = o;
            parse_cpc(&Object::Package(items))
        };
        assert_eq!(with(1, Object::Integer(1)), Err("_CPC's revision is neither 2 nor 3"));
        assert_eq!(with(0, Object::Integer(21)), Err("_CPC's entry count is not its revision's"));
        assert_eq!(parse_cpc(&Object::Package(good[..22].to_vec())), Err("_CPC's entry count is not its revision's"));
        assert_eq!(with(3, Object::Integer(41)), Err("_CPC's performance scale is out of order"));
        assert_eq!(with(5, Object::Integer(13)), Err("_CPC's performance scale is out of order"));
        assert_eq!(with(2, Object::Integer(0)), Err("_CPC's performance scale is out of order"));
        assert_eq!(with(7, reg(SYSTEM_MEMORY, 0)), Err("_CPC has no desired performance register"));
        assert_eq!(with(7, Object::String("x".into())), Err("a _CPC field is neither an integer nor a register"));
        assert_eq!(with(7, Object::Buffer(vec![0x82, 1])), Err("a _CPC register is not a Generic Register descriptor"));
        assert_eq!(with(21, Object::Integer(3001)), Err("_CPC's lowest frequency is over its nominal"));
        // A scale whose highest is a register: unknown, not refused.
        let c = with(2, reg(FIXED_HARDWARE, 0x771)).unwrap();
        assert_eq!(c.highest, None);
        assert!(describe(&c).starts_with("performance 8-a register (nominal 30"));
        // A highest of 0 with nothing else given.
        let Object::Package(mut zero) = cpc3([0, 0, 0, 0], 0, 0) else { unreachable!() };
        zero[3] = reg(FIXED_HARDWARE, 1);
        zero[4] = reg(FIXED_HARDWARE, 1);
        zero[5] = reg(FIXED_HARDWARE, 1);
        assert_eq!(parse_cpc(&Object::Package(zero)), Err("_CPC's highest performance is 0"));
    }

    /// Where each control is written, as power says it: a port, memory,
    /// a fixed value, not supported, another space by number; and
    /// autonomous selection off, through a register, or not said.
    #[test]
    fn each_place_a_control_is_written_is_said() {
        let Object::Package(good) = cpc3([40, 30, 12, 8], 0, 0) else { unreachable!() };
        let with = |changes: &[(usize, Object)]| {
            let mut items = good.clone();
            for (n, o) in changes {
                items[*n] = o.clone();
            }
            describe(&parse_cpc(&Object::Package(items)).unwrap())
        };
        let said = with(&[(7, reg(SYSTEM_IO, 0xB2)), (8, reg(SYSTEM_MEMORY, 0xFED0_0000)), (9, Object::Integer(40)), (17, Object::Integer(0))]);
        assert!(said.ends_with("; desired through port 0xb2, minimum memory at 0xfed00000, maximum fixed at 40; autonomous selection off"), "{said}");
        let said = with(&[(8, reg(SYSTEM_MEMORY, 0)), (9, reg(0x02, 0x40)), (17, reg(0x03, 0x10))]);
        assert!(said.ends_with("; desired through the CPU's MSRs, minimum not supported, maximum space 0x2; autonomous selection through space 0x3"), "{said}");
        // No autonomous selection: nothing said of it.
        let said = with(&[(17, reg(SYSTEM_MEMORY, 0))]);
        assert!(said.ends_with("; desired, minimum and maximum through the CPU's MSRs"), "{said}");
    }

    /// A nominal performance of 0 gives no frequency (no division by 0),
    /// whatever the frequencies say.
    #[test]
    fn a_nominal_of_0_has_no_frequency() {
        let mut c = parse_cpc(&cpc3([40, 30, 12, 8], 800, 3000)).unwrap();
        c.nominal = Some(0);
        c.lowest = Some(0);
        assert_eq!((c.mhz(0), c.mhz(40)), (None, None));
        assert_eq!(c.levels(), [(40, None), (0, None), (12, None)]);
    }

    #[test]
    fn the_fake_processors_cpc_through_the_interpreter() {
        let mut aml = Interpreter::new();
        aml.load(include_bytes!("../testdata/ssdt-cppc.aml"), &mut Nothing).expect("the fake SSDT loads");
        let c = read(&mut aml, "\\_SB_.CPX0", &mut Nothing).unwrap().unwrap();
        assert_eq!(c, parse_cpc(&cpc3([40, 30, 12, 8], 800, 3000)).unwrap());
        assert!(read(&mut aml, "\\_SB_.NONE", &mut Nothing).is_none());
    }
}
