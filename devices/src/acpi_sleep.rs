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
