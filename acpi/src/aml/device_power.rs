//! Device power states (K83): putting a device to sleep (D3) and waking
//! it (D0) as its firmware says.
//!
//! A device may have methods for each state (`_PS0`, `_PS3`), and may
//! need power resources - a rail, a clock, shared with other devices -
//! for each (`_PR0`, `_PR3`: packages naming `PowerResource` objects,
//! each with `_ON`, `_OFF` and `_STA`). A resource is on while any
//! device in a state that needs it is; so it is counted, and turned off
//! only when the last device that needed it has gone to a state that
//! does not. As ACPI's chapter 7 says (and Linux does):
//!
//! - to D0: each resource of `_PR0` taken (turned on if it was off),
//!   then `_PS0`; then `_PR3`'s let go;
//! - to D3: `_PS3`, then each resource of `_PR3` taken, then `_PR0`'s
//!   let go (turned off if nothing else needs them).
//!
//! The counts start with every present device in D0, holding its
//! `_PR0`: firmware leaves them on, and a resource another device needs
//! must not be turned off because this one went to sleep. Only D0 and
//! D3 (hot) are handled: D1 and D2 are rare, and D3 cold (the device's
//! power cut) needs its driver to start it again from nothing.
//!
//! Nothing in the system asks for this yet: the mechanism, tested here,
//! for the drivers that will put an idle device to sleep.

use alloc::vec::Vec;

use super::value::{Object, Reference, Value};
use super::{status, Error, Host, Interpreter, Result};

/// The states handled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    D0,
    D3,
}

/// The power resources' counts, and each device's state as set here.
#[derive(Default)]
pub struct DevicePower {
    /// Resource node, devices holding it.
    users: Vec<(usize, u32)>,
    /// Device node, its state.
    states: Vec<(usize, State)>,
    counted: bool,
}

impl DevicePower {
    pub fn new() -> DevicePower {
        DevicePower::default()
    }

    /// A device's state, as set here (D0 for one never set: as the
    /// firmware left it).
    pub fn state(&self, device: usize) -> State {
        self.states.iter().find(|(d, _)| *d == device).map_or(State::D0, |&(_, s)| s)
    }

    /// How many devices hold resource `node`.
    pub fn users(&self, node: usize) -> u32 {
        self.users.iter().find(|(r, _)| *r == node).map_or(0, |&(_, n)| n)
    }

    /// Puts `device` in `state`. One step budget for all of it.
    pub fn set<H: Host>(&mut self, aml: &mut Interpreter<H>, device: usize, state: State) -> Result<()> {
        aml.operation(|aml| self.set_inner(aml, device, state))
    }

    fn set_inner<H: Host>(&mut self, aml: &mut Interpreter<H>, device: usize, state: State) -> Result<()> {
        if !self.counted {
            self.count(aml)?;
        }
        if self.state(device) == state {
            return Ok(());
        }
        let d0 = resources(aml, device, *b"_PR0")?;
        let d3 = resources(aml, device, *b"_PR3")?;
        match state {
            State::D0 => {
                for &r in &d0 {
                    self.take(aml, r)?;
                }
                run(aml, device, *b"_PS0")?;
                for &r in &d3 {
                    self.let_go(aml, r)?;
                }
            }
            State::D3 => {
                run(aml, device, *b"_PS3")?;
                for &r in &d3 {
                    self.take(aml, r)?;
                }
                for &r in &d0 {
                    self.let_go(aml, r)?;
                }
            }
        }
        match self.states.iter_mut().find(|(d, _)| *d == device) {
            Some(entry) => entry.1 = state,
            None => self.states.push((device, state)),
        }
        Ok(())
    }

    /// The starting counts: every present device's `_PR0`, held. A
    /// device whose `_PR0` cannot be read holds nothing (its own change
    /// will fail on it; the others' must not).
    fn count<H: Host>(&mut self, aml: &mut Interpreter<H>) -> Result<()> {
        for device in aml.devices() {
            if aml.status(device).is_ok_and(|s| s & status::PRESENT != 0) {
                for r in resources(aml, device, *b"_PR0").unwrap_or_default() {
                    self.add(r, 1);
                }
            }
        }
        self.counted = true;
        Ok(())
    }

    fn add(&mut self, node: usize, n: i32) -> u32 {
        let at = match self.users.iter().position(|(r, _)| *r == node) {
            Some(at) => at,
            None => {
                self.users.push((node, 0));
                self.users.len() - 1
            }
        };
        let users = &mut self.users[at].1;
        *users = users.saturating_add_signed(n);
        *users
    }

    /// A device needs `r`: on, if it was not.
    fn take<H: Host>(&mut self, aml: &mut Interpreter<H>, r: usize) -> Result<()> {
        if self.add(r, 1) == 1 && !resource_on(aml, r)? {
            run(aml, r, *b"_ON_")?;
        }
        Ok(())
    }

    /// A device no longer needs `r`: off, if nothing else does.
    fn let_go<H: Host>(&mut self, aml: &mut Interpreter<H>, r: usize) -> Result<()> {
        if self.users(r) == 0 {
            return Ok(()); // never counted as held: not ours to turn off
        }
        if self.add(r, -1) == 0 && resource_on(aml, r)? {
            run(aml, r, *b"_OFF")?;
        }
        Ok(())
    }
}

/// The power resources a `_PRx` names (none if there is no `_PRx`).
fn resources<H: Host>(aml: &mut Interpreter<H>, device: usize, name: [u8; 4]) -> Result<Vec<usize>> {
    let Some(value) = aml.evaluate_child(device, name)? else { return Ok(Vec::new()) };
    let Value::Package(elements) = value else { return Err(Error::named("not a package", name)) };
    let scope = aml.ns.node(device).parent;
    let mut found = Vec::new();
    for element in elements.borrow().iter() {
        let node = match element {
            Value::Reference(Reference::Node(n)) => Some(*n),
            Value::Unresolved(path, at) => aml.ns.resolve(*at, path),
            Value::String(text) => core::str::from_utf8(text).ok().and_then(super::Path::parse).and_then(|p| aml.ns.resolve(scope, &p)),
            _ => None,
        };
        match node {
            Some(n) if matches!(aml.ns.node(n).object, Object::PowerResource) => {
                if !found.contains(&n) {
                    found.push(n);
                }
            }
            _ => return Err(Error::named("an element that is not a power resource", name)),
        }
    }
    Ok(found)
}

/// Runs `node`'s child method `name`, if it has one.
fn run<H: Host>(aml: &mut Interpreter<H>, node: usize, name: [u8; 4]) -> Result<()> {
    aml.evaluate_child(node, name).map(|_| ())
}

/// A resource's `_STA`: on?
fn resource_on<H: Host>(aml: &mut Interpreter<H>, r: usize) -> Result<bool> {
    match aml.evaluate_child(r, *b"_STA")? {
        Some(value) => Ok(aml.as_integer(&value)? & 1 != 0),
        None => Err(Error::named("a power resource without _STA", aml.ns.node(r).name)),
    }
}
