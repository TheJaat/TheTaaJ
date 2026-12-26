//! HID beyond the boot protocol, and a laptop's touchpad (K220).
//!
//! A laptop's touchpad and touchscreen are not on USB or PS/2 any more:
//! they are HID devices on an I2C bus ("HID over I2C", Microsoft's
//! specification, 2012), described in ACPI (`PNP0C50` / `ACPI0C50`, with
//! its I2C address and the register of its HID descriptor), on the I2C
//! controller of the chipset - on Intel and AMD laptops a Synopsys
//! DesignWare controller (`INT33C3`, `INT3432`, `AMDI0010`, ... in ACPI;
//! on newer Intel chipsets a PCI function with the same registers).
//!
//! Three layers, each tested on the host:
//!
//!   - `report`: a HID report descriptor read - the device's own
//!     description of its reports: which bits are X, Y, a button, a
//!     finger's contact - and a report taken apart with it. USB devices
//!     beyond the boot protocol need the same (a touchpad's precision
//!     reports, a tablet's absolute ones).
//!   - `i2c`: HID over I2C - the 30-byte HID descriptor, the commands
//!     (RESET, SET_POWER, GET_REPORT) written to the command register,
//!     input reports read with their length in front.
//!   - `designware`: the I2C controller - its registers, a write and a
//!     read with a repeated start between them, the FIFOs' depths, an
//!     aborted transfer (no device at the address) said as such.
//!
//! QEMU has no HID over I2C device and no DesignWare controller on x86
//! (its `i2c` bus is the SMBus of the PC's chipset, with EEPROMs on it),
//! so none of this has a boot test; the parsing is checked against
//! descriptors as real touchpads give them.
//!
//! Since i2c-hid-1: `touchpad`, a precision touchpad's fingers as a
//! mouse's motion, wheel and clicks, and its Input Mode feature report;
//! `designware::lpss`, Intel's Serial IO controllers by PCI ID with
//! their clocks, and counts given by the firmware (`SSCN`/`FMCN`). The
//! namespace's part is devices::i2c_hid, run by power; the program that
//! drives a touchpad is user/src/bin/i2chid.rs. Still not: the GPIO
//! interrupt the touchpad raises (on the chipset's GPIO controller,
//! another driver) - the driver polls.

#![cfg_attr(not(test), no_std)]

pub mod designware;
pub mod gpio;
pub mod i2c;
pub mod report;
pub mod touchpad;

#[cfg(test)]
mod tests;
