//! The AML interpreter itself (aml/src/eval.rs): a firmware table loaded,
//! then every method it defines run - what power, the battery and
//! thermal readers and the device list do with a laptop's DSDT and SSDTs,
//! which are outside input. battery-trip-1's acpi_battery target found
//! two panics here only through the battery methods it calls; this one
//! runs every method, with integer arguments, against a host whose
//! registers answer with values drawn from the table's own bytes, so
//! field and region code runs too.
//!
//! The property: no panic, and the interpreter still answers after any
//! error (a failed method leaves nothing that breaks the next one).
#![no_main]
use aml::{Error, Host, Interpreter, Object};

/// Registers that answer from the input's bytes, and take any write.
struct Registers<'a> {
    bytes: &'a [u8],
    at: usize,
    writes: u32,
}

impl Host for Registers<'_> {
    fn read(&mut self, space: u8, address: u64, bits: u8) -> Result<u64, Error> {
        if self.bytes.is_empty() || space == 0xFF {
            return Err(Error::Host(space));
        }
        let mut value = 0u64;
        for i in 0..usize::from(bits.min(64) / 8).max(1) {
            value |= u64::from(self.bytes[(self.at + i) % self.bytes.len()]) << (8 * i);
        }
        self.at = self.at.wrapping_add(address as usize).wrapping_add(1);
        Ok(value)
    }
    fn write(&mut self, _: u8, _: u64, _: u8, _: u64) -> Result<(), Error> {
        self.writes = self.writes.saturating_add(1);
        Ok(())
    }
}

/// The most methods run for one input, and arguments tried for each.
const METHODS: usize = 64;
const ARGUMENTS: [u64; 3] = [0, 1, u64::MAX];

fuzz::fuzz_target!(|data: &[u8]| {
    let mut host = Registers { bytes: data.get(36..).unwrap_or(&[]), at: 0, writes: 0 };
    let mut aml = Interpreter::new();
    let _ = aml.load(data, &mut host);
    let methods: Vec<(String, u8)> = aml
        .names()
        .filter_map(|(path, object)| match object {
            Object::Method(m) => Some((path.clone(), m.args)),
            _ => None,
        })
        .take(METHODS)
        .collect();
    for (path, arity) in &methods {
        for value in ARGUMENTS {
            let args: Vec<Object> = (0..*arity).map(|_| Object::Integer(value)).collect();
            let _ = aml.evaluate(path, &args, &mut host);
        }
        // Wrong argument counts are the caller's mistake, refused, never a panic.
        let _ = aml.evaluate(path, &[], &mut host);
        let _ = aml.evaluate(path, &[const { Object::Integer(0) }; 8], &mut host);
    }
    // The device list (power's and dev's view): every _HID, _ADR, _CRS.
    let _ = aml.devices(&mut host);
    // Still answering: a name that cannot exist is an error, not a panic.
    assert!(aml.evaluate("\\ZZZZ", &[], &mut host).is_err());
});
