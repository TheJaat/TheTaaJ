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
//! "swizzle", `swizzle`). A bridge with a `_PRT` of its own - a PC's
//! PCI Express root port, often - says where its slots' pins go, and
//! the swizzle stops there (`route_path`, K14's bridges: the bridges
//! below a root, by `_ADR`, in `Bridge::below`).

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
/// has none), and the routes, or why there are none; and the bridges
/// below it that have routes of their own, or have such bridges below.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bridge {
    pub path: String,
    pub bus: u8,
    pub routes: Result<Vec<Route>, Error>,
    pub below: Vec<Below>,
}

/// A device below a root bridge, as the namespace has it - a PCI-PCI
/// bridge, by its `_ADR` (device << 16 | function) on the bus above -
/// with the routes of its own `_PRT` (None: it has none, or it failed:
/// then the swizzle goes on through it, as Linux does), and the devices
/// below it. Kept only where a `_PRT` is, at it or below.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Below {
    pub path: String,
    pub adr: u32,
    pub routes: Option<Vec<Route>>,
    pub below: Vec<Below>,
}

/// Most levels of bridges below a root looked into: as deep as the
/// kernel follows a pin (its BRIDGES_MAX); deeper names are left out.
pub const BELOW_MAX: usize = 8;

/// Every PCI root bridge's routes (HID or CID PNP0A03, or PNP0A08 for
/// PCI Express), after telling the firmware the APIC is used if it has
/// `\_PIC` (where it fails, the firmware is left as it was and its
/// answer taken).
pub fn routes(aml: &mut Interpreter, host: &mut dyn Host) -> Vec<Bridge> {
    if aml.get("\\_PIC").is_some() {
        let _ = aml.evaluate("\\_PIC", &[Object::Integer(1)], host);
    }
    let devices = aml.devices(host);
    // Every present device with an _ADR, for the bridges below the roots.
    let addressed: Vec<(String, u32)> =
        devices.iter().filter_map(|d| Some((d.path.clone(), u32::try_from(d.adr?).ok()?))).collect();
    let roots: Vec<String> = devices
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
            let below = below(aml, host, &addressed, &path, 1);
            Bridge { path, bus, routes, below }
        })
        .collect()
}

/// The devices just below `parent` (one name more in their path) that
/// have a `_PRT`, or such devices below them.
fn below(aml: &mut Interpreter, host: &mut dyn Host, addressed: &[(String, u32)], parent: &str, depth: usize) -> Vec<Below> {
    if depth > BELOW_MAX {
        return Vec::new();
    }
    let children: Vec<(String, u32)> = addressed
        .iter()
        .filter(|(path, _)| path.strip_prefix(parent).and_then(|rest| rest.strip_prefix('.')).is_some_and(|seg| !seg.contains('.')))
        .cloned()
        .collect();
    let mut found = Vec::new();
    for (path, adr) in children {
        let routes = match aml.get(&alloc::format!("{path}._PRT")) {
            Some(_) => bridge_routes(aml, host, &path).ok(),
            None => None,
        };
        let deeper = below(aml, host, addressed, &path, depth + 1);
        if routes.is_some() || !deeper.is_empty() {
            found.push(Below { path, adr, routes, below: deeper });
        }
    }
    found
}

/// Where a function's pin arrives, the bridges above it known (K14's
/// bridges): root bus `bus`; `bridges`, each bridge's (device,
/// function) from the root down - the first on the root bus, each next
/// on the bus behind the one before; the function in slot `device` on
/// the bus behind the last, its pin `pin` (0-3).
///
/// From the function up, as Linux's acpi_pci_irq_lookup: the routes of
/// the bus it is on - a bridge's own `_PRT` - if they have its slot and
/// pin; else the pin swizzled through that bridge, and the same asked of
/// the bus above; at the root bus, the root bridge's `_PRT`. A bridge the
/// namespace does not name, or names without a `_PRT`, is swizzled
/// through. With no bridge `_PRT` on the way this is exactly the root's
/// `_PRT` after the whole swizzle, as before.
///
/// Also the path of the bridge whose `_PRT` said, None for the root's:
/// power says which table decided.
pub fn route_path<'a>(bridges: &'a [Bridge], bus: u8, path: &[(u8, u8)], device: u8, pin: u8) -> Option<(Route, Option<&'a str>)> {
    let root = bridges.iter().find(|b| b.bus == bus)?;
    // The namespace's node for each bridge of the path, as far as it
    // names them.
    let mut nodes: Vec<&Below> = Vec::new();
    let mut level = &root.below;
    for &(d, f) in path {
        let adr = u32::from(d) << 16 | u32::from(f);
        match level.iter().find(|n| n.adr == adr) {
            Some(node) => {
                nodes.push(node);
                level = &node.below;
            }
            None => break,
        }
    }
    let (mut device, mut pin) = (device, pin);
    for k in (0..path.len()).rev() {
        // (device, pin) is on the bus behind bridge k.
        if let Some(node) = nodes.get(k) {
            if let Some(route) = node.routes.as_deref().and_then(|routes| find(routes, device, pin)) {
                return Some((route.clone(), Some(node.path.as_str())));
            }
        }
        pin = swizzle(device, pin);
        device = path[k].0;
    }
    find(root.routes.as_ref().ok()?, device, pin).map(|route| (route.clone(), None))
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
