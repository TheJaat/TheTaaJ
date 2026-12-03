//! What the AML says about events and the devices they concern (K17,
//! K159): the GPE methods, the embedded controller, the regions'
//! `_REG`, and the lid, the battery, the AC adapter and the buttons -
//! the devices ACPI itself defines, known by their ids.

use alloc::string::String;
use alloc::vec::Vec;

use super::value::{space, Object, Value};
use super::{resource, status, Error, Host, Interpreter, Result, ROOT};
use crate::ec::Ec;
use crate::gpe::{self, Trigger};

/// The devices ACPI defines, by `_HID`/`_CID`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// PNP0C0C: a power button the AML tells of (`Notify (PWRB, 0x80)`),
    /// on machines without the fixed one.
    PowerButton,
    /// PNP0C0E.
    SleepButton,
    /// PNP0C0D: `_LID` says open (non-zero) or shut.
    Lid,
    /// PNP0C0A: `_BST`, `_BIF`/`_BIX`.
    Battery,
    /// ACPI0003: `_PSR` says whether it is plugged in.
    AcAdapter,
    /// PNP0C09.
    EmbeddedController,
}

const KINDS: [(&str, Kind); 6] = [
    ("PNP0C0C", Kind::PowerButton),
    ("PNP0C0E", Kind::SleepButton),
    ("PNP0C0D", Kind::Lid),
    ("PNP0C0A", Kind::Battery),
    ("ACPI0003", Kind::AcAdapter),
    ("PNP0C09", Kind::EmbeddedController),
];

/// What `Notify` values mean for these devices.
pub mod notify {
    /// A button pressed; a lid's or a battery's status changed; the AC
    /// adapter plugged in or out.
    pub const STATUS: u64 = 0x80;
    /// A battery's information changed (a different one put in).
    pub const INFORMATION: u64 = 0x81;
}

/// A battery's state, from `_STA`, `_BIF` or `_BIX`, and `_BST`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Battery {
    /// `_STA` bit 4: a battery is in the slot.
    pub present: bool,
    pub charging: bool,
    pub discharging: bool,
    pub critical: bool,
    /// Capacities in mWh, or mAh if `amps`; None: unknown (0xFFFFFFFF).
    pub remaining: Option<u32>,
    pub full: Option<u32>,
    pub amps: bool,
}

impl Battery {
    /// How full, in percent, if both capacities are known.
    pub fn percent(&self) -> Option<u32> {
        let (remaining, full) = (self.remaining?, self.full?);
        (full != 0).then(|| (u64::from(remaining.min(full)) * 100 / u64::from(full)) as u32)
    }
}

/// The spaces whose `_REG` is run at start: the ones always there.
pub const ALWAYS_THERE: [u8; 3] = [space::MEMORY, space::IO, space::PCI_CONFIG];

/// `_STA` bit 4, for batteries.
const BATTERY_PRESENT: u64 = 1 << 4;
const UNKNOWN: u64 = 0xFFFF_FFFF;

impl<H: Host> Interpreter<H> {
    /// The GPE methods: `\_GPE`'s `_Lxx` and `_Exx`.
    pub fn gpe_methods(&self) -> Vec<(u16, Trigger)> {
        let Some(scope) = self.ns.child(ROOT, *b"_GPE") else { return Vec::new() };
        self.ns
            .children(scope)
            .filter(|&n| matches!(self.ns.node(n).object, Object::Method(_)))
            .filter_map(|n| gpe::method(self.ns.node(n).name))
            .collect()
    }

    /// Runs event `gpe`'s method (one operation: one step budget).
    pub fn run_gpe(&mut self, gpe: u16, trigger: Trigger) -> Result<()> {
        let hex = |d: u16| b"0123456789ABCDEF"[usize::from(d & 0xF)];
        let name = [b'_', if trigger == Trigger::Level { b'L' } else { b'E' }, hex(gpe >> 4), hex(gpe)];
        let scope = self.ns.child(ROOT, *b"_GPE").ok_or(Error::new("no \\_GPE scope"))?;
        let method = self.ns.child(scope, name).ok_or(Error::named("no such GPE method", name))?;
        self.operation(|aml| aml.evaluate_node(method, Vec::new())).map(|_| ())
    }

    /// Runs the embedded controller's `_Qxx` for event `n`: Ok(false) if
    /// it has none.
    pub fn run_query(&mut self, ec: usize, n: u8) -> Result<bool> {
        let hex = |d: u8| b"0123456789ABCDEF"[usize::from(d & 0xF)];
        let name = [b'_', b'Q', hex(n >> 4), hex(n)];
        match self.ns.child(ec, name) {
            Some(method) => self.operation(|aml| aml.evaluate_node(method, Vec::new())).map(|_| true),
            None => Ok(false),
        }
    }

    /// What kind of ACPI-defined device `device` is, if any.
    pub fn kind(&mut self, device: usize) -> Option<Kind> {
        KINDS.iter().find(|(id, _)| self.has_id(device, id)).map(|&(_, kind)| kind)
    }

    /// The devices of `kind` whose `_STA` says present, top down.
    pub fn devices_of(&mut self, kind: Kind) -> Vec<usize> {
        let id = KINDS.iter().find(|(_, k)| *k == kind).map(|(id, _)| *id).expect("every kind has an id");
        let mut found = Vec::new();
        for device in self.devices() {
            if self.has_id(device, id) && self.status(device).is_ok_and(|s| s & status::PRESENT != 0) {
                found.push(device);
            }
        }
        found
    }

    /// The embedded controller, if the machine has one: its node, its
    /// ports (the first two port ranges of `_CRS`) and its GPE (`_GPE`,
    /// a number; a package - a GPE block device's - is not handled).
    pub fn embedded_controller(&mut self) -> Result<Option<(usize, Ec, Option<u16>)>> {
        let Some(&node) = self.devices_of(Kind::EmbeddedController).first() else { return Ok(None) };
        let template = match self.evaluate_child(node, *b"_CRS")? {
            Some(Value::Buffer(b)) => b.borrow().clone(),
            _ => return Err(Error::new("an embedded controller without a _CRS buffer")),
        };
        let ports = resource::ports(&template);
        let (Some(data), Some(command)) = (ports.first(), ports.get(1)) else {
            return Err(Error::new("an embedded controller's _CRS without its two ports"));
        };
        let gpe = match self.evaluate_child(node, *b"_GPE")? {
            Some(Value::Integer(n)) if n < 0x1_0000 => Some(n as u16),
            _ => None,
        };
        Ok(Some((node, Ec { data: data.base, command: command.base }, gpe)))
    }

    /// `_REG (space, 1)` for each scope that declares a region of
    /// `space`: "you may use it now", which firmware waits for before it
    /// touches the embedded controller, and some before PCI. Once per
    /// scope. What failed, by path.
    pub fn connect_regions(&mut self, space: u8) -> Vec<(String, Error)> {
        let mut scopes: Vec<usize> = Vec::new();
        for n in 0..self.ns.count() {
            let node = self.ns.node(n);
            if node.live && matches!(&node.object, Object::Region(r) if r.space == space) && !scopes.contains(&node.parent) {
                scopes.push(node.parent);
            }
        }
        let mut failed = Vec::new();
        self.operation(|aml| {
            for scope in scopes {
                if let Some(reg) = aml.ns.child(scope, *b"_REG") {
                    let args = alloc::vec![Value::Integer(u64::from(space)), Value::Integer(1)];
                    if let Err(error) = aml.evaluate_node(reg, args) {
                        failed.push((aml.ns.path_of(reg), error));
                    }
                }
            }
        });
        failed
    }

    /// A lid: open?
    pub fn lid_open(&mut self, lid: usize) -> Result<bool> {
        let value = self.operation(|aml| aml.evaluate_child(lid, *b"_LID"))?.ok_or(Error::new("a lid without _LID"))?;
        Ok(self.integer(&value)? != 0)
    }

    /// An AC adapter: plugged in?
    pub fn ac_online(&mut self, adapter: usize) -> Result<bool> {
        let value = self.operation(|aml| aml.evaluate_child(adapter, *b"_PSR"))?.ok_or(Error::new("an AC adapter without _PSR"))?;
        Ok(self.integer(&value)? != 0)
    }

    /// A battery's state (not present: the rest left unknown).
    pub fn battery(&mut self, battery: usize) -> Result<Battery> {
        self.operation(|aml| aml.battery_inner(battery))
    }

    fn battery_inner(&mut self, battery: usize) -> Result<Battery> {
        let mut found = Battery { present: self.status(battery)? & BATTERY_PRESENT != 0, ..Battery::default() };
        if !found.present {
            return Ok(found);
        }
        // _BIX (ACPI 4 and later): a revision first, so each field one
        // further on than in _BIF.
        let (info, skip) = match self.evaluate_child(battery, *b"_BIX")? {
            Some(info) => (info, 1),
            None => (self.evaluate_child(battery, *b"_BIF")?.ok_or(Error::new("a battery without _BIF or _BIX"))?, 0),
        };
        let info = self.numbers(&info, 4 + skip)?;
        found.amps = info[skip] == 1;
        found.full = known(info[skip + 2]).or(known(info[skip + 1]));
        let state = self.evaluate_child(battery, *b"_BST")?.ok_or(Error::new("a battery without _BST"))?;
        let state = self.numbers(&state, 4)?;
        found.discharging = state[0] & 1 != 0;
        found.charging = state[0] & 2 != 0;
        found.critical = state[0] & 4 != 0;
        found.remaining = known(state[2]);
        Ok(found)
    }

    /// The first `n` elements of a package, as numbers.
    fn numbers(&mut self, value: &Value, n: usize) -> Result<Vec<u64>> {
        let Value::Package(elements) = value else { return Err(Error::new("a battery method that did not return a package")) };
        let elements = elements.borrow().clone();
        if elements.len() < n {
            return Err(Error::new("a battery package too short"));
        }
        elements[..n].iter().map(|e| self.integer(e)).collect()
    }
}

/// A capacity: None if the firmware says it does not know.
fn known(n: u64) -> Option<u32> {
    (n != UNKNOWN && n <= u64::from(u32::MAX)).then_some(n as u32)
}
