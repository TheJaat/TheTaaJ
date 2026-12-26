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
//!
//! pss-2 hands the table to the kernel (`call::PERF_STATES`):
//! `kernel_table` makes abi::perf's entries of it - only for the CPU's
//! MSRs, never a port - and `_PSD` (ACPI 6.5, 8.4.5.5) says whether the
//! CPUs' requests are coordinated by the hardware (taken) or must be by
//! software for a domain (a later step: not handed over).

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
    register_as(object, "a _PCT register is not a buffer", "a _PCT register is not a Generic Register descriptor")
}

/// A register buffer of `_PCT`'s or `_PTC`'s (the same form), with the
/// object's own words for why it is refused.
fn register_as(object: &Object, not_buffer: &'static str, not_generic: &'static str) -> Result<Register, &'static str> {
    let Object::Buffer(b) = object else { return Err(not_buffer) };
    if b.len() < 15 || b[0] != GENERIC_REGISTER || u16::from_le_bytes([b[1], b[2]]) < 12 {
        return Err(not_generic);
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

/// `_PSD`'s coordination types.
pub const SW_ALL: u64 = 0xFC;
pub const SW_ANY: u64 = 0xFD;
pub const HW_ALL: u64 = 0xFE;

/// A processor's `_PSD`: its domain, how its CPUs' requests are
/// coordinated, and how many CPUs the domain has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dependency {
    pub domain: u64,
    pub coordination: u64,
    pub processors: u64,
}

impl Dependency {
    /// Each CPU may ask for its own speed: the hardware coordinates.
    pub fn per_cpu(&self) -> bool {
        self.coordination == HW_ALL || self.processors <= 1
    }
}

/// `_PSD`'s value: a package holding one package of five integers
/// (entries 5, revision 0, domain, coordination type, processors).
pub fn parse_psd(psd: &Object) -> Result<Dependency, &'static str> {
    dependency(psd).map_err(|why| match why {
        Odd::NotPackage => "_PSD is not a package",
        Odd::NoPackage => "_PSD holds no package",
        Odd::NotFive => "_PSD is not five integers",
        Odd::Coordination => "_PSD's coordination type is none of SW_ALL, SW_ANY, HW_ALL",
    })
}

/// Why a `_PSD` or a `_TSD` (the same form, ACPI 6.5, 8.4.4.4) is
/// refused - each said in its own object's name.
enum Odd {
    NotPackage,
    NoPackage,
    NotFive,
    Coordination,
}

fn dependency(object: &Object) -> Result<Dependency, Odd> {
    let Object::Package(outer) = object else { return Err(Odd::NotPackage) };
    let Some(Object::Package(inner)) = outer.first() else { return Err(Odd::NoPackage) };
    let words: Vec<u64> = inner.iter().filter_map(|o| if let Object::Integer(n) = o { Some(*n) } else { None }).collect();
    if inner.len() != 5 || words.len() != 5 || words[0] != 5 {
        return Err(Odd::NotFive);
    }
    if ![SW_ALL, SW_ANY, HW_ALL].contains(&words[3]) {
        return Err(Odd::Coordination);
    }
    Ok(Dependency { domain: words[2], coordination: words[3], processors: words[4] })
}

/// A dependency domain (m7-power-1, K157): the processors whose `_PSD`
/// (or `_TSD`) name it, as they say it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Domain {
    pub domain: u64,
    pub coordination: u64,
    /// How many processors its `_PSD`s say it has (the first's).
    pub declared: u64,
    pub members: Vec<String>,
}

impl Domain {
    /// Its CPUs' requests must be one, by software (SW_ALL, SW_ANY),
    /// for more than one CPU.
    pub fn software(&self) -> bool {
        self.coordination != HW_ALL && (self.declared > 1 || self.members.len() > 1)
    }
}

/// `_PSD`'s or `_TSD`'s coordination type, said.
pub fn coordination_name(coordination: u64) -> &'static str {
    match coordination {
        SW_ALL => "SW_ALL",
        SW_ANY => "SW_ANY",
        HW_ALL => "HW_ALL",
        _ => "unknown",
    }
}

/// The processors grouped by their dependency (`_PSD` or `_TSD`):
/// each domain once, in the order first named, and what does not agree
/// - a domain whose processors give different coordination types or
/// counts, or whose count is not the processors that name it. A domain
/// in doubt is taken as coordinated by software: one request for all
/// is never wrong, only less saving (the caller's SHARED).
pub fn domains(each: &[(String, Dependency)]) -> (Vec<Domain>, Vec<String>) {
    let mut out: Vec<Domain> = Vec::new();
    let mut odd = Vec::new();
    for (path, d) in each {
        match out.iter_mut().find(|x| x.domain == d.domain) {
            Some(x) => {
                if x.coordination != d.coordination || x.declared != d.processors {
                    odd.push(format!(
                        "domain {}: {path} says {} of {}, {} said {} of {}",
                        d.domain,
                        coordination_name(d.coordination),
                        d.processors,
                        x.members[0],
                        coordination_name(x.coordination),
                        x.declared
                    ));
                    if x.coordination == HW_ALL {
                        x.coordination = d.coordination;
                    }
                }
                x.members.push(path.clone());
            }
            None => out.push(Domain { domain: d.domain, coordination: d.coordination, declared: d.processors, members: alloc::vec![path.clone()] }),
        }
    }
    for x in &out {
        if x.declared != x.members.len() as u64 {
            odd.push(format!("domain {}: {} processors by its count, {} name it", x.domain, x.declared, x.members.len()));
        }
    }
    (out, odd)
}

/// A domain said: "domain 0: SW_ALL, 2 processors (\\_SB_.CPX0 \\_SB_.CPX1)".
pub fn describe_domain(d: &Domain) -> String {
    let n = d.members.len();
    format!("domain {}: {}, {n} processor{} ({})", d.domain, coordination_name(d.coordination), if n == 1 { "" } else { "s" }, d.members.join(" "))
}

/// Processor `path`'s `_PSD`: None if it has none (each CPU its own).
pub fn read_psd(aml: &mut Interpreter, path: &str, host: &mut dyn Host) -> Option<Result<Dependency, String>> {
    let name = format!("{path}._PSD");
    aml.get(&name)?;
    Some(aml.evaluate(&name, &[], host).map_err(|e| format!("_PSD: {e:?}")).and_then(|v| parse_psd(&v).map_err(String::from)))
}

/// The table for `call::PERF_STATES`: abi::perf's entries, fastest
/// first, and the limit (`_PPC`; one past the last is 0, as Linux
/// ignores it). Refused, with why, where the kernel could not use it:
/// a control register that is not the CPU's MSRs, more states than the
/// ABI takes, a control value past 32 bits.
pub fn kernel_table(p: &PStates) -> Result<(Vec<u8>, u64), String> {
    use abi::perf::ENTRIES_MAX;
    if p.control != Register::FixedHardware {
        return Err(format!("control {} - not the kernel's to write", register_name(p.control)));
    }
    if p.states.len() > ENTRIES_MAX {
        return Err(format!("{} states, more than the kernel takes ({ENTRIES_MAX})", p.states.len()));
    }
    let mut table = Vec::new();
    for s in &p.states {
        let control = u32::try_from(s.control).map_err(|_| format!("{} MHz: a control value past 32 bits", s.mhz))?;
        for word in [s.mhz, control, s.latency_us, s.power_mw] {
            table.extend_from_slice(&word.to_le_bytes());
        }
    }
    let limit = if (p.limit as usize) < p.states.len() { p.limit } else { 0 };
    Ok((table, limit))
}

/// The table THROTTLE_STATES takes (K157, tstates-apply-1): an entry per
/// T-state (percent, control, latency, power), and `_TPC` as the state
/// in force - or why the kernel is not handed them: a control register
/// not the CPU's MSRs (System I/O, or no `_PTC` - the processor block's
/// P_CNT, which is not read), too many states, a control value past 32
/// bits. `_TPC` past the last state is the full clock (ignored, as
/// `describe_tstates` says). Whether the CPU takes each value is the
/// kernel's to check (kernel64::throttle).
pub fn throttle_table(t: &TStates) -> Result<(Vec<u8>, u64), String> {
    use abi::throttle::ENTRIES_MAX;
    match t.registers {
        Some((Register::FixedHardware, _)) => {}
        Some((control, _)) => return Err(format!("control {} - not the kernel's to write", register_name(control))),
        None => return Err(String::from("no _PTC: the processor block's register is not the kernel's to write")),
    }
    if t.states.len() > ENTRIES_MAX {
        return Err(format!("{} states, more than the kernel takes ({ENTRIES_MAX})", t.states.len()));
    }
    let mut table = Vec::new();
    for s in &t.states {
        let control = u32::try_from(s.control).map_err(|_| format!("{}%: a control value past 32 bits", s.percent))?;
        for word in [s.percent, control, s.latency_us, s.power_mw] {
            table.extend_from_slice(&word.to_le_bytes());
        }
    }
    let limit = if (t.limit as usize) < t.states.len() { t.limit } else { 0 };
    Ok((table, limit))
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

// ---------------------------------------------------------------------
// Throttling (T-states, tstates-1; K243 with K157): ACPI 6.5, 8.4.4.
//
// A T-state runs the processor's clock for only part of the time - on
// Intel, the duty cycle of IA32_CLOCK_MODULATION (MSR 0x19A). It saves
// little power next to a P-state (the voltage stays), so firmware uses
// it as the last brake when a zone is too hot and the P-states are
// already at their slowest. Four objects:
// - `_PTC`: (control, status) registers, as `_PCT`'s; Functional Fixed
//   Hardware means the clock-modulation MSR. Optional: without it the
//   processor block's P_CNT (FADT's duty cycle) is the register - not
//   read here, said as such.
// - `_TSS`: a package per state, fastest first, each five integers -
//   the share of the clock (percent), power (mW), latency (us), the
//   control value to write and the status value that says it took.
// - `_TPC`: the fastest state allowed now, an index (0: all), changed
//   by the firmware (when hot) and said with Notify 0x82 on the
//   processor (acpi_notify).
// - `_TSD`: the domain whose CPUs throttle together, as `_PSD`.
//
// The clock-modulation MSR is not written: `_TPC`'s share is handed to
// the kernel as the speed cap instead (energy-cap-1, ENERGY_INFO's
// CAP_SET; `TStates::cap_percent`), a P-state ceiling, which saves more
// power than skipping clocks at the same voltage.
// ---------------------------------------------------------------------

/// The longest a T-state change may take that is believed: clock
/// modulation takes effect within microseconds; a second is a table's
/// garbage, not a latency.
pub const TSTATE_LATENCY_MAX_US: u64 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TState {
    /// The share of the clock the processor runs, 1-100.
    pub percent: u32,
    pub power_mw: u32,
    pub latency_us: u32,
    pub control: u64,
    pub status: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TStates {
    /// `_PTC`'s (control, status); None: no `_PTC` - the processor
    /// block's P_CNT is the register (not read here).
    pub registers: Option<(Register, Register)>,
    pub states: Vec<TState>,
    /// `_TPC`: the fastest state allowed, an index into `states`.
    pub limit: u64,
}

impl TStates {
    /// The speed cap `_TPC` asks for (energy-cap-1), in percent: its
    /// state's share of the clock - 100 for `_TPC` 0, and for an index
    /// past the last state (ignored, as `describe_tstates` says). The
    /// kernel applies it as a P-state ceiling (abi::energy::CAP_SET),
    /// not by clock modulation: it lowers the speed - and the power -
    /// where modulation only skips clocks at the same voltage.
    pub fn cap_percent(&self) -> u64 {
        match (self.limit, self.states.get(self.limit as usize)) {
            (0, _) | (_, None) => 100,
            (_, Some(s)) => u64::from(s.percent),
        }
    }
}

/// `_PTC`'s value: (control, status).
pub fn parse_ptc(ptc: &Object) -> Result<(Register, Register), &'static str> {
    let Object::Package(items) = ptc else { return Err("_PTC is not a package") };
    let [control, status] = &items[..] else { return Err("_PTC is not (control, status)") };
    let one = |r| register_as(r, "a _PTC register is not a buffer", "a _PTC register is not a Generic Register descriptor");
    Ok((one(control)?, one(status)?))
}

/// `_TSS`'s value: its states in its order. Refused, with why, unless
/// every share is 1-100 and each slower than the one before (the order
/// `_TPC`'s index counts in), every latency under a second.
pub fn parse_tss(tss: &Object) -> Result<Vec<TState>, &'static str> {
    let Object::Package(items) = tss else { return Err("_TSS is not a package") };
    if items.is_empty() {
        return Err("_TSS has no states");
    }
    if items.len() > STATES_MAX {
        return Err("_TSS has more states than any processor");
    }
    let clamp = |v: u64| v.min(u64::from(u32::MAX)) as u32;
    let mut states: Vec<TState> = Vec::with_capacity(items.len());
    for item in items {
        let Object::Package(fields) = item else { return Err("a T-state is not a package") };
        let [Object::Integer(percent), Object::Integer(power), Object::Integer(latency), Object::Integer(control), Object::Integer(status)] = &fields[..] else {
            return Err("a T-state is not five integers");
        };
        if !(1..=100).contains(percent) {
            return Err("a T-state's share of the clock is not 1-100 percent");
        }
        if *latency > TSTATE_LATENCY_MAX_US {
            return Err("a T-state's latency is over a second");
        }
        if states.last().is_some_and(|last| u64::from(last.percent) <= *percent) {
            return Err("_TSS's states are not each slower than the one before");
        }
        states.push(TState { percent: *percent as u32, power_mw: clamp(*power), latency_us: *latency as u32, control: *control, status: *status });
    }
    Ok(states)
}

/// `_TSD`'s value: the domain that throttles together.
pub fn parse_tsd(tsd: &Object) -> Result<Dependency, &'static str> {
    dependency(tsd).map_err(|why| match why {
        Odd::NotPackage => "_TSD is not a package",
        Odd::NoPackage => "_TSD holds no package",
        Odd::NotFive => "_TSD is not five integers",
        Odd::Coordination => "_TSD's coordination type is none of SW_ALL, SW_ANY, HW_ALL",
    })
}

/// Processor `path`'s T-states: None if it has no `_TSS`. `_PTC` may be
/// absent (the processor block's register); `_TPC` is 0 when absent.
pub fn read_tstates(aml: &mut Interpreter, path: &str, host: &mut dyn Host) -> Option<Result<TStates, String>> {
    let tss_name = format!("{path}._TSS");
    aml.get(&tss_name)?;
    let mut eval = |what: &str| -> Option<Result<Object, String>> {
        let name = format!("{path}.{what}");
        aml.get(&name)?;
        Some(aml.evaluate(&name, &[], host).map_err(|e| format!("{what}: {e:?}")))
    };
    let result = (|| {
        let states = parse_tss(&eval("_TSS").unwrap_or_else(|| Err(String::from("no _TSS")))?)?;
        let registers = match eval("_PTC") {
            None => None,
            Some(value) => Some(parse_ptc(&value?)?),
        };
        let limit = match eval("_TPC") {
            None => 0,
            Some(Ok(Object::Integer(n))) => n,
            Some(Ok(_)) => return Err(String::from("_TPC is not an integer")),
            Some(Err(e)) => return Err(e),
        };
        Ok(TStates { registers, states, limit })
    })();
    Some(result)
}

/// Processor `path`'s `_TSD`: None if it has none (each CPU its own).
pub fn read_tsd(aml: &mut Interpreter, path: &str, host: &mut dyn Host) -> Option<Result<Dependency, String>> {
    let name = format!("{path}._TSD");
    aml.get(&name)?;
    Some(aml.evaluate(&name, &[], host).map_err(|e| format!("_TSD: {e:?}")).and_then(|v| parse_tsd(&v).map_err(String::from)))
}

/// `100% 4000 mW, 50% 2500 mW, 25% 1800 mW (5 us); control the CPU's
/// MSRs; _TPC 1: at most 50%`.
pub fn describe_tstates(t: &TStates) -> String {
    let mut line = String::new();
    for (n, s) in t.states.iter().enumerate() {
        if n > 0 {
            line.push_str(", ");
        }
        line.push_str(&format!("{}% {} mW", s.percent, s.power_mw));
    }
    let latency = t.states.iter().map(|s| s.latency_us).max().unwrap_or(0);
    line.push_str(&format!(" ({latency} us); "));
    match t.registers {
        None => line.push_str("no _PTC: the processor block's register"),
        Some((control, status)) => {
            line.push_str(&format!("control {}", register_name(control)));
            if status != control {
                line.push_str(&format!(", status {}", register_name(status)));
            }
        }
    }
    match (t.limit, t.states.get(t.limit as usize)) {
        (0, _) => line.push_str("; _TPC 0: all allowed"),
        (n, Some(s)) => line.push_str(&format!("; _TPC {n}: at most {}%", s.percent)),
        (n, None) => line.push_str(&format!("; _TPC {n}: past the last state - ignored")),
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
    fn the_t_states_are_read_from_the_table_and_handed_over() {
        let mut aml = Interpreter::new();
        aml.load(include_bytes!("../testdata/ssdt-tstates.aml"), &mut Nothing).unwrap();
        let cpus = crate::acpi_cstate::processors(&mut aml, &mut Nothing);
        let t = read_tstates(&mut aml, &cpus[0], &mut Nothing).unwrap().unwrap();
        assert_eq!(t.registers, Some((Register::FixedHardware, Register::FixedHardware)));
        assert_eq!(t.limit, 1);
        assert_eq!(t.states.iter().map(|s| (s.percent, s.control)).collect::<Vec<_>>(), [(100, 0), (75, 0x1C), (50, 0x18), (25, 0x14)]);
        assert_eq!(describe_tstates(&t), "100% 4000 mW, 75% 3000 mW, 50% 2000 mW, 25% 1000 mW (5 us); control the CPU's MSRs; _TPC 1: at most 75%");
        let (table, limit) = throttle_table(&t).unwrap();
        assert_eq!((table.len(), limit), (4 * abi::throttle::ENTRY_BYTES, 1));
        assert_eq!(table[16..20], 75u32.to_le_bytes());
        assert_eq!(table[20..24], 0x1Cu32.to_le_bytes());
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
    fn the_kernels_table() {
        let mut aml = Interpreter::new();
        aml.load(PSTATES, &mut Nothing).unwrap();
        let p = read(&mut aml, "\\_SB_.CPX0", &mut Nothing).unwrap().unwrap();
        let (table, limit) = kernel_table(&p).unwrap();
        assert_eq!((table.len(), limit), (3 * abi::perf::ENTRY_BYTES, 1));
        assert_eq!(table[..16], [0x60, 0x09, 0, 0, 0x00, 0x18, 0, 0, 10, 0, 0, 0, 0xB8, 0x88, 0, 0], "2400 MHz, 0x1800, 10 us, 35000 mW");
        let mut io = p.clone();
        io.control = Register::Io { port: 0xB2, bits: 8 };
        assert!(kernel_table(&io).unwrap_err().contains("not the kernel's"));
        let mut many = p.clone();
        many.states = vec![p.states[2]; abi::perf::ENTRIES_MAX + 1];
        assert!(kernel_table(&many).is_err());
        let mut wide = p.clone();
        wide.states[0].control = 1 << 32;
        assert!(kernel_table(&wide).is_err());
        let mut past = p;
        past.limit = 7;
        assert_eq!(kernel_table(&past).unwrap().1, 0, "a _PPC past the end is ignored");
    }

    #[test]
    fn psd_says_who_coordinates() {
        let psd = |words: [u64; 5]| Object::Package(vec![Object::Package(words.iter().map(|w| Object::Integer(*w)).collect())]);
        let hw = parse_psd(&psd([5, 0, 0, HW_ALL, 4])).unwrap();
        assert!(hw.per_cpu());
        assert!(!parse_psd(&psd([5, 0, 1, SW_ANY, 2])).unwrap().per_cpu());
        assert!(parse_psd(&psd([5, 0, 1, SW_ALL, 1])).unwrap().per_cpu(), "a domain of one CPU is its own");
        assert_eq!(parse_psd(&psd([5, 0, 0, 0x12, 4])), Err("_PSD's coordination type is none of SW_ALL, SW_ANY, HW_ALL"));
        assert_eq!(parse_psd(&psd([4, 0, 0, HW_ALL, 4])), Err("_PSD is not five integers"));
        assert_eq!(parse_psd(&Object::Integer(0)), Err("_PSD is not a package"));
        assert_eq!(parse_psd(&Object::Package(vec![])), Err("_PSD holds no package"));
    }

    #[test]
    fn the_limit_is_said_and_checked() {
        let p = |limit| PStates { control: Register::Io { port: 0xB2, bits: 8 }, status: Register::Io { port: 0xB3, bits: 8 }, states: vec![parse_pss(&Object::Package(vec![state(2000)])).unwrap()[0]], limit };
        assert_eq!(describe(&p(0)), "2000 MHz 1000 mW (10 us); control I/O 0xb2 (8 bits), status I/O 0xb3 (8 bits); _PPC 0: all allowed");
        assert!(describe(&p(5)).ends_with("; _PPC 5: past the last state - ignored"));
    }

    fn tstate(percent: u64, latency: u64) -> Object {
        Object::Package(vec![Object::Integer(percent), Object::Integer(percent * 40), Object::Integer(latency), Object::Integer(percent), Object::Integer(0)])
    }

    #[test]
    fn t_states_are_parsed_and_checked() {
        let tss = Object::Package(vec![tstate(100, 5), tstate(50, 5), tstate(25, 3)]);
        let states = parse_tss(&tss).unwrap();
        assert_eq!(states.iter().map(|s| s.percent).collect::<Vec<_>>(), [100, 50, 25]);
        let msr = || generic(FIXED_HARDWARE, 0, 0);
        let t = TStates { registers: Some(parse_ptc(&Object::Package(vec![msr(), msr()])).unwrap()), states, limit: 1 };
        assert_eq!(describe_tstates(&t), "100% 4000 mW, 50% 2000 mW, 25% 1000 mW (5 us); control the CPU's MSRs; _TPC 1: at most 50%");
        let none = TStates { registers: None, limit: 7, ..t.clone() };
        assert_eq!(describe_tstates(&none), "100% 4000 mW, 50% 2000 mW, 25% 1000 mW (5 us); no _PTC: the processor block's register; _TPC 7: past the last state - ignored");
        let io = TStates { registers: Some((Register::Io { port: 0x410, bits: 4 }, Register::Io { port: 0x410, bits: 4 })), limit: 0, ..t.clone() };
        assert!(describe_tstates(&io).ends_with("control I/O 0x410 (4 bits); _TPC 0: all allowed"));
        // A status register apart from the control one is said too (devices-cover-1).
        let two = TStates { registers: Some((Register::Io { port: 0x410, bits: 4 }, Register::Io { port: 0x411, bits: 4 })), limit: 0, ..t.clone() };
        assert!(describe_tstates(&two).ends_with("control I/O 0x410 (4 bits), status I/O 0x411 (4 bits); _TPC 0: all allowed"));
        // The cap each asks for (energy-cap-1): _TPC 1's 50%; past the
        // end, ignored; 0, none.
        assert_eq!(t.cap_percent(), 50);
        assert_eq!(none.cap_percent(), 100);
        assert_eq!(io.cap_percent(), 100);
        assert_eq!(TStates { limit: 2, ..io }.cap_percent(), 25);
    }

    #[test]
    fn t_states_become_the_kernels_table() {
        let msr = || generic(FIXED_HARDWARE, 0, 0);
        let mut states = parse_tss(&Object::Package(vec![tstate(100, 5), tstate(50, 5), tstate(25, 3)])).unwrap();
        states[1].control = 0x18;
        states[2].control = 0x14;
        let t = TStates { registers: Some(parse_ptc(&Object::Package(vec![msr(), msr()])).unwrap()), states, limit: 2 };
        let (table, limit) = throttle_table(&t).unwrap();
        assert_eq!(limit, 2);
        assert_eq!(table.len(), 3 * abi::throttle::ENTRY_BYTES);
        let word = |n: usize| u32::from_le_bytes(table[n * 4..n * 4 + 4].try_into().unwrap());
        assert_eq!([word(4), word(5), word(6), word(7)], [50, 0x18, 5, 2000]);
        assert_eq!([word(8), word(9)], [25, 0x14]);
        assert_eq!(throttle_table(&TStates { limit: 3, ..t.clone() }).unwrap().1, 0, "_TPC past the last: the full clock");
        assert_eq!(throttle_table(&TStates { registers: None, ..t.clone() }), Err(String::from("no _PTC: the processor block's register is not the kernel's to write")));
        let io = Register::Io { port: 0x410, bits: 4 };
        assert_eq!(throttle_table(&TStates { registers: Some((io, io)), ..t.clone() }), Err(String::from("control I/O 0x410 (4 bits) - not the kernel's to write")));
        let mut wide = t.clone();
        wide.states[1].control = 1 << 32;
        assert_eq!(throttle_table(&wide), Err(String::from("50%: a control value past 32 bits")));
        let mut many = t.clone();
        many.states = vec![many.states[0].clone(); abi::throttle::ENTRIES_MAX + 1];
        assert_eq!(throttle_table(&many), Err(format!("{} states, more than the kernel takes ({})", abi::throttle::ENTRIES_MAX + 1, abi::throttle::ENTRIES_MAX)));
        many.states.pop();
        assert!(throttle_table(&many).is_ok(), "ENTRIES_MAX exactly");
    }

    #[test]
    fn what_is_not_a_tss_ptc_or_tsd() {
        let tss = |states: Vec<Object>| parse_tss(&Object::Package(states));
        assert_eq!(parse_tss(&Object::Integer(1)), Err("_TSS is not a package"));
        assert_eq!(tss(vec![]), Err("_TSS has no states"));
        assert_eq!(tss(vec![tstate(100, 1); STATES_MAX + 1]), Err("_TSS has more states than any processor"));
        assert_eq!(tss(vec![Object::Integer(100)]), Err("a T-state is not a package"));
        assert_eq!(tss(vec![state(800)]), Err("a T-state is not five integers"), "a P-state's six are not a T-state's five");
        assert_eq!(tss(vec![tstate(0, 1)]), Err("a T-state's share of the clock is not 1-100 percent"));
        assert_eq!(tss(vec![tstate(101, 1)]), Err("a T-state's share of the clock is not 1-100 percent"));
        assert_eq!(tss(vec![tstate(100, TSTATE_LATENCY_MAX_US + 1)]), Err("a T-state's latency is over a second"));
        assert!(tss(vec![tstate(100, TSTATE_LATENCY_MAX_US)]).is_ok(), "a second exactly is believed");
        assert_eq!(tss(vec![tstate(50, 1), tstate(100, 1)]), Err("_TSS's states are not each slower than the one before"));
        assert_eq!(tss(vec![tstate(100, 1), tstate(100, 1)]), Err("_TSS's states are not each slower than the one before"), "two the same: _TPC's index would mean nothing");
        assert_eq!(parse_ptc(&Object::Integer(0)), Err("_PTC is not a package"));
        assert_eq!(parse_ptc(&Object::Package(vec![generic(FIXED_HARDWARE, 0, 0)])), Err("_PTC is not (control, status)"));
        assert_eq!(parse_ptc(&Object::Package(vec![Object::Integer(0), Object::Integer(0)])), Err("a _PTC register is not a buffer"));
        let short = Object::Buffer(vec![GENERIC_REGISTER, 12, 0]);
        assert_eq!(parse_ptc(&Object::Package(vec![short.clone(), short])), Err("a _PTC register is not a Generic Register descriptor"));
        let tsd = |words: &[u64]| Object::Package(vec![Object::Package(words.iter().map(|w| Object::Integer(*w)).collect())]);
        assert_eq!(parse_tsd(&tsd(&[5, 0, 1, SW_ALL, 2])), Ok(Dependency { domain: 1, coordination: SW_ALL, processors: 2 }));
        assert_eq!(parse_tsd(&Object::Integer(5)), Err("_TSD is not a package"));
        assert_eq!(parse_tsd(&Object::Package(vec![])), Err("_TSD holds no package"));
        assert_eq!(parse_tsd(&tsd(&[4, 0, 1, SW_ALL, 2])), Err("_TSD is not five integers"));
        assert_eq!(parse_tsd(&tsd(&[5, 0, 1, 7, 2])), Err("_TSD's coordination type is none of SW_ALL, SW_ANY, HW_ALL"));
        // _PSD keeps its own words.
        assert_eq!(parse_psd(&tsd(&[5, 0, 1, 7, 2])), Err("_PSD's coordination type is none of SW_ALL, SW_ANY, HW_ALL"));
    }

    /// m7-power-1 (K157): processors grouped by their `_PSD`'s domain,
    /// what disagrees said, a domain in doubt software's.
    #[test]
    fn processors_are_grouped_into_their_domains() {
        let d = |domain, coordination, processors| Dependency { domain, coordination, processors };
        let p = |n: usize| alloc::format!("\\_SB_.CPU{n}");
        // Two hardware domains of two, as a laptop's: none software.
        let each = [(p(0), d(0, HW_ALL, 2)), (p(1), d(0, HW_ALL, 2)), (p(2), d(1, HW_ALL, 2)), (p(3), d(1, HW_ALL, 2))];
        let (domains, odd) = super::domains(&each);
        assert_eq!(domains.len(), 2);
        assert!(odd.is_empty(), "{odd:?}");
        assert!(domains.iter().all(|x| !x.software()));
        assert_eq!(describe_domain(&domains[1]), "domain 1: HW_ALL, 2 processors (\\_SB_.CPU2 \\_SB_.CPU3)");
        // One software domain of all four (SW_ALL, as many AMD tables).
        let each: Vec<_> = (0..4).map(|n| (p(n), d(0, SW_ALL, 4))).collect();
        let (domains, odd) = super::domains(&each);
        assert_eq!((domains.len(), domains[0].members.len(), domains[0].software()), (1, 4, true));
        assert!(odd.is_empty());
        // SW_ANY of one CPU: its own.
        let (domains, _) = super::domains(&[(p(0), d(3, SW_ANY, 1))]);
        assert!(!domains[0].software());
        assert_eq!(describe_domain(&domains[0]), "domain 3: SW_ANY, 1 processor (\\_SB_.CPU0)");
        // Disagreements: a count that is not its members; types that
        // differ (taken as software); a later count that differs.
        let (domains_, odd) = super::domains(&[(p(0), d(0, HW_ALL, 2)), (p(1), d(0, SW_ALL, 2)), (p(2), d(0, HW_ALL, 2))]);
        assert!(domains_[0].software(), "a domain in doubt is software's");
        assert_eq!(odd, [
            "domain 0: \\_SB_.CPU1 says SW_ALL of 2, \\_SB_.CPU0 said HW_ALL of 2",
            "domain 0: \\_SB_.CPU2 says HW_ALL of 2, \\_SB_.CPU0 said SW_ALL of 2",
            "domain 0: 2 processors by its count, 3 name it",
        ]);
        let (_, odd) = super::domains(&[(p(0), d(5, SW_ANY, 2)), (p(1), d(5, SW_ANY, 3))]);
        assert_eq!(odd[0], "domain 5: \\_SB_.CPU1 says SW_ANY of 3, \\_SB_.CPU0 said SW_ANY of 2");
        assert_eq!(coordination_name(7), "unknown");
    }
}
