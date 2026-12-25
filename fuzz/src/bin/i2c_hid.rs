//! HID-over-I2C devices as the firmware describes them
//! (devices/src/i2c_hid.rs, i2c-hid-1, K220): a table loaded into the
//! AML interpreter and its touchpads found - what power does at its
//! start - then their description encoded for the driver and read back;
//! and any bytes read as power's answer, as the driver reads it. Nothing
//! may panic, what power finds must come back as it went (its path cut
//! to PATH_MAX), and an answer the driver takes must be the one encoding
//! of what it says.
#![no_main]
use aml::{Error, Host, Interpreter};
use devices::i2c_hid::{decode, encode, find, ANSWER_MAX, PATH_MAX};

struct Nothing;
impl Host for Nothing {
    fn read(&mut self, space: u8, _: u64, _: u8) -> Result<u64, Error> {
        Err(Error::Host(space))
    }
    fn write(&mut self, space: u8, _: u64, _: u8, _: u64) -> Result<(), Error> {
        Err(Error::Host(space))
    }
}

fuzz::fuzz_target!(|data: &[u8]| {
    if let Some(list) = decode(data) {
        assert!(list.len() <= ANSWER_MAX);
        assert_eq!(encode(&list), data, "one answer, one encoding");
    }
    let mut aml = Interpreter::new();
    if aml.load(data, &mut Nothing).is_err() {
        return 0;
    }
    let (found, _) = find(&mut aml, &mut Nothing);
    let back = decode(&encode(&found)).expect("power's own answer reads back");
    for (sent, got) in found.iter().zip(&back) {
        assert!(got.path.len() <= PATH_MAX && sent.path.starts_with(got.path.as_str()));
        assert_eq!((sent.pci, sent.address, sent.speed, sent.descriptor_register, sent.gpio, sent.standard, sent.fast), (got.pci, got.address, got.speed, got.descriptor_register, got.gpio, got.standard, got.fast));
    }
    assert_eq!(back.len(), found.len().min(ANSWER_MAX));
});
