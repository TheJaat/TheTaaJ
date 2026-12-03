//! An AML interpreter (K13): the firmware's code, run.
//!
//! The DSDT and SSDTs describe the machine as a namespace of objects,
//! many of them methods in AML, ACPI's byte code: how to switch off
//! (`\_S5`, `\_PTS`), where each PCI slot's interrupt pins go (`_PRT`,
//! and the link devices' `_CRS`), whether a lid is shut (`_LID`), how
//! full a battery is (`_BST`), what a general-purpose event means
//! (`\_GPE._Lxx`). Reading them needs this.
//!
//! It is a small interpreter - enough of ACPI 6's AML for what firmware
//! writes - built to be safe with firmware that is buggy or hostile:
//! every read of the code is checked, every loop is bounded by a step
//! budget, every call by a depth, every size by a limit; anything it
//! cannot do is an error that names it, and loading a table skips the
//! term it failed on and goes on. It runs in `power` (user space), and
//! here on the host against hand-written AML and simulated hardware.
//!
//! What the AML reaches - memory, I/O ports, PCI configuration space,
//! the embedded controller - it reaches through `Host`, which says no
//! to what the program was not given.
//!
//! Not supported (each an error): loading tables from AML (`Load`), data
//! table regions, references to locals, GPIO and serial-bus fields.

pub mod device_power;
pub mod events;
pub mod namespace;
pub mod pci;
pub mod resource;
pub mod value;

mod field;
mod interp;

#[cfg(test)]
mod tests;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

pub use interp::{Interpreter, Notification, BUDGET, MAX_DEPTH, MAX_NESTING};
pub use namespace::{Path, Seg, ROOT};
pub use value::{Object, Reference, Value};

/// What went wrong, and where: the name it was about, the opcode, the
/// offset in the table's AML.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub what: &'static str,
    pub name: Option<Seg>,
    pub byte: Option<u8>,
    pub at: Option<usize>,
}

pub type Result<T> = core::result::Result<T, Error>;

impl Error {
    pub fn new(what: &'static str) -> Error {
        Error { what, name: None, byte: None, at: None }
    }

    pub fn named(what: &'static str, name: Seg) -> Error {
        Error { name: Some(name), ..Error::new(what) }
    }

    /// Named by a path's last segment.
    pub fn path(what: &'static str, path: &Path) -> Error {
        Error { name: path.segs.last().copied(), ..Error::new(what) }
    }

    pub fn with_byte(self, byte: u8) -> Error {
        Error { byte: Some(byte), ..self }
    }

    /// Where, if not said already (the innermost place is the useful one).
    pub fn at(self, at: usize) -> Error {
        Error { at: self.at.or(Some(at)), ..self }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.what)?;
        if let Some(name) = self.name {
            write!(f, " ({})", String::from_utf8_lossy(&name))?;
        }
        if let Some(byte) = self.byte {
            write!(f, " ({byte:#04x})")?;
        }
        if let Some(at) = self.at {
            write!(f, " at AML offset {at:#x}")?;
        }
        Ok(())
    }
}

/// An address space, as the host is asked to reach it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Space {
    Memory,
    Io,
    /// A function's configuration space; the address is the offset in it.
    PciConfig { segment: u16, bus: u8, device: u8, function: u8 },
    EmbeddedControl,
    Other(u8),
}

/// The machine, as the AML reaches it.
pub trait Host {
    /// Reads `width` bytes (1, 2, 4 or 8) at `address` of `space`.
    fn read(&mut self, space: Space, address: u64, width: u8) -> core::result::Result<u64, &'static str>;
    fn write(&mut self, space: Space, address: u64, width: u8, value: u64) -> core::result::Result<(), &'static str>;
    /// AML's `Sleep`: milliseconds (at most 10 s per call).
    fn sleep(&mut self, _milliseconds: u64) {}
    /// AML's `Stall`: microseconds (at most 100).
    fn stall(&mut self, _microseconds: u64) {}
    /// AML's `Timer`: a count of 100 ns.
    fn timer(&mut self) -> u64 {
        0
    }
    /// What the AML stores into `Debug`.
    fn debug(&mut self, _text: &str) {}
}

/// `EISAID ("PNP0A03")`: a hardware id as firmware compresses it into
/// a number - three letters in five bits each, four hex digits, the
/// bytes of each half swapped.
pub fn eisa_id(text: &str) -> Option<u32> {
    let b = text.as_bytes();
    if b.len() != 7 || !b[..3].iter().all(u8::is_ascii_uppercase) {
        return None;
    }
    let letters = (u16::from(b[0] - 0x40) << 10) | (u16::from(b[1] - 0x40) << 5) | u16::from(b[2] - 0x40);
    let product = u16::from_str_radix(text.get(3..)?, 16).ok()?;
    Some(u32::from(letters.swap_bytes()) | u32::from(product.swap_bytes()) << 16)
}

/// The device status bits (`_STA`).
pub mod status {
    pub const PRESENT: u64 = 1 << 0;
    pub const ENABLED: u64 = 1 << 1;
    pub const FUNCTIONING: u64 = 1 << 3;
    /// A device with no `_STA`: there, on, working.
    pub const DEFAULT: u64 = 0x0F;
}

/// The two PCI root bridge ids: PCI, and PCI Express.
pub const PCI_ROOT_IDS: [&str; 2] = ["PNP0A03", "PNP0A08"];

impl<H: Host> Interpreter<H> {
    /// The node of an absolute path (`"\\_SB.PCI0"`), if declared.
    pub fn find(&self, path: &str) -> Option<usize> {
        self.ns.resolve(ROOT, &Path::parse(path)?)
    }

    /// Evaluates the object at `path` (a method called with `args`):
    /// None if there is none.
    pub fn evaluate(&mut self, path: &str, args: Vec<Value>) -> Result<Option<Value>> {
        match self.find(path) {
            Some(node) => self.evaluate_node(node, args).map(Some),
            None => Ok(None),
        }
    }

    /// A child of `node` evaluated, if it has one.
    pub fn evaluate_child(&mut self, node: usize, name: Seg) -> Result<Option<Value>> {
        match self.ns.child(node, name) {
            Some(child) => self.evaluate_node(child, Vec::new()).map(Some),
            None => Ok(None),
        }
    }

    /// A value as an integer (references followed).
    pub fn as_integer(&mut self, value: &Value) -> Result<u64> {
        self.integer(value)
    }

    /// A device's `_STA`, or "there and working" if it has none.
    pub fn status(&mut self, device: usize) -> Result<u64> {
        match self.evaluate_child(device, *b"_STA")? {
            Some(value) => self.integer(&value),
            None => Ok(status::DEFAULT),
        }
    }

    /// Whether `_HID` or one of the `_CID`s is `id` (as an EISA number
    /// or as a string).
    pub fn has_id(&mut self, device: usize, id: &str) -> bool {
        let number = eisa_id(id);
        let is = |value: &Value| match value {
            Value::Integer(n) => number == Some(*n as u32),
            Value::String(s) => s.as_slice() == id.as_bytes(),
            _ => false,
        };
        for name in [*b"_HID", *b"_CID"] {
            match self.evaluate_child(device, name) {
                Ok(Some(Value::Package(ids))) if ids.borrow().iter().any(is) => return true,
                Ok(Some(value)) if is(&value) => return true,
                _ => {}
            }
        }
        false
    }

    /// Whether `device` is a PCI root bridge.
    pub fn is_pci_root(&mut self, device: usize) -> bool {
        PCI_ROOT_IDS.iter().any(|id| self.has_id(device, id))
    }

    /// Every device in the namespace, parents before their children.
    pub fn devices(&self) -> Vec<usize> {
        let mut found = Vec::new();
        let mut stack = alloc::vec![ROOT];
        while let Some(at) = stack.pop() {
            let children: Vec<usize> = self.ns.children(at).collect();
            for &child in children.iter().rev() {
                stack.push(child);
            }
            if at != ROOT && matches!(self.ns.node(at).object, Object::Device) {
                found.push(at);
            }
        }
        found
    }

    /// What the operating system does once the tables are loaded:
    /// `\_PIC (1)` (interrupts through the I/O APIC, so `_PRT` gives
    /// global interrupt numbers), `\_SB._INI`, then each device's
    /// `_INI` - those whose `_STA` says present, top down, a device's
    /// children skipped when it is neither present nor functioning.
    /// What failed, by path; the rest went on.
    pub fn initialize(&mut self, apic: bool) -> Vec<(String, Error)> {
        self.operation(|aml| aml.initialize_inner(apic))
    }

    fn initialize_inner(&mut self, apic: bool) -> Vec<(String, Error)> {
        let mut failed = Vec::new();
        if let Some(node) = self.find("\\_PIC") {
            if let Err(error) = self.evaluate_node(node, alloc::vec![Value::Integer(u64::from(apic))]) {
                failed.push((self.ns.path_of(node), error));
            }
        }
        if let Some(node) = self.find("\\_SB._INI") {
            if let Err(error) = self.evaluate_node(node, Vec::new()) {
                failed.push((self.ns.path_of(node), error));
            }
        }
        let mut stack: Vec<usize> = self.ns.children(ROOT).collect();
        stack.reverse();
        while let Some(at) = stack.pop() {
            if self.spent() {
                failed.push((self.ns.path_of(at), Error::new("AML that ran too long (a loop that never ends?)")));
                break;
            }
            let is_device = matches!(self.ns.node(at).object, Object::Device);
            if is_device {
                let status = self.status(at).unwrap_or_else(|error| {
                    failed.push((self.ns.path_of(at), error));
                    0
                });
                if status & status::PRESENT != 0 {
                    if let Some(init) = self.ns.child(at, *b"_INI") {
                        if let Err(error) = self.evaluate_node(init, Vec::new()) {
                            failed.push((self.ns.path_of(init), error));
                        }
                    }
                }
                if status & (status::PRESENT | status::FUNCTIONING) == 0 {
                    continue;
                }
            }
            let children: Vec<usize> = self.ns.children(at).collect();
            stack.extend(children.into_iter().rev());
        }
        failed
    }

    /// The SLP_TYP values for sleep state `\_Sn` (for PM1a, for PM1b),
    /// whether `\_Sn` is a package or a method that returns one.
    pub fn sleep_type(&mut self, state: u8) -> Result<(u8, u8)> {
        if state > 5 {
            return Err(Error::new("there are no sleep states past S5"));
        }
        let name = [b'_', b'S', b'0' + state, b'_'];
        let node = self.ns.child(ROOT, name).ok_or(Error::named("the firmware has no such sleep state", name))?;
        let value = self.evaluate_node(node, Vec::new())?;
        let Value::Package(elements) = value else {
            return Err(Error::named("a sleep state that is not a package", name));
        };
        let elements = elements.borrow().clone();
        let a = elements.first().ok_or(Error::named("an empty sleep state package", name))?;
        let a = self.integer(a)?;
        // One element: the old form, both values in it.
        let b = match elements.get(1) {
            Some(b) => self.integer(b)?,
            None => return Ok(((a & 7) as u8, ((a >> 8) & 7) as u8)),
        };
        Ok(((a & 7) as u8, (b & 7) as u8))
    }

    /// `\_PTS (state)`, "prepare to sleep", if the firmware has one: run
    /// before the machine is switched off or put to sleep.
    pub fn prepare_to_sleep(&mut self, state: u8) -> Result<bool> {
        Ok(self.evaluate("\\_PTS", alloc::vec![Value::Integer(u64::from(state))])?.is_some())
    }
}
