//! power - switches the machine off, and resets it, when init asks.
//!
//! The kernel finds how this machine is switched off and hands exactly
//! that to init (kernel64/src/power.rs); init gives it to this program,
//! and keeps the only channel that reaches it. So nothing but init can
//! switch the machine off - and init does only after it has stopped the
//! other services, so that the disk is left whole.
//!
//! On a PC: ACPI. The DSDT, read-only, from which `\_S5` (the sleep
//! type that means "off") is read at start - so that a DSDT this program
//! cannot read is reported at boot, not when someone wants to switch
//! off - and the I/O ports the FADT names. What to write to them is in
//! the `acpi` crate, tested on the host against a simulated chipset.
//!
//! On AArch64: a power handle, and the POWER system call - the kernel
//! makes PSCI's SYSTEM_OFF or SYSTEM_RESET call, which only it can.
//!
//! The power button (K15), on a PC whose FADT names the PM1 event
//! registers: the kernel also hands on those ports and the SCI, ACPI's
//! interrupt. This program switches the chipset into ACPI mode at
//! start (else the firmware takes the button), lets the button raise
//! the SCI, and waits for it beside its requests. A press is told to
//! init (abi::power::BUTTON), which switches off as for `poweroff`:
//! the services stopped in order, the disk told, then OFF back here.
//!
//! The firmware's AML (K13, K14), on a PC: after the description init
//! sends the kernel's power handle for it (protocols::power::Firmware).
//! Through it this program reads the DSDT and SSDTs and loads them into
//! the `acpi` crate's interpreter, runs what an operating system runs
//! at start (`\_PIC (1)`, the devices' `_INI`), reads `\_S5` - the
//! byte pattern is kept for when that fails - and the PCI interrupt
//! routes (`_PRT`), which it gives the kernel for cards without MSI; and
//! runs `\_PTS (5)` before switching off. Every access the AML makes
//! is the kernel's to allow or refuse (kernel64/src/firmware.rs). A
//! machine whose AML this program cannot run is switched off as before.
//!
//! Startup handles, from init:
//!   1  the request channel: one byte, abi::power::OFF or RESET. An
//!      answer comes back only if it did not work: why, as text.
//!   2  the description channel: init sends the PowerInfo (abi) with
//!      its handles, a fresh copy for each start of this program; then,
//!      on a PC, the Firmware message with the AML's handle

#![no_std]
#![no_main]

extern crate alloc;

use acpi::aml::events::{self, Kind};
use acpi::aml::{Interpreter, Space};
use acpi::ec::Ec;
use acpi::gpe::{Gpes, Trigger, Work};
use alloc::vec::Vec;
use abi::{power, PciRoute, PowerInfo};
use taaj::{println, Handle};

taaj::program!(main);

/// What this machine is switched off with.
enum Way {
    /// ACPI: the ports, and the sleep type for S5 - or why there is
    /// none (resetting still works); the power button's event registers
    /// and the SCI's line, if it has one (K15); and the firmware's AML,
    /// loaded, if it could be (K13). Only x86's switch-off runs the
    /// AML (`\_PTS`); an AArch64 machine switches off through PSCI, so
    /// there the field is kept but never read.
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
    Acpi(acpi::Controls, Result<(u8, u8), &'static str>, Option<(acpi::Events, Handle)>, Option<Aml>),
    Psci(Handle),
}

/// The firmware's AML, run here: the interpreter, reaching the machine
/// through the kernel.
type Aml = Interpreter<Firmware>;

/// The machine as the AML reaches it: each access asked of the kernel
/// (abi::power::ACCESS), which allows only the firmware's own.
struct Firmware {
    handle: Handle,
    /// `Debug` stores said so far: a firmware that logs in a loop is not
    /// let flood the log.
    said: u32,
    /// The embedded controller, once found and connected (K17): its
    /// address space is carried through its two ports.
    ec: Option<Ec>,
}

impl Firmware {
    fn how(space: Space, width: u8, write: bool) -> Result<u64, &'static str> {
        Ok(match space {
            Space::Memory => power::access(power::space::MEMORY, width, write, 0),
            Space::Io => power::access(power::space::IO, width, write, 0),
            Space::PciConfig { segment: 0, bus, device, function } => {
                power::access(power::space::PCI_CONFIG, width, write, u16::from(bus) << 8 | u16::from(device & 0x1F) << 3 | u16::from(function & 7))
            }
            Space::PciConfig { .. } => return Err("a PCI segment other than 0: not supported"),
            Space::EmbeddedControl => return Err("the embedded controller: reached through its ports"),
            Space::Other(_) => return Err("an address space this system does not reach"),
        })
    }

    fn why(error: taaj::Error) -> &'static str {
        match error {
            taaj::Error::AccessDenied => "the kernel refused the access (not the firmware's to make)",
            taaj::Error::OutOfMemory => "more pages of firmware memory than the kernel maps",
            taaj::Error::InvalidArgument => "an access the kernel cannot make",
            _ => "the access failed",
        }
    }
}

impl Firmware {
    /// The embedded controller's space: a byte at a time, as its
    /// protocol goes (a wider field is its bytes, little-endian).
    fn ec_access(&mut self, address: u64, width: u8, write: Option<u64>) -> Result<u64, &'static str> {
        let ec = self.ec.ok_or("the embedded controller: not found, or not usable")?;
        if !matches!(width, 1 | 2 | 4 | 8) || address + u64::from(width) > 256 {
            return Err("past the embedded controller's 256 bytes");
        }
        let mut value = 0u64;
        for i in 0..u64::from(width) {
            let at = (address + i) as u8;
            match write {
                Some(v) => ec.write(self, at, (v >> (8 * i)) as u8)?,
                None => value |= u64::from(ec.read(self, at)?) << (8 * i),
            }
        }
        Ok(value)
    }
}

/// The GPE ports and the embedded controller's, a byte at a time,
/// through the kernel (abi::power::ACCESS), as the AML's own are.
impl acpi::gpe::Io for Firmware {
    fn read8(&mut self, port: u16) -> Result<u8, &'static str> {
        let how = power::access(power::space::IO, 1, false, 0);
        taaj::power_call(self.handle, power::ACCESS, how, u64::from(port), 0).map(|v| v as u8).map_err(Self::why)
    }

    fn write8(&mut self, port: u16, value: u8) -> Result<(), &'static str> {
        let how = power::access(power::space::IO, 1, true, 0);
        taaj::power_call(self.handle, power::ACCESS, how, u64::from(port), u64::from(value)).map(|_| ()).map_err(Self::why)
    }
}

impl acpi::ec::Wait for Firmware {
    fn pause(&mut self) {
        taaj::sleep(1);
    }
}

impl acpi::aml::Host for Firmware {
    fn read(&mut self, space: Space, address: u64, width: u8) -> Result<u64, &'static str> {
        if space == Space::EmbeddedControl {
            return self.ec_access(address, width, None);
        }
        let how = Self::how(space, width, false)?;
        taaj::power_call(self.handle, power::ACCESS, how, address, 0).map_err(Self::why)
    }

    fn write(&mut self, space: Space, address: u64, width: u8, value: u64) -> Result<(), &'static str> {
        if space == Space::EmbeddedControl {
            return self.ec_access(address, width, Some(value)).map(|_| ());
        }
        let how = Self::how(space, width, true)?;
        taaj::power_call(self.handle, power::ACCESS, how, address, value).map(|_| ()).map_err(Self::why)
    }

    fn sleep(&mut self, milliseconds: u64) {
        taaj::sleep(milliseconds.div_ceil(10));
    }

    fn timer(&mut self) -> u64 {
        // 100 ns units: a tick is 10 ms.
        taaj::ticks().saturating_mul(100_000)
    }

    fn debug(&mut self, text: &str) {
        if self.said < 20 {
            self.said += 1;
            println!("[power] the firmware's AML says: {text}");
        }
    }
}

/// The biggest table loaded (a real DSDT is under 1 MiB).
const TABLE_MAX: u64 = 4 << 20;

/// Waits (a second at most) for the Firmware message after the
/// description, and loads the tables it gives access to. None - and
/// why, said - if there is none, or nothing could be loaded.
fn load_aml(described: Handle) -> Option<Aml> {
    if !matches!(taaj::object_wait_until(&[described], taaj::ticks() + 100), Ok(Some(_))) {
        println!("[power] no handle for the firmware's AML: \\_S5 read by its pattern, no _PRT");
        return None;
    }
    let mut message = [0u8; 8];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let (n, count) = taaj::receive(described, &mut message, &mut handles).ok()?;
    let Some(firmware) = protocols::power::Firmware::decode(&message[..n]).filter(|_| count == 1) else {
        println!("[power] a message that is not the firmware's handle: no AML");
        return None;
    };
    let handle = handles[0];
    let mut aml = Interpreter::new(Firmware { handle, said: 0, ec: None });
    let mut loaded = 0;
    for index in 0..u64::from(firmware.tables) {
        let Some(bytes) = read_table(handle, index) else { continue };
        match aml.load(&bytes) {
            Ok(()) => loaded += 1,
            Err(error) => println!("[power] table {index} ({}) not loaded: {error}", bytes.get(..4).and_then(|s| core::str::from_utf8(s).ok()).unwrap_or("?")),
        }
    }
    if loaded == 0 {
        println!("[power] none of the firmware's {} table(s) could be loaded: no AML", firmware.tables);
        return None;
    }
    let skipped = aml.load_errors.len();
    match aml.load_errors.first() {
        Some(first) => println!("[power] AML: {loaded} table(s), {} names; {skipped} term(s) skipped, the first: {first}", aml.ns.count()),
        None => println!("[power] AML: {loaded} table(s), {} names", aml.ns.count()),
    }
    // What an operating system does at start: the regions' _REG for the
    // spaces always there, the embedded controller's when it is found
    // (K17); interrupts through the I/O APIC (so _PRT gives global
    // numbers); the devices' _INI.
    let mut failed: Vec<_> = events::ALWAYS_THERE.iter().flat_map(|&space| aml.connect_regions(space)).collect();
    connect_ec(&mut aml);
    failed.extend(aml.initialize(true));
    if let Some((path, error)) = failed.first() {
        println!("[power] AML: {} _INI/_STA failed, the first {path}: {error}", failed.len());
    }
    Some(aml)
}

/// The embedded controller (K17), if the machine has one: its ports
/// from `_CRS`, then `_REG (3, 1)` - the firmware's AML keeps off it
/// until told. One whose `_GLK` says it must be shared with the
/// firmware under ACPI's global lock is left to the firmware: this
/// system does not take that lock yet, and reaching the controller
/// without it could cut into the firmware's own transaction.
fn connect_ec(aml: &mut Aml) {
    let (node, ec, gpe) = match aml.embedded_controller() {
        Ok(Some(found)) => found,
        Ok(None) => return,
        Err(error) => {
            println!("[power] the embedded controller: {error} - not used");
            return;
        }
    };
    let path = aml.ns.path_of(node);
    let locked = match aml.evaluate_child(node, *b"_GLK") {
        Ok(Some(value)) => aml.as_integer(&value).map_or(true, |n| n != 0),
        Ok(None) => false,
        Err(_) => true,
    };
    if locked {
        println!("[power] the embedded controller ({path}) needs the global lock: left to the firmware (no battery or lid through it)");
        return;
    }
    aml.host.ec = Some(ec);
    for (at, error) in aml.connect_regions(acpi::aml::value::space::EMBEDDED_CONTROL) {
        println!("[power] {at}: {error}");
    }
    match gpe {
        Some(gpe) => println!("[power] the embedded controller ({path}): ports {:#x}/{:#x}, GPE {gpe:#x}", ec.data, ec.command),
        None => println!("[power] the embedded controller ({path}): ports {:#x}/{:#x}, no GPE (its events are not seen)", ec.data, ec.command),
    }
}

/// A table through abi::power::TABLE (`index`, or TABLE_FADT).
fn read_table(handle: Handle, index: u64) -> Option<Vec<u8>> {
    let size = taaj::power_call(handle, power::TABLE, index, 0, 0).ok().filter(|&size| size <= TABLE_MAX)?;
    let mut bytes: Vec<u8> = alloc::vec![0; size as usize];
    taaj::power_call(handle, power::TABLE, index, bytes.as_mut_ptr() as u64, size).ok()?;
    Some(bytes)
}

/// Messages about events said at most this many times: a firmware
/// whose method fails at every event, or that notifies something this
/// program does not act on many times a second, is not let flood the log.
const EVENT_SAYINGS: u32 = 40;

/// The machine's events (K17, K159): the GPEs and what their methods
/// tell of - the lid, the batteries, the AC adapter, a power button
/// the AML reports. Each is said in the log; a power button's press is
/// told to init as the fixed button's is.
struct Watch {
    gpes: Gpes,
    /// The embedded controller's node and GPE: its events are queried
    /// (QR_EC) and its `_Qxx` methods run.
    ec: Option<(usize, Ec, u16)>,
    lids: Vec<usize>,
    batteries: Vec<(usize, Option<events::Battery>)>,
    adapters: Vec<usize>,
    buttons: Vec<usize>,
    said: u32,
}

impl Watch {
    /// The GPE blocks from the FADT; every event disabled, then those
    /// with a method (and the embedded controller's) enabled; the
    /// devices found and their state said. None if there are no GPEs.
    /// The machine must be in ACPI mode already.
    fn start(aml: &mut Aml) -> Option<Watch> {
        let Some(fadt) = read_table(aml.host.handle, power::TABLE_FADT) else {
            println!("[power] GPEs: the FADT could not be read - none watched");
            return None;
        };
        let blocks = acpi::gpe::blocks(&fadt);
        if blocks.is_empty() {
            println!("[power] GPEs: the FADT names no GPE block - none watched");
            return None;
        }
        let ec = match (aml.host.ec, aml.embedded_controller()) {
            (Some(ec), Ok(Some((node, _, Some(gpe))))) => Some((node, ec, gpe)),
            _ => None,
        };
        let mut methods = aml.gpe_methods();
        if let Some((_, _, gpe)) = ec {
            // The controller's GPE is the controller's: queried, not a method.
            methods.retain(|&(n, _)| n != gpe);
            methods.push((gpe, Trigger::Edge));
        }
        let (gpes, outside) = Gpes::start(&mut aml.host, blocks.clone(), &methods);
        let ports: Vec<_> = blocks.iter().map(|b| alloc::format!("{:#x} ({} bytes)", b.port, b.length)).collect();
        println!(
            "[power] GPEs: {} event(s) enabled, of {} with a method{}; blocks at {}",
            gpes.enabled(),
            methods.len(),
            if outside > 0 { " (some in no block)" } else { "" },
            ports.join(", ")
        );
        let mut watch = Watch {
            gpes,
            ec,
            lids: aml.devices_of(Kind::Lid),
            batteries: aml.devices_of(Kind::Battery).into_iter().map(|b| (b, None)).collect(),
            adapters: aml.devices_of(Kind::AcAdapter),
            buttons: aml.devices_of(Kind::PowerButton),
            said: 0,
        };
        for lid in watch.lids.clone() {
            watch.lid(aml, lid);
        }
        for i in 0..watch.batteries.len() {
            watch.battery(aml, i);
        }
        for adapter in watch.adapters.clone() {
            watch.adapter(aml, adapter);
        }
        Some(watch)
    }

    fn say(&mut self, text: core::fmt::Arguments) {
        if self.said < EVENT_SAYINGS {
            self.said += 1;
            println!("[power] {text}");
            if self.said == EVENT_SAYINGS {
                println!("[power] (no more said about events: there were too many)");
            }
        }
    }

    /// After an SCI: the pending events' methods run, and what they
    /// notified acted on. Whether a power button the AML tells of was
    /// pressed.
    fn handle(&mut self, aml: &mut Aml) -> bool {
        for work in self.gpes.pending(&mut aml.host, taaj::ticks()) {
            match work {
                Work::Run(gpe, trigger) => {
                    let result = match self.ec {
                        Some((node, ec, ec_gpe)) if ec_gpe == gpe => self.queries(aml, node, ec),
                        _ => aml.run_gpe(gpe, trigger).map_err(|e| alloc::format!("GPE {gpe:#x}'s method: {e}")),
                    };
                    if let Err(why) = result {
                        self.say(format_args!("{why}"));
                    }
                    self.gpes.done(&mut aml.host, gpe, trigger);
                }
                Work::Disabled(gpe, why) => println!("[power] GPE {gpe:#x} disabled: {why}"),
            }
        }
        self.notified(aml)
    }

    /// The embedded controller's events: each queried and its `_Qxx`
    /// run, at most acpi::ec::QUERIES_MAX after one SCI.
    fn queries(&mut self, aml: &mut Aml, node: usize, ec: Ec) -> Result<(), alloc::string::String> {
        for _ in 0..acpi::ec::QUERIES_MAX {
            if !ec.has_event(&mut aml.host).map_err(alloc::string::String::from)? {
                return Ok(());
            }
            let Some(n) = ec.query(&mut aml.host).map_err(alloc::string::String::from)? else { return Ok(()) };
            match aml.run_query(node, n) {
                Ok(true) => {}
                Ok(false) => self.say(format_args!("the embedded controller's event {n:#04x} has no _Q method")),
                Err(e) => self.say(format_args!("the embedded controller's _Q{n:02X}: {e}")),
            }
        }
        Ok(())
    }

    fn notified(&mut self, aml: &mut Aml) -> bool {
        let mut pressed = false;
        for note in aml.take_notifications() {
            let node = note.node;
            if note.value == events::notify::STATUS && self.buttons.contains(&node) {
                pressed = true;
            } else if self.lids.contains(&node) {
                self.lid(aml, node);
            } else if let Some(i) = self.batteries.iter().position(|&(b, _)| b == node) {
                self.battery(aml, i);
            } else if self.adapters.contains(&node) {
                self.adapter(aml, node);
            } else {
                let path = aml.ns.path_of(node);
                self.say(format_args!("{path}: Notify {:#x} - not acted on", note.value));
            }
        }
        pressed
    }

    fn lid(&mut self, aml: &mut Aml, lid: usize) {
        let path = aml.ns.path_of(lid);
        match aml.lid_open(lid) {
            Ok(open) => self.say(format_args!("the lid ({path}) is {}", if open { "open" } else { "shut" })),
            Err(e) => self.say(format_args!("the lid ({path}): {e}")),
        }
    }

    fn adapter(&mut self, aml: &mut Aml, adapter: usize) {
        let path = aml.ns.path_of(adapter);
        match aml.ac_online(adapter) {
            Ok(on) => self.say(format_args!("the AC adapter ({path}) is {}", if on { "plugged in" } else { "unplugged" })),
            Err(e) => self.say(format_args!("the AC adapter ({path}): {e}")),
        }
    }

    /// A battery's state, said when it is new: present or not, charging
    /// or not, or a tenth of its charge further on.
    fn battery(&mut self, aml: &mut Aml, i: usize) {
        let (node, last) = self.batteries[i];
        let path = aml.ns.path_of(node);
        let now = match aml.battery(node) {
            Ok(now) => now,
            Err(e) => return self.say(format_args!("the battery ({path}): {e}")),
        };
        let tenth = |b: &events::Battery| b.percent().map(|p| p / 10);
        let new = last.is_none_or(|l| (l.present, l.charging, l.discharging, tenth(&l)) != (now.present, now.charging, now.discharging, tenth(&now)));
        self.batteries[i].1 = Some(now);
        if !new {
            return;
        }
        if !now.present {
            return self.say(format_args!("the battery ({path}): none in the slot"));
        }
        let how = if now.charging {
            "charging"
        } else if now.discharging {
            "discharging"
        } else {
            "neither charging nor discharging"
        };
        let critical = if now.critical { ", critically low" } else { "" };
        match now.percent() {
            Some(p) => self.say(format_args!("the battery ({path}): {p}%, {how}{critical}")),
            None => self.say(format_args!("the battery ({path}): charge unknown, {how}{critical}")),
        }
    }
}

/// The PCI interrupt routes, read from `_PRT` and given to the kernel.
fn give_routes(aml: &mut Aml) {
    let found = aml.pci_routes();
    for problem in found.problems.iter().take(3) {
        println!("[power] _PRT: {problem}");
    }
    let mut bytes: Vec<u8> = Vec::with_capacity(found.routes.len() * PciRoute::SIZE);
    for route in found.routes.iter().take(power::ROUTES_MAX as usize) {
        let flags = if route.edge { PciRoute::EDGE } else { 0 } | if route.active_low { PciRoute::ACTIVE_LOW } else { 0 } | if route.isa { PciRoute::ISA } else { 0 };
        bytes.extend_from_slice(&PciRoute { bus: route.bus, device: route.device, pin: route.pin, flags, gsi: route.gsi }.to_bytes());
    }
    let count = (bytes.len() / PciRoute::SIZE) as u64;
    match taaj::power_call(aml.host.handle, power::ROUTES, bytes.as_ptr() as u64, count, 0) {
        Ok(_) => println!("[power] _PRT: {count} PCI interrupt routes given to the kernel"),
        Err(error) => println!("[power] _PRT: the kernel would not take the routes: {error:?}"),
    }
}

/// The ports, through the instructions that reach them (`in`, `out`):
/// the kernel lets this process use exactly the ones it was given.
#[cfg(target_arch = "x86_64")]
struct Ports;

#[cfg(target_arch = "x86_64")]
impl acpi::Ports for Ports {
    fn read16(&mut self, port: u16) -> u16 {
        // SAFETY: one of the ports enabled at start (an access to any
        // other ends this process); reading PM1 control changes nothing.
        unsafe { taaj::port::in16(port) }
    }

    fn write16(&mut self, port: u16, value: u16) {
        // SAFETY: as for read16; the value is the acpi crate's.
        unsafe { taaj::port::out16(port, value) }
    }

    fn write8(&mut self, port: u16, value: u8) {
        // SAFETY: as for write16.
        unsafe { taaj::port::out8(port, value) }
    }

    fn pause(&mut self) {
        taaj::sleep(1);
    }

    fn ticks(&mut self) -> u64 {
        taaj::ticks()
    }
}

/// Reads the description and its handles, and gets ready.
fn start(described: Handle) -> Result<Way, &'static str> {
    let mut message = [0u8; 64];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let (n, count) = taaj::receive(described, &mut message, &mut handles).map_err(|_| "no description from init")?;
    let info = PowerInfo::from_bytes(&message[..n]).ok_or("a description that is not a PowerInfo")?;
    if count != info.handles() {
        return Err("a description without its handles");
    }
    match info.kind {
        power::PSCI => Ok(Way::Psci(handles[0])),
        power::ACPI => acpi_start(&info, &handles[..count], described),
        _ => Err("a kind of power control this program does not know"),
    }
}

fn acpi_start(info: &PowerInfo, handles: &[Handle], described: Handle) -> Result<Way, &'static str> {
    // The ports: every handle after the DSDT's - but the SCI's line,
    // the last, if it came.
    let (ports, sci) = match info.sci {
        0 => (&handles[1..], None),
        _ => (&handles[1..handles.len() - 1], handles.last().copied()),
    };
    for &ports in ports {
        taaj::ioports_enable(ports).map_err(|_| "the kernel would not enable the ports")?;
    }
    let controls = acpi::Controls {
        pm1a_control: info.pm1a_control,
        pm1b_control: info.pm1b_control,
        smi_command: info.smi_command,
        acpi_enable: info.acpi_enable,
        reset_port: info.reset_port,
        reset_value: info.reset_value,
    };
    // The DSDT, mapped read-only: the handle allows nothing else.
    let offset = (info.dsdt % taaj::page_size()) as usize;
    let length = info.dsdt_length as usize;
    let fits = taaj::memory_size(handles[0]).is_ok_and(|size| (offset + length) as u64 <= size);
    let types = match (fits, taaj::memory_map(handles[0], false)) {
        (true, Ok(page)) => {
            // SAFETY: inside the mapping (checked above), which nothing
            // writes: the firmware's table, read-only.
            let table = unsafe { core::slice::from_raw_parts(page.add(offset), length) };
            acpi::sleep_type(table, 5)
        }
        _ => Err("the DSDT could not be read"),
    };
    let button = sci.and_then(|line| arm_button(info, &controls).map(|events| (events, line)));
    // The AML (K13): \_S5 as the interpreter reads it - a method too,
    // which the pattern cannot - else the pattern's; the routes (K14).
    let mut aml = load_aml(described);
    let types = match aml.as_mut().map(|aml| aml.sleep_type(5)) {
        Some(Ok(types)) => Ok(types),
        Some(Err(error)) => {
            println!("[power] AML: \\_S5: {error} - its pattern read instead");
            types
        }
        None => types,
    };
    if let Some(aml) = aml.as_mut() {
        give_routes(aml);
    }
    Ok(Way::Acpi(controls, types, button, aml))
}

/// K15: ACPI mode, so that the button raises the SCI and does not go
/// to the firmware; then the button let through. None if either fails:
/// there is then no button, and switching off still works.
#[cfg(target_arch = "x86_64")]
fn arm_button(info: &PowerInfo, controls: &acpi::Controls) -> Option<acpi::Events> {
    let events = acpi::Events { pm1a: info.pm1a_event, pm1b: info.pm1b_event, length: info.pm1_event_length };
    if let Err(why) = acpi::enable_acpi_mode(&mut Ports, controls) {
        println!("[power] the power button: {why}");
        return None;
    }
    acpi::arm_power_button(&mut Ports, &events);
    Some(events)
}

#[cfg(not(target_arch = "x86_64"))]
fn arm_button(_info: &PowerInfo, _controls: &acpi::Controls) -> Option<acpi::Events> {
    None
}

/// After an SCI: was it the button? (Its press is cleared if so.)
#[cfg(target_arch = "x86_64")]
fn pressed(events: &acpi::Events) -> bool {
    acpi::power_button_pressed(&mut Ports, events)
}

#[cfg(not(target_arch = "x86_64"))]
fn pressed(_events: &acpi::Events) -> bool {
    false
}

/// What a program prints is queued, and written to the serial line
/// when a CPU is idle (the kernel's console.rs). A machine switched off
/// right after a `println!` would take the line with it: wait this long
/// first (0.2 s), so the log says what happened last.
const SAID: u64 = 20;

/// Does what was asked; returns only if it did not work - why.
fn act(way: &mut Way, request: u8) -> &'static str {
    match (way, request) {
        #[cfg(target_arch = "x86_64")]
        (Way::Acpi(controls, Ok(types), _, aml), power::OFF) => {
            // \_PTS (5) first, as ACPI asks: some machines turn off what
            // would wake them there. Its failure does not stop the switch.
            if let Some(aml) = aml.as_mut() {
                match aml.prepare_to_sleep(5) {
                    Ok(true) => println!("[power] \\_PTS (5) run"),
                    Ok(false) => {}
                    Err(error) => println!("[power] \\_PTS (5): {error} - switching off all the same"),
                }
            }
            println!("[power] switching off: sleep type {}/{} into PM1 control (ACPI S5)", types.0, types.1);
            taaj::sleep(SAID);
            acpi::switch_off(&mut Ports, controls, *types)
        }
        (Way::Acpi(_, Err(why), _, _), power::OFF) => why,
        #[cfg(target_arch = "x86_64")]
        (Way::Acpi(controls, _, _, _), power::RESET) => {
            println!("[power] resetting: {:#x} into port {:#x}", controls.reset_value, controls.reset_port);
            taaj::sleep(SAID);
            acpi::reset(&mut Ports, controls)
        }
        (Way::Psci(handle), power::OFF | power::RESET) => {
            println!("[power] {} (PSCI)", if request == power::OFF { "switching off" } else { "resetting" });
            taaj::sleep(SAID);
            match taaj::power(*handle, request) {
                Ok(()) | Err(_) => "the firmware refused",
            }
        }
        _ => "an unknown request",
    }
}

fn main() -> i64 {
    let (Some(requests), Some(described)) = (taaj::startup_handle(0), taaj::startup_handle(1)) else {
        println!("[power] started without its handles");
        return 1;
    };
    let mut way = match start(described) {
        Ok(way) => way,
        Err(why) => {
            println!("[power] {why} - cannot switch off or reset");
            return 2;
        }
    };
    match &way {
        Way::Acpi(controls, types, button, _) => {
            let off = match types {
                Ok((a, b)) => {
                    let mut text = taaj::Buffer::<48>::new();
                    let _ = core::fmt::Write::write_fmt(&mut text, format_args!("sleep type {a}/{b} (\\_S5)"));
                    text
                }
                Err(why) => {
                    let mut text = taaj::Buffer::<48>::new();
                    let _ = core::fmt::Write::write_str(&mut text, "cannot: ");
                    let _ = core::fmt::Write::write_str(&mut text, why);
                    text
                }
            };
            println!(
                "[power] ACPI: off is {}; reset is {:#x} into port {:#x}; ready",
                core::str::from_utf8(off.as_bytes()).unwrap_or("?"),
                controls.reset_value,
                controls.reset_port
            );
            if let Some((events, _)) = button {
                println!("[power] the power button: armed (PM1 events at {:#x}, the SCI)", events.pm1a);
            }
        }
        Way::Psci(_) => println!("[power] PSCI: SYSTEM_OFF and SYSTEM_RESET; ready"),
    }
    let mut button = match &way {
        Way::Acpi(_, _, Some((events, line)), _) => Some((*events, *line)),
        _ => None,
    };
    // The GPEs (K17, K159), on the SCI too - only if it is watched and
    // the machine is in ACPI mode (both are so when `button` is).
    let mut watch = match (&button, &mut way) {
        (Some(_), Way::Acpi(_, _, _, Some(aml))) => Watch::start(aml),
        _ => None,
    };
    // Told init of a press: once is enough - it is switching off.
    let mut told = false;
    let mut message = [0u8; 8];
    loop {
        if let Some((events, line)) = button {
            // The SCI as well as requests: whichever comes.
            match taaj::object_wait(&[requests, line]) {
                Ok(1) => {
                    let _ = taaj::interrupt_wait(line); // taken: it fired
                    let mut press = pressed(&events);
                    if let (Some(watch), Way::Acpi(_, _, _, Some(aml))) = (&mut watch, &mut way) {
                        if watch.handle(aml) {
                            println!("[power] the power button (the firmware's AML told of it) was pressed");
                            press = true;
                        }
                    }
                    if press && !told {
                        println!("[power] the power button was pressed - telling init");
                        told = taaj::send(requests, &[power::BUTTON], &[]).is_ok();
                    }
                    continue;
                }
                Ok(_) => {}
                // The line cannot be waited on: said, and on without the
                // button - switching off and resetting still work. (It
                // used to end here, silently, and be restarted for ever.)
                Err(error) => {
                    println!("[power] cannot wait for the power button ({error:?}): it is not watched");
                    button = None;
                    continue;
                }
            }
        }
        let Ok((n, _)) = taaj::receive(requests, &mut message, &mut []) else {
            return 0; // init has gone: nobody can ask any more
        };
        let why = act(&mut way, if n == 1 { message[0] } else { 0 });
        println!("[power] could not: {why}");
        let _ = taaj::send(requests, why.as_bytes(), &[]);
    }
}
