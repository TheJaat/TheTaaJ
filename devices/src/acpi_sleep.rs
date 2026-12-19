//! Switching off through the firmware's AML (K13's last part): the
//! sleep types of `\_Sn` as the interpreter reads them, and `\_PTS(n)`,
//! which ACPI says the OS runs before it enters a sleep state - S5,
//! off, included (ACPI 6.5, 7.4.1 and 16.1.6).
//!
//! `power` used to read `\_S5` with `acpi::sleep_type`, a scan of the
//! DSDT's bytes for `Name (_S5_, Package ...)`. That covers most PCs,
//! but not a `\_S5` defined by a method, a package whose elements are
//! names, or one in an SSDT: all of which the interpreter handles.
//! The scan stays as the fallback for a machine whose AML the
//! interpreter could not load.

use aml::{Host, Interpreter, Object};

/// `\_Sn`'s sleep types for PM1a and PM1b, as the interpreter evaluates
/// it: a package whose first two elements are the two values, or the
/// old one-element form, a in the low byte and b in the next. Only the
/// low 3 bits are used (SLP_TYP is 3 bits wide).
pub fn sleep_types(aml: &mut Interpreter, host: &mut dyn Host, state: u8) -> Result<(u8, u8), &'static str> {
    if state > 5 {
        return Err("there are no sleep states past S5");
    }
    let path = alloc::format!("\\_S{state}_");
    let value = aml.evaluate(&path, &[], host).map_err(|_| "\\_Sn could not be evaluated (or is not there)")?;
    types_of(&value)
}

/// What a `\_Sn` package says. Separate, so the host tests check every
/// form without a table for each.
pub fn types_of(value: &Object) -> Result<(u8, u8), &'static str> {
    let bad = "\\_Sn is not a package of numbers";
    let Object::Package(items) = value else { return Err(bad) };
    let number = |item: Option<&Object>| match item {
        Some(Object::Integer(n)) => Some(*n),
        _ => None,
    };
    match (number(items.first()), number(items.get(1))) {
        (Some(a), Some(b)) => Ok(((a & 7) as u8, (b & 7) as u8)),
        (Some(both), None) if items.len() == 1 => Ok(((both & 7) as u8, ((both >> 8) & 7) as u8)),
        _ => Err(bad),
    }
}

/// What `\_PTS(state)` did: not there (most firmware has one, QEMU's
/// too), run, or failed - which does not stop the sleep: the firmware
/// is told, and a machine that cannot be told must still switch off.
#[derive(Debug, PartialEq, Eq)]
pub enum Prepared {
    NotThere,
    Ran,
    Failed(aml::Error),
}

/// Runs `\_PTS(state)`, "prepare to sleep", if the firmware has it.
pub fn prepare(aml: &mut Interpreter, host: &mut dyn Host, state: u8) -> Prepared {
    if aml.get("\\_PTS").is_none() {
        return Prepared::NotThere;
    }
    match aml.evaluate("\\_PTS", &[Object::Integer(u64::from(state))], host) {
        Ok(_) => Prepared::Ran,
        Err(error) => Prepared::Failed(error),
    }
}

// ---- A sleep's firmware steps (K18/K158, s3-steps-1) -------------------
//
// suspend-1 ran `\_PTS(3)` before the sleep and `\_WAK(3)` after it, and
// nothing else. ACPI (6.5, 7.3 and 16.1) and what Linux does through
// ACPICA have three more, each one some firmware relies on:
// - `\_TTS(n)`, "transition to state", at the very start - before any
//   device is put to sleep - and `\_TTS(0)` at the very end, after they
//   are back. Laptops' firmware uses it to know a sleep is coming before
//   `\_PTS`: some save the EC's or the keyboard light's state there.
// - `\_SI._SST(n)`, the system status indicator (the power LED's blink):
//   3 "sleeping" for S1-S3, 4 "sleeping with context saved" for S4, as
//   the last thing before the sleep; 2 "waking" first after it, before
//   `\_WAK`; 1 "working" once the machine is back.
// - `\_WAK`'s answer: a package whose first element says a wake was
//   signalled but failed - for want of power (bit 0) or for a thermal
//   condition (bit 1). Ignored before; now said.
// `\_BFS` (ACPI 1.0-4.0) is left out, as ACPICA left it out when ACPI 5
// removed it. Every step is run only if the firmware has it, and a
// failure stops nothing: the sleep goes on, as with `\_PTS`.

/// `\_SI._SST`'s values (ACPI 6.5, 9.1.1).
pub const SST_OFF: u8 = 0;
pub const SST_WORKING: u8 = 1;
pub const SST_WAKING: u8 = 2;
pub const SST_SLEEPING: u8 = 3;
pub const SST_SLEEPING_WITH_CONTEXT: u8 = 4;

/// The indicator for a sleep state: as ACPICA's `acpi_enter_sleep_state_prep`.
pub fn indicator(state: u8) -> u8 {
    match state {
        0 => SST_WORKING,
        1..=3 => SST_SLEEPING,
        4 => SST_SLEEPING_WITH_CONTEXT,
        _ => SST_OFF,
    }
}

/// One firmware step of a sleep: a method and its one argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub path: &'static str,
    pub argument: u8,
}

const TTS: &str = "\\_TTS";
const PTS: &str = "\\_PTS";
const SST: &str = "\\_SI_._SST";
const WAK: &str = "\\_WAK";

/// First, before any device is put to sleep: `\_TTS(state)`.
pub fn starting(state: u8) -> [Step; 1] {
    [Step { path: TTS, argument: state }]
}

/// Last before the sleep, after the devices: `\_PTS(state)`, then the
/// indicator.
pub fn entering(state: u8) -> [Step; 2] {
    [Step { path: PTS, argument: state }, Step { path: SST, argument: indicator(state) }]
}

/// First after the wake (or after a sleep that did not happen), before
/// the devices: the indicator "waking", then `\_WAK(state)`.
pub fn leaving(state: u8) -> [Step; 2] {
    [Step { path: SST, argument: SST_WAKING }, Step { path: WAK, argument: state }]
}

/// Once the machine's events are put back (its GPEs): "working".
pub fn working() -> [Step; 1] {
    [Step { path: SST, argument: SST_WORKING }]
}

/// Last, after the devices are back: `\_TTS(0)`.
pub fn ended() -> [Step; 1] {
    [Step { path: TTS, argument: 0 }]
}

/// What one step did.
#[derive(Debug, PartialEq)]
pub enum Ran {
    NotThere,
    Ran(Object),
    Failed(aml::Error),
}

/// Runs `steps` in order, each only if the firmware has it; a failure
/// does not stop the rest.
pub fn run(aml: &mut Interpreter, host: &mut dyn Host, steps: &[Step]) -> alloc::vec::Vec<(Step, Ran)> {
    steps
        .iter()
        .map(|&step| {
            let ran = if aml.get(step.path).is_none() {
                Ran::NotThere
            } else {
                match aml.evaluate(step.path, &[Object::Integer(u64::from(step.argument))], host) {
                    Ok(value) => Ran::Ran(value),
                    Err(error) => Ran::Failed(error),
                }
            };
            (step, ran)
        })
        .collect()
}

/// Whether `step` is `\_WAK`: only its answer is read for trouble.
pub fn is_wak(step: &Step) -> bool {
    step.path == WAK
}

/// What `\_WAK`'s answer says went wrong, if anything: its package's
/// first element, bit 0 a wake signalled but failed for want of power,
/// bit 1 for a thermal condition (ACPI 6.5, 7.4.5). Firmware that
/// returns nothing, an integer or zero has nothing to say.
pub fn wake_trouble(value: &Object) -> Option<&'static str> {
    let Object::Package(elements) = value else { return None };
    match elements.first() {
        Some(Object::Integer(status)) => match status & 3 {
            0 => None,
            1 => Some("a wake was signalled but failed: not enough power"),
            2 => Some("a wake was signalled but failed: a thermal condition"),
            _ => Some("a wake was signalled but failed: not enough power, and a thermal condition"),
        },
        _ => None,
    }
}

/// Which sleep types to write: the interpreter's when it has them; the
/// byte scan's otherwise. A disagreement is reported (`Some(text)`) and
/// the interpreter wins: it read what the firmware defines, where the
/// scan may have matched the wrong four bytes.
pub fn choose(by_aml: Result<(u8, u8), &'static str>, by_scan: Result<(u8, u8), &'static str>) -> (Result<(u8, u8), &'static str>, Option<alloc::string::String>) {
    match (by_aml, by_scan) {
        (Ok(a), Ok(s)) if a != s => (Ok(a), Some(alloc::format!("the AML says {}/{}, the byte scan {}/{}: the AML's used", a.0, a.1, s.0, s.1))),
        (Ok(a), _) => (Ok(a), None),
        (Err(_), Ok(s)) => (Ok(s), None),
        (Err(_), Err(why)) => (Err(why), None),
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use alloc::vec;
    use alloc::vec::Vec;

    struct Nothing;
    impl Host for Nothing {
        fn read(&mut self, space: u8, _: u64, _: u8) -> Result<u64, aml::Error> {
            Err(aml::Error::Host(space))
        }
        fn write(&mut self, space: u8, _: u64, _: u8, _: u64) -> Result<(), aml::Error> {
            Err(aml::Error::Host(space))
        }
    }

    /// An SSDT around `body` (hand-assembled AML, as testdata's are:
    /// there is no iasl here). Revision 2: 64-bit integers.
    fn table(body: &[u8]) -> Vec<u8> {
        let mut t = Vec::new();
        t.extend_from_slice(b"SSDT");
        t.extend_from_slice(&((36 + body.len()) as u32).to_le_bytes());
        t.push(2);
        t.push(0); // checksum, below
        t.extend_from_slice(b"TAAJ  ");
        t.extend_from_slice(b"SLEEPTST");
        t.extend_from_slice(&1u32.to_le_bytes());
        t.extend_from_slice(b"TAAJ");
        t.extend_from_slice(&1u32.to_le_bytes());
        t.extend_from_slice(body);
        let sum = t.iter().fold(0u8, |s, &b| s.wrapping_add(b));
        t[9] = 0u8.wrapping_sub(sum);
        t
    }

    /// One-byte PkgLength (under 64 bytes): it counts itself.
    fn with_length(op: u8, inner: &[u8]) -> Vec<u8> {
        assert!(inner.len() + 1 < 64);
        let mut v = vec![op, (inner.len() + 1) as u8];
        v.extend_from_slice(inner);
        v
    }

    fn package(elements: &[&[u8]]) -> Vec<u8> {
        let mut inner = vec![elements.len() as u8];
        for e in elements {
            inner.extend_from_slice(e);
        }
        with_length(0x12, &inner)
    }

    fn loaded(body: &[u8]) -> Interpreter {
        let mut aml = Interpreter::new();
        aml.load(&table(body), &mut Nothing).unwrap();
        aml
    }

    const S5: &[u8] = b"\\_S5_";

    #[test]
    fn a_named_package_as_most_firmware_has() {
        // Name (\_S5, Package (4) { 5, Zero, Zero, Zero })
        let mut body = vec![0x08];
        body.extend_from_slice(S5);
        body.extend(package(&[&[0x0A, 5], &[0x00], &[0x00], &[0x00]]));
        let mut aml = loaded(&body);
        assert_eq!(sleep_types(&mut aml, &mut Nothing, 5), Ok((5, 0)));
    }

    #[test]
    fn a_method_the_byte_scan_cannot_read() {
        // Method (\_S5) { Return (Package (2) { 7, 6 }) }
        let mut inner = S5.to_vec();
        inner.push(0); // no arguments
        inner.push(0xA4);
        inner.extend(package(&[&[0x0A, 7], &[0x0A, 6]]));
        let body = with_length(0x14, &inner);
        let t = table(&body);
        assert!(acpi::sleep_type(&t, 5).is_err(), "the scan cannot run a method");
        let mut aml = loaded(&body);
        assert_eq!(sleep_types(&mut aml, &mut Nothing, 5), Ok((7, 6)));
    }

    #[test]
    fn the_old_one_element_form_and_bad_ones() {
        assert_eq!(types_of(&Object::Package(vec![Object::Integer(0x0705)])), Ok((5, 7)));
        assert_eq!(types_of(&Object::Package(vec![Object::Integer(0xFD), Object::Integer(9)])), Ok((5, 1)), "3 bits each");
        assert!(types_of(&Object::Package(vec![])).is_err());
        assert!(types_of(&Object::Integer(5)).is_err());
        assert!(types_of(&Object::Package(vec![Object::Integer(5), Object::String("x".into())])).is_err());
    }

    #[test]
    fn no_s5_and_past_s5() {
        let mut aml = loaded(&[]);
        assert!(sleep_types(&mut aml, &mut Nothing, 5).is_err());
        assert!(sleep_types(&mut aml, &mut Nothing, 6).is_err());
    }

    #[test]
    fn pts_is_run_with_the_state() {
        // Name (PTSA, 0xFF)  Method (\_PTS, 1) { Store (Arg0, PTSA) }
        let mut body = vec![0x08];
        body.extend_from_slice(b"PTSA");
        body.extend_from_slice(&[0x0A, 0xFF]);
        let mut inner = b"\\_PTS".to_vec();
        inner.push(1); // one argument
        inner.extend_from_slice(&[0x70, 0x68]);
        inner.extend_from_slice(b"PTSA");
        body.extend(with_length(0x14, &inner));
        let mut aml = loaded(&body);
        assert_eq!(prepare(&mut aml, &mut Nothing, 5), Prepared::Ran);
        assert_eq!(aml.evaluate("\\PTSA", &[], &mut Nothing), Ok(Object::Integer(5)));
        assert_eq!(prepare(&mut loaded(&[]), &mut Nothing, 5), Prepared::NotThere);
    }

    #[test]
    fn a_pts_that_fails_is_told() {
        // Method (\_PTS, 1) { Store (Arg0, NOPE) } - NOPE is nowhere: the
        // error comes back, and the caller sleeps all the same.
        let mut inner = b"\\_PTS".to_vec();
        inner.push(1);
        inner.extend_from_slice(&[0x70, 0x68]);
        inner.extend_from_slice(b"NOPE");
        let mut aml = loaded(&with_length(0x14, &inner));
        assert!(matches!(prepare(&mut aml, &mut Nothing, 5), Prepared::Failed(_)));
    }

    /// Method (NAME, 1) { Store (Arg0, KEEP) } and Name (KEEP, 0xFF),
    /// both under the root: what the method was given is read back.
    fn keeper(method: &[u8], keep: &[u8; 4]) -> Vec<u8> {
        let mut body = vec![0x08, b'\\'];
        body.extend_from_slice(keep);
        body.extend_from_slice(&[0x0A, 0xFF]);
        let mut inner = method.to_vec();
        inner.push(1);
        inner.extend_from_slice(&[0x70, 0x68, b'\\']);
        inner.extend_from_slice(keep);
        body.extend(with_length(0x14, &inner));
        body
    }

    #[test]
    fn the_steps_are_acpicas_order() {
        assert_eq!(starting(3).map(|s| (s.path, s.argument)), [("\\_TTS", 3)]);
        assert_eq!(entering(3).map(|s| (s.path, s.argument)), [("\\_PTS", 3), ("\\_SI_._SST", SST_SLEEPING)]);
        assert_eq!(leaving(3).map(|s| (s.path, s.argument)), [("\\_SI_._SST", SST_WAKING), ("\\_WAK", 3)]);
        assert_eq!(working().map(|s| (s.path, s.argument)), [("\\_SI_._SST", SST_WORKING)]);
        assert_eq!(ended().map(|s| (s.path, s.argument)), [("\\_TTS", 0)]);
        assert_eq!(entering(4)[1].argument, SST_SLEEPING_WITH_CONTEXT);
        assert_eq!(entering(5)[1].argument, SST_OFF);
        assert_eq!(indicator(0), SST_WORKING);
        assert_eq!(indicator(1), SST_SLEEPING);
    }

    #[test]
    fn each_step_runs_with_its_argument_and_a_missing_one_is_passed_over() {
        // \_TTS and \_SI._SST there, \_PTS and \_WAK not.
        let mut body = keeper(b"\\_TTS", b"TTSA");
        body.extend(keeper(b"SSTX", b"SSTA")); // a decoy at the root: not \_SI._SST
        let mut scope = b"\\_SI_".to_vec();
        let mut inner = b"_SST".to_vec();
        inner.push(1);
        inner.extend_from_slice(&[0x70, 0x68, b'\\']);
        inner.extend_from_slice(b"SSTA");
        scope.extend(with_length(0x14, &inner));
        body.extend(with_length(0x10, &scope));
        let mut aml = loaded(&body);
        let ran = run(&mut aml, &mut Nothing, &starting(3));
        assert!(matches!(ran[0].1, Ran::Ran(_)));
        assert_eq!(aml.evaluate("\\TTSA", &[], &mut Nothing), Ok(Object::Integer(3)));
        let ran = run(&mut aml, &mut Nothing, &entering(3));
        assert_eq!(ran[0].1, Ran::NotThere, "no \\_PTS");
        assert!(matches!(ran[1].1, Ran::Ran(_)));
        assert_eq!(aml.evaluate("\\SSTA", &[], &mut Nothing), Ok(Object::Integer(u64::from(SST_SLEEPING))));
        let ran = run(&mut aml, &mut Nothing, &leaving(3));
        assert_eq!(aml.evaluate("\\SSTA", &[], &mut Nothing), Ok(Object::Integer(u64::from(SST_WAKING))));
        assert_eq!(ran[1].1, Ran::NotThere, "no \\_WAK");
        run(&mut aml, &mut Nothing, &working());
        assert_eq!(aml.evaluate("\\SSTA", &[], &mut Nothing), Ok(Object::Integer(u64::from(SST_WORKING))));
        run(&mut aml, &mut Nothing, &ended());
        assert_eq!(aml.evaluate("\\TTSA", &[], &mut Nothing), Ok(Object::Integer(0)));
        // A firmware with none of them: every step passed over.
        let mut none = loaded(&[]);
        let all: Vec<Step> = starting(3).into_iter().chain(entering(3)).chain(leaving(3)).chain(working()).chain(ended()).collect();
        assert!(run(&mut none, &mut Nothing, &all).iter().all(|(_, r)| *r == Ran::NotThere));
    }

    #[test]
    fn a_failing_step_does_not_stop_the_next() {
        // Method (\_TTS, 1) { Store (Arg0, NOPE) } - NOPE is nowhere.
        let mut inner = b"\\_TTS".to_vec();
        inner.push(1);
        inner.extend_from_slice(&[0x70, 0x68]);
        inner.extend_from_slice(b"NOPE");
        let mut body = with_length(0x14, &inner);
        body.extend(keeper(b"\\_PTS", b"PTSA"));
        let mut aml = loaded(&body);
        let steps = [starting(3)[0], entering(3)[0]];
        let ran = run(&mut aml, &mut Nothing, &steps);
        assert!(matches!(ran[0].1, Ran::Failed(_)));
        assert!(matches!(ran[1].1, Ran::Ran(_)));
        assert_eq!(aml.evaluate("\\PTSA", &[], &mut Nothing), Ok(Object::Integer(3)));
    }

    #[test]
    fn wak_says_what_went_wrong() {
        let package = |status: u64| Object::Package(vec![Object::Integer(status), Object::Integer(0)]);
        assert_eq!(wake_trouble(&package(0)), None);
        assert!(wake_trouble(&package(1)).unwrap().contains("power"));
        assert!(wake_trouble(&package(2)).unwrap().contains("thermal"));
        assert!(wake_trouble(&package(3)).unwrap().contains("and a thermal"));
        assert_eq!(wake_trouble(&package(4)), None, "only the two defined bits");
        assert_eq!(wake_trouble(&Object::Integer(1)), None, "not a package");
        assert_eq!(wake_trouble(&Object::Package(vec![])), None);
        // Method (\_WAK, 1) { Return (Package (2) { 2, 0 }) }
        let mut inner = b"\\_WAK".to_vec();
        inner.push(1);
        inner.push(0xA4);
        inner.extend(package_of(&[&[0x0A, 2], &[0x00]]));
        let mut aml = loaded(&with_length(0x14, &inner));
        let ran = run(&mut aml, &mut Nothing, &leaving(3));
        assert!(is_wak(&ran[1].0) && !is_wak(&ran[0].0));
        let Ran::Ran(value) = &ran[1].1 else { panic!("\\_WAK ran: {:?}", ran[1].1) };
        assert!(wake_trouble(value).unwrap().contains("thermal"));
    }

    fn package_of(elements: &[&[u8]]) -> Vec<u8> {
        package(elements)
    }

    #[test]
    fn the_interpreter_wins_and_a_disagreement_is_told() {
        assert_eq!(choose(Ok((5, 0)), Ok((5, 0))), (Ok((5, 0)), None));
        let (types, said) = choose(Ok((7, 0)), Ok((5, 0)));
        assert_eq!(types, Ok((7, 0)));
        assert!(said.unwrap().contains("7/0"));
        assert_eq!(choose(Err("x"), Ok((5, 0))), (Ok((5, 0)), None), "the scan when the AML cannot");
        assert_eq!(choose(Ok((5, 0)), Err("method")), (Ok((5, 0)), None));
        assert_eq!(choose(Err("a"), Err("b")), (Err("b"), None), "the scan's reason, as before");
    }
}
