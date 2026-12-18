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
//! Startup handles, from init:
//!   1  the request channel: one byte, abi::power::OFF or RESET. An
//!      answer comes back only if it did not work: why, as text.
//!   2  the description channel: init sends the PowerInfo (abi) with
//!      its handles, a fresh copy for each start of this program

#![no_std]
#![no_main]

use abi::{power, PowerInfo};
use devices::{acpi_backlight, acpi_regions, acpi_battery, acpi_cstate, acpi_ec, acpi_notify, acpi_pstate, acpi_gpe, acpi_lid, acpi_power, acpi_sleep, acpi_thermal, acpi_wake};
use taaj::{println, Handle};

// K14's Route: the number init sends (abi::power::ROUTE) is the one
// idl/power.idl gives (12, after the power stack's 4 to 11). Checked
// when built, so the two can never drift apart again.
const _: () = assert!(power::ROUTE == protocols::power::OP_ROUTE);
// K14's bridges' RoutePath, and the bridges it can carry: the kernel's
// PCI_PATH says no more than the protocol's bytes8 holds.
const _: () = assert!(power::ROUTE_PATH == protocols::power::OP_ROUTE_PATH);
const _: () = assert!(abi::device::PATH_BRIDGES_MAX <= 255);

extern crate alloc;

taaj::program!(main);

/// What this machine is switched off with.
enum Way {
    /// ACPI: the ports, and the sleep type for S5 - or why there is
    /// none (resetting still works); and the power button's event
    /// registers and the SCI's line, if it has one (K15).
    Acpi(acpi::Controls, Result<(u8, u8), &'static str>, Option<(acpi::Events, Handle)>),
    /// The firmware's calls, made by the kernel through the power
    /// handle: PSCI's (AArch64) or the SBI's (RISC-V) - the name says.
    Firmware(Handle, &'static str),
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
/// The firmware's AML (thermal-1), loaded from the DSDT and SSDTs, and
/// what is watched in it: the thermal zones, each with its policy;
/// the batteries and AC adapters (battery-1), and the source last told
/// to the kernel.
struct Firmware {
    aml: aml::Interpreter,
    zones: alloc::vec::Vec<(alloc::string::String, acpi_thermal::Policy)>,
    batteries: alloc::vec::Vec<alloc::string::String>,
    adapters: alloc::vec::Vec<alloc::string::String>,
    /// What the kernel was told: Some(true) on battery. None until the
    /// machine says (a desktop, a VM never does).
    on_battery: Option<bool>,
    /// The batteries as last logged, so that a change is logged once.
    seen: alloc::vec::Vec<acpi_battery::Battery>,
    looked: bool,
    /// The interpreter's host: the EC, if one answers (ec-1).
    machine: Machine,
    /// The EC device's path, when it is used: its `_Qxx` events run.
    ec: Option<alloc::string::String>,
    /// Its death said (once).
    ec_dead_said: bool,
    /// The GPE blocks (gpe-1), with a handler for each GPE enabled.
    gpes: acpi_gpe::Gpes,
    /// The EC's events come by the SCI (its `_GPE` enabled): the poll
    /// is then only the fallback, and says so when it finds one.
    ec_by_sci: bool,
    fallback_said: bool,
    /// The lids (lid-1), each with its last reading, and what a close
    /// does (`lid ACTION`).
    lids: alloc::vec::Vec<(alloc::string::String, acpi_lid::Watch)>,
    lid_action: acpi_lid::Action,
    /// What the batteries running down does (`power.critical`, K17/K246),
    /// and how far that has gone (`acpi_battery::Critical`, host-tested).
    critical_action: acpi_lid::Action,
    critical: acpi_battery::Critical,
    /// Devices with power methods or a wake GPE (devpower-2): to D3 and
    /// their wake armed before a sleep, back to D0 after.
    powered: alloc::vec::Vec<acpi_power::Powered>,
    /// Set by a lid's close when the setting is suspend (suspend-1):
    /// the main loop, which holds the way to S3, does it.
    wants_suspend: bool,
    /// Whether this machine can suspend: S3's sleep types and the
    /// kernel's handle for it both came (suspend-1). For `lid`'s text.
    can_suspend: bool,
    /// What is to be told to the watchers (K159), in order: (kind,
    /// value, text). The main loop, which holds them, tells it after
    /// each look, SCI and suspend.
    told: alloc::vec::Vec<(u8, u32, alloc::string::String)>,
    /// The batteries as last told (K159): changes are told against it.
    summary: Option<acpi_battery::Summary>,
    /// What a look found init must do (switch off: a lid closed, a zone
    /// critical; hibernate), sent after the watchers are told - so that
    /// a watcher hears "lid closed" before init starts switching off.
    to_init: alloc::vec::Vec<u8>,
    /// The PCI roots' interrupt routing, from their `_PRT`s (K14): for
    /// power::ROUTE requests.
    routing: alloc::vec::Vec<aml::routing::Bridge>,
    /// The panels whose brightness the firmware sets (backlight-1, K220):
    /// each output with `_BCL` and `_BCM`, and its levels.
    backlights: alloc::vec::Vec<(alloc::string::String, acpi_backlight::Levels)>,
    /// The panels whose brightness the user has moved by a key since
    /// power started (backlight-2): their level is the user's, and a
    /// change of power source no longer sets `_BCL`'s default on them.
    brightness_moved: alloc::vec::Vec<alloc::string::String>,
}

/// Byte ports: the EC's two (ec-1, as `acpi_ec` drives them) and the GPE
/// blocks (gpe-1, `acpi_gpe`) - enabled at start with the rest of the
/// kernel's port handles.
struct BytePorts;

impl acpi_ec::Ports for BytePorts {
    fn inb(&mut self, port: u16) -> u8 {
        // SAFETY: the EC's data or status port, enabled at start;
        // reading data takes the byte the protocol is waiting for.
        #[cfg(target_arch = "x86_64")]
        return unsafe { taaj::port::in8(port) };
        #[cfg(not(target_arch = "x86_64"))]
        return { let _ = port; 0xFF };
    }
    fn outb(&mut self, port: u16, value: u8) {
        // SAFETY: as for inb; the protocol's bytes.
        #[cfg(target_arch = "x86_64")]
        unsafe { taaj::port::out8(port, value) };
        #[cfg(not(target_arch = "x86_64"))]
        let _ = (port, value);
    }
}

/// The machine as the interpreter sees it: `EmbeddedControl` regions
/// through the EC when there is one (ec-1); every other space refused,
/// so a method that needs other hardware (the chipset's registers,
/// SMBus) fails and says so.
type Machine = acpi_ec::Board<BytePorts>;

/// How often the thermal zones, batteries and adapters are read: every 2 s.
const LOOK_TICKS: u64 = 200;

/// How often the profile in force is read for the disks (device-idle-2):
/// every 5 s, and only while init granted `power.profile`. The shell's
/// `profile` sets it in the kernel, and nothing tells power: a disk
/// follows within 5 s, for one ENERGY_INFO call per look.
const PROFILE_LOOK_TICKS: u64 = 5 * abi::TICKS_PER_SECOND;

/// The profile the devices follow (`devices::power::for_devices`), read
/// from the kernel: word 6 is the profile in force, word 8 the flags (as
/// the shell reads them) - not `WORDS - 1`: energy-cap-1 adds a word
/// after the flags. None under passive cooling (its saver is for the
/// CPU: the devices keep theirs), or if it cannot be read.
fn devices_profile(system: Handle) -> Option<&'static devices::power::Profile> {
    let words = taaj::energy_info(system, abi::energy::KEEP).ok()?;
    devices::power::for_devices(words[6], words[8])
}

/// The disks' share of the profile (device-idle-2): the profile in
/// force, as one byte (`devices::power::Profile::to_byte`), on
/// `power.profile` - init turns it into the disk drivers' `options`
/// message. Sent when it changes; at the start the first look sends it.
struct DiskProfile {
    channel: Option<Handle>,
    sent: Option<u8>,
    next_look: u64,
}

impl DiskProfile {
    fn new(system: Option<Handle>) -> DiskProfile {
        let channel = taaj::startup_handle(devices::power::PROFILE_HANDLE);
        match (channel, system) {
            (None, _) => println!("[power] disks: no power.profile channel from init - a profile's disk choices reach the drivers only from the command line"),
            (Some(_), None) => println!("[power] disks: no system handle to read the profile from - the disks keep their start's choices"),
            _ => {}
        }
        DiskProfile { channel: channel.filter(|_| system.is_some()), sent: None, next_look: taaj::ticks() }
    }

    /// When to look next; u64::MAX with nothing to send on.
    fn deadline(&self) -> u64 {
        if self.channel.is_some() {
            self.next_look
        } else {
            u64::MAX
        }
    }

    /// True when the profile was seen to change (device-idle-3: USB's
    /// policy is then sent at once, not at its next minute).
    fn look(&mut self, system: Option<Handle>) -> bool {
        let (Some(channel), Some(system)) = (self.channel, system) else { return false };
        if taaj::ticks() < self.next_look {
            return false;
        }
        self.next_look = taaj::ticks() + PROFILE_LOOK_TICKS;
        let Some(profile) = devices_profile(system) else { return false };
        let byte = profile.to_byte();
        if self.sent == Some(byte) {
            return false;
        }
        match taaj::send(channel, &[byte], &[]) {
            Ok(()) => {
                println!("[power] disks: the {} profile's choices ({}) sent to init", profile.name, profile.disk_options());
                self.sent = Some(byte);
                return true;
            }
            // init not reading yet: sent again at the next look.
            Err(taaj::Error::QueueFull) => {}
            Err(error) => {
                println!("[power] disks: power.profile cannot be sent on ({error:?}) - no more profile changes for the disks");
                self.channel = None;
            }
        }
        false
    }
}

/// The batteries critical (K17/K246): how long from the warning to the
/// action, and from the action to switching off if the machine is still
/// on a flat battery. Half a minute: time to plug in or to save, and well
/// within what a battery at 5% has left (a laptop's is minutes).
const CRITICAL_GRACE: u64 = 30 * abi::TICKS_PER_SECOND;

impl Firmware {
    /// The tables (the DSDT first) loaded; None if none loads.
    fn load(tables: &[&[u8]], ec_ports: Option<(u16, u16)>, blocks: alloc::vec::Vec<acpi_gpe::Block>) -> Option<Firmware> {
        let mut aml = aml::Interpreter::new();
        let mut machine = Machine { ec: None, ports: BytePorts };
        let mut loaded = 0;
        for (i, table) in tables.iter().enumerate() {
            match aml.load(table, &mut machine) {
                Ok(()) => {
                    println!("[power] ACPI: {} loaded ({} bytes)", core::str::from_utf8(table.get(..4).unwrap_or(b"????")).unwrap_or("?"), table.len());
                    loaded += 1;
                }
                // Its objects are kept: what loaded is used.
                Err(error) => {
                    println!("[power] ACPI: table {i} ({}) loaded in part: {error:?}", core::str::from_utf8(table.get(..4).unwrap_or(b"????")).unwrap_or("?"));
                    loaded += 1;
                }
            }
        }
        if loaded == 0 {
            return None;
        }
        let ec = ec_ports.and_then(|ports| Self::connect_ec(&mut aml, &mut machine, ports));
        let zones = acpi_thermal::zones(&aml).into_iter().map(|z| (z, acpi_thermal::Policy::default())).collect();
        let batteries = acpi_battery::batteries(&mut aml, &mut machine);
        let adapters = acpi_battery::adapters(&mut aml, &mut machine);
        let (gpes, ec_by_sci) = Self::enable_gpes(&mut aml, &mut machine, ec.as_deref(), blocks);
        let lids = acpi_lid::lids(&mut aml, &mut machine).into_iter().map(|l| (l, acpi_lid::Watch::default())).collect();
        let powered = acpi_power::devices(&mut aml, &mut machine);
        if !powered.is_empty() {
            let wakes = acpi_power::wake_gpes(&powered, 3);
            println!("[power] ACPI: {} devices with power methods or a wake GPE; waking from S3 by GPE {:x?}", powered.len(), wakes);
        }
        // K14: the PCI roots' routing, worked out once - the firmware is
        // told the APIC is used (`\_PIC(1)`) first.
        let routing = aml::routing::routes(&mut aml, &mut machine);
        for bridge in &routing {
            match &bridge.routes {
                Ok(routes) => {
                    let low = routes.iter().map(|r| r.gsi).min().unwrap_or(0);
                    let high = routes.iter().map(|r| r.gsi).max().unwrap_or(0);
                    println!("[power] ACPI: {} (bus {}) routes {} PCI pins to GSIs {low}-{high} (_PRT)", bridge.path, bridge.bus, routes.len());
                }
                Err(error) => println!("[power] ACPI: {} (bus {}): no PCI routing - {error:?}", bridge.path, bridge.bus),
            }
            // K14's bridges: those below that route their own slots.
            let mut below: alloc::vec::Vec<&aml::routing::Below> = bridge.below.iter().collect();
            while let Some(node) = below.pop() {
                if let Some(routes) = &node.routes {
                    println!("[power] ACPI: {} (a bridge, _ADR {:#x}) routes {} PCI pins itself (_PRT)", node.path, node.adr, routes.len());
                }
                below.extend(node.below.iter());
            }
        }
        // K220: the panels' brightness - the brightness keys' Notifys are
        // acted on (on_notices); found once, as their lists don't change.
        let mut backlights = alloc::vec::Vec::new();
        for output in acpi_backlight::outputs(&aml) {
            match acpi_backlight::levels(&mut aml, &output, &mut machine) {
                Some(levels) => {
                    let now = acpi_backlight::current(&mut aml, &output, &mut machine);
                    println!("[power] backlight: {output}, levels {}, now {}", levels.describe(), now.map_or(alloc::string::String::from("not known"), |n| alloc::format!("{n}")));
                    backlights.push((output, levels));
                }
                None => println!("[power] backlight: {output}: _BCL unreadable or too short - its keys are not acted on"),
            }
        }
        // backlight-2: the adapters told (`_DOS`) that the system sets the
        // panel's brightness at a change of power source - power does,
        // in look_at_batteries - so the firmware doesn't as well.
        let panels: alloc::vec::Vec<alloc::string::String> = backlights.iter().map(|(o, _)| o.clone()).collect();
        for adapter in acpi_backlight::adapters(&panels) {
            match acpi_backlight::tell_adapter(&mut aml, &adapter, &mut machine) {
                Some(Ok(())) => println!("[power] backlight: {adapter}: _DOS({}) - the brightness at a change of source is the system's", acpi_backlight::DOS_ARGUMENT),
                Some(Err(error)) => println!("[power] backlight: {adapter}: _DOS failed ({error:?}) - the firmware may change the brightness at a change of source too"),
                None => {}
            }
        }
        Some(Firmware {
            aml,
            zones,
            batteries,
            adapters,
            on_battery: None,
            seen: alloc::vec::Vec::new(),
            looked: false,
            machine,
            ec,
            ec_dead_said: false,
            gpes,
            ec_by_sci,
            fallback_said: false,
            lids,
            powered,
            lid_action: acpi_lid::Action::DEFAULT,
            critical_action: acpi_battery::CRITICAL_DEFAULT,
            critical: acpi_battery::Critical::default(),
            wants_suspend: false,
            can_suspend: false,
            told: alloc::vec::Vec::new(),
            summary: None,
            to_init: alloc::vec::Vec::new(),
            routing,
            backlights,
            brightness_moved: alloc::vec::Vec::new(),
        })
    }

    /// The GPEs (gpe-1): all disabled and cleared, then each with a
    /// handler enabled - the firmware's `\_GPE._Lxx`/`_Exx`, and the
    /// EC's (its `_GPE`), which runs its queries. Whether the EC's
    /// events now come by the SCI.
    fn enable_gpes(aml: &mut aml::Interpreter, machine: &mut Machine, ec: Option<&str>, blocks: alloc::vec::Vec<acpi_gpe::Block>) -> (acpi_gpe::Gpes, bool) {
        let mut gpes = acpi_gpe::Gpes::new(blocks);
        if gpes.blocks.is_empty() {
            return (gpes, false);
        }
        gpes.reset(&mut machine.ports);
        let methods = gpes.methods(aml.names().map(|(path, _)| path.as_str()));
        for (n, handler) in methods {
            gpes.install(&mut machine.ports, n, handler);
        }
        let mut ec_by_sci = false;
        if let Some(ec) = ec {
            match aml.evaluate(&alloc::format!("{ec}._GPE"), &[], machine) {
                Ok(aml::Object::Integer(n)) if gpes.install(&mut machine.ports, n as u32, acpi_gpe::Handler::Ec) => ec_by_sci = true,
                Ok(aml::Object::Integer(n)) => println!("[power] GPE: the EC's _GPE {n:#x} is in no block handed - its events polled"),
                // A package (a GPE block device's) or none: polled.
                _ => println!("[power] GPE: the EC names no GPE in the FADT's blocks - its events polled"),
            }
        }
        let list: alloc::vec::Vec<_> = gpes
            .handlers
            .iter()
            .map(|(n, h)| match h {
                acpi_gpe::Handler::Method(path, acpi_gpe::Kind::Level) => alloc::format!("{n:#04x} {path} (level)"),
                acpi_gpe::Handler::Method(path, acpi_gpe::Kind::Edge) => alloc::format!("{n:#04x} {path} (edge)"),
                acpi_gpe::Handler::Ec => alloc::format!("{n:#04x} the EC"),
            })
            .collect();
        println!("[power] GPE: {} enabled, by the SCI: {}", list.len(), list.join(", "));
        (gpes, ec_by_sci)
    }

    /// The firmware's Notifys since the last turn (cpu-notify-1): a
    /// processor's `_CST` changed (0x81) - read and handed to the kernel
    /// again; its `_PPC` changed (0x80) - read, said and handed to the
    /// kernel again with the new limit (pss-2). Everything recorded is
    /// taken.
    fn on_notices(&mut self, system: Option<Handle>) {
        if self.aml.notified.is_empty() {
            return;
        }
        // The brightness keys first (backlight-1): taken out, the rest
        // left for the processors' take, which drops what it doesn't use.
        let outputs: alloc::vec::Vec<alloc::string::String> = self.backlights.iter().map(|(o, _)| o.clone()).collect();
        for (output, asked) in acpi_backlight::take(&mut self.aml.notified, &outputs) {
            match asked {
                acpi_backlight::Asked::Step(press) => self.brightness(&output, press),
                // backlight-2: said, not acted on (acpi_backlight's note).
                acpi_backlight::Asked::Zero => println!("[power] backlight: {output}: the firmware asks for zero brightness (Notify 0x88) - not acted on"),
                acpi_backlight::Asked::Off => println!("[power] backlight: {output}: the firmware asks for the display off (Notify 0x89) - not acted on"),
            }
        }
        let cpus = acpi_cstate::processors(&mut self.aml, &mut self.machine);
        let asked = acpi_notify::take(&mut self.aml.notified, &cpus);
        if asked.cstates {
            println!("[power] C-states: the firmware says they changed (Notify 0x81) - read again");
            say_cstates(self, system);
        }
        if asked.pstates {
            println!("[power] P-states: the firmware says the limit changed (Notify 0x80) - read again");
            say_pstates(self, system);
        }
    }

    /// `_BCM(level)` on `output`, each access the machine refused noted
    /// (backlight-3): what the firmware needed that power cannot give.
    fn set_brightness(&mut self, output: &str, levels: &acpi_backlight::Levels, level: u64) -> (Result<(), aml::Error>, alloc::vec::Vec<acpi_regions::Access>) {
        let mut noting = acpi_regions::Noting::new(&mut self.machine);
        let result = acpi_backlight::set(&mut self.aml, output, levels, level, &mut noting);
        (result, noting.into_refused())
    }

    /// Each refused access in words: the space, the address, the region
    /// the tables declare it in, and - in Intel's IGD OpRegion - the
    /// field. The real PC's log then says what to serve (K3).
    fn say_refused(&self, output: &str, refused: &[acpi_regions::Access]) {
        for access in refused {
            println!("[power] backlight: {output}: the firmware tried {}", acpi_regions::describe(&self.aml, access));
        }
    }

    /// A brightness key (backlight-1): the panel's level now read
    /// (`_BQC` - a firmware may have moved it itself), the next level in
    /// the key's direction set by `_BCM`, and said. At an end, nothing.
    fn brightness(&mut self, output: &str, press: acpi_backlight::Press) {
        let Some((_, levels)) = self.backlights.iter().find(|(o, _)| o == output) else { return };
        let levels = levels.clone();
        // The user's from now on (backlight-2) - a press at an end too:
        // it says where they want it.
        if !self.brightness_moved.iter().any(|o| o == output) {
            self.brightness_moved.push(alloc::string::String::from(output));
        }
        let now = acpi_backlight::current(&mut self.aml, output, &mut self.machine);
        let Some(next) = levels.step(now, press) else {
            println!("[power] backlight: {output}: {} at the end ({}) - left as it is", press.word(), now.map_or(alloc::string::String::from("not known"), |n| alloc::format!("{n}")));
            return;
        };
        let (result, refused) = self.set_brightness(output, &levels, next);
        match result {
            Ok(()) => println!("[power] backlight: {output}: {} - {} to {next}", press.word(), now.map_or(alloc::string::String::from("?"), |n| alloc::format!("{n}"))),
            // Often a region power's machine doesn't serve (the graphics
            // card's OpRegion, an SMI port): said, with each access the
            // firmware tried (backlight-3), so the gap is seen exactly.
            Err(error) => {
                println!("[power] backlight: {output}: {} to {next} failed ({error:?})", press.word());
                self.say_refused(output, &refused);
            }
        }
    }

    /// After an SCI (gpe-1): the GPEs that fired, each handled - its
    /// method run, or the EC queried - edge ones cleared before, level
    /// ones after (acpi_gpe). True if any fired.
    fn on_sci(&mut self) -> bool {
        let fired = self.gpes.take(&mut self.machine.ports, taaj::ticks());
        for f in &fired {
            match &f.handler {
                acpi_gpe::Handler::Ec => self.query_ec(false),
                acpi_gpe::Handler::Method(path, _) => match self.aml.evaluate(path, &[], &mut self.machine) {
                    Ok(_) => println!("[power] GPE {:#04x}: {path} run, by the SCI", f.number),
                    Err(error) => println!("[power] GPE {:#04x}: {path} failed ({error:?}), by the SCI", f.number),
                },
            }
        }
        for n in self.gpes.finish(&mut self.machine.ports, &fired) {
            println!("[power] GPE {n:#04x}: fired {} times in a second - a storm: disabled", acpi_gpe::STORM);
        }
        // A lid's change comes as a Notify from what just ran: read now.
        self.look_at_lids();
        !fired.is_empty()
    }

    /// Where PCI bus `bus`'s slot `device`'s pin `pin` (0-3) arrives, as
    /// power::ROUTE answers it (K14).
    fn route(&self, bus: u8, device: u8, pin: u8) -> Option<u64> {
        let bridge = self.routing.iter().find(|b| b.bus == bus)?;
        let route = aml::routing::find(bridge.routes.as_ref().ok()?, device, pin)?;
        Some(abi::device::route(route.gsi, route.level, route.active_low))
    }

    /// power::ROUTE_PATH's answer (K14's bridges): the pin of slot
    /// `device` behind `bridges` (each `device << 3 | function`, from
    /// root bus `bus` down), the nearest bridge `_PRT` that has it
    /// deciding (aml::routing::route_path). None for a pin past INTD#,
    /// too many bridges, or no route.
    fn route_path(&self, bus: u8, bridges: &[u8], device: u8, pin: u8) -> Option<u64> {
        if pin > 3 || device > 31 || bridges.len() > abi::device::PATH_BRIDGES_MAX {
            return None;
        }
        let mut path = [(0u8, 0u8); abi::device::PATH_BRIDGES_MAX];
        for (place, &b) in path.iter_mut().zip(bridges) {
            *place = (b >> 3, b & 7);
        }
        let (route, by) = aml::routing::route_path(&self.routing, bus, &path[..bridges.len()], device, pin)?;
        // Said only when a bridge's own _PRT decided: the root's answers
        // are Route's, said by init (prt-test.sh's third boot looks for
        // this line).
        if let Some(by) = by {
            println!("[power] PCI: slot {device}'s INT{}# behind {} bridge(s) of bus {bus}: GSI {} by {by}'s own _PRT", (b'A' + pin) as char, bridges.len(), route.gsi);
        }
        Some(abi::device::route(route.gsi, route.level, route.active_low))
    }

    /// The EC (ec-1) at the ports the kernel handed, if the namespace's
    /// PNP0C09 device names the same ones (`_CRS`) and something
    /// answers there; then `_REG`, so the firmware knows its regions
    /// work. Its path, or None (and why, said).
    fn connect_ec(aml: &mut aml::Interpreter, machine: &mut Machine, (data, command): (u16, u16)) -> Option<alloc::string::String> {
        let Some((path, crs)) = acpi_ec::find(aml, machine) else {
            println!("[power] EC: ports {data:#x}/{command:#x} handed, but no PNP0C09 device in the namespace - not used");
            return None;
        };
        if let Some((d, c)) = crs.filter(|&p| p != (data, command)) {
            println!("[power] EC {path}: its _CRS names {d:#x}/{c:#x}, not the ports handed ({data:#x}/{command:#x}) - not used");
            return None;
        }
        let mut ec = acpi_ec::Ec::new(data, command);
        let status = match ec.probe(&mut machine.ports) {
            Ok(status) => status,
            Err(status) => {
                println!("[power] EC {path} at {data:#x}/{command:#x}: nothing answers (status {status:#x}) - its regions are not read");
                return None;
            }
        };
        machine.ec = Some(ec);
        let reg = match acpi_ec::connect(aml, &path, machine) {
            Ok(true) => alloc::string::String::from("; _REG run"),
            Ok(false) => alloc::string::String::from("; no _REG"),
            Err(error) => alloc::format!("; _REG failed ({error:?})"),
        };
        println!("[power] EC {path} at {data:#x}/{command:#x}: status {status:#x}, its regions read through it{reg}");
        Some(path)
    }

    /// The EC's events (ec-1): while SCI_EVT says one waits, its query
    /// number read and the firmware's `_Qxx` run - the lid, a hot key,
    /// a battery plugged in. By the SCI when its GPE is enabled (gpe-1:
    /// `on_sci`); else, and as the fallback, polled every LOOK_TICKS
    /// (`polled`) - a poll that finds an event when the SCI should have
    /// brought it says so, once. At most 8 at a time, so a stuck
    /// SCI_EVT cannot hold `power`.
    fn query_ec(&mut self, polled: bool) {
        let Some(path) = self.ec.clone() else { return };
        for _ in 0..8 {
            let acpi_ec::Board { ec, ports } = &mut self.machine;
            let Some(ec) = ec.as_mut() else { return };
            let q = match ec.query(ports) {
                Ok(Some(q)) => q,
                Ok(None) => break,
                Err(error) => {
                    println!("[power] EC {path}: a query failed ({error:?})");
                    break;
                }
            };
            if polled && self.ec_by_sci && !self.fallback_said {
                self.fallback_said = true;
                println!("[power] EC {path}: an event waited, and no SCI came for it - found by the poll (the fallback)");
            }
            let method = acpi_ec::query_method(&path, q);
            if self.aml.get(&method).is_none() {
                println!("[power] EC {path}: event {q:#04x}, and no {method} to run");
                continue;
            }
            match self.aml.evaluate(&method, &[], &mut self.machine) {
                Ok(_) => println!("[power] EC {path}: event {q:#04x} - {method} run"),
                Err(error) => println!("[power] EC {path}: event {q:#04x} - {method} failed ({error:?})"),
            }
        }
        if self.machine.ec.as_ref().is_some_and(|ec| ec.is_dead()) && !self.ec_dead_said {
            self.ec_dead_said = true;
            println!("[power] EC {path}: no answer {} times running - taken for dead, its regions no longer read", acpi_ec::FAILS_MAX);
        }
    }

    /// Anything to read every LOOK_TICKS.
    fn watching(&self) -> bool {
        !self.zones.is_empty() || !self.batteries.is_empty() || !self.adapters.is_empty() || self.ec.is_some() || !self.lids.is_empty()
    }

    /// What `lid` says the setting is, and what it does on this machine.
    fn lid_setting(&self) -> alloc::string::String {
        use acpi_lid::Action;
        let what = match self.lid_action {
            Action::Nothing => "nothing is done",
            // suspend-1: S3 where the machine has it (the DSDT's \_S3,
            // the FACS); where it has not, "nothing".
            Action::Suspend if self.can_suspend => "the machine is suspended to RAM (ACPI S3)",
            Action::Suspend => "this machine cannot suspend (no \\_S3, or no FACS): nothing is done",
            // Asked of init, which needs a passphrase for the image
            // (suspend-1's journal: the user's decision).
            Action::Hibernate => "init is asked to hibernate (it cannot yet without a passphrase: nothing is done)",
            Action::SwitchOff => "the machine is switched off, through init",
        };
        alloc::format!("on close: {} - {what}", self.lid_action.word())
    }

    /// The lids (lid-1): each read; a change said, and a close acted on
    /// as the setting says. After every SCI and every LOOK_TICKS.
    fn look_at_lids(&mut self) {
        for n in 0..self.lids.len() {
            let path = self.lids[n].0.clone();
            let now = acpi_lid::open(&mut self.aml, &path, &mut self.machine);
            let first = self.lids[n].1.open.is_none() && now.is_some();
            match self.lids[n].1.step(now, self.lid_action) {
                _ if first => {
                    println!("[power] lid {path}: {}; {}", if now == Some(true) { "open" } else { "closed" }, self.lid_setting());
                    // K159: the first reading told as it is, for a
                    // watcher that came before it.
                    self.told.push((power::EVENT_LID, u32::from(now == Some(true)), alloc::format!("lid {path}: {}", if now == Some(true) { "open" } else { "closed" })));
                }
                None => {}
                Some(acpi_lid::Change::Opened) => {
                    println!("[power] lid {path}: opened");
                    self.told.push((power::EVENT_LID, 1, alloc::format!("lid {path}: opened")));
                }
                Some(acpi_lid::Change::Closed(action)) => {
                    println!("[power] lid {path}: closed; {}", self.lid_setting());
                    self.told.push((power::EVENT_LID, 0, alloc::format!("lid {path}: closed; {}", self.lid_setting())));
                    match action {
                        acpi_lid::Action::SwitchOff => {
                            self.to_init.push(power::BUTTON);
                        }
                        acpi_lid::Action::Suspend => self.wants_suspend = self.can_suspend,
                        acpi_lid::Action::Hibernate => {
                            self.to_init.push(power::HIBERNATE);
                        }
                        acpi_lid::Action::Nothing => {}
                    }
                }
            }
        }
    }

    /// The batteries and adapters read (battery-1): a battery's state
    /// logged when it changes (its percent by whole steps of 5, so a
    /// draining battery is not a line every 2 s), and the kernel told
    /// the source when it changes - under `profile auto` it then holds
    /// the saver on battery (energy::effective).
    fn look_at_batteries(&mut self, system: Option<Handle>) {
        let read: alloc::vec::Vec<_> = self.batteries.iter().map(|b| acpi_battery::read(&mut self.aml, b, &mut self.machine)).collect();
        let online: alloc::vec::Vec<_> = self.adapters.iter().map(|a| acpi_battery::online(&mut self.aml, a, &mut self.machine)).collect();
        for (n, b) in read.iter().enumerate() {
            let step = |b: &acpi_battery::Battery| (b.present, b.state, b.percent().map(|p| p / 5));
            if self.seen.get(n).is_some_and(|old| step(old) == step(b)) {
                continue;
            }
            match (b.present, b.percent()) {
                (false, _) => println!("[power] battery {}: not in its bay", b.path),
                (true, percent) => println!(
                    "[power] battery {}: {}{}, {} of {} mWh (design {}), {}{}",
                    b.path,
                    if b.model.is_empty() { "a battery" } else { b.model.as_str() },
                    percent.map(|p| alloc::format!(" at {p}%")).unwrap_or_default(),
                    b.remaining.map(|v| alloc::format!("{v}")).unwrap_or("?".into()),
                    b.full.map(|v| alloc::format!("{v}")).unwrap_or("?".into()),
                    b.design.map(|v| alloc::format!("{v}")).unwrap_or("?".into()),
                    b.state_text(),
                    b.rate.map(|r| alloc::format!(" at {r} mW")).unwrap_or_default(),
                ),
            }
        }
        if !self.looked {
            for (path, on) in self.adapters.iter().zip(&online) {
                let what = match on {
                    Some(true) => "plugged in",
                    Some(false) => "unplugged",
                    None => "says nothing (_PSR)",
                };
                println!("[power] AC adapter {path}: {what}");
            }
        }
        let now = acpi_battery::on_battery(&online, &read);
        self.seen = read;
        if now.is_some() && now != self.on_battery {
            let what = if now == Some(true) { abi::energy::SOURCE_BATTERY } else { abi::energy::SOURCE_MAINS };
            let done = system.is_some_and(|s| taaj::energy_info(s, what).is_ok());
            println!(
                "[power] the power source: {}{}",
                if now == Some(true) { "the battery" } else { "mains" },
                if done { " - told to the kernel" } else { " (not told: no system handle)" }
            );
            // backlight-2: each panel to its default for the new source,
            // unless the user moved it (acpi_backlight::default_after_change).
            if let Some(battery) = now {
                for i in 0..self.backlights.len() {
                    let (output, levels) = self.backlights[i].clone();
                    let moved = self.brightness_moved.iter().any(|o| *o == output);
                    let Some(level) = acpi_backlight::default_after_change(&levels, self.on_battery, battery, moved) else { continue };
                    let source = if battery { "the battery" } else { "mains" };
                    let (result, refused) = self.set_brightness(&output, &levels, level);
                    match result {
                        Ok(()) => println!("[power] backlight: {output}: {level}, the default on {source}"),
                        Err(error) => {
                            println!("[power] backlight: {output}: the default on {source} ({level}) failed ({error:?})");
                            self.say_refused(&output, &refused);
                        }
                    }
                }
            }
            self.on_battery = now;
        }
        // K159: the source and the charge, as changes, to the watchers.
        let summary = acpi_battery::summary(&self.seen, self.on_battery);
        for (kind, value) in acpi_battery::changes(self.summary.as_ref(), &summary) {
            self.told.push((kind, value, event_text(kind, value, &summary)));
        }
        self.act_on_charge(&summary);
        self.summary = Some(summary);
    }

    /// What `critical` says on this machine: the action, and what it
    /// then does here.
    fn critical_setting(&self) -> alloc::string::String {
        use acpi_lid::Action;
        let what = match self.critical_action {
            Action::Nothing => "nothing is done",
            Action::Suspend if self.can_suspend => "the machine is suspended to RAM (ACPI S3), switched off if still on a flat battery after",
            Action::Suspend => "this machine cannot suspend: switched off instead",
            Action::Hibernate => "init is asked to hibernate (with the keyring's key), switched off if no image is written",
            Action::SwitchOff => "the machine is switched off, through init",
        };
        alloc::format!("at {}% on battery: {} - {what}", power::BATTERY_CRITICAL, self.critical_action.word())
    }

    /// The batteries run down (K17, K246): warned, then after
    /// CRITICAL_GRACE (time to plug in or save) the action of
    /// `power.critical`, and switched off if the machine is still on a flat
    /// battery CRITICAL_GRACE after that. The order is
    /// `acpi_battery::Critical`'s, tested on the host.
    fn act_on_charge(&mut self, summary: &acpi_battery::Summary) {
        use acpi_battery::CriticalStep;
        use acpi_lid::Action;
        let action = self.critical_action;
        let Some(step) = self.critical.step(taaj::ticks(), summary, action, CRITICAL_GRACE) else { return };
        let percent = summary.percent;
        let seconds = CRITICAL_GRACE / abi::TICKS_PER_SECOND;
        match step {
            CriticalStep::Warn(Action::Nothing) => println!("[power] battery critical: {percent}% on battery - power.critical is nothing: nothing will be done"),
            CriticalStep::Warn(action) => {
                // The watchers were told the charge as it fell to the
                // level ("critical: save your work", `changes`) - not
                // told twice.
                println!("[power] battery critical: {percent}% on battery - {} in {seconds} s unless plugged in", action.word());
            }
            CriticalStep::CalledOff => println!("[power] battery critical: called off - {}", if summary.source == 2 { "charged over the level" } else { "on mains" }),
            CriticalStep::Act(Action::Suspend) if self.can_suspend => {
                println!("[power] battery critical: {percent}% - suspending");
                self.wants_suspend = true;
            }
            CriticalStep::Act(Action::Hibernate) => {
                println!("[power] battery critical: {percent}% - asking init to hibernate");
                self.to_init.push(power::HIBERNATE);
            }
            // Off as asked; or a suspend this machine cannot do; or
            // still on a flat battery after the action - each through
            // init, as the power button, so services stop and the disks
            // finish their writes.
            CriticalStep::Act(_) | CriticalStep::Escalate => {
                println!(
                    "[power] battery critical: {percent}% - switching off, through init{}",
                    if step == CriticalStep::Escalate { alloc::format!(" (still on battery {seconds} s after: {})", action.word()) } else { alloc::string::String::new() }
                );
                self.to_init.push(power::BUTTON);
            }
        }
    }

    /// The state as it is (K159), for a new watcher: each lid, the
    /// source and the charge, where known.
    fn state(&self) -> alloc::vec::Vec<(u8, u32, alloc::string::String)> {
        let mut state = alloc::vec::Vec::new();
        for (path, watch) in &self.lids {
            if let Some(open) = watch.open {
                state.push((power::EVENT_LID, u32::from(open), alloc::format!("lid {path}: {}", if open { "open" } else { "closed" })));
            }
        }
        if let Some(summary) = &self.summary {
            if summary.source != 0 {
                state.push((power::EVENT_SOURCE, u32::from(summary.source), event_text(power::EVENT_SOURCE, u32::from(summary.source), summary)));
            }
            if summary.percent != 255 {
                state.push((power::EVENT_BATTERY, u32::from(summary.percent), event_text(power::EVENT_BATTERY, u32::from(summary.percent), summary)));
            }
        }
        state
    }

    /// Each zone read, and what it calls for done: fans through their
    /// power resources, passive cooling through the kernel's profile
    /// (the saver held), and at `_CRT` init told to switch off - as the
    /// power button does, so the system stops cleanly.
    fn look(&mut self, system: Option<Handle>) {
        use acpi_thermal::{celsius, Action};
        self.query_ec(true);
        self.look_at_lids();
        self.look_at_batteries(system);
        let first = !self.looked;
        self.looked = true;
        for (path, policy) in self.zones.iter_mut() {
            let zone = acpi_thermal::read(&mut self.aml, path, &mut self.machine);
            let Some(t) = zone.temperature else {
                if first {
                    println!("[power] thermal: {path}: its temperature cannot be read (_TMP)");
                }
                continue;
            };
            if first {
                let trip = |name: &str, v: Option<u64>| v.map(|v| alloc::format!(", {name} {} °C", celsius(v))).unwrap_or_default();
                let mut active = alloc::string::String::new();
                for (x, (trip, fans)) in zone.active.iter().enumerate() {
                    active.push_str(&alloc::format!(", active {x} {} °C ({})", celsius(*trip), fans.join(" ")));
                }
                println!("[power] thermal: {path} at {} °C{}{}{}{active}", celsius(t), trip("critical", zone.critical), trip("hot", zone.hot), trip("passive", zone.passive));
            }
            for action in policy.step(&zone) {
                match action {
                    Action::SwitchOff => {
                        println!("[power] thermal: {path} at {} °C, at or over its critical {} °C - switching off, through init", celsius(t), zone.critical.map(celsius).unwrap_or_default());
                        self.told.push((power::EVENT_THERMAL, tenths(t), alloc::format!("thermal: {path} at {} °C, critical - switching off", celsius(t))));
                        self.to_init.push(power::BUTTON);
                    }
                    Action::Slow(on) => {
                        self.told.push((power::EVENT_THERMAL, tenths(t), alloc::format!("thermal: {path} at {} °C - passive cooling {}", celsius(t), if on { "on" } else { "off" })));
                        let what = if on { abi::energy::THERMAL_SLOW } else { abi::energy::THERMAL_NORMAL };
                        let done = system.is_some_and(|s| taaj::energy_info(s, what).is_ok());
                        println!(
                            "[power] thermal: {path} at {} °C - passive cooling {}{}",
                            celsius(t),
                            if on { "on: the CPU held at the saver profile" } else { "off: the profile as chosen again" },
                            if done { "" } else { " (not done: no system handle)" }
                        );
                    }
                    Action::Fan(device, on) => match acpi_thermal::set_fan(&mut self.aml, &device, on, &mut self.machine) {
                        Ok(ran) => println!("[power] thermal: {path} at {} °C - fan {device} {} ({ran})", celsius(t), if on { "on" } else { "off" }),
                        Err(error) => println!("[power] thermal: fan {device} could not be switched {} ({error:?})", if on { "on" } else { "off" }),
                    },
                }
            }
        }
    }
}

/// A temperature in ACPI's tenths of a kelvin as EVENT_THERMAL's
/// value: tenths of a degree Celsius, 0 for any below freezing (a
/// watcher is told of heat, never of cold).
fn tenths(dk: u64) -> u32 {
    dk.saturating_sub(2732).min(u64::from(u32::MAX)) as u32
}

/// The line a source or charge event is shown as.
fn event_text(kind: u8, value: u32, summary: &acpi_battery::Summary) -> alloc::string::String {
    match kind {
        power::EVENT_SOURCE if value == 2 => alloc::string::String::from("power: on battery"),
        power::EVENT_SOURCE => alloc::string::String::from("power: on mains"),
        _ => {
            let on_battery = summary.source == 2;
            let level = if !on_battery {
                ""
            } else if value <= u32::from(power::BATTERY_CRITICAL) {
                " - critical: save your work"
            } else if value <= u32::from(power::BATTERY_LOW) {
                " - low"
            } else {
                ""
            };
            alloc::format!("battery: {value}%{level}")
        }
    }
}

/// The programs watching (K159): each a channel power tells EVENTs on,
/// passed by init from "power.watch". A watcher whose end is closed is
/// forgotten; one whose queue is full (it does not read) misses that
/// event and is kept - power never waits for a watcher, except for a
/// holder before a suspend, and then for SUSPEND_WAIT_MS at most
/// (suspend-3).
struct Watchers(alloc::vec::Vec<Watcher>);

struct Watcher {
    channel: Handle,
    /// It sent HOLD (suspend-3): waited for before each suspend, by
    /// this name in the log.
    holds: Option<alloc::string::String>,
}

/// The most watchers: a desktop, a few applets, the tests.
const WATCHERS_MAX: usize = 16;

impl Watchers {
    fn tell(&mut self, kind: u8, value: u32, text: &str) {
        if self.0.is_empty() {
            return;
        }
        let mut out = [0u8; 256];
        // The text cut to fit (on a character's boundary).
        let mut text = text;
        while text.len() > out.len() - 6 {
            let mut end = text.len() - 1;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text = &text[..end];
        }
        let Some(n) = (protocols::power::Event { kind, value, text }).encode(&mut out) else { return };
        self.0.retain(|watcher| match taaj::send(watcher.channel, &out[..n], &[]) {
            Ok(()) | Err(taaj::Error::QueueFull) => true,
            Err(_) => {
                let _ = taaj::close(watcher.channel);
                false
            }
        });
    }

    /// What the watchers sent since the last look (suspend-3): HOLD
    /// marks one a holder; a READY from a round that had ended (it came
    /// too late) is dropped here, so it cannot answer the next round.
    /// Read when a suspend comes - nothing else is ever sent to power on
    /// these channels.
    fn read_holds(&mut self) {
        let mut message = [0u8; 128];
        self.0.retain_mut(|watcher| loop {
            if !matches!(taaj::object_wait_until(&[watcher.channel], taaj::ticks()), Ok(Some(_))) {
                return true;
            }
            let Ok((n, _)) = taaj::receive(watcher.channel, &mut message, &mut []) else {
                let _ = taaj::close(watcher.channel);
                return false; // closed
            };
            if let Some(hold) = protocols::power::Hold::decode(&message[..n]) {
                let name = if hold.name.is_empty() { "a watcher" } else { hold.name };
                watcher.holds = Some(alloc::string::String::from(name));
            }
        });
    }

    /// After EVENT_SUSPENDING is told (suspend-3): every holder's READY,
    /// waited for SUSPEND_WAIT_MS at most in all. What happened, for
    /// the log.
    fn wait_for_holders(&mut self) -> alloc::string::String {
        let holders: alloc::vec::Vec<usize> = (0..self.0.len()).filter(|&n| self.0[n].holds.is_some()).collect();
        if holders.is_empty() {
            return alloc::string::String::new();
        }
        let mut round = devices::suspend_hold::Round::new(holders.iter().copied(), taaj::ticks(), abi::TICKS_PER_SECOND);
        let mut message = [0u8; 128];
        while !round.over(taaj::ticks()) {
            let waiting: alloc::vec::Vec<usize> = round.waiting().to_vec();
            let channels: alloc::vec::Vec<Handle> = waiting.iter().map(|&n| self.0[n].channel).collect();
            let Ok(Some(at)) = taaj::object_wait_until(&channels, round.deadline()) else { break };
            let who = waiting[at];
            match taaj::receive(channels[at], &mut message, &mut []) {
                Ok((n, _)) if n == 1 && message[0] == power::READY => {
                    round.ready(who);
                }
                Ok(_) => {} // a second HOLD, or anything else: still waited for
                Err(_) => round.gone(who),
            }
        }
        let late: alloc::vec::Vec<&str> = round.waiting().iter().filter_map(|&n| self.0[n].holds.as_deref()).collect();
        if late.is_empty() {
            alloc::format!("{} of {} holders ready", holders.len(), holders.len())
        } else {
            alloc::format!(
                "{} of {} holders ready; not answered in {} ms, suspending anyway: {}",
                holders.len() - late.len(),
                holders.len(),
                power::SUSPEND_WAIT_MS,
                late.join(", ")
            )
        }
    }

    /// What the firmware's looks found, told in order; then what they
    /// found init must do, sent to init.
    fn tell_all(&mut self, firmware: Option<&mut Firmware>, requests: Handle) {
        if let Some(f) = firmware {
            for (kind, value, text) in core::mem::take(&mut f.told) {
                self.tell(kind, value, &text);
            }
            for message in core::mem::take(&mut f.to_init) {
                let _ = taaj::send(requests, &[message], &[]);
            }
        }
    }
}

fn start(described: Handle) -> Result<(Way, Option<Firmware>, Option<(u8, u8)>), &'static str> {
    let mut message = [0u8; 64];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let (n, count) = taaj::receive(described, &mut message, &mut handles).map_err(|_| "no description from init")?;
    let info = PowerInfo::from_bytes(&message[..n]).ok_or("a description that is not a PowerInfo")?;
    if count != info.handles() {
        return Err("a description without its handles");
    }
    match info.kind {
        power::PSCI => Ok((Way::Firmware(handles[0], "PSCI"), None, None)),
        power::SBI => Ok((Way::Firmware(handles[0], "SBI"), None, None)),
        power::ACPI => acpi_start(&info, &handles[..count]),
        _ => Err("a kind of power control this program does not know"),
    }
}

fn acpi_start(info: &PowerInfo, handles: &[Handle]) -> Result<(Way, Option<Firmware>, Option<(u8, u8)>), &'static str> {
    // The ports: every handle after the tables' - but the SCI's line,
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
    // The AML, mapped read-only (the handle allows nothing else): the
    // DSDT from the object's first byte, then the SSDTs (thermal-1), one
    // after another, each table's length in its header.
    let mut tables: alloc::vec::Vec<&[u8]> = alloc::vec::Vec::new();
    let size = taaj::memory_size(handles[0]).unwrap_or(0) as usize;
    let all: &'static [u8] = match taaj::memory_map(handles[0], false) {
        // SAFETY: the object's `size` bytes, mapped read-only for as
        // long as this program runs; nothing writes them.
        Ok(page) => unsafe { core::slice::from_raw_parts(page, size) },
        Err(_) => &[],
    };
    let dsdt_length = info.dsdt_length as usize;
    let types = match all.get(..dsdt_length) {
        Some(dsdt) => {
            tables.push(dsdt);
            acpi::sleep_type(dsdt, 5)
        }
        None => Err("the DSDT could not be read"),
    };
    // S3's (suspend-1), if the DSDT has \_S3 (QEMU's q35 only with
    // `-global ICH9-LPC.disable_s3=0`).
    let s3 = all.get(..dsdt_length).and_then(|dsdt| acpi::sleep_type(dsdt, 3).ok());
    let mut at = dsdt_length;
    for _ in 0..info.ssdts {
        let length = all.get(at + 4..at + 8).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
        let Some(table) = all.get(at..at + length).filter(|_| length >= 36) else {
            println!("[power] ACPI: the SSDT at {at} of the copy has a bad length ({length}): the rest are not read");
            break;
        };
        tables.push(table);
        at += length;
    }
    let ec_ports = (info.ec_data != 0).then_some((info.ec_data, info.ec_command));
    // The GPE blocks (gpe-1): GPE0's events from 0, GPE1's from its base.
    let mut blocks = alloc::vec::Vec::new();
    if info.gpe0_block != 0 {
        blocks.push(acpi_gpe::Block { port: info.gpe0_block, length: info.gpe0_length, base: 0 });
    }
    if info.gpe1_block != 0 {
        blocks.push(acpi_gpe::Block { port: info.gpe1_block, length: info.gpe1_length, base: u32::from(info.gpe1_base) });
    }
    let firmware = Firmware::load(&tables, ec_ports, blocks);
    let button = sci.and_then(|line| arm_button(info, &controls).map(|events| (events, line)));
    Ok((Way::Acpi(controls, types, button), firmware, s3))
}

/// What the devices' power methods did (devpower-2): a line, with any
/// that failed named.
fn say_done(when: &str, done: &acpi_power::Done) {
    if done.is_empty() {
        return;
    }
    let failed: alloc::vec::Vec<alloc::string::String> = done.iter().filter_map(|(path, m, e)| e.as_ref().map(|e| alloc::format!("{path}.{m} ({e:?})"))).collect();
    if failed.is_empty() {
        println!("[power] suspend: {when}, {} device power methods run", done.len());
    } else {
        println!("[power] suspend: {when}, {} device power methods run; failed: {}", done.len(), failed.join(", "));
    }
}

/// One line for a sleep's firmware steps (s3-steps-1): those run, and
/// those that failed - which stop nothing. Steps the firmware does not
/// have are not named; with none run, nothing is said.
fn say_steps(when: &str, ran: &[(acpi_sleep::Step, acpi_sleep::Ran)]) {
    let name = |step: &acpi_sleep::Step| alloc::format!("{}({})", step.path, step.argument);
    let run: alloc::vec::Vec<_> = ran.iter().filter(|(_, r)| matches!(r, acpi_sleep::Ran::Ran(_))).map(|(s, _)| name(s)).collect();
    let failed: alloc::vec::Vec<_> = ran.iter().filter_map(|(s, r)| match r {
        acpi_sleep::Ran::Failed(error) => Some(alloc::format!("{} ({error:?})", name(s))),
        _ => None,
    }).collect();
    if run.is_empty() && failed.is_empty() {
        return;
    }
    let or_none = |names: alloc::vec::Vec<alloc::string::String>| if names.is_empty() { alloc::string::String::from("none") } else { names.join(", ") };
    println!("[power] suspend: {when}: ran {}; failed: {} - going on", or_none(run), or_none(failed));
}

/// Suspends the machine to RAM (K18, suspend-1): `\_PTS(3)`, the
/// kernel's SUSPEND with S3's sleep types - and, back, what the sleep
/// lost put back: ACPI mode and the power button, `\_WAK(3)`, the GPEs,
/// the EC's state; then init told (abi::power::WOKE), which restarts
/// the drivers. Returns what to say: done, or why not.
/// `suspend` with the watchers told (K159): before, that the machine is
/// about to sleep - told, not waited for: no watcher can hold a suspend
/// back; after, what the wake found (a lid opened) and that it is back,
/// or that it did not sleep. Nothing is told where it cannot suspend at
/// all.
fn suspended(way: &Way, mut firmware: Option<&mut Firmware>, sleep: Option<(Handle, (u8, u8))>, requests: Handle, watchers: &mut Watchers) -> alloc::string::String {
    if sleep.is_some() {
        // suspend-3 (K158): who holds is read first, then everyone is
        // told, then the holders are waited for - at most
        // SUSPEND_WAIT_MS.
        watchers.read_holds();
        watchers.tell(power::EVENT_SUSPENDING, 0, "suspending to RAM");
        let waited = watchers.wait_for_holders();
        if !waited.is_empty() {
            println!("[power] suspend: {waited}");
        }
    }
    let said = suspend(way, firmware.as_deref_mut(), sleep, requests);
    if sleep.is_some() {
        let back = said.starts_with("suspend: slept");
        watchers.tell(power::EVENT_WOKE, u32::from(back), &said);
        watchers.tell_all(firmware, requests);
    }
    said
}

fn suspend(way: &Way, firmware: Option<&mut Firmware>, sleep: Option<(Handle, (u8, u8))>, requests: Handle) -> alloc::string::String {
    let Some((handle, types)) = sleep else {
        return alloc::string::String::from("suspend: this machine cannot (no \\_S3, or no FACS)");
    };
    let mut firmware = firmware;
    if let Some(f) = firmware.as_deref_mut() {
        // \_TTS(3) before anything (s3-steps-1): the firmware told a
        // sleep is coming while every device is still up.
        say_steps("starting", &acpi_sleep::run(&mut f.aml, &mut f.machine, &acpi_sleep::starting(3)));
        // The devices first (devpower-2): to D3, those that wake told
        // so and their GPEs enabled - the lid's, the button's - then
        // \_PTS and the indicator.
        let done = acpi_power::to_sleep(&mut f.aml, &mut f.machine, &f.powered, 3);
        say_done("before the sleep", &done);
        let wakes = acpi_power::wake_gpes(&f.powered, 3);
        // Each one's status cleared first (wake-why-1): what is set after
        // the wake is then this wake's (`acpi_wake`).
        for &n in &wakes {
            f.gpes.clear(&mut f.machine.ports, n);
        }
        let armed = wakes.iter().filter(|&&n| f.gpes.set_enabled(&mut f.machine.ports, n, true)).count();
        if !wakes.is_empty() {
            println!("[power] suspend: {armed} of {} wake GPEs enabled", wakes.len());
        }
        say_steps("entering", &acpi_sleep::run(&mut f.aml, &mut f.machine, &acpi_sleep::entering(3)));
    }
    // PM1's wake bits cleared (wake-why-1), as ACPI asks before SLP_EN:
    // read again after the wake, they say what woke it this time.
    #[cfg(target_arch = "x86_64")]
    let events = match way {
        Way::Acpi(_, _, Some((events, _))) => Some(*events),
        _ => None,
    };
    #[cfg(target_arch = "x86_64")]
    if let Some(events) = &events {
        acpi::clear_wake_status(&mut Ports, events);
    }
    println!("[power] suspend: to S3 (sleep type {}/{})", types.0, types.1);
    taaj::sleep(SAID);
    let slept = match taaj::suspend(handle, types) {
        Ok(slept) => slept,
        Err(error) => {
            // Not asleep: the firmware is told the machine is awake.
            if let Some(f) = firmware.as_deref_mut() {
                say_steps("not asleep after all", &acpi_sleep::run(&mut f.aml, &mut f.machine, &acpi_sleep::leaving(3)));
                let done = acpi_power::to_wake(&mut f.aml, &mut f.machine, &f.powered);
                say_done("not asleep after all", &done);
                f.gpes.rearm(&mut f.machine.ports);
                let back: alloc::vec::Vec<_> = acpi_sleep::working().into_iter().chain(acpi_sleep::ended()).collect();
                say_steps("not asleep after all", &acpi_sleep::run(&mut f.aml, &mut f.machine, &back));
            }
            return alloc::format!("suspend: the kernel did not ({error:?})");
        }
    };
    println!("[power] suspend: awake after {slept} s");
    // Why (wake-why-1, K18): PM1 status and the GPEs' read now, before
    // anything clears them - arming the button again clears PWRBTN_STS,
    // `rearm` every GPE's status.
    #[cfg(target_arch = "x86_64")]
    let pm1 = events.as_ref().map(|events| acpi::wake_status(&mut Ports, events));
    #[cfg(not(target_arch = "x86_64"))]
    let pm1: Option<u16> = None;
    let why = match firmware.as_deref_mut() {
        Some(f) => {
            let set = f.gpes.set_status(&mut f.machine.ports);
            let wakes: alloc::vec::Vec<(u32, alloc::string::String)> = f.powered.iter().filter_map(|d| d.wake.map(|(gpe, _)| (gpe, d.path.clone()))).collect();
            acpi_wake::reason(pm1, &set, &wakes, &acpi_power::wake_gpes(&f.powered, 3))
        }
        None => acpi_wake::reason(pm1, &[], &[], &[]),
    };
    println!("[power] woke by: {}", why.describe());
    #[cfg(target_arch = "x86_64")]
    if let Way::Acpi(controls, _, button) = way {
        // The chipset was reset: ACPI mode and the button again.
        match acpi::enable_acpi_mode(&mut Ports, controls) {
            Ok(()) => {
                if let Some((events, _)) = button {
                    acpi::arm_power_button(&mut Ports, events);
                }
            }
            Err(why) => println!("[power] suspend: after the wake, {why}"),
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = way;
    if let Some(f) = firmware {
        // "Waking" and \_WAK(3) (s3-steps-1), and what \_WAK says went
        // wrong, if anything.
        let left = acpi_sleep::run(&mut f.aml, &mut f.machine, &acpi_sleep::leaving(3));
        say_steps("waking", &left);
        if let Some(trouble) = left.iter().find_map(|(step, ran)| match ran {
            acpi_sleep::Ran::Ran(value) if acpi_sleep::is_wak(step) => acpi_sleep::wake_trouble(value),
            _ => None,
        }) {
            println!("[power] suspend: \\_WAK says {trouble}");
        }
        let gpes = f.gpes.rearm(&mut f.machine.ports);
        say_steps("working", &acpi_sleep::run(&mut f.aml, &mut f.machine, &acpi_sleep::working()));
        let done = acpi_power::to_wake(&mut f.aml, &mut f.machine, &f.powered);
        say_done("after the wake", &done);
        say_steps("ended", &acpi_sleep::run(&mut f.aml, &mut f.machine, &acpi_sleep::ended()));
        // The EC was reset with the rest: its handshake state and any
        // count of timeouts start again.
        if let Some(ec) = f.machine.ec.as_mut() {
            *ec = acpi_ec::Ec::new(ec.data, ec.command);
        }
        f.ec_dead_said = false;
        println!("[power] suspend: ACPI mode, the button, {gpes} GPEs and the EC put back");
        // The lid was opened (or the button pressed): read now.
        f.look_at_lids();
    }
    let _ = taaj::send(requests, &[power::WOKE], &[]);
    alloc::format!("suspend: slept {slept} s, and back")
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
fn act(way: &Way, firmware: Option<&mut Firmware>, request: u8) -> &'static str {
    #[cfg(not(target_arch = "x86_64"))]
    let _ = firmware; // AArch64's way is PSCI, through the kernel: no AML
    match (way, request) {
        #[cfg(target_arch = "x86_64")]
        (Way::Acpi(controls, Ok(types), _), power::OFF) => {
            // "Prepare to sleep", S5 (K13): ACPI has the OS run \_PTS
            // before it enters any sleep state, off included - firmware
            // saves state or sets a LED there. Its failure is said and
            // does not stop the switch off.
            if let Some(f) = firmware {
                match acpi_sleep::prepare(&mut f.aml, &mut f.machine, 5) {
                    acpi_sleep::Prepared::Ran => println!("[power] switching off: \\_PTS(5) run"),
                    acpi_sleep::Prepared::Failed(error) => println!("[power] switching off: \\_PTS(5) failed ({error:?}) - going on"),
                    acpi_sleep::Prepared::NotThere => {}
                }
            }
            println!("[power] switching off: sleep type {}/{} into PM1 control (ACPI S5)", types.0, types.1);
            taaj::sleep(SAID);
            acpi::switch_off(&mut Ports, controls, *types)
        }
        (Way::Acpi(_, Err(why), _), power::OFF) => why,
        #[cfg(target_arch = "x86_64")]
        (Way::Acpi(controls, _, _), power::RESET) => {
            println!("[power] resetting: {:#x} into port {:#x}", controls.reset_value, controls.reset_port);
            taaj::sleep(SAID);
            acpi::reset(&mut Ports, controls)
        }
        (Way::Firmware(handle, name), power::OFF | power::RESET) => {
            println!("[power] {} ({name})", if request == power::OFF { "switching off" } else { "resetting" });
            taaj::sleep(SAID);
            match taaj::power(*handle, request) {
                Ok(()) | Err(_) => "the firmware refused",
            }
        }
        _ => "an unknown request",
    }
}

/// How long power waits for settingsd's answer, once, at its start
/// (lid-setting-1): settingsd answers late while it reads /etc from the
/// disk, and power must not stand still meanwhile - init's watchdog asks
/// it, and the button must work. Half a second, then the default.
const SETTINGS_WAIT_TICKS: u64 = abi::TICKS_PER_SECOND / 2;

/// One request to settingsd on "settings": answered OK and text, or None
/// - refused, no such setting, or not answered in SETTINGS_WAIT_TICKS.
fn ask_settings(settings: Handle, op: u8, text: &str, also: Option<Handle>) -> Option<alloc::vec::Vec<u8>> {
    let (answer, theirs) = taaj::channel_create().ok()?;
    let mut request = alloc::vec![op];
    request.extend_from_slice(text.as_bytes());
    let mut handles = alloc::vec![theirs];
    handles.extend(also);
    if taaj::send(settings, &request, &handles).is_err() {
        for handle in handles {
            let _ = taaj::close(handle);
        }
        let _ = taaj::close(answer);
        return None;
    }
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + SETTINGS_WAIT_TICKS);
    let _ = taaj::close(answer);
    match got {
        Ok((n, _)) if n >= 1 && reply[0] == abi::settings::OK => Some(reply[1..n].to_vec()),
        _ => None,
    }
}

/// How soon power looks for settingsd again after it went (it is
/// restarted by init), and the most it waits between looks: each look
/// may stand power still for up to two SETTINGS_WAIT_TICKS, so they
/// grow apart while settingsd stays away (power-setting-2).
const SETTINGS_RETRY_FIRST: u64 = LOOK_TICKS;
const SETTINGS_RETRY_MOST: u64 = 60 * abi::TICKS_PER_SECOND;

/// power's two settings in settingsd (power-setting-2): what closing the
/// lid does (`power.lid`, lid-setting-1) and what the power button does
/// (`power.button`). Watched with one watch of "power.", first, then
/// read - in that order, so a change made between the two is not lost.
struct Settings {
    /// The channel the changes come on; None while settingsd is away.
    events: Option<Handle>,
    /// The button's action. (The lid's is the Firmware's: the lids are.)
    button: acpi_lid::Action,
    /// While settingsd is away: when to look again, the gap doubling
    /// (`acpi_lid::Retry`, host-tested).
    retry: acpi_lid::Retry,
}

impl Settings {
    fn new() -> Settings {
        Settings { events: None, button: acpi_lid::BUTTON_DEFAULT, retry: acpi_lid::Retry::new(SETTINGS_RETRY_FIRST, SETTINGS_RETRY_MOST) }
    }

    /// The watch, and both settings as they are now. False without
    /// settingsd: the defaults (and `lid ACTION`) only.
    fn watch(&mut self, firmware: Option<&mut Firmware>) -> bool {
        // The names channel is power.service's fourth grant (a service's
        // handles come in its grants' order, not flagged like a program's).
        let Some(registry) = taaj::startup_handle(3) else { return false };
        let Ok(settings) = taaj::services::Services::new(registry).lookup("settings") else { return false };
        let Ok((events, theirs)) = taaj::channel_create() else {
            let _ = taaj::close(settings);
            return false;
        };
        // Unanswered in time (settingsd still starting - one CPU, a slow
        // disk): looked for again later, as when it has gone. Kept, the
        // watch would be taken when settingsd got to it, but the reads
        // below would not have been answered either, and a watch says
        // only what changes after it - so a kept `power.button` stayed
        // at the default until it was changed again (hibernate-user64,
        // k245-user-1).
        if ask_settings(settings, abi::settings::WATCH, acpi_lid::PREFIX, Some(theirs)).is_none() {
            let _ = taaj::close(events);
            let _ = taaj::close(settings);
            if !self.retry.waiting() {
                self.retry.gone(taaj::ticks());
            }
            println!("[power] settingsd did not answer the watch of {}* in time - the defaults until it does; looking again in {} s", acpi_lid::PREFIX, self.retry.gap() / abi::TICKS_PER_SECOND);
            return false;
        }
        let mut firmware = firmware;
        for name in [acpi_lid::SETTING, acpi_lid::BUTTON_SETTING, acpi_battery::CRITICAL_SETTING] {
            if let Some(value) = ask_settings(settings, abi::settings::GET, name, None) {
                let line = alloc::format!("{name}={}", core::str::from_utf8(&value).unwrap_or(""));
                // Said once by the caller, as it then is.
                self.take(&line, firmware.as_deref_mut(), false);
            }
        }
        let _ = taaj::close(settings);
        self.events = Some(events);
        self.retry.back();
        true
    }

    /// A `name=value` line: set and said if it is one of power's, a word
    /// that is no action said and ignored.
    fn take(&mut self, line: &str, firmware: Option<&mut Firmware>, say: bool) {
        const NO_ACTION: &str = "is no action (nothing, suspend, hibernate or off)";
        if let Some(lid) = acpi_lid::from_setting(line) {
            // Read on every machine; used only where there is a lid.
            let Some(f) = firmware.filter(|f| !f.lids.is_empty()) else { return };
            match lid {
                Some(action) => {
                    f.lid_action = action;
                    if say {
                        println!("[power] lid: {} - {}", acpi_lid::SETTING, f.lid_setting());
                    }
                }
                None => println!("[power] lid: {line:?} {NO_ACTION}: kept at {}", f.lid_action.word()),
            }
        } else if let Some(critical) = acpi_battery::critical_from_setting(line) {
            // As the lid's: read on every machine, used where there are
            // batteries.
            let Some(f) = firmware.filter(|f| !f.batteries.is_empty()) else { return };
            match critical {
                Some(action) => {
                    f.critical_action = action;
                    if say {
                        println!("[power] battery: {} - {}", acpi_battery::CRITICAL_SETTING, f.critical_setting());
                    }
                }
                None => println!("[power] battery: {line:?} {NO_ACTION}: kept at {}", f.critical_action.word()),
            }
        } else if let Some(button) = acpi_lid::button_from_setting(line) {
            match button {
                Some(action) => {
                    self.button = action;
                    if say {
                        println!("[power] button: {} - on a press: {}", acpi_lid::BUTTON_SETTING, action.word());
                    }
                }
                None => println!("[power] button: {line:?} {NO_ACTION}: kept at {}", self.button.word()),
            }
        }
    }

    /// A change from settingsd. False when its channel has gone.
    fn changed(&mut self, firmware: Option<&mut Firmware>) -> bool {
        let Some(events) = self.events else { return false };
        let mut event = [0u8; 1 + abi::settings::NAME_MAX + 1 + abi::settings::VALUE_MAX];
        let Ok((n, _)) = taaj::receive(events, &mut event, &mut []) else { return false };
        if n >= 1 && event[0] == abi::settings::CHANGED {
            let line = alloc::string::String::from_utf8_lossy(&event[1..n]).into_owned();
            self.take(&line, firmware, true);
        }
        true
    }

    /// settingsd has gone (its end of the channel closed - init restarts
    /// it): let go, and look again soon. Its watches were its own, so a
    /// new settingsd knows nothing of power's (power-setting-2; until
    /// then power watched no more, lid-setting-1's journal).
    fn gone(&mut self, why: &str) {
        if let Some(events) = self.events.take() {
            let _ = taaj::close(events);
        }
        println!("[power] settingsd {why} - {}* not watched; looking again in {} s", acpi_lid::PREFIX, self.retry.gap() / abi::TICKS_PER_SECOND);
        self.retry.gone(taaj::ticks());
    }

    /// Time to look again: done, and the gap doubled if it failed.
    fn retry(&mut self, firmware: Option<&mut Firmware>) {
        if self.retry.due(taaj::ticks()) {
            if self.watch(firmware) {
                println!("[power] settingsd is back: {}* watched again", acpi_lid::PREFIX);
            } else {
                self.retry.failed(taaj::ticks());
            }
        }
    }
}

/// What a press of the power button does (power-setting-2), as
/// `power.button` says. "off" as before: told init once (it is switching
/// off). The others may be asked again on the next press. A press within
/// WAKE_PRESS_TICKS of a wake is the press that woke the machine - its
/// status is cleared when the button is armed again after the wake, but
/// should it still come, it must not suspend the machine again at once.
const WAKE_PRESS_TICKS: u64 = abi::TICKS_PER_SECOND;

fn on_press(action: acpi_lid::Action, firmware: Option<&mut Firmware>, woke_at: Option<u64>, told: &mut bool, watchers: &mut Watchers, requests: Handle) {
    use acpi_lid::Action;
    match action {
        Action::SwitchOff if !*told => {
            println!("[power] the power button was pressed - telling init");
            watchers.tell(power::EVENT_BUTTON, 0, "the power button was pressed: switching off");
            *told = taaj::send(requests, &[power::BUTTON], &[]).is_ok();
        }
        Action::SwitchOff => {}
        Action::Suspend if woke_at.is_some_and(|at| taaj::ticks() < at + WAKE_PRESS_TICKS) => {
            println!("[power] the power button was pressed - the press that woke the machine: not suspending again");
        }
        Action::Suspend => match firmware.filter(|f| f.can_suspend) {
            Some(f) => {
                println!("[power] the power button was pressed - power.button is suspend: suspending");
                watchers.tell(power::EVENT_BUTTON, 0, "the power button was pressed: suspending");
                f.wants_suspend = true;
            }
            None => println!("[power] the power button was pressed - power.button is suspend, which this machine cannot: nothing is done"),
        },
        Action::Hibernate => {
            println!("[power] the power button was pressed - power.button is hibernate: asking init");
            watchers.tell(power::EVENT_BUTTON, 0, "the power button was pressed: hibernating");
            let _ = taaj::send(requests, &[power::HIBERNATE], &[]);
        }
        Action::Nothing => {
            println!("[power] the power button was pressed - power.button is nothing: nothing is done");
            watchers.tell(power::EVENT_BUTTON, 0, "the power button was pressed: nothing is done");
        }
    }
}

/// Each processor's `_CST`, said: its states, or why they could not be
/// read; and how many processors had none (QEMU's have none).
///
/// Then (K157, idle-states-1) the kernel is handed them: one table for
/// every CPU, from the first processor's `_CST` - only if every
/// processor with one has the same (per-CPU tables are a later step).
/// What the kernel may not do (a port read) is left out here and said;
/// what this CPU cannot do the kernel refuses, and its log says why.
/// The processors' performance states (K157's P-states, pss-1): each
/// one's `_PSS`, `_PCT` and `_PPC`, read and said - only said: which
/// speed a CPU runs at is a policy to agree with Track A before anything
/// reaches the kernel. Processors with the same states are said once.
fn say_pstates(f: &mut Firmware, system: Option<Handle>) {
    let cpus = acpi_cstate::processors(&mut f.aml, &mut f.machine);
    let mut without = 0;
    let mut said: alloc::vec::Vec<acpi_pstate::PStates> = alloc::vec::Vec::new();
    let mut tables: alloc::vec::Vec<Result<(alloc::vec::Vec<u8>, u64), alloc::string::String>> = alloc::vec::Vec::new();
    let mut software = false;
    for path in &cpus {
        match acpi_pstate::read(&mut f.aml, path, &mut f.machine) {
            Some(Ok(states)) => {
                if !said.contains(&states) {
                    println!("[power] P-states of {path}: {}", acpi_pstate::describe(&states));
                    said.push(states.clone());
                }
                tables.push(acpi_pstate::kernel_table(&states));
                // pss-2: a domain coordinated by software (SW_ALL,
                // SW_ANY) needs one request for all its CPUs - a later
                // step; a `_PSD` that cannot be read is treated so too.
                match acpi_pstate::read_psd(&mut f.aml, path, &mut f.machine) {
                    None => {}
                    Some(Ok(d)) if d.per_cpu() => {}
                    Some(Ok(_)) => software = true,
                    Some(Err(why)) => {
                        println!("[power] P-states of {path}: {why}");
                        software = true;
                    }
                }
            }
            Some(Err(why)) => println!("[power] P-states of {path}: could not be read ({why})"),
            None => without += 1,
        }
    }
    if without > 0 {
        println!("[power] P-states: {without} of {} processors have no _PSS", cpus.len());
    }
    // pss-2: handed to the kernel - one table for every CPU, the same
    // in every processor's `_PSS`, coordinated by the hardware.
    let Some(first) = tables.first() else { return };
    let (table, limit) = match first {
        Ok(t) => t,
        Err(why) => {
            println!("[power] P-states: not handed over - {why}");
            return;
        }
    };
    if tables.iter().any(|t| t != first) {
        println!("[power] P-states: the processors' _PSS differ - none handed to the kernel (one table per CPU is a later step)");
        return;
    }
    if software {
        println!("[power] P-states: software-coordinated domains (_PSD) - a later step; not handed over");
        return;
    }
    let Some(system) = system else { return };
    match taaj::perf_states(system, table, *limit) {
        Ok(n) if n & abi::perf::HWP != 0 => println!("[power] P-states: the CPU chooses its own speed (HWP) - _PSS not used; _PPC made its maximum (ratio {})", n & 0xFF),
        Ok(n) => println!("[power] P-states: the kernel took {n} states for every CPU, the fastest allowed {limit}"),
        Err(taaj::Error::NotFound) => println!("[power] P-states: not handed over - the kernel cannot set this CPU's speed (not Intel's EIST, or a virtual machine)"),
        Err(taaj::Error::AccessDenied) => println!("[power] P-states: not handed over - power's system handle has no POWER right (power.service's grant)"),
        Err(error) => println!("[power] P-states: the kernel refused them ({error:?})"),
    }
}

fn say_cstates(f: &mut Firmware, system: Option<Handle>) {
    let cpus = acpi_cstate::processors(&mut f.aml, &mut f.machine);
    let mut without = 0;
    let mut tables: alloc::vec::Vec<alloc::vec::Vec<u8>> = alloc::vec::Vec::new();
    for path in &cpus {
        match acpi_cstate::read(&mut f.aml, path, &mut f.machine) {
            Some(Ok(states)) if !states.is_empty() => {
                println!("[power] C-states of {path}: {}", acpi_cstate::describe(&states));
                let (table, dropped) = acpi_cstate::kernel_table(&states);
                if tables.is_empty() {
                    for why in dropped {
                        println!("[power] C-states: left out - {why}");
                    }
                }
                tables.push(table);
            }
            Some(Ok(_)) => println!("[power] C-states of {path}: _CST has none"),
            Some(Err(why)) => println!("[power] C-states of {path}: _CST could not be read ({why})"),
            None => without += 1,
        }
    }
    if without > 0 {
        println!("[power] C-states: {without} of {} processors have no _CST", cpus.len());
    }
    let Some(first) = tables.first() else { return };
    if tables.iter().any(|t| t != first) {
        println!("[power] C-states: the processors' _CST differ - none handed to the kernel (one table per CPU is a later step)");
        return;
    }
    let Some(system) = system else { return };
    match taaj::idle_states(system, first) {
        Ok(n) => println!("[power] C-states: the kernel took {n} states for every CPU"),
        Err(taaj::Error::AccessDenied) => println!("[power] C-states: not handed over - power's system handle has no POWER right (power.service's grant)"),
        Err(error) => println!("[power] C-states: the kernel refused them ({error:?})"),
    }
}

fn main() -> i64 {
    let (Some(requests), Some(described)) = (taaj::startup_handle(0), taaj::startup_handle(1)) else {
        println!("[power] started without its handles");
        return 1;
    };
    // The system's handle (thermal-1): the profile held at the saver
    // for passive cooling - and the power source (battery-1).
    let system = taaj::startup_handle(2);
    let (way, mut firmware, s3) = match start(described) {
        Ok(started) => started,
        Err(why) => {
            println!("[power] {why} - cannot switch off or reset");
            return 2;
        }
    };
    // \_S5 and \_S3 as the interpreter evaluates them (K13): a method,
    // names in the package, an SSDT's - what the byte scan of the DSDT
    // cannot read. The scan's answer is kept where the interpreter has
    // none, and a disagreement is said: the interpreter's is used.
    let (way, s3) = match way {
        Way::Acpi(controls, scanned, button) => {
            let mut by_aml = |state| firmware.as_mut().map_or(Err("no AML"), |f| acpi_sleep::sleep_types(&mut f.aml, &mut f.machine, state));
            let (types, said) = acpi_sleep::choose(by_aml(5), scanned);
            if let Some(text) = said {
                println!("[power] \\_S5: {text}");
            }
            let (s3, said) = acpi_sleep::choose(by_aml(3), s3.ok_or("no \\_S3"));
            if let Some(text) = said {
                println!("[power] \\_S3: {text}");
            }
            (Way::Acpi(controls, types, button), s3.ok())
        }
        other => (other, s3),
    };
    match &way {
        Way::Acpi(controls, types, button) => {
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
        Way::Firmware(_, "PSCI") => println!("[power] PSCI: SYSTEM_OFF and SYSTEM_RESET; ready"),
        Way::Firmware(_, name) => println!("[power] {name}: off and reset; ready"),
    }
    // S3's handle (suspend-1): a second message on the description
    // channel, after the first, when the kernel found a FACS. Init
    // sends both before this runs - so a short wait is enough.
    let mut sleep_handle = None;
    if matches!(way, Way::Acpi(..)) && matches!(taaj::object_wait_until(&[described], taaj::ticks() + 10), Ok(Some(0))) {
        let mut said = [0u8; 8];
        let mut handles = [0u64; 1];
        if let Ok((n, 1)) = taaj::receive(described, &mut said, &mut handles) {
            if &said[..n] == b"sleep" {
                sleep_handle = Some(handles[0]);
            }
        }
    }
    let sleep = sleep_handle.zip(s3);
    match (sleep_handle, s3) {
        (Some(_), Some((a, b))) => println!("[power] suspend: S3 is sleep type {a}/{b} (\\_S3)"),
        (None, Some(_)) => println!("[power] suspend: the DSDT has \\_S3, but the kernel found no FACS - no S3"),
        (_, None) if matches!(way, Way::Acpi(..)) => println!("[power] suspend: no \\_S3 in the DSDT - this machine does not offer S3"),
        _ => {}
    }
    if let Some(f) = firmware.as_mut() {
        f.can_suspend = sleep.is_some();
    }
    let mut button = match &way {
        Way::Acpi(_, _, Some((events, line))) => Some((*events, *line)),
        _ => None,
    };
    if let Some(f) = firmware.as_ref() {
        println!("[power] ACPI: the firmware's AML loaded ({} names); {} thermal zones, {} batteries, {} AC adapters", f.aml.names().count(), f.zones.len(), f.batteries.len(), f.adapters.len());
    }
    // The processors' idle states (cst-1, K157's first step): read and
    // said. Using them is the kernel's idle loop's - the next step.
    if let Some(f) = firmware.as_mut() {
        say_cstates(f, system);
        say_pstates(f, system);
    }
    // What the lid and the button do (lid-setting-1, power-setting-2):
    // `power.lid` and `power.button` in settingsd, read now and watched -
    // on a machine with a lid or a button.
    let mut settings = Settings::new();
    if button.is_some() || firmware.as_ref().is_some_and(|f| !f.lids.is_empty() || !f.batteries.is_empty()) {
        if !settings.watch(firmware.as_mut()) && !settings.retry.waiting() {
            println!("[power] no settings service: the defaults");
        }
        if let Some(f) = firmware.as_ref().filter(|f| !f.lids.is_empty()) {
            println!("[power] lid: {} - {}", acpi_lid::SETTING, f.lid_setting());
        }
        if button.is_some() {
            println!("[power] button: {} - on a press: {}", acpi_lid::BUTTON_SETTING, settings.button.word());
        }
        if let Some(f) = firmware.as_ref().filter(|f| !f.batteries.is_empty()) {
            println!("[power] battery: {} - {}", acpi_battery::CRITICAL_SETTING, f.critical_setting());
        }
    }
    // When the machine last woke (power-setting-2: the press that woke it).
    let mut woke_at = None;
    // Told init of a press: once is enough - it is switching off.
    let mut told = false;
    let mut message = [0u8; 32];
    let mut watchers = Watchers(alloc::vec::Vec::new());
    let mut next_look = taaj::ticks();
    // USB selective suspend's policy (usb-suspend-1, K83): to each bus
    // over its `usb.power` - the first controller's usb on handle 4, the
    // second's (usb2) on handle 5 (k83-usb-two-1; before it, the second
    // controller's devices were never suspended) - at the start and every
    // minute: a bus started again hears it within a minute, and suspends
    // nothing meanwhile. Step 1: only devices no class driver took, after
    // 2 s.
    let usb_policy = [(taaj::startup_handle(devices::usb_power::POWER_HANDLES[0]), "the bus"), (taaj::startup_handle(devices::usb_power::POWER_HANDLES[1]), "the second controller's bus")];
    let mut next_usb_policy = taaj::ticks();
    // The policy last said for each bus: said again when it changes.
    let mut usb_policy_said = [None; 2];
    let mut disk_profile = DiskProfile::new(system);
    // device-idle-3: the profile USB's policy came from last - kept
    // while passive cooling hides the chosen one; balanced (step 1, as
    // before) until one is read.
    let mut usb_profile = &devices::power::PROFILES[1];
    loop {
        if disk_profile.look(system) {
            next_usb_policy = taaj::ticks();
        }
        if taaj::ticks() >= next_usb_policy {
            // The profile's own (device-idle-3): read at each sending,
            // so a change reaches the bus within the minute - at once
            // where the disks' look saw it.
            if let Some(profile) = system.and_then(devices_profile) {
                usb_profile = profile;
            }
            let policy = devices::usb_power::Policy::for_profile(usb_profile);
            for (n, (channel, which)) in usb_policy.iter().enumerate() {
                // QueueFull (the bus not reading) or no bus - with one
                // controller init closed usb2's end: tried again at the
                // next minute, quietly. Each said when it first went, and again when
                // the policy changes (device-idle-3: a profile change).
                if let Some(channel) = *channel {
                    if taaj::send(channel, &policy.encode(), &[]).is_ok() && usb_policy_said[n] != Some(policy) {
                        println!("[power] USB selective suspend: {} (sent to {which})", policy.describe());
                        usb_policy_said[n] = Some(policy);
                    }
                }
            }
            next_usb_policy = taaj::ticks() + 60 * abi::TICKS_PER_SECOND;
        }
        // What the firmware's methods notified since the last turn - an
        // SCI's, an EC query's, a look's, a suspend's (cpu-notify-1):
        // the processors' changes acted on, the rest dropped, the list
        // emptied (it used to grow for as long as power ran).
        if let Some(f) = firmware.as_mut() {
            f.on_notices(system);
        }
        // The thermal zones (thermal-1), the batteries and adapters
        // (battery-1), every LOOK_TICKS, between requests and presses.
        let watching = firmware.as_ref().is_some_and(Firmware::watching);
        if watching && taaj::ticks() >= next_look {
            if let Some(f) = firmware.as_mut() {
                f.look(system);
            }
            watchers.tell_all(firmware.as_mut(), requests);
            next_look = taaj::ticks() + LOOK_TICKS;
        }
        // A lid closed with the setting at suspend (suspend-1).
        if firmware.as_ref().is_some_and(|f| f.wants_suspend) {
            if let Some(f) = firmware.as_mut() {
                f.wants_suspend = false;
            }
            let said = suspended(&way, firmware.as_mut(), sleep, requests, &mut watchers);
            println!("[power] {said}");
            woke_at = Some(taaj::ticks());
            continue;
        }
        settings.retry(firmware.as_mut());
        let deadline = if watching { next_look } else { u64::MAX };
        let deadline = settings.retry.wake(deadline);
        // ... and the USB policy's next sending (usb-suspend-1).
        let deadline = if usb_policy.iter().any(|(channel, _)| channel.is_some()) { deadline.min(next_usb_policy) } else { deadline };
        // ... and the disks' next look at the profile (device-idle-2).
        let deadline = deadline.min(disk_profile.deadline());
        // The SCI and the settings' changes as well as requests: whichever
        // comes. (`waits`: requests first, then the SCI's line, then
        // the setting's channel - each only when there.)
        let mut waits = alloc::vec![requests];
        waits.extend(button.as_ref().map(|(_, line)| *line));
        waits.extend(settings.events);
        if waits.len() > 1 || settings.retry.waiting() {
            let line = button.as_ref().map(|(_, line)| *line);
            match taaj::object_wait_until(&waits, deadline) {
                Ok(None) => continue,
                Ok(Some(i)) if Some(waits[i]) == settings.events => {
                    if !settings.changed(firmware.as_mut()) {
                        settings.gone("has gone");
                    }
                    continue;
                }
                Ok(Some(i)) if Some(waits[i]) == line => {
                    let Some((events, line)) = button else { continue };
                    let _ = taaj::interrupt_wait(line); // taken: it fired
                    // The SCI is shared: the button (PM1's fixed event)
                    // and the GPEs (gpe-1) - each looked at.
                    if pressed(&events) {
                        // power.* not watched (settingsd did not answer
                        // in time, or has gone): `settings.button` is the
                        // default, not what the machine was set to - so
                        // look now, before acting, rather than at the
                        // next retry. full-1218's hibernate-user64: the
                        // press came 2 s before the retry, with settingsd
                        // already up, and switched the machine off where
                        // power.button said hibernate (full-1218-mak-fix-1,
                        // k245-user-1's bug 6's sibling). Still unanswered:
                        // the default, as before - the button must work.
                        if settings.events.is_none() && settings.watch(firmware.as_mut()) {
                            println!("[power] settingsd is back (looked at the press): {}* watched again", acpi_lid::PREFIX);
                        }
                        on_press(settings.button, firmware.as_mut(), woke_at, &mut told, &mut watchers, requests);
                    }
                    if let Some(f) = firmware.as_mut() {
                        f.on_sci();
                    }
                    watchers.tell_all(firmware.as_mut(), requests);
                    continue;
                }
                Ok(Some(_)) => {}
                // The line cannot be waited on: said, and on without the
                // button - switching off and resetting still work. (It
                // used to end here, silently, and be restarted for ever.)
                Err(error) if button.is_some() => {
                    println!("[power] cannot wait for the power button ({error:?}): it is not watched");
                    button = None;
                    continue;
                }
                // Only the settings' channel left to blame: let go of it.
                Err(error) => {
                    settings.gone(&alloc::format!("cannot be waited for ({error:?})"));
                    continue;
                }
            }
        }
        // Only requests to wait for: until the deadline, if there is one
        // (a look, the settings' retry, the USB policy), else for ever.
        if waits.len() == 1 && deadline != u64::MAX && matches!(taaj::object_wait_until(&[requests], deadline), Ok(None)) {
            continue;
        }
        let mut handles = [0u64; 1];
        let Ok((n, count)) = taaj::receive(requests, &mut message, &mut handles) else {
            return 0; // init has gone: nobody can ask any more
        };
        // WATCH (K159), from a program on "power.watch", passed on by
        // init with the program's channel: told the state now, then each
        // change. No answer: the events are the answer.
        if n == 1 && message[0] == power::WATCH && count == 1 {
            // Those whose program has gone dropped first: their channel's
            // peer closed, which `read_holds` finds (a wait is ready on
            // it, and the receive fails). Before, a watcher stayed until
            // a send to it failed - so a program init started again (it
            // watches again at once) was counted twice, and as a holder
            // twice (TheJat-WSL's mailbox 27). A HOLD read here is taken
            // as at a suspend; nothing else is sent on these channels.
            let before = watchers.0.len();
            watchers.read_holds();
            if watchers.0.len() < before {
                println!("[power] {} watcher(s) gone: dropped", before - watchers.0.len());
            }
            if watchers.0.len() >= WATCHERS_MAX {
                println!("[power] a watcher refused: {WATCHERS_MAX} already");
                let _ = taaj::close(handles[0]);
                continue;
            }
            watchers.0.push(Watcher { channel: handles[0], holds: None });
            println!("[power] a watcher added ({} now)", watchers.0.len());
            let state = firmware.as_ref().map(Firmware::state).unwrap_or_default();
            let mut new = Watchers(alloc::vec![Watcher { channel: handles[0], holds: None }]);
            for (kind, value, text) in &state {
                new.tell(*kind, *value, text);
            }
            if new.0.is_empty() {
                // Gone already: forgotten (its handle was closed by tell).
                watchers.0.pop();
            }
            continue;
        }
        if count > 0 {
            let _ = taaj::close(handles[0]);
        }
        // `lid [ACTION]` (lid-1), from the shell through init: shown or
        // set; answered on the same channel, which init passes back.
        if let Some(rest) = message[..n].strip_prefix(b"lid") {
            let word = core::str::from_utf8(rest).unwrap_or("").trim();
            let answer = match (firmware.as_mut(), word) {
                (Some(f), _) if f.lids.is_empty() => alloc::string::String::from("lid: this machine has no lid"),
                (None, _) => alloc::string::String::from("lid: this machine has no lid"),
                (Some(f), "") => alloc::format!("lid: {}", f.lid_setting()),
                (Some(f), word) => match acpi_lid::Action::parse(word) {
                    Some(action) => {
                        // Until power.lid changes, or power starts again:
                        // power may only read the settings, so the lasting
                        // way is `setting set power.lid ...` (lid-setting-1).
                        f.lid_action = action;
                        println!("[power] lid: the setting is now {} (until {} changes)", action.word(), acpi_lid::SETTING);
                        alloc::format!("lid: {}", f.lid_setting())
                    }
                    None => alloc::string::String::from("usage: lid [nothing|suspend|hibernate|off]"),
                },
            };
            let _ = taaj::send(requests, answer.as_bytes(), &[]);
            continue;
        }
        // BATTERY (battery-2), from the shell through init: the
        // batteries as last read (every LOOK_TICKS), as one.
        if n == 1 && message[0] == power::BATTERY {
            let summary = match firmware.as_ref() {
                Some(f) => acpi_battery::summary(&f.seen, f.on_battery),
                None => acpi_battery::summary(&[], None),
            };
            let answer = protocols::power::Batteries {
                source: summary.source,
                count: summary.count,
                percent: summary.percent,
                state: summary.state,
                rate_mw: summary.rate_mw,
                minutes: summary.minutes,
            };
            let mut out = [0u8; 16];
            if let Some(length) = answer.encode(&mut out) {
                let _ = taaj::send(requests, &out[..length], &[]);
            }
            continue;
        }
        // `suspend` (suspend-1), from the shell through init: answered
        // when back - or at once, if it cannot.
        if &message[..n] == power::ASK_SUSPEND {
            let said = suspended(&way, firmware.as_mut(), sleep, requests, &mut watchers);
            woke_at = Some(taaj::ticks());
            let _ = taaj::send(requests, said.as_bytes(), &[]);
            continue;
        }
        // K14: a PCI pin's route - answered, and nothing else done.
        if n == 4 && message[0] == power::ROUTE {
            let answer = firmware.as_ref().and_then(|f| f.route(message[1], message[2], message[3]));
            let bytes = answer.map(u64::to_le_bytes);
            let _ = taaj::send(requests, bytes.as_ref().map_or(&[][..], |b| &b[..]), &[]);
            continue;
        }
        // K14's bridges: the same, the bridges above the pin known. A
        // message that does not decode is answered with nothing, as a pin
        // the firmware says nothing of: init counts one answer per question.
        if n > 0 && message[0] == power::ROUTE_PATH {
            let asked = protocols::power::RoutePath::decode(&message[..n]);
            let answer = asked.and_then(|q| firmware.as_ref()?.route_path(q.bus, q.bridges, q.device, q.pin));
            let bytes = answer.map(u64::to_le_bytes);
            let _ = taaj::send(requests, bytes.as_ref().map_or(&[][..], |b| &b[..]), &[]);
            continue;
        }
        let why = act(&way, firmware.as_mut(), if n == 1 { message[0] } else { 0 });
        println!("[power] could not: {why}");
        let _ = taaj::send(requests, why.as_bytes(), &[]);
    }
}
