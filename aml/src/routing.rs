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
//!
//! **A link the firmware left unset** (K13, prt-1): its `_STA` says not
//! enabled, or its `_CRS` names no line - or line 0, which is how
//! QEMU's PIIX links (and many boards') say "disabled" (`IQCR`: the
//! interrupt descriptor with 0 in it). Taken as it was, that routed the
//! slot's pins to global interrupt 0, the timer's. Such a link is set
//! here as Linux's `drivers/acpi/pci_link.c` sets it: a line chosen from
//! its `_PRS` by penalty (`Links::choose`), and asked for by `_SRS` with
//! a template in the `_PRS` descriptor's own form
//! (`resource::interrupt_template`). Once per link, however many `_PRT`
//! entries name it: the links are remembered across every bridge of one
//! `routes` (`Links`).

use alloc::collections::BTreeMap;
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
    let mut links = Links::from_devices(&devices);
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
            let routes = routes_of(aml, host, &path, &mut links);
            let below = below(aml, host, &addressed, &path, 1, &mut links);
            Bridge { path, bus, routes, below }
        })
        .collect()
}

/// The devices just below `parent` (one name more in their path) that
/// have a `_PRT`, or such devices below them.
fn below(aml: &mut Interpreter, host: &mut dyn Host, addressed: &[(String, u32)], parent: &str, depth: usize, links: &mut Links) -> Vec<Below> {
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
            Some(_) => routes_of(aml, host, &path, links).ok(),
            None => None,
        };
        let deeper = below(aml, host, addressed, &path, depth + 1, links);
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

/// The routes `<path>._PRT` gives (an unset link it names set as
/// `routes` sets one, the other links' lines not known).
pub fn bridge_routes(aml: &mut Interpreter, host: &mut dyn Host, path: &str) -> Result<Vec<Route>, Error> {
    routes_of(aml, host, path, &mut Links::default())
}

fn routes_of(aml: &mut Interpreter, host: &mut dyn Host, path: &str, links: &mut Links) -> Result<Vec<Route>, Error> {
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
                let (gsi, level, active_low) = links.interrupt(aml, host, &link, index)?;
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

/// What a link's `_CRS` says it is set to: its interrupt descriptor's
/// line `index` (0 nearly always) - None if it names none, or line 0
/// (unset: see the module's notes).
fn link_current(aml: &mut Interpreter, host: &mut dyn Host, link: &str, index: u32) -> Result<Option<(u32, bool, bool)>, Error> {
    let crs = aml.evaluate(&alloc::format!("{link}._CRS"), &[], host)?;
    let Object::Buffer(bytes) = crs else { return Err(Error::Type("a link's _CRS is not a buffer")) };
    for r in resource::parse(&bytes)? {
        if let Resource::Irq { lines, level, active_low, .. } = r {
            return Ok(lines.get(index as usize).or(lines.first()).copied().filter(|&line| line != 0).map(|line| (line, level, active_low)));
        }
    }
    Ok(None)
}

/// A link's `_STA` says it is enabled (bit 1) - or it has none.
fn link_enabled(aml: &mut Interpreter, host: &mut dyn Host, link: &str) -> bool {
    match aml.evaluate(&alloc::format!("{link}._STA"), &[], host) {
        Ok(Object::Integer(status)) => status & 2 != 0,
        _ => true,
    }
}

/// Penalties for choosing a line (Linux's `acpi_irq_penalty`, in its
/// order of size): lines the PC's own devices have whether or not a
/// table says so - the timer, the keyboard, the cascade, the RTC, the
/// FPU's - then those that are usually taken - the serial ports, the
/// floppy, the mouse, the IDE channels (TheTaaJ's own serial console
/// is COM1's 4) - then each link already on a line.
const PENALTY_ALWAYS: u64 = 1 << 20;
const PENALTY_USUALLY: u64 = 1 << 12;
const PENALTY_PER_LINK: u64 = 1 << 4;

fn isa_penalty(line: u32) -> u64 {
    match line {
        0 | 1 | 2 | 8 | 13 => PENALTY_ALWAYS,
        3 | 4 | 6 | 12 | 14 | 15 => PENALTY_USUALLY,
        _ => 0,
    }
}

/// The PCI interrupt links of one `routes`: how many are on each line,
/// and each link's answer once worked out.
#[derive(Default)]
struct Links {
    on_line: BTreeMap<u32, u64>,
    known: BTreeMap<String, Result<(u32, bool, bool), Error>>,
}

impl Links {
    /// Every link device (`_HID` PNP0C0F) enabled and on a line counts
    /// on it, before any is set - so the first set does not take the
    /// line a later `_PRT` entry's link is already on.
    fn from_devices(devices: &[crate::eval::Device]) -> Links {
        let mut links = Links::default();
        for device in devices.iter().filter(|d| d.hid.as_deref() == Some("PNP0C0F") && d.status & 2 != 0) {
            let line = device.resources.iter().find_map(|r| match r {
                Resource::Irq { lines, .. } => lines.first().copied().filter(|&line| line != 0),
                _ => None,
            });
            if let Some(line) = line {
                *links.on_line.entry(line).or_default() += 1;
            }
        }
        links
    }

    /// The line of `lines` with the smallest penalty; of equals, the last
    /// listed (Linux walks the list from its end, taking only a smaller
    /// one: firmware lists lines low to high, and the high ones are
    /// further from the ISA devices').
    fn choose(&self, lines: &[u32]) -> Option<u32> {
        let penalty = |line: u32| isa_penalty(line) + PENALTY_PER_LINK * self.on_line.get(&line).copied().unwrap_or(0);
        lines.iter().rev().copied().filter(|&line| line != 0).fold(None, |best: Option<u32>, line| match best {
            Some(b) if penalty(b) <= penalty(line) => Some(b),
            _ => Some(line),
        })
    }

    /// The interrupt link `link` gives - set now if the firmware left it
    /// unset.
    fn interrupt(&mut self, aml: &mut Interpreter, host: &mut dyn Host, link: &str, index: u32) -> Result<(u32, bool, bool), Error> {
        if let Some(known) = self.known.get(link) {
            return known.clone();
        }
        let answer = self.work_out(aml, host, link, index);
        self.known.insert(link.into(), answer.clone());
        answer
    }

    fn work_out(&mut self, aml: &mut Interpreter, host: &mut dyn Host, link: &str, index: u32) -> Result<(u32, bool, bool), Error> {
        // A _CRS that cannot be read (a region the host does not serve)
        // is the answer: an _SRS through the same registers would fail
        // the same way.
        let current = link_current(aml, host, link, index)?;
        if let Some(set) = current.filter(|_| link_enabled(aml, host, link)) {
            return Ok(set);
        }
        let possible = match aml.evaluate(&alloc::format!("{link}._PRS"), &[], host) {
            Ok(Object::Buffer(bytes)) => bytes,
            Ok(_) => return Err(Error::Type("a link's _PRS is not a buffer")),
            Err(Error::NotFound(_)) => return Err(Error::Type("a link left unset, with no _PRS to set it from")),
            Err(e) => return Err(e),
        };
        // The lines of its first interrupt descriptor, and how they are
        // signalled: what the line is asked for in, and what it will be.
        let (lines, level, active_low) = resource::parse(&possible)?
            .into_iter()
            .find_map(|r| match r {
                Resource::Irq { lines, level, active_low, .. } => Some((lines, level, active_low)),
                _ => None,
            })
            .ok_or(Error::Type("a link's _PRS offers no interrupt"))?;
        let line = self.choose(&lines).ok_or(Error::Type("a link's _PRS offers no interrupt"))?;
        let template = resource::interrupt_template(&possible, line)?.ok_or(Error::Type("a link's _PRS offers no interrupt"))?;
        aml.evaluate(&alloc::format!("{link}._SRS"), &[Object::Buffer(template)], host)?;
        // Then taken as set, as Linux does: it reads _CRS back only to
        // say so if the firmware answers otherwise - boards whose _CRS
        // reads a register _SRS did not write, or reads it as 0 again,
        // still route the line asked for.
        *self.on_line.entry(line).or_default() += 1;
        Ok((line, level, active_low))
    }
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
