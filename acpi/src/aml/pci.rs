//! PCI interrupt routing from `_PRT` (K14).
//!
//! A PCI function's interrupt pin (INTA-INTD) is wired, by the board,
//! to an interrupt controller's input; only the firmware knows which,
//! and says so in `_PRT` - a package under each PCI root bridge (and
//! under some bridges below it) with an entry per slot and pin:
//! `Package { address, pin, source, index }`. The address's high word is
//! the slot (device number); the pin is 0 for INTA to 3 for INTD. If the
//! source is 0, the index is the global interrupt number (GSI) itself;
//! else the source names a "link device" - a router in the chipset -
//! whose `_CRS` says which interrupt it is set to.
//!
//! A pin interrupt is level-triggered and active low unless a link's
//! descriptor says otherwise (QEMU's are active high).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::value::{Reference, Value};
use super::{resource, status, Host, Interpreter, Result};

/// Where one slot's pin goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    pub bus: u8,
    pub device: u8,
    /// 0 INTA .. 3 INTD.
    pub pin: u8,
    pub gsi: u32,
    pub edge: bool,
    pub active_low: bool,
    /// The number is an ISA IRQ (a link's small IRQ descriptor), which
    /// the MADT's overrides map to a global one; else it is global.
    pub isa: bool,
}

/// Every route the firmware gives, and what could not be read (one
/// entry's trouble does not lose the others).
#[derive(Debug, Default)]
pub struct Routes {
    pub routes: Vec<Route>,
    pub problems: Vec<String>,
}

/// More entries than a `_PRT` has (32 slots, 4 pins).
const MAX_ENTRIES: usize = 1024;

impl<H: Host> Interpreter<H> {
    /// The routes of every PCI root bridge that is present, and of the
    /// bridges below them that have a `_PRT` of their own.
    /// Call `initialize` first: `\_PIC (1)` decides which table QEMU's
    /// (and many PCs') `_PRT` returns.
    pub fn pci_routes(&mut self) -> Routes {
        self.operation(Self::pci_routes_inner)
    }

    fn pci_routes_inner(&mut self) -> Routes {
        let mut routes = Routes::default();
        let roots: Vec<usize> = self.devices().into_iter().filter(|&d| self.is_pci_root(d)).collect();
        for root in roots {
            if self.status(root).unwrap_or(0) & status::PRESENT == 0 {
                continue;
            }
            let bus = match self.child_integer(root, *b"_BBN") {
                Ok(n) => n.unwrap_or(0) as u8,
                Err(error) => {
                    routes.problems.push(format!("{}._BBN: {error}", self.ns.path_of(root)));
                    continue;
                }
            };
            self.routes_below(root, bus, &mut routes, 0);
        }
        routes
    }

    /// `device`'s `_PRT` (its secondary bus is `bus`), then those of the
    /// bridges under it that have one.
    fn routes_below(&mut self, device: usize, bus: u8, routes: &mut Routes, depth: usize) {
        if depth > 8 {
            return;
        }
        if self.ns.child(device, *b"_PRT").is_some() {
            if let Err(error) = self.read_prt(device, bus, routes) {
                routes.problems.push(format!("{}._PRT: {error}", self.ns.path_of(device)));
            }
        }
        let children: Vec<usize> = self.ns.children(device).collect();
        for child in children {
            if !matches!(self.ns.node(child).object, super::Object::Device) || self.ns.child(child, *b"_PRT").is_none() {
                continue;
            }
            if self.status(child).unwrap_or(0) & status::PRESENT == 0 {
                continue;
            }
            match self.bus_of_bridge(child, bus) {
                Ok(Some(secondary)) => self.routes_below(child, secondary, routes, depth + 1),
                Ok(None) => {}
                Err(error) => routes.problems.push(format!("{}: {error}", self.ns.path_of(child))),
            }
        }
    }

    /// A bridge's secondary bus, read from it (byte 0x19 of its header);
    /// None if no function answers at its address.
    fn bus_of_bridge(&mut self, bridge: usize, bus: u8) -> Result<Option<u8>> {
        let address = self.child_integer(bridge, *b"_ADR")?.unwrap_or(0);
        let space = super::Space::PciConfig { segment: 0, bus, device: (address >> 16) as u8 & 0x1F, function: address as u8 & 7 };
        let vendor = self.host.read(space, 0, 2).map_err(super::Error::new)?;
        if vendor == 0xFFFF {
            return Ok(None);
        }
        let secondary = self.host.read(space, 0x19, 1).map_err(super::Error::new)?;
        Ok((secondary != 0).then_some(secondary as u8))
    }

    fn read_prt(&mut self, device: usize, bus: u8, routes: &mut Routes) -> Result<()> {
        let table = self.evaluate_child(device, *b"_PRT")?.unwrap_or(Value::Uninitialized);
        let Value::Package(entries) = table else {
            return Err(super::Error::new("_PRT is not a package"));
        };
        let entries = entries.borrow().clone();
        for (i, entry) in entries.iter().enumerate().take(MAX_ENTRIES) {
            if self.spent() {
                return Err(super::Error::new("AML that ran too long (a loop that never ends?)"));
            }
            match self.route(entry, bus) {
                Ok(route) => routes.routes.push(route),
                Err(why) => routes.problems.push(format!("{}._PRT entry {i}: {why}", self.ns.path_of(device))),
            }
        }
        Ok(())
    }

    fn route(&mut self, entry: &Value, bus: u8) -> core::result::Result<Route, String> {
        let entry = match entry {
            Value::Reference(r) => self.deref(r).map_err(|e| format!("{e}"))?,
            other => other.clone(),
        };
        let Value::Package(fields) = entry else {
            return Err(String::from("not a package"));
        };
        let fields = fields.borrow().clone();
        if fields.len() < 4 {
            return Err(String::from("fewer than four elements"));
        }
        let address = self.integer(&fields[0]).map_err(|e| format!("its address: {e}"))?;
        let pin = self.integer(&fields[1]).map_err(|e| format!("its pin: {e}"))?;
        if pin > 3 {
            return Err(format!("pin {pin}: there are four"));
        }
        let index = self.integer(&fields[3]).map_err(|e| format!("its index: {e}"))?;
        let device = ((address >> 16) & 0x1F) as u8;
        let pin = pin as u8;
        let link = match &fields[2] {
            Value::Integer(0) => None,
            Value::Integer(_) => return Err(String::from("a source that is a number other than 0")),
            Value::Reference(Reference::Node(n)) => Some(*n),
            Value::Unresolved(path, scope) => {
                Some(self.ns.resolve(*scope, path).ok_or_else(|| format!("its link {path:?} names nothing"))?)
            }
            Value::String(text) => {
                let path = core::str::from_utf8(text).ok().and_then(super::Path::parse).ok_or("a link named by a string that is not a name")?;
                Some(self.ns.resolve(super::ROOT, &path).ok_or("its link names nothing")?)
            }
            _ => return Err(String::from("a source that is neither 0 nor a device")),
        };
        let Some(link) = link else {
            // Wired straight to a global interrupt: level, active low.
            let gsi = u32::try_from(index).map_err(|_| "a global interrupt number too big")?;
            return Ok(Route { bus, device, pin, gsi, edge: false, active_low: true, isa: false });
        };
        let link = self.unalias(link);
        let name = self.ns.path_of(link);
        let state = self.status(link).map_err(|e| format!("{name}._STA: {e}"))?;
        if state & status::ENABLED == 0 {
            return Err(format!("its link {name} is not set up (_STA {state:#x}); choosing one (_SRS) is not supported"));
        }
        let crs = self.evaluate_child(link, *b"_CRS").map_err(|e| format!("{name}._CRS: {e}"))?.ok_or(format!("{name} has no _CRS"))?;
        let bytes = match crs {
            Value::Buffer(b) => b.borrow().clone(),
            _ => return Err(format!("{name}._CRS is not a buffer")),
        };
        let interrupts = resource::interrupts(&bytes);
        let interrupt = interrupts.get(index as usize).or(interrupts.first()).ok_or(format!("{name}._CRS names no interrupt"))?;
        if interrupt.number == 0 {
            return Err(format!("{name} is set to no interrupt"));
        }
        Ok(Route { bus, device, pin, gsi: interrupt.number, edge: interrupt.edge, active_low: interrupt.active_low, isa: !interrupt.extended })
    }
}
