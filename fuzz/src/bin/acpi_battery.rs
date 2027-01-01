//! The power service's batteries (devices/src/acpi_battery.rs, K17):
//! the firmware's tables loaded into the AML interpreter, each battery
//! read, and its trip worked out and set (battery-trip-1) - what a
//! laptop's DSDT feeds power at every look. A trip must be a level the
//! reading really moves at: never past the last full charge, under
//! what remains while discharging, over it while charging.
#![no_main]
use aml::{Error, Host, Interpreter};
use devices::acpi_battery::{batteries, in_own_units, read, set_trip, trip, CHARGING, DISCHARGING};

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
    let mut aml = Interpreter::new();
    let _ = aml.load(data, &mut Nothing);
    for path in batteries(&mut aml, &mut Nothing).iter().take(4) {
        for _ in 0..2 {
            let b = read(&mut aml, path, &mut Nothing);
            let Some(level) = trip(&b) else { continue };
            let (full, remaining) = (b.full.unwrap(), b.remaining.unwrap());
            assert!(level <= full);
            if b.state & CHARGING != 0 {
                assert!(level > remaining);
            } else {
                assert!(b.state & DISCHARGING != 0 && level <= remaining && level > 0);
            }
            let _ = set_trip(&mut aml, path, in_own_units(&b, level), &mut Nothing);
        }
    }
});
