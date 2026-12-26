//! AML, the ACPI Machine Language: the firmware's description of the
//! machine, read into a namespace, and its methods run - the first step
//! of TheTaaJ's own ACPI interpreter.
//!
//! The firmware describes most of a PC not in fixed tables but as a
//! program: the DSDT and SSDTs hold AML byte code that declares devices
//! (`Device (TPD0)`), what they are (`_HID`, "PNP0C50": a HID-over-I2C
//! touchpad), where (`_ADR`, `_CRS`: its I2C address, its interrupt),
//! whether they are there (`_STA`), and methods the operating system is
//! meant to run - for the battery (`_BST`), the thermal zones (`_TMP`),
//! the lid, the keys a laptop's embedded controller reports (`_Qxx`),
//! sleep. TheTaaJ read one constant until now (`acpi::sleep_type`,
//! `\_S5`); the touchpad's address, the battery, the temperatures and
//! the function keys all need the methods run.
//!
//! What is here:
//!
//! - `Interpreter::load`: a DSDT or SSDT run as the specification says
//!   a table is loaded - its definitions (scopes, devices, names,
//!   methods, operation regions and their fields, processors, thermal
//!   zones, power resources, mutexes, aliases, externals) made into the
//!   namespace, and its top-level code (`If (...)` around definitions)
//!   run.
//! - `Interpreter::evaluate`: a name's value, a method run - with
//!   arguments, locals, `If`/`While`, the arithmetic, logic, string,
//!   buffer and package operators, buffer fields, references, and
//!   operation-region fields read and written through a `Host`.
//!   **Bounded**: every evaluation has an operation budget and a depth
//!   limit, so firmware that loops forever (or a table built to) costs a
//!   few milliseconds and an error, never a hang.
//! - `Interpreter::devices`: every device with what its `_HID`, `_CID`,
//!   `_UID`, `_ADR`, `_STA` and `_CRS` say, the resources decoded
//!   (`resource`).
//!
//! Where it runs: in a program, not in the kernel (the microkernel's
//! rule for anything this large and this exposed to the firmware's
//! mistakes). The kernel already hands the tables to `power`; the
//! regions' reads and writes go through the program's `Host`, which
//! asks the kernel for exactly the ports and memory the regions name.
//!
//! - `pci_config`: PCI_Config regions served through the configuration
//!   windows power is handed (K13, k13-pci-1), and their `_REG`.
//!
//! Not yet: `Load`/`LoadTable` (tables loaded by a method), `Match`,
//! data table regions, regions in the embedded controller's, SMBus and
//! generic serial bus spaces (the host refuses them), bank fields'
//! writes, and notifications delivered to anyone (they are recorded).

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod eval;
pub mod name;
pub mod pci_config;
pub mod resource;
pub mod routing;
#[cfg(test)]
mod tests;

pub use eval::{Device, Field, FieldKind, Host, Interpreter, Method, Object, Place, Region};

/// What can go wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The code or a table ended in the middle of something.
    Truncated,
    /// Not a DSDT or SSDT, or its checksum is wrong.
    BadTable,
    /// An opcode not known (`0x5Bxx` for the extended ones).
    BadOpcode(u16),
    /// Known, but not done here.
    Unsupported(&'static str),
    /// A name that is not in the namespace.
    NotFound(alloc::string::String),
    /// The evaluation took more operations than it was given.
    Budget,
    /// Methods called inside each other too deeply, or expressions
    /// nested too deeply.
    Depth,
    /// An object of the wrong type for what was done with it.
    Type(&'static str),
    /// An index past the end of a buffer, string or package.
    Index,
    DivideByZero,
    /// The host refused a region access (a space it does not serve).
    Host(u8),
    /// The firmware's `Fatal`.
    Fatal,
}

/// Region spaces.
pub mod space {
    pub const SYSTEM_MEMORY: u8 = 0;
    pub const SYSTEM_IO: u8 = 1;
    pub const PCI_CONFIG: u8 = 2;
    pub const EMBEDDED_CONTROL: u8 = 3;
    pub const SMBUS: u8 = 4;
    pub const CMOS: u8 = 5;
    pub const PCI_BAR_TARGET: u8 = 6;
    pub const IPMI: u8 = 7;
    pub const GPIO: u8 = 8;
    pub const GENERIC_SERIAL_BUS: u8 = 9;
    pub const PCC: u8 = 10;
}

/// A compressed EISA id (`EISAID ("PNP0A08")`, what most `_HID`s are)
/// as its text.
pub fn eisa_id(value: u64) -> alloc::string::String {
    let v = (value as u32).swap_bytes();
    let letter = |shift: u32| char::from(b'@' + ((v >> shift) & 0x1F) as u8);
    alloc::format!("{}{}{}{:04X}", letter(26), letter(21), letter(16), v & 0xFFFF)
}
