//! PCI interrupt routing from `_PRT` (K14): which interrupt each PCI
//! slot's pins raise, as the firmware describes it.
//!
//! A PCI function's wired interrupt is one of four pins, INTA#-INTD#
//! (config space 0x3D: 1-4). Where each pin of each slot goes is the
//! board's wiring, and only the firmware knows it: a root bridge's (or a
//! bridge's) `_PRT` method returns a package of entries, each
//!
//!   { Address, Pin, Source, Source Index }
//!
//! - Address: the slot - its device number in the high word, 0xFFFF in
//!   the low (any function);
//! - Pin: 0-3 for INTA#-INTD#;
//! - Source 0: the pin is wired to global system interrupt Source Index,
//!   level-triggered and active-low (PCI's own signalling);
//! - Source a name: a link device ("LNKA", "GSIA"), whose current
//!   resources (`_CRS`) give the interrupt, its trigger and polarity.
//!
//! Firmware on the PC answers for the 8259 PICs unless told the APIC is
//! used: `\_PIC(1)` first (`routes` does it).
//!
//! Only the firmware's answer is worked out here; the kernel applies it.
//! A function behind a PCI-PCI bridge with no `_PRT` of its own reaches
//! the root through the bridge's own pins, rotated by its slot (the
//! "swizzle", `swizzle`) - the kernel does that, knowing the bridges.

use alloc::string::String;
use alloc::vec::Vec;

use crate::eval::{Host, Interpreter, Object};
use crate::resource::{self, Resource};
use crate::Error;

/// Where one slot's pin goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    /// The device (slot) number on the bus the `_PRT` is for.
    pub device: u8,
    /// 0-3: INTA#-INTD#.
    pub pin: u8,
    /// The global system interrupt.
    pub gsi: u32,
    /// Level-triggered (else edge).
    pub level: bool,
    pub active_low: bool,
}

/// One root bridge's routes: its path, its bus number (`_BBN`, 0 if it
/// has none), and the routes, or why there are none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bridge {
    pub path: String,
    pub bus: u8,
    pub routes: Result<Vec<Route>, Error>,
}

/// Every PCI root bridge's routes (HID or CID PNP0A03, or PNP0A08 for
/// PCI Express), after telling the firmware the APIC is used if it has
/// `\_PIC` (where it fails, the firmware is left as it was and its
/// answer taken).
pub fn routes(aml: &mut Interpreter, host: &mut dyn Host) -> Vec<Bridge> {
    if aml.get("\\_PIC").is_some() {
        let _ = aml.evaluate("\\_PIC", &[Object::Integer(1)], host);
    }
    let roots: Vec<String> = aml
        .devices(host)
        .into_iter()
        .filter(|d| is_root(d.hid.as_deref()) || d.cids.iter().any(|c| is_root(Some(c))))
        .map(|d| d.path)
        .collect();
    roots
        .into_iter()
        .map(|path| {
            let bus = match aml.evaluate(&alloc::format!("{path}._BBN"), &[], host) {
                Ok(Object::Integer(n)) => n as u8,
                _ => 0,
            };
            let routes = bridge_routes(aml, host, &path);
            Bridge { path, bus, routes }
        })
        .collect()
}

fn is_root(id: Option<&str>) -> bool {
    matches!(id, Some("PNP0A03") | Some("PNP0A08"))
}

/// The routes `<path>._PRT` gives.
pub fn bridge_routes(aml: &mut Interpreter, host: &mut dyn Host, path: &str) -> Result<Vec<Route>, Error> {
    let table = match aml.evaluate(&alloc::format!("{path}._PRT"), &[], host)? {
        Object::Package(entries) => entries,
        _ => return Err(Error::Type("_PRT is not a package")),
    };
    let mut routes = Vec::with_capacity(table.len());
    for entry in table {
        let Object::Package(fields) = entry else { return Err(Error::Type("a _PRT entry is not a package")) };
        let (Some(Object::Integer(address)), Some(Object::Integer(pin))) = (fields.first(), fields.get(1)) else {
            return Err(Error::Type("a _PRT entry without its address and pin"));
        };
        if *pin > 3 {
            return Err(Error::Type("a _PRT pin past INTD#"));
        }
        let device = (address >> 16) as u8;
        let index = match fields.get(3) {
            Some(Object::Integer(n)) => *n as u32,
            _ => 0,
        };
        let route = match fields.get(2) {
            // Wired to a global system interrupt: PCI's level, low.
            Some(Object::Integer(0)) | None => Route { device, pin: *pin as u8, gsi: index, level: true, active_low: true },
            Some(Object::Name(link)) | Some(Object::String(link)) => {
                let link = resolve(aml, path, link);
                let (gsi, level, active_low) = link_interrupt(aml, host, &link, index)?;
                Route { device, pin: *pin as u8, gsi, level, active_low }
            }
            Some(_) => return Err(Error::Type("a _PRT source that is neither 0 nor a name")),
        };
        routes.push(route);
    }
    Ok(routes)
}

/// A link device's name as the package had it, made a path: already one
/// if the interpreter resolved it, else looked for from the bridge up.
fn resolve(aml: &Interpreter, bridge: &str, link: &str) -> String {
    if link.starts_with('\\') {
        return link.into();
    }
    let mut scope: Option<String> = Some(bridge.into());
    while let Some(here) = scope {
        let candidate = crate::name::join(&here, link);
        if aml.get(&candidate).is_some() {
            return candidate;
        }
        scope = crate::name::parent(&here);
    }
    link.into()
}

/// The interrupt a link device is set to now: its `_CRS`'s interrupt
/// descriptor, line `index` of it (0 nearly always).
fn link_interrupt(aml: &mut Interpreter, host: &mut dyn Host, link: &str, index: u32) -> Result<(u32, bool, bool), Error> {
    let crs = aml.evaluate(&alloc::format!("{link}._CRS"), &[], host)?;
    let Object::Buffer(bytes) = crs else { return Err(Error::Type("a link's _CRS is not a buffer")) };
    for r in resource::parse(&bytes)? {
        if let Resource::Irq { lines, level, active_low, .. } = r {
            let gsi = lines.get(index as usize).or(lines.first()).copied().ok_or(Error::Type("a link's interrupt descriptor has no line"))?;
            return Ok((gsi, level, active_low));
        }
    }
    Err(Error::Type("a link's _CRS has no interrupt"))
}

/// The pin a function's pin `pin` (0-3) arrives on at the bridge above,
/// for a function in slot `device` behind a PCI-PCI bridge that has no
/// `_PRT` of its own: the PCI-to-PCI bridge specification's rotation.
pub fn swizzle(device: u8, pin: u8) -> u8 {
    (pin + device) % 4
}

/// The route for slot `device`'s pin `pin` among `routes`.
pub fn find(routes: &[Route], device: u8, pin: u8) -> Option<&Route> {
    routes.iter().find(|r| r.device == device && r.pin == pin)
}
