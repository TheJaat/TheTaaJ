//! The firmware's `Notify`s about processors (cpu-notify-1, K157): what
//! its methods - a GPE's, an EC query's `_Qxx` - say changed. The AML
//! interpreter records every Notify (`Interpreter::notified`); `power`
//! hands the list here after each SCI and each look, and it is emptied
//! every time: before this step nothing took it, and it grew with each
//! Notify for as long as power ran.
//!
//! For a processor (ACPI 6.5, 5.6.6, table 5.187):
//! - 0x80: its performance limit (`_PPC`) changed - read again;
//! - 0x81: its idle states (`_CST`) changed - read again, and handed to
//!   the kernel again.
//! Anything else is not a processor's matter here (a lid's 0x80 is read
//! by `look_at_lids` after every SCI anyway) and is dropped.

use alloc::string::String;
use alloc::vec::Vec;

pub const PERFORMANCE_CHANGED: u64 = 0x80;
pub const POWER_CHANGED: u64 = 0x81;

/// What the processors' Notifys asked for.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Processors {
    pub cstates: bool,
    pub pstates: bool,
}

/// Two namespace paths the same, whatever their segments' padding: the
/// interpreter's names are four characters (`_SB_`), a path in AML may
/// leave the underscores out (`\_SB.CPX0`).
pub fn same_path(a: &str, b: &str) -> bool {
    let segments = |p: &str| -> Vec<String> { p.trim_start_matches('\\').split('.').map(|s| String::from(s.trim_end_matches('_'))).collect() };
    segments(a) == segments(b)
}

/// Takes every recorded Notify out of `notified` (leaving it empty) and
/// says what the processors among `processors` asked for.
pub fn take(notified: &mut Vec<(String, u64)>, processors: &[String]) -> Processors {
    let mut asked = Processors::default();
    for (path, value) in notified.drain(..) {
        if !processors.iter().any(|p| same_path(p, &path)) {
            continue;
        }
        match value {
            PERFORMANCE_CHANGED => asked.pstates = true,
            POWER_CHANGED => asked.cstates = true,
            _ => {}
        }
    }
    asked
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use aml::{Host, Interpreter, Object};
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

    #[test]
    fn a_processors_notifys_are_taken_from_what_the_firmware_ran() {
        let mut aml = Interpreter::new();
        aml.load(include_bytes!("../testdata/ssdt-pstates.aml"), &mut Nothing).unwrap();
        let cpus = crate::acpi_cstate::processors(&mut aml, &mut Nothing);
        aml.evaluate("\\_SB_.CPX0.NTFY", &[Object::Integer(POWER_CHANGED)], &mut Nothing).unwrap();
        assert_eq!(aml.notified.len(), 1);
        assert_eq!(take(&mut aml.notified, &cpus), Processors { cstates: true, pstates: false });
        assert!(aml.notified.is_empty(), "taken, not left to grow");
        aml.evaluate("\\_SB_.CPX0.NTFY", &[Object::Integer(PERFORMANCE_CHANGED)], &mut Nothing).unwrap();
        aml.evaluate("\\_SB_.CPX0.NTFY", &[Object::Integer(PERFORMANCE_CHANGED)], &mut Nothing).unwrap();
        assert_eq!(take(&mut aml.notified, &cpus), Processors { cstates: false, pstates: true });
        assert_eq!(take(&mut aml.notified, &cpus), Processors::default());
    }

    #[test]
    fn other_notifys_are_dropped() {
        let cpus = vec![String::from("\\_SB_.CPX0")];
        let mut notified = vec![
            (String::from("\\_SB_.LID0"), 0x80),
            (String::from("\\_SB_.CPX0"), 0x82), // a throttling limit: not read yet
            (String::from("\\_SB_.CPX1"), 0x81), // not a processor power knows
        ];
        assert_eq!(take(&mut notified, &cpus), Processors::default());
        assert!(notified.is_empty());
        assert!(same_path("\\_SB_.CPX0", "\\_SB.CPX0"));
        assert!(same_path("\\_PR_.CPU0", "\\_PR.CPU0"));
        assert!(!same_path("\\_SB_.CPX0", "\\_SB.CPX1"));
    }
}
