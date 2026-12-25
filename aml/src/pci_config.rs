//! The firmware's PCI_Config regions served through configuration
//! windows (K13, k13-pci-1).
//!
//! AML reaches a PCI function's configuration space through an
//! `OperationRegion (..., PCI_Config, ...)` declared in the function's
//! device (its `_ADR`, on the bus of its root's `_BBN`). On a PC the one
//! that matters is the ISA/LPC bridge's: its PIRQ routing registers
//! (Intel's 0x60-0x63, and 0x68-0x6B on the ICH), which the interrupt
//! link devices read in `_STA`/`_CRS` and write in `_SRS`.
//!
//! `power` runs the AML, and is not given configuration space: init
//! hands it windows (prt-2's `device::CONFIG_WINDOW`, made by init for
//! the lines of power.service, device-config-1). A window's handle reads
//! the whole 256 bytes of one function and writes one range of it, past
//! the standard header and clear of the capabilities the kernel keeps.
//! `Windows` is what power's AML host serves PCI_Config through:
//!
//! - **Only functions power holds a window on.** Any other function -
//!   one AML names but init gave no window on - is refused, read or
//!   written (`Refused::NoWindow`). So AML reaches no device power was
//!   not handed, and with no window at all (every machine but a PC with
//!   an Intel ISA bridge, and power started without the grant) every
//!   PCI_Config access is refused, as before.
//! - **Reads anywhere in the function's 256 bytes**, as the window's own
//!   CONFIG_READ allows: `_STA` and `_CRS` read the routing registers,
//!   and firmware reads ids and the like. Never past 256 bytes: a
//!   window has no extended (PCI Express) space.
//! - **Writes only inside one window**, and never in the standard header
//!   (below 0x40): the command register (decoding, bus mastering), the
//!   BARs and a bridge's bus numbers and memory windows are where a
//!   device's driver and the kernel decide what the device decodes and
//!   where its DMA goes. AML writing them behind the drivers' back could
//!   move a device's registers under its driver or open a bridge onto
//!   memory - and ACPI asks for no such write: `_SRS` of a PCI link
//!   writes the chipset's routing registers, a device's own `_SRS`
//!   (where firmware has one) is the OS's resource assignment, which
//!   TheTaaJ never asks of the firmware. The kernel checks the same
//!   range again (`device::CONFIG_WRITE`); here the refusal is said in
//!   power's log, with the register, before any call.
//! - **One access as asked**: 8, 16 or 32 bits, aligned to its width, as
//!   the kernel's CONFIG_READ and CONFIG_WRITE take it. 64 bits
//!   (QWordAcc) is refused, as Linux's `acpi_os_read_pci_configuration`
//!   refuses it: two accesses would not be the one AML asked for. An
//!   unaligned access is refused the same way, not split.
//! - **All or nothing**: `may_write` answers ahead (aml's `Host`), so a
//!   field across two units, one inside the window and one outside, is
//!   refused before either is written.
//!
//! `connect` runs `_REG (PCI_Config, 1)` for the devices whose regions
//! are now served, as ACPICA does when the PCI_Config handler is
//! installed: firmware often keeps a flag set there, and reads its
//! registers only once told it may.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crate::eval::{Host, Interpreter, Object};
use crate::{space, Error};

/// Where the standard header ends: no write below it, ever.
pub const HEADER_END: u16 = 0x40;
/// The bytes of a function's configuration space a window reaches.
pub const SPACE: u16 = 0x100;
/// Most windows kept (power.service asks for 2; servicefile's limit is 4).
pub const WINDOWS_MAX: usize = 8;

/// One PCI function.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Function {
    pub bus: u8,
    pub device: u8,
    pub function: u8,
}

impl Function {
    /// The function and the register of an address as aml gives it
    /// (`bus << 20 | device << 15 | function << 12 | offset`). None for
    /// bits above the bus (no PCI segment is reached this way).
    pub fn of(address: u64) -> Option<(Function, u16)> {
        if address >> 28 != 0 {
            return None;
        }
        let function = Function { bus: (address >> 20) as u8, device: ((address >> 15) & 0x1F) as u8, function: ((address >> 12) & 7) as u8 };
        Some((function, (address & 0xFFF) as u16))
    }

    /// Its address, register 0.
    pub fn address(self) -> u64 {
        u64::from(self.bus) << 20 | u64::from(self.device) << 15 | u64::from(self.function) << 12
    }
}

impl fmt::Display for Function {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02x}:{:02x}.{}", self.bus, self.device, self.function)
    }
}

/// One window: a handle, the function it is on, and the registers it
/// writes, `first..end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub function: Function,
    pub first: u16,
    pub end: u16,
    pub handle: u64,
}

/// How a window's handle is used: the kernel's CONFIG_READ and
/// CONFIG_WRITE (`bytes` 1, 2 or 4, `offset` aligned to it). None for an
/// access the kernel refused.
pub trait Config {
    fn read(&mut self, window: u64, offset: u16, bytes: u8) -> Option<u32>;
    fn write(&mut self, window: u64, offset: u16, bytes: u8, value: u32) -> Option<()>;
}

/// Why an access was not served.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// No window on the function.
    NoWindow,
    /// Not 8, 16 or 32 bits, or not aligned to its width, or a value
    /// wider than it.
    Width,
    /// Past the function's 256 bytes.
    Past,
    /// A write in the standard header (below 0x40).
    Header,
    /// A write outside every window on the function.
    Outside,
    /// The kernel refused it.
    Kernel,
}

impl Refused {
    pub fn says(self) -> &'static str {
        match self {
            Refused::NoWindow => "no configuration window on that function",
            Refused::Width => "not an aligned 8, 16 or 32-bit access",
            Refused::Past => "past the function's 256 bytes",
            Refused::Header => "in the standard header (BARs, command, bus numbers)",
            Refused::Outside => "outside the function's windows",
            Refused::Kernel => "refused by the kernel",
        }
    }
}

/// The windows power was handed, and what was done through them.
pub struct Windows<C> {
    windows: Vec<Window>,
    pub config: C,
    /// Accesses served.
    pub reads: u64,
    pub writes: u64,
}

impl<C: Config> Windows<C> {
    pub fn new(config: C) -> Windows<C> {
        Windows { windows: Vec::new(), config, reads: 0, writes: 0 }
    }

    /// A window taken: on `function`, writing `first..=last`. Refused if
    /// it starts in the header, ends past 256 bytes, is empty, or one too
    /// many - init's message is checked again here, so a window that
    /// said more than the kernel would allow is never trusted by power.
    pub fn add(&mut self, function: Function, first: u8, last: u8, handle: u64) -> Result<(), &'static str> {
        let (first, end) = (u16::from(first), u16::from(last) + 1);
        if first < HEADER_END {
            return Err("it starts in the standard header");
        }
        if end <= first || end > SPACE {
            return Err("an empty range");
        }
        if function.device > 0x1F || function.function > 7 {
            return Err("no such function");
        }
        if self.windows.len() == WINDOWS_MAX {
            return Err("too many windows");
        }
        self.windows.push(Window { function, first, end, handle });
        Ok(())
    }

    pub fn windows(&self) -> &[Window] {
        &self.windows
    }

    /// Whether a function has a window (its whole space may be read).
    pub fn has(&self, function: Function) -> bool {
        self.windows.iter().any(|w| w.function == function)
    }

    /// The access checked, without doing it: the window that serves it.
    fn check(&self, address: u64, bits: u8, write: Option<u64>) -> Result<(Window, u16, u8), Refused> {
        let (function, offset) = Function::of(address).ok_or(Refused::NoWindow)?;
        let window = *self.windows.iter().find(|w| w.function == function).ok_or(Refused::NoWindow)?;
        let bytes = match bits {
            8 => 1u8,
            16 => 2,
            32 => 4,
            _ => return Err(Refused::Width),
        };
        if offset % u16::from(bytes) != 0 {
            return Err(Refused::Width);
        }
        if offset + u16::from(bytes) > SPACE {
            return Err(Refused::Past);
        }
        let Some(value) = write else { return Ok((window, offset, bytes)) };
        if value >> bits != 0 {
            return Err(Refused::Width);
        }
        if offset < HEADER_END {
            return Err(Refused::Header);
        }
        let end = offset + u16::from(bytes);
        self.windows
            .iter()
            .find(|w| w.function == function && w.first <= offset && end <= w.end)
            .map(|w| (*w, offset, bytes))
            .ok_or(Refused::Outside)
    }

    /// AML's read of `bits` at `address`.
    pub fn read(&mut self, address: u64, bits: u8) -> Result<u64, Refused> {
        let (window, offset, bytes) = self.check(address, bits, None)?;
        let value = self.config.read(window.handle, offset, bytes).ok_or(Refused::Kernel)?;
        self.reads += 1;
        Ok(u64::from(value))
    }

    /// AML's write of `value`, `bits` wide, at `address`.
    pub fn write(&mut self, address: u64, bits: u8, value: u64) -> Result<(), Refused> {
        let (window, offset, bytes) = self.check(address, bits, Some(value))?;
        self.config.write(window.handle, offset, bytes, value as u32).ok_or(Refused::Kernel)?;
        self.writes += 1;
        Ok(())
    }

    /// Why a write of `bits` at `address` would be refused before the
    /// kernel is asked; None if it would be tried.
    pub fn write_refused(&self, address: u64, bits: u8) -> Option<Refused> {
        self.check(address, bits, Some(0)).err()
    }

    /// Whether `write` would be tried (aml's `Host::may_write`).
    pub fn may_write(&self, address: u64, bits: u8) -> bool {
        self.write_refused(address, bits).is_none()
    }
}

/// An access in words: `00:1f.0 +0x60 (8 bits)`.
pub fn describe(address: u64, bits: u8) -> String {
    match Function::of(address) {
        Some((function, offset)) => format!("{function} +{offset:#x} ({bits} bits)"),
        None => format!("{address:#x} ({bits} bits)"),
    }
}

/// `_REG (PCI_Config, 1)` run in each device that declares a PCI_Config
/// region on a function `served` says is served (one that has a window):
/// the firmware told its regions there now work. Each device once, in
/// path order; its path and what `_REG` did. A device with no `_REG`
/// needs none and is not listed. Devices whose function is not served
/// are not told: their regions are refused, and `_REG` would tell the
/// firmware otherwise.
pub fn connect(aml: &mut Interpreter, host: &mut dyn Host, served: &dyn Fn(Function) -> bool) -> Vec<(String, Result<(), Error>)> {
    let mut scopes: Vec<String> = aml
        .names()
        .filter_map(|(_, object)| match object {
            Object::Region(region) if region.space == space::PCI_CONFIG => Some(region.scope.clone()),
            _ => None,
        })
        .collect();
    scopes.sort();
    scopes.dedup();
    let mut told = Vec::new();
    for scope in scopes {
        let reg = crate::name::join(&scope, "_REG");
        if !matches!(aml.get(&reg), Some(Object::Method(_))) {
            continue;
        }
        let Ok(address) = aml.pci_function(&scope, host) else { continue };
        let Some((function, _)) = Function::of(address) else { continue };
        if !served(function) {
            continue;
        }
        let args = [Object::Integer(u64::from(space::PCI_CONFIG)), Object::Integer(1)];
        let result = aml.evaluate(&reg, &args, host).map(|_| ());
        told.push((reg, result));
    }
    told
}
