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
use devices::{i2c_hid, acpi_pins, acpi_backlight, acpi_regions, acpi_battery, acpi_cppc, acpi_cstate, acpi_ec, acpi_notify, acpi_pstate, acpi_gpe, acpi_lid, acpi_power, acpi_sleep, acpi_thermal, acpi_wake, savings, suspend_hold};
use taaj::{println, Handle};

// K14's Route: the number init sends (abi::power::ROUTE) is the one
// idl/power.idl gives (12, after the power stack's 4 to 11). Checked
// when built, so the two can never drift apart again.
const _: () = assert!(power::ROUTE == protocols::power::OP_ROUTE);
// K14's bridges' RoutePath, and the bridges it can carry: the kernel's
// PCI_PATH says no more than the protocol's bytes8 holds.
const _: () = assert!(power::ROUTE_PATH == protocols::power::OP_ROUTE_PATH);
const _: () = assert!(abi::device::PATH_BRIDGES_MAX <= 255);
// i2c-hid-1's I2cHid, sent on power.watch as Watch is.
const _: () = assert!(power::I2C_HID == protocols::power::OP_I2C_HID);
// sysinfo-thermal-1's Thermal, sent on power.watch as I2cHid is.
const _: () = assert!(power::THERMAL == protocols::power::OP_THERMAL);
// m7-power-1's Savings (K247), sent on power.watch as Thermal is.
const _: () = assert!(power::SAVINGS == protocols::power::OP_SAVINGS);
const _: () = assert!(power::PLATFORM_DEVICES == protocols::power::OP_PLATFORM_DEVICES);
// desktop-basics-1's CanSuspend, sent on power.watch as Thermal is.
const _: () = assert!(power::CAN_SUSPEND == protocols::power::OP_CAN_SUSPEND);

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
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
struct Ports;

#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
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

/// One thermal zone watched (thermal-1), and when it is read
/// (thermal-notify-1): each zone at its own period (`_TZP`, bounded),
/// or at once when the firmware notifies it.
struct ZoneWatch {
    path: alloc::string::String,
    policy: acpi_thermal::Policy,
    /// The passive formula's cap, while passive cooling is on.
    passive: acpi_thermal::Passive,
    /// The cap last said, so a change is said once.
    cap_said: Option<u64>,
    /// When it is next read, and when it was last (ticks).
    next: u64,
    last: Option<u64>,
    /// Its first reading said (its trips, its period).
    said: bool,
    /// Its first Notify said: a firmware that notifies on every read
    /// would otherwise be a line a second.
    notify_said: bool,
    /// Whether its fans have been read (fan-speed-1: variable speed or
    /// on/off; kept in `Firmware::fans`): not at a first reading without
    /// a temperature, which steps no policy.
    fans_read: bool,
    /// Its `_TMP` failing read after read (fan-shared-2): what it last
    /// asked of its fans stays (`acpi_thermal::Staleness`), said once.
    stale: acpi_thermal::Staleness,
}

/// A fan any zone lists in an `_ALx` (fan-shared-1), by its ACPI path:
/// what each zone wants of it, and what was last done. One per fan, not
/// per zone, so a fan two zones list is driven once, as the most
/// demanding asks (`acpi_thermal::Demands`).
struct SharedFan {
    device: alloc::string::String,
    demands: acpi_thermal::Demands,
    /// An on/off fan's want as last applied (None: nothing done yet).
    applied: Option<Option<u64>>,
    /// How it is driven by speed, if it is (fan-speed-1).
    speed: Option<SpeedFan>,
    /// What its last Notify 0x80 line said and when (k243-sensors-1):
    /// a firmware that notifies at every `_FSL` or every small change
    /// says much the same again (`acpi_thermal::fan_notice_due`).
    notice_said: Option<acpi_thermal::FanSaid>,
}

impl SharedFan {
    /// Whether power has switched it on (Some(true)) or off, or None if
    /// it has not driven it yet - then its state is the firmware's, as
    /// at the start (fan-shared-2: what a wake puts back).
    fn driven(&self) -> Option<bool> {
        match &self.speed {
            None => self.applied.map(|want| want.is_some()),
            // Powered at the start without a level given: not driven yet.
            Some(speed) if speed.powered && speed.level.is_none() => None,
            Some(speed) => Some(speed.powered),
        }
    }
}

/// A fan driven by speed (fan-speed-1): how, and what was last done.
struct SpeedFan {
    speeds: acpi_thermal::FanSpeeds,
    /// The level `_FSL` was last given: said once per change, as two
    /// demands can come to one state.
    level: Option<u64>,
    /// Whether it may be in D0: true at the start where it can be
    /// powered at all (as firmware left it, unknown), so the first "none
    /// on" switches it off as an on/off fan's first step does.
    powered: bool,
    /// Its speed as last read (`_FST`, else its `_FPS` state's), for
    /// `sysinfo` (k243-sensors-1).
    rpm: Option<u64>,
}

/// Reads the description and its handles, and gets ready.
/// The firmware's AML (thermal-1), loaded from the DSDT and SSDTs, and
/// what is watched in it: the thermal zones, each with its policy;
/// the batteries and AC adapters (battery-1), and the source last told
/// to the kernel.
struct Firmware {
    /// The HID-over-I2C devices (i2c-hid-1, K220), for I2C_HID.
    touchpads: alloc::vec::Vec<i2c_hid::Touchpad>,
    /// The controllers only the AML describes that the kernel granted
    /// (platform-dev-1, abi::device::PLATFORM): what their drivers are
    /// told, and the device handle a copy of which each is given
    /// (PLATFORM_DEVICES).
    granted: alloc::vec::Vec<(acpi_pins::Granted, Handle)>,
    aml: aml::Interpreter,
    zones: alloc::vec::Vec<ZoneWatch>,
    /// The zones' fans, each once however many zones list it, and which
    /// of them hold each power resource on (fan-shared-1).
    fans: alloc::vec::Vec<SharedFan>,
    power_holders: acpi_thermal::PowerHolders,
    /// The batteries' first Notify said (thermal-notify-1).
    battery_notify_said: bool,
    /// The processors' T-states as last said, when they were last read,
    /// and when a Notify 0x82 asks them read again (a review of
    /// tstates-1: every 0x82 re-read every processor and printed it all,
    /// so firmware sending it often would fill the log) - read never
    /// twice within a second, said only when what they say changed.
    tstates_said: Option<alloc::string::String>,
    tstates_read: Option<u64>,
    tstates_due: Option<u64>,
    /// The speed cap `_TPC` asks for (energy-cap-1): the lowest share
    /// of the processors' limits, in percent - 100 none.
    tstates_cap: u64,
    /// The T-states' table for the kernel (tstates-apply-1): None with
    /// no `_TSS`, or why there is none to hand over; the one last
    /// handed over (or decided on), so each change is told once; and
    /// whether the kernel holds a table - then it modulates the clock
    /// to `_TPC`'s state itself, and `_TPC` is no longer part of the
    /// speed cap (`apply_cap`).
    tstates_table: Option<KernelTable>,
    tstates_told: Option<Option<KernelTable>>,
    tstates_taken: bool,
    /// The cap the kernel was last told (ENERGY_INFO's CAP_SET), 100
    /// none - so a change is told and said once (`apply_cap`).
    cap_told: u64,
    /// The firmware's milliwatts of the idle states the kernel took, in
    /// its table's order (K247, m7-power-1) - empty until it took them;
    /// what SAVINGS weighs each state's time by.
    cstate_powers: alloc::vec::Vec<u32>,
    batteries: alloc::vec::Vec<alloc::string::String>,
    adapters: alloc::vec::Vec<alloc::string::String>,
    /// What the kernel was told: Some(true) on battery. None until the
    /// machine says (a desktop, a VM never does).
    on_battery: Option<bool>,
    /// The batteries as last logged, so that a change is logged once.
    seen: alloc::vec::Vec<acpi_battery::Battery>,
    /// Each battery's `_BTP` trip as last set, in its own units, 0
    /// cleared (battery-trip-1, K17): set again only when the charge's
    /// next step moves. `trip_off`: no `_BTP`, or it failed (said once) -
    /// not tried again; the battery is then read every LOOK_TICKS only.
    trips: alloc::vec::Vec<Option<u64>>,
    trip_off: alloc::vec::Vec<bool>,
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
/// kernel's port handles. And PCI configuration space, through the
/// windows init handed (k13-pci-1, K13): the firmware's PCI_Config
/// regions - the interrupt links' PIRQ registers - read and written
/// there, and nowhere else (aml::pci_config says what is refused, and
/// why).
struct BytePorts {
    windows: aml::pci_config::Windows<KernelWindows>,
    /// The functions whose refused reads were said: each once, as a
    /// link's _STA is read at every device listing. Writes are said
    /// every time (rare: `_SRS`, a handful a boot).
    reads_refused_said: alloc::vec::Vec<u64>,
}

/// A configuration window's handle, used through the kernel: CONFIG_READ
/// and CONFIG_WRITE (abi::device), whose range the kernel checks again.
struct KernelWindows;

impl aml::pci_config::Config for KernelWindows {
    fn read(&mut self, window: u64, offset: u16, bytes: u8) -> Option<u32> {
        taaj::device::config_read(window, u64::from(offset), u64::from(bytes)).ok().map(|v| v as u32)
    }
    fn write(&mut self, window: u64, offset: u16, bytes: u8, value: u32) -> Option<()> {
        taaj::device::config_write(window, offset, bytes, value).ok()
    }
}

/// power.service's `config.windows` (device-config-1): after the USB
/// policy's channels, wherever the device table puts their end
/// (devices::power::CONFIG_WINDOWS_HANDLE).
const CONFIG_WINDOWS_HANDLE: u64 = devices::power::CONFIG_WINDOWS_HANDLE;

impl BytePorts {
    /// The windows init sent before this start (device-config-1: one
    /// message each, `config` + bus, device, function, first, last, with
    /// the window's handle), read until the channel is empty. Each said;
    /// one whose message is not a window's is closed and not used.
    fn with_windows() -> BytePorts {
        let mut windows = aml::pci_config::Windows::new(KernelWindows);
        match taaj::startup_handle(CONFIG_WINDOWS_HANDLE) {
            None => println!("[power] PCI_Config: no config.windows channel from init - the firmware's PCI_Config regions are refused"),
            Some(channel) => {
                let mut message = [0u8; abi::MESSAGE_MAX as usize];
                let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                while let Ok(Some(_)) = taaj::poll(&[channel]) {
                    let Ok((length, count)) = taaj::receive(channel, &mut message, &mut handles) else { break };
                    let window = servicefile::config::decode(&message[..length]).filter(|_| count == 1);
                    let taken = window.map(|(bus, device, function, first, last)| {
                        let at = aml::pci_config::Function { bus, device, function };
                        (at, first, last, windows.add(at, first, last, handles[0]))
                    });
                    match taken {
                        Some((at, first, last, Ok(()))) => println!("[power] PCI_Config: a configuration window on {at}, {first:#x}-{last:#x}"),
                        Some((at, first, last, Err(why))) => println!("[power] PCI_Config: the window on {at}, {first:#x}-{last:#x} not used: {why}"),
                        None => println!("[power] PCI_Config: a message on config.windows that is no window ({length} bytes, {count} handles) - closed"),
                    }
                    if !matches!(taken, Some((.., Ok(())))) {
                        for &handle in &handles[..count] {
                            let _ = taaj::close(handle);
                        }
                    }
                }
                if windows.windows().is_empty() {
                    println!("[power] PCI_Config: no configuration window from init (no Intel ISA bridge here) - the firmware's PCI_Config regions are refused");
                }
            }
        }
        BytePorts { windows, reads_refused_said: alloc::vec::Vec::new() }
    }

    /// What was served, for the log after the firmware's start.
    fn say_served(&self, when: &str) {
        if self.windows.windows().is_empty() {
            return;
        }
        println!("[power] PCI_Config: {} reads and {} writes served through the configuration windows, {when}", self.windows.reads, self.windows.writes);
    }
}

impl acpi_ec::Ports for BytePorts {
    fn inb(&mut self, port: u16) -> u8 {
        // SAFETY: the EC's data or status port, enabled at start;
        // reading data takes the byte the protocol is waiting for.
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        return unsafe { taaj::port::in8(port) };
        #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
        return { let _ = port; 0xFF };
    }
    fn outb(&mut self, port: u16, value: u8) {
        // SAFETY: as for inb; the protocol's bytes.
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
        unsafe { taaj::port::out8(port, value) };
        #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
        let _ = (port, value);
    }
    fn pci_read(&mut self, address: u64, bits: u8) -> Option<u64> {
        self.windows
            .read(address, bits)
            .inspect_err(|why| {
                // Said once a function: what the firmware wanted to read
                // that power cannot reach.
                let function = address & !0xFFF;
                if !self.reads_refused_said.contains(&function) && self.reads_refused_said.len() < 16 {
                    self.reads_refused_said.push(function);
                    println!("[power] PCI_Config: the firmware's read of {} refused: {}", aml::pci_config::describe(address, bits), why.says());
                }
            })
            .ok()
    }
    fn pci_write(&mut self, address: u64, bits: u8, value: u64) -> Option<()> {
        // Asked ahead (pci_may_write), so only the kernel's refusal is
        // left to say here.
        self.windows
            .write(address, bits, value)
            .inspect_err(|why| println!("[power] PCI_Config: the firmware's write of {value:#x} to {} refused: {}", aml::pci_config::describe(address, bits), why.says()))
            .ok()
    }
    fn pci_may_write(&mut self, address: u64, bits: u8) -> bool {
        match self.windows.write_refused(address, bits) {
            None => true,
            // Every refused write said: AML writes configuration space a
            // handful of times a boot, and a write power would not let
            // through (a BAR, a bridge's bus numbers, a function with no
            // window) is worth finding in the log.
            Some(why) => {
                println!("[power] PCI_Config: the firmware's write to {} refused: {}", aml::pci_config::describe(address, bits), why.says());
                false
            }
        }
    }
}

/// The machine as the interpreter sees it: `EmbeddedControl` regions
/// through the EC when there is one (ec-1), `PCI_Config` regions through
/// the configuration windows init handed (k13-pci-1); every other space
/// refused, so a method that needs other hardware (SMBus, the chipset's
/// I/O ports) fails and says so.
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
    fn load(tables: &[&[u8]], ec_ports: Option<(u16, u16)>, blocks: alloc::vec::Vec<acpi_gpe::Block>, platform: Platform) -> Option<Firmware> {
        let mut aml = aml::Interpreter::new();
        let mut machine = Machine { ec: None, ports: BytePorts::with_windows() };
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
        // k13-pci-1: the firmware told its PCI_Config regions now work
        // where power has a window - before anything reads them (the
        // links' _STA and _CRS, in the device lists and the routing).
        let windows: alloc::vec::Vec<aml::pci_config::Function> = machine.ports.windows.windows().iter().map(|w| w.function).collect();
        for (reg, result) in aml::pci_config::connect(&mut aml, &mut machine, &|f| windows.contains(&f)) {
            match result {
                Ok(()) => println!("[power] PCI_Config: {reg}(PCI_Config, 1) run"),
                Err(error) => println!("[power] PCI_Config: {reg}(PCI_Config, 1) failed ({error:?})"),
            }
        }
        let ec = ec_ports.and_then(|ports| Self::connect_ec(&mut aml, &mut machine, ports));
        let now = taaj::ticks();
        let zones = acpi_thermal::zones(&aml)
            .into_iter()
            .map(|path| ZoneWatch { path, policy: acpi_thermal::Policy::default(), passive: acpi_thermal::Passive::default(), cap_said: None, next: now, last: None, said: false, notify_said: false, fans_read: false, stale: acpi_thermal::Staleness::default() })
            .collect();
        let batteries = acpi_battery::batteries(&mut aml, &mut machine);
        let adapters = acpi_battery::adapters(&mut aml, &mut machine);
        let (gpes, ec_by_sci) = Self::enable_gpes(&mut aml, &mut machine, ec.as_deref(), blocks);
        let lids = acpi_lid::lids(&mut aml, &mut machine).into_iter().map(|l| (l, acpi_lid::Watch::default())).collect();
        let powered = acpi_power::devices(&mut aml, &mut machine);
        // devpower-3: the devices found in D0 hold their _PR0 power
        // resources from the start, in the count the fans use too - a
        // fan switched off does not take a resource from a device.
        let mut power_holders = acpi_thermal::PowerHolders::default();
        acpi_power::hold_at_start(&mut aml, &mut machine, &powered, &mut power_holders);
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
        // K220 (i2c-hid-1): the touchpads and touchscreens on I2C, which
        // only the namespace describes - found once, told to their
        // driver when it asks (I2C_HID).
        let devices = aml.devices(&mut machine);
        let (touchpads, problems) = i2c_hid::find_in(&mut aml, &mut machine, &devices);
        for t in &touchpads {
            let controller = t.pci.map_or(alloc::string::String::from("a controller not on PCI"), |(d, f)| alloc::format!("PCI 00:{d:02x}.{f}"));
            let pin = t.gpio.map_or(alloc::string::String::from("no GPIO interrupt"), |p| alloc::format!("GPIO pin {p:#x}"));
            let counts = if t.fast.is_some() || t.standard.is_some() { "the firmware's SCL counts" } else { "SCL counts from the clock" };
            println!("[power] I2C-HID: {} at {:#x}, {} kHz, on {controller}; HID descriptor at {:#x}; {pin}; {counts}", t.path, t.address, t.speed / 1000, t.descriptor_register);
        }
        for problem in &problems {
            println!("[power] I2C-HID: {problem}");
        }
        machine.ports.say_served("at the firmware's start");
        // K220 (k220-k245-1): the controllers only the namespace describes
        // - the GPIO controller a touchpad's interrupt is on, AMD's I2C
        // controllers - and each touchpad's interrupt pin, said for a
        // laptop's log. Each a driver here can drive is asked of the
        // kernel through the platform handle (platform-dev-1,
        // abi::device::PLATFORM): whole pages and its line, which the
        // kernel checks are no memory, no other device's and no line
        // another holds. What it grants goes to the gpio driver and to
        // i2chid when they ask (PLATFORM_DEVICES).
        let controllers = acpi_pins::controllers(&devices);
        let pins = acpi_pins::pin_interrupts(&devices);
        let handle = platform.handle();
        let mut granted = alloc::vec::Vec::new();
        for c in &controllers {
            let described = acpi_pins::describe(c);
            let ask = match acpi_pins::platform_ask_or_why(c, 4096) {
                Ok(ask) => ask,
                Err(why) => {
                    println!("[power] ACPI-only: {described} - {why}");
                    continue;
                }
            };
            let Some(platform) = handle else {
                println!("[power] ACPI-only: {described} - no platform handle to ask the kernel with");
                continue;
            };
            match taaj::device::platform_acpi(platform, ask.start, ask.size, ask.route) {
                Ok(device) => {
                    println!("[power] ACPI-only: {described} - granted by the kernel ({:#x}, {:#x} bytes), for its driver", ask.start, ask.size);
                    granted.push((acpi_pins::Granted::of(c, &ask, &pins), device));
                }
                Err(error) => println!("[power] ACPI-only: {described} - the kernel refused it ({error:?})"),
            }
        }
        // Every controller asked: the platform handles are sealed - no
        // new platform device for anyone from now on, a power started
        // again given only what was granted (the third review of
        // platform-dev-1) - and this one let go, so that nothing power
        // runs later, the AML's methods among it, can ask with it. A power
        // started again is given it again by init.
        drop(platform);
        for pin in &pins {
            println!("[power] I2C-HID: {}", acpi_pins::describe_pin(pin, &controllers));
        }
        drop(devices);
        Some(Firmware {
            touchpads,
            granted,
            aml,
            zones,
            fans: alloc::vec::Vec::new(),
            power_holders,
            battery_notify_said: false,
            tstates_said: None,
            tstates_read: None,
            tstates_due: None,
            tstates_cap: 100,
            tstates_table: None,
            tstates_told: None,
            tstates_taken: false,
            cap_told: 100,
            cstate_powers: alloc::vec::Vec::new(),
            batteries,
            adapters,
            on_battery: None,
            seen: alloc::vec::Vec::new(),
            trips: alloc::vec::Vec::new(),
            trip_off: alloc::vec::Vec::new(),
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
    /// kernel again with the new limit (pss-2). A thermal zone's (0x80,
    /// 0x81, 0x82; thermal-notify-1): the zone read at once rather than
    /// at its next poll - but never twice within a second, as firmware
    /// whose `_TMP` notifies its own zone would otherwise be read in a
    /// loop. True if a battery's or an adapter's status changed: the
    /// caller reads them at once, by the same rule. A processor's `_TPC`
    /// changed (0x82): read and said (tstates-1). Everything recorded
    /// is taken.
    fn on_notices(&mut self, system: Option<Handle>) -> bool {
        if self.aml.notified.is_empty() {
            return false;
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
        let zones: alloc::vec::Vec<_> = self.zones.iter().map(|z| z.path.clone()).collect();
        let fans: alloc::vec::Vec<_> = self.fans.iter().map(|f| f.device.clone()).collect();
        let watched = acpi_notify::Watched { processors: &cpus, zones: &zones, batteries: &self.batteries, adapters: &self.adapters, fans: &fans };
        let notices = acpi_notify::sort(&mut self.aml.notified, &watched);
        for &f in &notices.fans {
            self.fan_notified(f);
        }
        let now = taaj::ticks();
        for &z in &notices.zones {
            let zone = &mut self.zones[z];
            zone.next = zone.next.min(soonest(now, zone.last));
            if !zone.notify_said {
                zone.notify_said = true;
                println!("[power] thermal: {}: the firmware notifies it - read at once, not only at its period", zone.path);
            }
        }
        if notices.batteries && !self.battery_notify_said {
            self.battery_notify_said = true;
            println!("[power] battery: the firmware notifies a battery's or an adapter's change - read at once, not only every {} s", LOOK_TICKS / abi::TICKS_PER_SECOND);
        }
        let asked = notices.processors;
        if asked.cstates {
            println!("[power] C-states: the firmware says they changed (Notify 0x81) - read again");
            say_cstates(self, system);
        }
        if asked.pstates {
            println!("[power] P-states: the firmware says the limit changed (Notify 0x80) - read again");
            say_pstates(self, system);
        }
        if asked.tstates {
            // Read at once - or a second after the last read (as zones'
            // Notifys are): `look_tstates`, from the loop.
            let due = soonest(now, self.tstates_read);
            self.tstates_due = Some(self.tstates_due.map_or(due, |d| d.min(due)));
        }
        notices.batteries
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

    /// The kept brightness (brightness-1, `power.brightness`): every
    /// panel the firmware sets brought to its level nearest `percent`,
    /// and the level the user's from now on (a change of power source no
    /// longer sets `_BCL`'s default on it, as after a key).
    fn kept_brightness(&mut self, percent: u64) {
        for (output, levels) in self.backlights.clone() {
            let Some(level) = levels.nearest(percent) else { continue };
            if !self.brightness_moved.iter().any(|o| *o == output) {
                self.brightness_moved.push(output.clone());
            }
            let (result, refused) = self.set_brightness(&output, &levels, level);
            match result {
                Ok(()) => println!("[power] backlight: {output}: {} {percent}% - level {level}", acpi_backlight::SETTING),
                Err(error) => {
                    println!("[power] backlight: {output}: {} {percent}% - level {level} failed ({error:?})", acpi_backlight::SETTING);
                    self.say_refused(&output, &refused);
                }
            }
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

    /// Anything to read every LOOK_TICKS. The thermal zones are not:
    /// each has its own period (`next_zone`, thermal-notify-1).
    fn watching(&self) -> bool {
        !self.batteries.is_empty() || !self.adapters.is_empty() || self.ec.is_some() || !self.lids.is_empty()
    }

    /// When the next thermal zone is due to be read, if there are any -
    /// or the T-states a Notify 0x82 asked for (tstates-1), if sooner.
    fn next_zone(&self) -> Option<u64> {
        let zone = self.zones.iter().map(|z| z.next).min();
        match (zone, self.tstates_due) {
            (Some(z), Some(t)) => Some(z.min(t)),
            (z, t) => z.or(t),
        }
    }

    /// The speed cap the kernel holds the CPU under (energy-cap-1): the
    /// lowest of every zone's passive formula cap (while its passive
    /// cooling is on) and `_TPC`'s share - 100, none, when neither asks.
    /// Told with ENERGY_INFO's CAP_SET when it changes, and said once.
    /// The saver profile is still held for passive cooling as before
    /// (THERMAL_SLOW); the cap is on top of it, a finer ceiling.
    fn apply_cap(&mut self, system: Option<Handle>) {
        self.apply_throttle(system);
        let zones = self.zones.iter().filter_map(|z| z.cap_said);
        let passive = zones.min();
        // `_TPC`'s share, unless the kernel modulates the clock to it.
        let tpc = if self.tstates_taken { 100 } else { self.tstates_cap };
        let cap = passive.unwrap_or(100).min(tpc).clamp(1, 100);
        if cap == self.cap_told {
            return;
        }
        let Some(system) = system else {
            // Said once: without the handle nothing is ever told, and
            // the cap would be said again at every change.
            if self.cap_told != 0 {
                println!("[power] thermal: the CPU's speed cap ({cap} %) not told: no system handle");
                self.cap_told = 0;
            }
            return;
        };
        match taaj::energy_info(system, abi::energy::CAP_SET | cap) {
            Ok(_) => {
                if cap == 100 {
                    println!("[power] thermal: the CPU's speed cap lifted");
                } else {
                    // Why: whichever asks for this cap (at least one
                    // does, as it is under 100) - or both alike.
                    let why = match (passive == Some(cap), tpc == cap) {
                        (true, true) => "passive cooling and the firmware's throttling limit",
                        (true, false) => "passive cooling",
                        _ => "the firmware's throttling limit (_TPC)",
                    };
                    println!("[power] thermal: the CPU capped at {cap} % ({why})");
                }
                self.cap_told = cap;
            }
            Err(error) => {
                // An old kernel without the cap refuses it: said, and not
                // asked again until the cap changes.
                println!("[power] thermal: the kernel did not take the CPU's speed cap of {cap} % ({error:?})");
                self.cap_told = cap;
            }
        }
    }

    /// The T-states handed to the kernel (tstates-apply-1, K157): the
    /// table and `_TPC` (THROTTLE_STATES), which every CPU then applies
    /// to its IA32_CLOCK_MODULATION - once per change of what was read
    /// (a Notify 0x82's new `_TPC` is handed over again). Where there is
    /// no table to hand over, or the kernel refuses it (no clock
    /// modulation, a virtual machine), `_TPC` stays a speed cap
    /// (energy-cap-1), as before; a table the kernel held is taken back
    /// (an empty one: the full clock).
    fn apply_throttle(&mut self, system: Option<Handle>) {
        if self.tstates_told.as_ref() == Some(&self.tstates_table) {
            return;
        }
        let Some(system) = system else { return };
        self.tstates_told = Some(self.tstates_table.clone());
        let table = match &self.tstates_table {
            None => None,
            Some(Err(why)) => {
                println!("[power] T-states: not handed to the kernel - {why}; _TPC kept as the CPU's speed cap");
                None
            }
            Some(Ok(t)) => Some(t),
        };
        let Some((table, limit)) = table else {
            if self.tstates_taken {
                self.tstates_taken = false;
                if let Err(error) = taaj::throttle_states(system, &[], 0) {
                    println!("[power] T-states: the kernel did not take its table back ({error:?})");
                }
            }
            return;
        };
        let was = self.tstates_taken;
        self.tstates_taken = false;
        match taaj::throttle_states(system, table, *limit) {
            Ok(n) => {
                self.tstates_taken = true;
                if !was {
                    println!("[power] T-states: the kernel took {n} states for every CPU (clock modulation), _TPC {limit} in force - no longer a speed cap");
                }
            }
            Err(taaj::Error::NotFound) => println!("[power] T-states: not handed over - the kernel cannot modulate this CPU's clock (not Intel's clock modulation, or a virtual machine); _TPC kept as the CPU's speed cap"),
            Err(taaj::Error::AccessDenied) => println!("[power] T-states: not handed over - power's system handle has no POWER right (power.service's grant)"),
            Err(error) => println!("[power] T-states: the kernel refused them ({error:?}); _TPC kept as the CPU's speed cap"),
        }
    }

    /// A Notify 0x82's re-read of the T-states, once it is due: read,
    /// and said if what they say changed (`say_tstates`).
    fn look_tstates(&mut self) {
        if self.tstates_due.is_some_and(|due| due <= taaj::ticks()) {
            self.tstates_due = None;
            say_tstates(self, Some("[power] T-states: the firmware says the throttling limit changed (Notify 0x82) - read again"));
        }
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
        self.set_trips(&read);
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

    /// Each battery asked to tell its next step (battery-trip-1, K17):
    /// `_BTP` set to the remaining capacity where power's reading of it
    /// next changes (acpi_battery::trip) - the firmware then notifies
    /// (0x80) when the charge passes it, and the battery is read at once
    /// (thermal-notify-1) instead of at the next look. Set only when it
    /// moves; cleared (0) when there is no next step. A battery without
    /// `_BTP` (it is optional) is left to the looks, quietly.
    fn set_trips(&mut self, read: &[acpi_battery::Battery]) {
        self.trips.resize(read.len(), None);
        self.trip_off.resize(read.len(), false);
        for (n, b) in read.iter().enumerate() {
            if self.trip_off[n] {
                continue;
            }
            let next = acpi_battery::trip(b);
            let level = next.map_or(0, |mwh| acpi_battery::in_own_units(b, mwh));
            if self.trips[n] == Some(level) || (self.trips[n].is_none() && level == 0) {
                continue;
            }
            match acpi_battery::set_trip(&mut self.aml, &b.path, level, &mut self.machine) {
                None => self.trip_off[n] = true,
                Some(false) => {
                    self.trip_off[n] = true;
                    println!("[power] battery {}: its trip (_BTP) failed - read every {} s only", b.path, LOOK_TICKS / abi::TICKS_PER_SECOND);
                }
                Some(true) => {
                    self.trips[n] = Some(level);
                    match (next, b.full) {
                        (Some(mwh), Some(full)) if full > 0 => {
                            let unit = if b.mah_voltage.is_some() { "mAh" } else { "mWh" };
                            println!("[power] battery {}: the firmware asked to notify at {level} {unit} (_BTP: the next step, {}%)", b.path, mwh * 100 / full);
                        }
                        _ => println!("[power] battery {}: its trip cleared (_BTP 0: no next step)", b.path),
                    }
                }
            }
        }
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
            // power-watch-1: whether they charge, for the panel.
            if let Some(charging) = summary.charging() {
                state.push((power::EVENT_CHARGING, u32::from(charging), event_text(power::EVENT_CHARGING, u32::from(charging), summary)));
            }
        }
        state
    }

    /// What each power item saves, for SAVINGS (K247, m7-power-1):
    /// `devices::savings`'s lines, worked out now - the idle states from
    /// the kernel's counters and `_CST`'s powers, throttling from `_TSS`,
    /// the speed cap, and what is drawn (the batteries' rate, RAPL).
    fn savings(&self, system: Option<Handle>) -> alloc::string::String {
        let words = system.and_then(|s| taaj::energy_info_with_idle(s, 256).ok());
        let stats = words.as_deref().and_then(devices::idle_stats::parse);
        let mut lines = alloc::vec::Vec::new();
        lines.push(savings::idle(stats.as_ref(), &self.cstate_powers).1);
        let table = match &self.tstates_table {
            Some(Ok((table, limit))) => Some((table.as_slice(), *limit)),
            _ => None,
        };
        if let Some(line) = savings::throttling(table.map(|t| t.0), table.map_or(0, |t| t.1), self.tstates_taken, self.tstates_cap) {
            lines.push(line);
        }
        if let Some(line) = savings::cap(self.cap_told) {
            lines.push(line);
        }
        let summary = acpi_battery::summary(&self.seen, self.on_battery);
        let rapl = words.as_deref().filter(|w| w[0] != abi::energy::SOURCE_NONE).map(|w| w[4]);
        lines.extend(savings::drawn(summary.source == 2, summary.rate_mw, rapl));
        let mut out = alloc::string::String::new();
        for line in lines {
            out.push_str(&line);
            out.push('\n');
        }
        out
    }

    /// The EC polled, the lids and the batteries read: every LOOK_TICKS.
    /// Every thermal zone read now, for THERMAL (sysinfo-thermal-1):
    /// `_TMP` and the trips run in the firmware's AML when a program
    /// asks, so `sysinfo` says this second's temperatures, and nothing
    /// is polled for it. Only read: the zones' policies step at their
    /// own periods (`look_zones`), and a reading here starts no fan and
    /// slows no CPU - it acts on nothing.
    fn zones_now(&mut self) -> alloc::vec::Vec<acpi_thermal::Zone> {
        self.zones.iter().map(|watch| acpi_thermal::read(&mut self.aml, &watch.path, &mut self.machine)).collect()
    }

    /// The fans as power last drove them, for THERMAL (k243-sensors-1):
    /// nothing is run - the speed is the one `_FST` last said (at the
    /// last change, or the last Notify 0x80).
    fn fans_now(&self) -> alloc::vec::Vec<acpi_thermal::FanTold> {
        self.fans
            .iter()
            .map(|fan| acpi_thermal::FanTold {
                path: fan.device.clone(),
                // A variable fan with nothing to power it on or off
                // (no _PR0, no _PS0) runs whenever it has a level:
                // `driven` would call it off.
                on: match &fan.speed {
                    Some(speed) if speed.level.is_some() && !acpi_thermal::fan_powered(&self.aml, &fan.device) => Some(true),
                    _ => fan.driven(),
                },
                variable: fan.speed.is_some(),
                fine_grain: fan.speed.as_ref().is_some_and(|s| s.speeds.fine_grain),
                level: fan.speed.as_ref().and_then(|s| s.level),
                rpm: fan.speed.as_ref().and_then(|s| s.rpm),
            })
            .collect()
    }

    /// Fan `index`'s Notify 0x80 (k243-sensors-1): its state changed -
    /// `_FST` read again and kept for `sysinfo` every time; said when its
    /// level changed or its speed moved by over a tenth, at most once in
    /// FAN_NOTICE_GAP (`acpi_thermal::fan_notice_due`, `fan_notice`).
    fn fan_notified(&mut self, index: usize) {
        let Some(fan) = self.fans.get_mut(index) else { return };
        let status = acpi_thermal::fan_status(&mut self.aml, &fan.device, &mut self.machine);
        if let (Some(speed), Some((_, rpm))) = (fan.speed.as_mut(), status) {
            speed.rpm = rpm;
        }
        let now = taaj::ticks();
        if !acpi_thermal::fan_notice_due(fan.notice_said, status, now, FAN_NOTICE_GAP) {
            return;
        }
        let speeds = fan.speed.as_ref().map(|s| &s.speeds);
        let line = acpi_thermal::fan_notice(speeds, fan.speed.as_ref().and_then(|s| s.level), status)
            .unwrap_or_else(|| alloc::string::String::from("it has no _FST to say how"));
        println!("[power] fan {}: the firmware says its state changed (Notify 0x80) - {line}", fan.device);
        fan.notice_said = Some((status, now));
    }

    fn look(&mut self, system: Option<Handle>) {
        self.query_ec(true);
        self.look_at_lids();
        self.look_at_batteries(system);
        self.looked = true;
    }

    /// Each zone due read (thermal-notify-1: at its own period, or at
    /// once when notified), and what it calls for done: fans through
    /// their power resources, passive cooling through the kernel's
    /// profile (the saver held), and at `_CRT` init told to switch off -
    /// as the power button does, so the system stops cleanly. While
    /// passive cooling is on, the passive formula's cap is worked out and
    /// said (`_TC1`, `_TC2`, every `_TSP`); `apply_cap` hands it to the
    /// kernel (energy-cap-1). True if any zone was read.
    ///
    /// In two passes (fan-shared-1): every zone due is read and stepped
    /// first, its wants told to its fans' `Demands`; then each zone's
    /// actions are done in its order, a fan driven as all the zones read
    /// together ask - so a fan two zones list is switched once per look
    /// at most, never off by one zone and on by the next.
    fn look_zones(&mut self, system: Option<Handle>) -> bool {
        use acpi_thermal::{celsius, Action};
        let now = taaj::ticks();
        let mut read_any = false;
        let mut stepped: alloc::vec::Vec<(usize, acpi_thermal::Zone, u64, alloc::vec::Vec<Action>)> = alloc::vec::Vec::new();
        for (index, watch) in self.zones.iter_mut().enumerate() {
            if watch.next > now {
                continue;
            }
            read_any = true;
            let path = watch.path.clone();
            let zone = acpi_thermal::read(&mut self.aml, &path, &mut self.machine);
            let first = !watch.said;
            watch.said = true;
            watch.last = Some(now);
            // A zone whose _TMP stops answering keeps what it last asked
            // of its fans (fan-shared-2: failing safe is cooling - see
            // acpi_thermal::Staleness); said once, and when it is back.
            // Never said while _TMP answers, so such logs are unchanged.
            match watch.stale.read(zone.temperature.is_some()) {
                Some(acpi_thermal::Stale::Gone(reads)) => println!("[power] thermal: {path}: no temperature for {reads} reads - its fans kept as they were"),
                Some(acpi_thermal::Stale::Back) => println!("[power] thermal: {path}: its temperature read again - its fans as it asks"),
                None => {}
            }
            let Some(t) = zone.temperature else {
                if first {
                    // thermal-test.sh matches this line whole: the
                    // period is said on a line of its own.
                    println!("[power] thermal: {path}: its temperature cannot be read (_TMP)");
                    println!("[power] thermal: {path}: {}", zone.period_text());
                }
                watch.next = now + zone.period(false, abi::TICKS_PER_SECOND);
                continue;
            };
            if first {
                let trip = |name: &str, v: Option<u64>| v.map(|v| alloc::format!(", {name} {} °C", celsius(v))).unwrap_or_default();
                let mut active = alloc::string::String::new();
                for (x, (trip, fans)) in zone.active.iter().enumerate() {
                    active.push_str(&alloc::format!(", active {x} {} °C ({})", celsius(*trip), fans.join(" ")));
                }
                println!("[power] thermal: {path} at {} °C{}{}{}{active}", celsius(t), trip("critical", zone.critical), trip("hot", zone.hot), trip("passive", zone.passive));
                println!("[power] thermal: {path}: {}", zone.period_text());
            }
            if !watch.fans_read {
                watch.fans_read = true;
                // Its fans driven by speed where they say how (fan-speed-1):
                // told to the policy before its first step, so a fan is
                // never switched both ways. A fan another zone read
                // already is not read (nor said) again (fan-shared-1).
                let mut fans: alloc::vec::Vec<&alloc::string::String> = zone.active.iter().flat_map(|(_, fans)| fans).collect();
                fans.sort();
                fans.dedup();
                for fan in fans {
                    if let Some(known) = self.fans.iter().find(|f| f.device == *fan) {
                        if known.speed.is_some() {
                            watch.policy.variable.push(fan.clone());
                        }
                        continue;
                    }
                    let speed = match acpi_thermal::read_fan_speeds(&mut self.aml, fan, &mut self.machine) {
                        None => None,
                        Some(Ok(speeds)) => {
                            let states: alloc::vec::Vec<alloc::string::String> = speeds.states.iter().map(|s| alloc::format!("{} RPM", s.rpm)).collect();
                            let how = if speeds.fine_grain { alloc::format!("0-100 % in steps of {}", speeds.step) } else { states.join(", ") };
                            // k243-sensors-1: said only where the firmware
                            // gives them, so the lines of before stay.
                            let mut more = alloc::string::String::new();
                            let named: alloc::vec::Vec<alloc::string::String> = speeds.states.iter().filter(|s| s.trip != acpi_thermal::NO_TRIP).map(|s| alloc::format!("_AC{} {} RPM", s.trip, s.rpm)).collect();
                            if !named.is_empty() {
                                more.push_str(&alloc::format!("; by _FPS's trip points: {}", named.join(", ")));
                            }
                            if speeds.low_speed_notify {
                                more.push_str("; it notifies a low speed (_FIF)");
                            }
                            println!("[power] fan {fan}: variable speed ({how}){more}");
                            watch.policy.variable.push(fan.clone());
                            let powered = acpi_thermal::fan_powered(&self.aml, fan);
                            Some(SpeedFan { speeds, level: None, powered, rpm: None })
                        }
                        Some(Err(why)) => {
                            println!("[power] fan {fan}: its speeds cannot be used ({why}) - switched on and off");
                            None
                        }
                    };
                    self.fans.push(SharedFan { device: fan.clone(), demands: acpi_thermal::Demands::default(), applied: None, speed, notice_said: None });
                }
            }
            let actions = watch.policy.step(&zone);
            // This zone's wants told to its fans (fan-shared-1). A fan
            // not read yet (an _ALx that changed since) is on/off.
            for action in &actions {
                let (device, demand) = match action {
                    Action::Fan(device, on) => (device, on.then_some((0, 1))),
                    Action::FanSpeed(device, demand) => (device, *demand),
                    _ => continue,
                };
                if !self.fans.iter().any(|f| f.device == *device) {
                    self.fans.push(SharedFan { device: device.clone(), demands: acpi_thermal::Demands::default(), applied: None, speed: None, notice_said: None });
                }
                let Some(fan) = self.fans.iter_mut().find(|f| f.device == *device) else { continue };
                // By _FPS's trip point field where the firmware fills it
                // in (k243-sensors-1): the active level behind the demand.
                let want = match &fan.speed {
                    Some(speed) => speed.speeds.speed_at(demand, acpi_thermal::level_of(&zone.active, device, demand)),
                    None => demand.map(|_| 0),
                };
                fan.demands.set(&path, want, t);
            }
            stepped.push((index, zone, t, actions));
        }
        for (index, zone, t, actions) in stepped {
            let path = self.zones[index].path.clone();
            for action in actions {
                match action {
                    Action::SwitchOff => {
                        println!("[power] thermal: {path} at {} °C, at or over its critical {} °C - switching off, through init", celsius(t), zone.critical.map(celsius).unwrap_or_default());
                        self.told.push((power::EVENT_THERMAL, tenths(t), alloc::format!("thermal: {path} at {} °C, critical - switching off", celsius(t))));
                        self.to_init.push(power::BUTTON);
                    }
                    Action::Slow(on) => {
                        // The hook for K157's CPU-power policy (k243-
                        // sensors-1): passive cooling asks the kernel's
                        // profile here (THERMAL_SLOW/NORMAL), and the
                        // passive formula's cap below goes through
                        // `apply_cap`. When K157's policy service takes
                        // the CPU's speed, this is where the thermal
                        // policy asks it to throttle and to let go - one
                        // request at each change, the cap with it - in
                        // place of the profile; nothing else here
                        // changes. On ARM the same request would go to
                        // SCMI's performance protocol (kernel64::scmi's
                        // `limits_set`), which the kernel offers.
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
                    Action::Fan(device, _) | Action::FanSpeed(device, _) => self.drive_fan(&device, &path),
                }
            }
            let watch = &mut self.zones[index];
            // The passive formula (thermal-notify-1), while passive
            // cooling is on and the zone gives its constants; started
            // afresh each time passive cooling comes on.
            match (watch.policy.slowed, zone.passive, zone.tc1, zone.tc2) {
                (true, Some(psv), Some(tc1), Some(tc2)) => {
                    // Sampled every _TSP only (a review of thermal-notify-
                    // 1): reads between - a short _TZP, a Notify - leave
                    // the cap as it is. No _TSP: the zone's own period.
                    let every = zone.sample_ticks(abi::TICKS_PER_SECOND).unwrap_or_else(|| zone.period(true, abi::TICKS_PER_SECOND));
                    let Some(cap) = watch.passive.sample(now, every, t, psv, tc1, tc2) else {
                        watch.next = now + zone.period(watch.policy.slowed, abi::TICKS_PER_SECOND);
                        continue;
                    };
                    if watch.cap_said != Some(cap) {
                        watch.cap_said = Some(cap);
                        println!("[power] thermal: {path} at {} °C - the passive formula's cap: {cap}% (_TC1 {tc1}, _TC2 {tc2})", celsius(t));
                    }
                }
                _ => {
                    watch.passive = acpi_thermal::Passive::default();
                    watch.cap_said = None;
                }
            }
            watch.next = now + zone.period(watch.policy.slowed, abi::TICKS_PER_SECOND);
        }
        read_any
    }

    /// The fans power has driven (fan-shared-2): devpower-2's wake
    /// leaves their `_PS0` to `fans_after_wake`.
    fn kept_fans(&self) -> alloc::vec::Vec<alloc::string::String> {
        self.fans.iter().filter(|f| f.driven().is_some()).map(|f| f.device.clone()).collect()
    }

    /// After a wake, or a sleep that did not happen (fan-shared-2): the
    /// fans as power left them before. S3 takes the power from every
    /// device and power resource, whatever `PowerHolders` counted, so
    /// the resources some fan holds are put back on (`restore`: only
    /// where `_STA` says off, and only those held - a resource no fan
    /// holds stays off, a fan that was off is not started); a fan on
    /// without resources gets its `_PS0` again; a variable fan on, its
    /// `_FSL` level again (the controller lost it with the power).
    /// Said in one line, only if anything was run - on QEMU, whose
    /// `PFAN` keeps its `_STA` in AML across the sleep, nothing is.
    fn fans_after_wake(&mut self, when: &str) {
        let mut ran: alloc::vec::Vec<(alloc::string::String, Option<aml::Error>)> = self.power_holders.restore(&mut self.aml, &mut self.machine);
        for fan in &self.fans {
            if fan.driven() != Some(true) {
                continue;
            }
            let has = |name: &str| self.aml.get(&alloc::format!("{}.{name}", fan.device)).is_some();
            if !has("_PR0") && has("_PS0") {
                let path = alloc::format!("{}._PS0", fan.device);
                let result = self.aml.evaluate(&path, &[], &mut self.machine);
                ran.push((path, result.err()));
            }
            if let Some(level) = fan.speed.as_ref().and_then(|s| s.level) {
                let result = acpi_thermal::set_fan_level(&mut self.aml, &fan.device, level, &mut self.machine);
                ran.push((alloc::format!("{}._FSL({level})", fan.device), result.err()));
            }
        }
        if ran.is_empty() {
            return;
        }
        let what: alloc::vec::Vec<alloc::string::String> = ran.iter().map(|(path, error)| match error {
            None => path.clone(),
            Some(error) => alloc::format!("{path} failed ({error:?})"),
        }).collect();
        println!("[power] suspend: {when}, the fans as they were: {}", what.join(", "));
    }

    /// Fan `device` driven as every zone listing it asks together
    /// (fan-shared-1: `Demands::result`), after zone `current`'s policy
    /// changed what it wants: nothing if that changes nothing; else the
    /// fan switched (its power resources counted: `PowerHolders`) or set
    /// to its speed, and said once, naming the zone that set it and that
    /// zone's temperature - with one zone per fan, the lines thermal-1
    /// and fan-speed-1 said, unchanged.
    fn drive_fan(&mut self, device: &str, current: &str) {
        use acpi_thermal::celsius;
        let Some(fan) = self.fans.iter_mut().find(|f| f.device == device) else { return };
        let Some((want, by, t)) = fan.demands.result(current) else { return };
        let path = alloc::string::String::from(by);
        let Some(fan_speed) = fan.speed.as_mut() else {
            if fan.applied == Some(want) {
                return;
            }
            fan.applied = Some(want);
            let on = want.is_some();
            match acpi_thermal::set_fan(&mut self.aml, device, on, &mut self.power_holders, &mut self.machine) {
                Ok(ran) => println!("[power] thermal: {path} at {} °C - fan {device} {} ({ran})", celsius(t), if on { "on" } else { "off" }),
                Err(error) => println!("[power] thermal: fan {device} could not be switched {} ({error:?})", if on { "on" } else { "off" }),
            }
            return;
        };
        let level = fan_speed.speeds.control(want);
        let can_power = acpi_thermal::fan_powered(&self.aml, device);
        // In D0 first where it can be powered at all: _FSL sets the speed
        // of a fan that is on (ACPI 6.5, 11.3) - once, not at every change
        // of speed.
        if want.is_some() && !fan_speed.powered && can_power {
            match acpi_thermal::set_fan(&mut self.aml, device, true, &mut self.power_holders, &mut self.machine) {
                Ok(_) => fan_speed.powered = true,
                Err(error) => println!("[power] fan {device}: could not be switched on ({error:?})"),
            }
        }
        if fan_speed.level != Some(level) {
            match acpi_thermal::set_fan_level(&mut self.aml, device, level, &mut self.machine) {
                Ok(()) => {
                    fan_speed.level = Some(level);
                    // The speed it really runs at, as it says (_FST); else
                    // the state's own.
                    let rpm = match acpi_thermal::fan_status(&mut self.aml, device, &mut self.machine) {
                        Some((_, rpm)) => rpm,
                        None => fan_speed.speeds.rpm(level),
                    };
                    fan_speed.rpm = rpm;
                    let rpm = rpm.map(|r| alloc::format!("{r} RPM")).unwrap_or_else(|| alloc::string::String::from("speed not said"));
                    let unit = if fan_speed.speeds.fine_grain { " %" } else { "" };
                    println!("[power] fan {device}: level {level}{unit} ({rpm}) - {path} at {} °C", celsius(t));
                }
                Err(error) => println!("[power] fan {device}: level {level} could not be set ({error:?})"),
            }
        }
        // Below the coolest level of every zone: its slowest level, then
        // off where it can be switched off - a slowest state that still
        // turns must not keep it running where the on/off policy would
        // have stopped it.
        if want.is_none() && fan_speed.powered && can_power {
            match acpi_thermal::set_fan(&mut self.aml, device, false, &mut self.power_holders, &mut self.machine) {
                Ok(ran) => {
                    fan_speed.powered = false;
                    println!("[power] fan {device}: off ({ran})");
                }
                Err(error) => println!("[power] fan {device}: could not be switched off ({error:?})"),
            }
        }
    }
}

/// When something notified is read (thermal-notify-1): now, unless it
/// was read less than a second ago - then a second after that read.
fn soonest(now: u64, last: Option<u64>) -> u64 {
    last.map_or(now, |last| now.max(last + abi::TICKS_PER_SECOND))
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
        power::EVENT_CHARGING if value == 1 => alloc::string::String::from("battery: charging"),
        power::EVENT_CHARGING => alloc::string::String::from("battery: not charging"),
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
/// holder before a suspend, and then for `power.suspend-wait` at most
/// (suspend-3; the setting since suspend-wait-1, SUSPEND_WAIT_MS when
/// not set).
struct Watchers(alloc::vec::Vec<Watcher>);

struct Watcher {
    channel: Handle,
    /// It sent HOLD (suspend-3): waited for before each suspend, by
    /// this name in the log.
    holds: Option<alloc::string::String>,
    /// SUSPENDING and WOKE that found its channel full: sent again, in
    /// order (keyd-lock-1's third review, as MaK-WSL prefers).
    pending: devices::suspend_hold::Pending,
}

/// A send to a watcher, as devices::suspend_hold sees it.
fn sent_to(channel: Handle, message: &[u8]) -> devices::suspend_hold::Sent {
    use devices::suspend_hold::Sent;
    match taaj::send(channel, message, &[]) {
        Ok(()) => Sent::Done,
        Err(taaj::Error::QueueFull) => Sent::Full,
        Err(_) => Sent::Gone,
    }
}

/// How soon power tries again a watcher's SUSPENDING or WOKE that found
/// its channel full - between READYs while a suspend waits, or as one
/// of power's own turns.
const PENDING_AGAIN_TICKS: u64 = abi::TICKS_PER_SECOND / 10;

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
        // SUSPENDING and WOKE are not dropped on a full channel as the
        // rest may be (keyd-lock-1's third review): a holder that never
        // hears WOKE takes the machine as asleep, one that never hears
        // SUSPENDING does not lock what it should. Kept for the watcher
        // and sent again in order - before anything newer, while a
        // suspend waits for its holders, at power's next short turn -
        // never waited for here. A peer gone: the watcher dropped.
        let must = kind == abi::power::EVENT_SUSPENDING || kind == abi::power::EVENT_WOKE;
        self.0.retain_mut(|watcher| {
            let channel = watcher.channel;
            let sent = if must || !watcher.pending.is_empty() {
                let flushed = watcher.pending.flush(&mut |m| sent_to(channel, m));
                match (must, flushed) {
                    (true, devices::suspend_hold::Sent::Gone) => flushed,
                    (true, _) => watcher.pending.send(&out[..n], &mut |m| sent_to(channel, m)),
                    // The rest may be dropped (as before), but not jump
                    // what waits.
                    (false, devices::suspend_hold::Sent::Done) => sent_to(channel, &out[..n]),
                    (false, other) => other,
                }
            } else {
                sent_to(channel, &out[..n])
            };
            if sent == devices::suspend_hold::Sent::Gone {
                let _ = taaj::close(channel);
                return false;
            }
            true
        });
    }

    /// Every watcher's kept SUSPENDING and WOKE sent again, as far as
    /// their channels take them; watchers gone dropped.
    fn flush_pending(&mut self) {
        self.0.retain_mut(|watcher| {
            let channel = watcher.channel;
            if watcher.pending.flush(&mut |m| sent_to(channel, m)) == devices::suspend_hold::Sent::Gone {
                let _ = taaj::close(channel);
                return false;
            }
            true
        });
    }

    /// Whether any watcher has an event kept for it.
    fn pending(&self) -> bool {
        self.0.iter().any(|watcher| !watcher.pending.is_empty())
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
    /// waited for `wait_ms` at most in all (the setting,
    /// suspend-wait-1). What happened, for the log.
    fn wait_for_holders(&mut self, wait_ms: u32) -> alloc::string::String {
        let holders: alloc::vec::Vec<usize> = (0..self.0.len()).filter(|&n| self.0[n].holds.is_some()).collect();
        if holders.is_empty() {
            return alloc::string::String::new();
        }
        let mut round = devices::suspend_hold::Round::new(holders.iter().copied(), taaj::ticks(), abi::TICKS_PER_SECOND, wait_ms);
        let mut message = [0u8; 128];
        while !round.over(taaj::ticks()) {
            // A holder whose SUSPENDING found its channel full is told it
            // again as the wait goes on (keyd-lock-1's third review): no
            // fixed wait per watcher, the round's own deadline the bound.
            // Watchers gone stay in the list here (the round counts them
            // by index): `gone` below, and the next tell drops them.
            let mut deadline = round.deadline();
            for &n in round.waiting() {
                let watcher = &mut self.0[n];
                let channel = watcher.channel;
                if watcher.pending.flush(&mut |m| sent_to(channel, m)) == devices::suspend_hold::Sent::Full {
                    deadline = deadline.min(taaj::ticks() + PENDING_AGAIN_TICKS);
                }
            }
            let waiting: alloc::vec::Vec<usize> = round.waiting().to_vec();
            let channels: alloc::vec::Vec<Handle> = waiting.iter().map(|&n| self.0[n].channel).collect();
            let at = match taaj::object_wait_until(&channels, deadline) {
                Ok(Some(at)) => at,
                Ok(None) => continue,
                Err(_) => break,
            };
            let who = waiting[at];
            match taaj::receive(channels[at], &mut message, &mut []) {
                Ok((n, _)) if n == 1 && message[0] == power::READY => {
                    round.ready(who);
                }
                Ok(_) => {} // a second HOLD, or anything else: still waited for
                Err(_) => round.gone(who),
            }
        }
        // A holder its SUSPENDING never reached (its channel full to the
        // end, keyd-lock-1's fourth review): it could do nothing before
        // the sleep - for the log-in, the machine sleeps with the user's
        // key ring unlocked. Said loudly, apart from a holder merely late.
        for &n in round.waiting() {
            if !self.0[n].pending.is_empty() {
                println!(
                    "[power] WARNING: {} never got SUSPENDING (its channel stayed full): it could not get ready - suspending anyway, with what it guards (a key ring) not made safe",
                    self.0[n].holds.as_deref().unwrap_or("a holder")
                );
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
                wait_ms,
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

/// The kernel's platform handle (platform-dev-1), sealed and let go when
/// this is dropped - on every path out of `start`, an early error, a
/// machine whose power is not ACPI's, or AML that does not load among
/// them, and after the asks where they are made (the fifth review: a
/// power that never reached its asks left the handles open for good).
/// Sealing early harms nothing: init asks for a tree's nodes before
/// power starts, and a power started again finds its grants again.
struct Platform(Option<Handle>);

impl Platform {
    fn take() -> Platform {
        Platform(taaj::startup_handle(::devices::power::PLATFORM_HANDLE))
    }

    fn handle(&self) -> Option<Handle> {
        self.0
    }
}

impl Drop for Platform {
    fn drop(&mut self) {
        if let Some(platform) = self.0.take() {
            if let Err(error) = taaj::device::platform_seal(platform) {
                println!("[power] the platform handle could not be sealed ({error:?})");
            }
            let _ = taaj::close(platform);
        }
    }
}

fn start(described: Handle) -> Result<(Way, Option<Firmware>, Option<(u8, u8)>), &'static str> {
    let platform = Platform::take();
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
        power::ACPI => acpi_start(&info, &handles[..count], platform),
        _ => Err("a kind of power control this program does not know"),
    }
}

fn acpi_start(info: &PowerInfo, handles: &[Handle], platform: Platform) -> Result<(Way, Option<Firmware>, Option<(u8, u8)>), &'static str> {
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
    let firmware = Firmware::load(&tables, ec_ports, blocks, platform);
    let button = sci.and_then(|line| arm_button(info, &controls).map(|events| (events, line)));
    Ok((Way::Acpi(controls, types, button), firmware, s3))
}

/// What the devices' power methods did (devpower-2): a line, with any
/// that failed named. The power resources switched (devpower-3) are
/// said apart, in a second line only if any were: devpower-2's count
/// stays the methods', so a machine whose devices have no `_PR0`/`_PR3`
/// (every QEMU boot) logs as before.
fn say_done(when: &str, done: &acpi_power::Done) {
    let failed = |steps: &[&(alloc::string::String, &'static str, Option<aml::Error>)]| -> alloc::vec::Vec<alloc::string::String> {
        steps.iter().filter_map(|(path, m, e)| e.as_ref().map(|e| alloc::format!("{path}.{m} ({e:?})"))).collect()
    };
    let (switched, methods): (alloc::vec::Vec<_>, alloc::vec::Vec<_>) = done.iter().partition(|(_, m, _)| acpi_power::is_resource_step(m));
    if !methods.is_empty() {
        let failed = failed(&methods);
        if failed.is_empty() {
            println!("[power] suspend: {when}, {} device power methods run", methods.len());
        } else {
            println!("[power] suspend: {when}, {} device power methods run; failed: {}", methods.len(), failed.join(", "));
        }
    }
    if !switched.is_empty() {
        let what: alloc::vec::Vec<alloc::string::String> = switched.iter().map(|(path, m, e)| match e {
            None => alloc::format!("{path}.{m}"),
            Some(e) => alloc::format!("{path}.{m} failed ({e:?})"),
        }).collect();
        println!("[power] suspend: {when}, devices' power resources switched: {}", what.join(", "));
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
/// `wait_ms`: how long the holders are waited for (`power.suspend-wait`).
fn suspended(way: &Way, mut firmware: Option<&mut Firmware>, sleep: Option<(Handle, (u8, u8))>, requests: Handle, watchers: &mut Watchers, wait_ms: u32) -> alloc::string::String {
    if sleep.is_some() {
        // suspend-3 (K158): who holds is read first, then everyone is
        // told, then the holders are waited for - at most `wait_ms`.
        watchers.read_holds();
        watchers.tell(power::EVENT_SUSPENDING, 0, "suspending to RAM");
        let waited = watchers.wait_for_holders(wait_ms);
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
        // The devices first (devpower-2): to D3 - or the D-state their
        // _S3D/_S3W allow (devpower-4) - those that wake told so and
        // their GPEs enabled - the lid's, the button's - then \_PTS
        // and the indicator.
        let done = acpi_power::to_sleep(&mut f.aml, &mut f.machine, &f.powered, 3, &mut f.power_holders);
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
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    let events = match way {
        Way::Acpi(_, _, Some((events, _))) => Some(*events),
        _ => None,
    };
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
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
                let kept = f.kept_fans();
                let kept: alloc::vec::Vec<&str> = kept.iter().map(|k| k.as_str()).collect();
                let done = acpi_power::to_wake(&mut f.aml, &mut f.machine, &f.powered, &kept, &mut f.power_holders);
                say_done("not asleep after all", &done);
                f.fans_after_wake("not asleep after all");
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
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    let pm1 = events.as_ref().map(|events| acpi::wake_status(&mut Ports, events));
    #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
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
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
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
    #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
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
        // The fans power drives are not devpower-2's to wake: put back
        // as they were, their power resources by the count
        // (fan-shared-2).
        let kept = f.kept_fans();
        let kept: alloc::vec::Vec<&str> = kept.iter().map(|k| k.as_str()).collect();
        let done = acpi_power::to_wake(&mut f.aml, &mut f.machine, &f.powered, &kept, &mut f.power_holders);
        say_done("after the wake", &done);
        f.fans_after_wake("after the wake");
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
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
fn arm_button(info: &PowerInfo, controls: &acpi::Controls) -> Option<acpi::Events> {
    let events = acpi::Events { pm1a: info.pm1a_event, pm1b: info.pm1b_event, length: info.pm1_event_length };
    if let Err(why) = acpi::enable_acpi_mode(&mut Ports, controls) {
        println!("[power] the power button: {why}");
        return None;
    }
    acpi::arm_power_button(&mut Ports, &events);
    Some(events)
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
fn arm_button(_info: &PowerInfo, _controls: &acpi::Controls) -> Option<acpi::Events> {
    None
}

/// After an SCI: was it the button? (Its press is cleared if so.)
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
fn pressed(events: &acpi::Events) -> bool {
    acpi::power_button_pressed(&mut Ports, events)
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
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
    #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
    let _ = firmware; // AArch64's way is PSCI, through the kernel: no AML
    match (way, request) {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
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
        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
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
    /// How long a suspend waits for its holders, in ms
    /// (`power.suspend-wait`, suspend-wait-1).
    suspend_wait: u32,
    /// While settingsd is away: when to look again, the gap doubling
    /// (`acpi_lid::Retry`, host-tested).
    retry: acpi_lid::Retry,
    /// The system handle, to set a kept profile with (`power.profile`,
    /// k246-kept-1); None without one.
    system: Option<Handle>,
}

impl Settings {
    fn new(system: Option<Handle>) -> Settings {
        Settings { events: None, button: acpi_lid::BUTTON_DEFAULT, suspend_wait: power::SUSPEND_WAIT_MS, retry: acpi_lid::Retry::new(SETTINGS_RETRY_FIRST, SETTINGS_RETRY_MOST), system }
    }

    /// The watch, and both settings as they are now. False without
    /// settingsd: the defaults (and `lid ACTION`) only.
    fn watch(&mut self, firmware: Option<&mut Firmware>, say: bool) -> bool {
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
        for name in [acpi_lid::SETTING, acpi_lid::BUTTON_SETTING, acpi_battery::CRITICAL_SETTING, suspend_hold::WAIT_SETTING, devices::power::PROFILE_SETTING, acpi_backlight::SETTING] {
            if let Some(value) = ask_settings(settings, abi::settings::GET, name, None) {
                let line = alloc::format!("{name}={}", core::str::from_utf8(&value).unwrap_or(""));
                // At the start said once by the caller, as it then is
                // (`say` false). Later - settingsd back after it did not
                // answer in time - said here, each as it is taken: the
                // start's lines were the defaults, and a kept value that
                // came late was used but never said (m4-all-1's first
                // test64: thermal64's slow boot 7, power.lid=nothing kept
                // and applied, no line).
                self.take(&line, firmware.as_deref_mut(), say);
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
        } else if let Some(wait) = suspend_hold::wait_from_setting(line) {
            match wait {
                Some(ms) => {
                    self.suspend_wait = ms;
                    if say {
                        println!("[power] suspend: {} - holders waited for {ms} ms at most", suspend_hold::WAIT_SETTING);
                    }
                }
                None => println!(
                    "[power] suspend: {line:?} is no wait ({} to {} ms): kept at {} ms",
                    suspend_hold::WAIT_MIN_MS,
                    suspend_hold::WAIT_MAX_MS,
                    self.suspend_wait
                ),
            }
        } else if let Some(kept) = acpi_backlight::from_setting(line) {
            // The panels' brightness kept (brightness-1): where the
            // firmware sets a panel's - read on every machine, used where
            // there is one, as the lid's.
            let Some(f) = firmware.filter(|f| !f.backlights.is_empty()) else { return };
            match kept {
                acpi_backlight::Kept::Percent(percent) => f.kept_brightness(percent),
                acpi_backlight::Kept::Removed => {
                    if say {
                        println!("[power] backlight: {} taken away - the level left as it is", acpi_backlight::SETTING);
                    }
                }
                acpi_backlight::Kept::Bad => println!("[power] backlight: {line:?} is no percentage (0 to 100): the level left as it is"),
            }
        } else if let Some(profile) = devices::power::profile_from_setting(line) {
            // The profile kept (k246-kept-1): the kernel's (the CPU's
            // side; the disks and USB follow it through this service). A
            // kept one is said even at the start - it changes the machine
            // from the kernel's own default.
            match (profile, self.system) {
                (Some(profile), Some(system)) => match taaj::energy_info(system, profile.number) {
                    Ok(_) => println!("[power] profile: {} - {}", devices::power::PROFILE_SETTING, profile.name),
                    Err(error) => println!("[power] profile: {} - {}, but the kernel did not take it ({error:?})", devices::power::PROFILE_SETTING, profile.name),
                },
                (Some(_), None) => println!("[power] profile: {line:?} - no system handle to set it with"),
                (None, _) => println!("[power] profile: {line:?} is no profile (saver, balanced, performance or auto): kept as it is"),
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
            if self.watch(firmware, true) {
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

/// A fan's Notify 0x80 said once in this at most (k243-sensors-1).
const FAN_NOTICE_GAP: u64 = 5 * abi::TICKS_PER_SECOND;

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
    let mut dependencies: alloc::vec::Vec<(alloc::string::String, acpi_pstate::Dependency)> = alloc::vec::Vec::new();
    let mut cppc_said: alloc::vec::Vec<acpi_cppc::Cppc> = alloc::vec::Vec::new();
    let mut cppc_with = 0;
    for path in &cpus {
        // CPPC (m7-power-1, K157): a processor's `_CPC`, read and said
        // (AArch64's P-states; x86's HWP machines give it too). Nothing
        // handed to the kernel: acpi_cppc's note.
        match acpi_cppc::read(&mut f.aml, path, &mut f.machine) {
            Some(Ok(c)) => {
                cppc_with += 1;
                if !cppc_said.contains(&c) {
                    println!("[power] CPPC of {path}: {}", acpi_cppc::describe(&c));
                    cppc_said.push(c);
                }
            }
            Some(Err(why)) => {
                cppc_with += 1;
                println!("[power] CPPC of {path}: could not be read ({why})");
            }
            None => {}
        }
        match acpi_pstate::read(&mut f.aml, path, &mut f.machine) {
            Some(Ok(states)) => {
                if !said.contains(&states) {
                    println!("[power] P-states of {path}: {}", acpi_pstate::describe(&states));
                    said.push(states.clone());
                }
                tables.push(acpi_pstate::kernel_table(&states));
                // pss-2: a domain coordinated by software (SW_ALL,
                // SW_ANY) needs one request for all its CPUs - since
                // m7-power-1 the kernel's SHARED speed; a `_PSD` that
                // cannot be read is treated so too.
                match acpi_pstate::read_psd(&mut f.aml, path, &mut f.machine) {
                    None => {}
                    Some(Ok(d)) => dependencies.push((path.clone(), d)),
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
    if cppc_with > 0 && cppc_with < cpus.len() {
        println!("[power] CPPC: {} of {} processors have no _CPC", cpus.len() - cppc_with, cpus.len());
    }
    if without > 0 {
        println!("[power] P-states: {without} of {} processors have no _PSS", cpus.len());
    }
    // The domains (m7-power-1): each coordinated by software said, and
    // what the processors' `_PSD`s disagree on - a domain in doubt is
    // software's.
    let (domains, odd) = acpi_pstate::domains(&dependencies);
    for line in &odd {
        println!("[power] P-states: _PSD {line} - taken as coordinated by software");
    }
    for d in domains.iter().filter(|d| d.software()) {
        println!("[power] P-states: {} - coordinated by software", acpi_pstate::describe_domain(d));
    }
    software |= !odd.is_empty() || domains.iter().any(acpi_pstate::Domain::software);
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
    let Some(system) = system else { return };
    // Software-coordinated domains (m7-power-1): one speed for every
    // CPU, the fastest any wants (abi::perf::SHARED) - right for any
    // grouping; per-domain speeds need the processors matched to the
    // kernel's CPUs, a later step.
    let domain = if software { abi::perf::SHARED } else { abi::perf::ALL_CPUS };
    match taaj::perf_states_for(system, domain, table, *limit) {
        Ok(n) if n & abi::perf::HWP != 0 => println!("[power] P-states: the CPU chooses its own speed (HWP) - _PSS not used; _PPC made its maximum (ratio {})", n & 0xFF),
        Ok(n) if software => println!("[power] P-states: the kernel took {n} states, one speed for every CPU (software-coordinated domains), the fastest allowed {limit}"),
        Ok(n) => println!("[power] P-states: the kernel took {n} states for every CPU, the fastest allowed {limit}"),
        Err(taaj::Error::NotFound) => println!("[power] P-states: not handed over - the kernel cannot set this CPU's speed (not Intel's EIST, or a virtual machine)"),
        Err(taaj::Error::AccessDenied) => println!("[power] P-states: not handed over - power's system handle has no POWER right (power.service's grant)"),
        Err(error) => println!("[power] P-states: the kernel refused them ({error:?})"),
    }
}

/// The processors' throttling states (tstates-1, K243 with K157): each
/// one's `_TSS`, `_PTC`, `_TPC` and `_TSD`, read and said. The
/// clock-modulation MSR is not written: `_TPC`'s share becomes the
/// kernel's speed cap instead (energy-cap-1, `Firmware::apply_cap`).
/// Nothing is said on a machine with no `_TSS` at all (QEMU's): T-states
/// are a real PC's, and their absence is no news. Processors with the
/// same states are said once.
///
/// Said only if what they say differs from what was said last
/// (`tstates_said`), so a firmware's repeated Notify 0x82 with nothing
/// changed says nothing. `why`, when given, goes before it (the
/// Notify's line).
fn say_tstates(f: &mut Firmware, why: Option<&str>) {
    let (text, cap, table) = tstates_text(f);
    // Kept whether or not the text changed: `apply_cap` hands it over.
    f.tstates_cap = cap;
    f.tstates_table = table;
    f.tstates_read = Some(taaj::ticks());
    if f.tstates_said.as_deref() == Some(text.as_str()) {
        return;
    }
    if let Some(why) = why {
        println!("{why}");
    }
    for line in text.lines() {
        println!("{line}");
    }
    f.tstates_said = Some(text);
}

/// What `say_tstates` says, as lines; the speed cap `_TPC` asks for
/// (energy-cap-1) - the lowest of the processors', 100 none; and the
/// table for the kernel (tstates-apply-1): one for every CPU, so only
/// where every processor with a `_TSS` has the same one, read whole. A
/// software `_TSD` domain needs one request for its CPUs: the kernel's
/// one state for every CPU is that (m7-power-1), so it is only said.
fn tstates_text(f: &mut Firmware) -> (alloc::string::String, u64, Option<KernelTable>) {
    use core::fmt::Write;
    let mut out = alloc::string::String::new();
    let cpus = acpi_cstate::processors(&mut f.aml, &mut f.machine);
    let mut with = 0;
    let mut cap = 100;
    let mut said: alloc::vec::Vec<acpi_pstate::TStates> = alloc::vec::Vec::new();
    let mut tables: alloc::vec::Vec<KernelTable> = alloc::vec::Vec::new();
    let mut unread = false;
    for path in &cpus {
        match acpi_pstate::read_tstates(&mut f.aml, path, &mut f.machine) {
            Some(Ok(states)) => {
                with += 1;
                cap = cap.min(states.cap_percent());
                tables.push(acpi_pstate::throttle_table(&states));
                if !said.contains(&states) {
                    let _ = writeln!(out, "[power] T-states of {path}: {}", acpi_pstate::describe_tstates(&states));
                    said.push(states);
                }
                match acpi_pstate::read_tsd(&mut f.aml, path, &mut f.machine) {
                    None => {}
                    Some(Ok(d)) if d.per_cpu() => {}
                    Some(Ok(d)) => {
                        let _ = writeln!(out, "[power] T-states of {path}: throttled with its domain {} ({} processors, coordinated by software) - the kernel's one state for every CPU keeps it together", d.domain, d.processors);
                    }
                    Some(Err(why)) => {
                        let _ = writeln!(out, "[power] T-states of {path}: {why}");
                    }
                }
            }
            Some(Err(why)) => {
                with += 1;
                unread = true;
                let _ = writeln!(out, "[power] T-states of {path}: could not be read ({why})");
            }
            None => {}
        }
    }
    if with > 0 && with < cpus.len() {
        let _ = writeln!(out, "[power] T-states: {} of {} processors have no _TSS", cpus.len() - with, cpus.len());
    }
    (out, cap, kernel_tstates(&tables, unread))
}

/// The one table for every CPU (tstates-apply-1), from the processors'
/// own: None without any `_TSS`; why not, where one could not be read,
/// two differ, or the first is not the kernel's to write. A domain
/// coordinated by software (`_TSD`) is no reason (m7-power-1): the
/// kernel's T-state is one for every CPU (kernel64::throttle), so every
/// domain is kept together.
fn kernel_tstates(tables: &[KernelTable], unread: bool) -> Option<KernelTable> {
    let first = tables.first()?;
    Some(if unread {
        Err(alloc::string::String::from("a processor's T-states could not be read"))
    } else if tables.iter().any(|t| t != first) {
        Err(alloc::string::String::from("the processors' _TSS differ (one table per CPU is a later step)"))
    } else {
        first.clone()
    })
}

/// A table for the kernel (abi::throttle's entries and the state in
/// force), or why there is none (tstates-apply-1).
type KernelTable = Result<(alloc::vec::Vec<u8>, u64), alloc::string::String>;

fn say_cstates(f: &mut Firmware, system: Option<Handle>) {
    let cpus = acpi_cstate::processors(&mut f.aml, &mut f.machine);
    let mut without = 0;
    let mut tables: alloc::vec::Vec<alloc::vec::Vec<u8>> = alloc::vec::Vec::new();
    let mut powers = alloc::vec::Vec::new();
    for path in &cpus {
        match acpi_cstate::read(&mut f.aml, path, &mut f.machine) {
            Some(Ok(states)) if !states.is_empty() => {
                println!("[power] C-states of {path}: {}", acpi_cstate::describe(&states));
                let (table, dropped) = acpi_cstate::kernel_table(&states);
                if tables.is_empty() {
                    powers = acpi_cstate::kernel_powers(&states);
                }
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
    let Some(first) = tables.first() else {
        // No _CST at all (QEMU's firmware, and many PCs that leave the
        // C-states to the OS): the states CPUID leaf 5 lists (K157,
        // k157-cpu-power-1) - C1's always, deeper ones only with ARAT.
        leaf5_cstates(system);
        return;
    };
    if tables.iter().any(|t| t != first) {
        println!("[power] C-states: the processors' _CST differ - none handed to the kernel (one table per CPU is a later step)");
        return;
    }
    let Some(system) = system else { return };
    match taaj::idle_states(system, first) {
        Ok(n) => {
            println!("[power] C-states: the kernel took {n} states for every CPU");
            f.cstate_powers = powers;
        }
        Err(taaj::Error::AccessDenied) => println!("[power] C-states: not handed over - power's system handle has no POWER right (power.service's grant)"),
        Err(error) => println!("[power] C-states: the kernel refused them ({error:?})"),
    }
}

/// The idle states from CPUID leaf 5, where no processor has a `_CST`
/// (K157, k157-cpu-power-1): devices::acpi_cstate::leaf5_table, handed
/// to the kernel as a `_CST`'s table is - and checked by it as any.
fn leaf5_cstates(system: Option<Handle>) {
    #[cfg(target_arch = "x86_64")]
    {
        use core::arch::x86_64::__cpuid;
        // A leaf past the highest is never asked.
        let (max, max_ext) = (__cpuid(0).eax, __cpuid(0x8000_0000).eax);
        let leaf = |n: u32, highest: u32| if n <= highest { Some(__cpuid(n)) } else { None };
        let cpu = acpi_cstate::Leaf5 {
            monitor: leaf(1, max).is_some_and(|l| l.ecx & (1 << 3) != 0),
            substates: leaf(5, max).map_or(0, |l| l.edx),
            break_on_interrupt: leaf(5, max).is_some_and(|l| l.ecx & 3 == 3),
            arat: leaf(6, max).is_some_and(|l| l.eax & (1 << 2) != 0),
            invariant_tsc: leaf(0x8000_0007, max_ext).is_some_and(|l| l.edx & (1 << 8) != 0),
        };
        let (table, line) = acpi_cstate::leaf5_table(&cpu);
        println!("[power] C-states: no _CST - from CPUID leaf 5: {line}");
        let Some(system) = system else { return };
        if table.is_empty() {
            return;
        }
        match taaj::idle_states(system, &table) {
            Ok(n) => println!("[power] C-states: the kernel took {n} states from CPUID for every CPU"),
            Err(taaj::Error::AccessDenied) => println!("[power] C-states: not handed over - power's system handle has no POWER right (power.service's grant)"),
            Err(error) => println!("[power] C-states: the kernel refused CPUID's states ({error:?})"),
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = system;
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
        say_tstates(f, None);
        // The cap the kernel holds now - not taken as none: a power
        // restarted by init (or after a crash) would otherwise never
        // lift a cap the one before it set. A kernel without the word
        // reads 0 (the wrapper's zeroes): none.
        if let Some(held) = system.and_then(|s| taaj::energy_info(s, abi::energy::KEEP).ok()) {
            f.cap_told = abi::energy::cap_percent(held[abi::energy::CAP_PERCENT]);
        }
        f.apply_cap(system);
    }
    // What the lid and the button do (lid-setting-1, power-setting-2):
    // `power.lid` and `power.button` in settingsd, read now and watched -
    // on a machine with a lid or a button.
    let mut settings = Settings::new(system);
    // Watched also where the machine can only suspend (suspend-wait-1):
    // the holders' wait is a setting too.
    if button.is_some() || sleep.is_some() || firmware.as_ref().is_some_and(|f| !f.lids.is_empty() || !f.batteries.is_empty()) {
        if !settings.watch(firmware.as_mut(), false) && !settings.retry.waiting() {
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
        if sleep.is_some() {
            println!("[power] suspend: {} - holders waited for {} ms at most", suspend_hold::WAIT_SETTING, settings.suspend_wait);
        }
    }
    // When the machine last woke (power-setting-2: the press that woke it).
    let mut woke_at = None;
    // Told init of a press: once is enough - it is switching off.
    let mut told = false;
    let mut message = [0u8; 32];
    let mut watchers = Watchers(alloc::vec::Vec::new());
    let mut next_look = taaj::ticks();
    let mut last_look: Option<u64> = None;
    // USB selective suspend's policy (usb-suspend-1, K83): to each bus
    // over its `usb.power` - the first controller's usb on handle 4, the
    // second's (usb2) on handle 5 (k83-usb-two-1; before it, the second
    // controller's devices were never suspended) - at the start and every
    // minute: a bus started again hears it within a minute, and suspends
    // nothing meanwhile. Step 1: only devices no class driver took, after
    // 2 s.
    // One per controller the device table drives (K76 step 2: power.service's
    // `each usb 1`), from handle 4.
    let usb_policy: [(Option<taaj::Handle>, &str); usb::class::controllers::MOST] = core::array::from_fn(|number| {
        let channel = if number < devices::Kind::Usb.most() { taaj::startup_handle(devices::usb_power::power_handle(number)) } else { None };
        let which = match number {
            0 => "the bus",
            1 => "the second controller's bus",
            2 => "the third controller's bus",
            3 => "the fourth controller's bus",
            _ => "a further controller's bus",
        };
        (channel, which)
    });
    let mut next_usb_policy = taaj::ticks();
    // The policy last said for each bus: said again when it changes.
    let mut usb_policy_said = [None; usb::class::controllers::MOST];
    let mut disk_profile = DiskProfile::new(system);
    // device-idle-3: the profile USB's policy came from last - kept
    // while passive cooling hides the chosen one; balanced (step 1, as
    // before) until one is read.
    let mut usb_profile = &devices::power::PROFILES[1];
    loop {
        // SUSPENDING and WOKE a watcher's full channel kept (keyd-lock-1's
        // third review): sent again at each turn, and a turn soon while
        // any waits (the deadline below).
        if watchers.pending() {
            watchers.flush_pending();
        }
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
        // A battery's or an adapter's Notify (thermal-notify-1): the
        // batteries read at once - but not twice within a second.
        if firmware.as_mut().is_some_and(|f| f.on_notices(system)) {
            next_look = next_look.min(soonest(taaj::ticks(), last_look));
        }
        // The batteries and adapters (battery-1), the lids, the EC's
        // poll: every LOOK_TICKS, between requests and presses.
        let watching = firmware.as_ref().is_some_and(Firmware::watching);
        if watching && taaj::ticks() >= next_look {
            if let Some(f) = firmware.as_mut() {
                f.look(system);
            }
            watchers.tell_all(firmware.as_mut(), requests);
            last_look = Some(taaj::ticks());
            next_look = taaj::ticks() + LOOK_TICKS;
        }
        // The thermal zones (thermal-1): each at its own period, or at
        // once when notified (thermal-notify-1).
        if firmware.as_mut().is_some_and(|f| f.look_zones(system)) {
            watchers.tell_all(firmware.as_mut(), requests);
        }
        if let Some(f) = firmware.as_mut() {
            f.look_tstates();
            // Either may have moved the speed cap (energy-cap-1).
            f.apply_cap(system);
        }
        let next_zone = firmware.as_ref().and_then(Firmware::next_zone);
        // A lid closed with the setting at suspend (suspend-1).
        if firmware.as_ref().is_some_and(|f| f.wants_suspend) {
            if let Some(f) = firmware.as_mut() {
                f.wants_suspend = false;
            }
            let said = suspended(&way, firmware.as_mut(), sleep, requests, &mut watchers, settings.suspend_wait);
            println!("[power] {said}");
            woke_at = Some(taaj::ticks());
            continue;
        }
        settings.retry(firmware.as_mut());
        let deadline = if watching { next_look } else { u64::MAX };
        let deadline = next_zone.map_or(deadline, |z| deadline.min(z));
        let deadline = settings.retry.wake(deadline);
        // ... and the USB policy's next sending (usb-suspend-1).
        let deadline = if usb_policy.iter().any(|(channel, _)| channel.is_some()) { deadline.min(next_usb_policy) } else { deadline };
        // ... and the disks' next look at the profile (device-idle-2).
        let deadline = deadline.min(disk_profile.deadline());
        // ... and a watcher's kept SUSPENDING or WOKE (third review).
        let deadline = if watchers.pending() { deadline.min(taaj::ticks() + PENDING_AGAIN_TICKS) } else { deadline };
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
                        if settings.events.is_none() && settings.watch(firmware.as_mut(), true) {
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
            watchers.0.push(Watcher { channel: handles[0], holds: None, pending: Default::default() });
            println!("[power] a watcher added ({} now)", watchers.0.len());
            let state = firmware.as_ref().map(Firmware::state).unwrap_or_default();
            let mut new = Watchers(alloc::vec![Watcher { channel: handles[0], holds: None, pending: Default::default() }]);
            for (kind, value, text) in &state {
                new.tell(*kind, *value, text);
            }
            if new.0.is_empty() {
                // Gone already: forgotten (its handle was closed by tell).
                watchers.0.pop();
            }
            continue;
        }
        // I2C_HID (i2c-hid-1, K220): the touchpads' driver asks, through
        // power.watch, what the firmware says is on its controllers - the
        // answer on its channel, which is then closed.
        if n == 1 && message[0] == power::I2C_HID && count == 1 {
            let answer = firmware.as_ref().map_or_else(|| i2c_hid::encode(&[]), |f| i2c_hid::encode(&f.touchpads));
            let told = taaj::send(handles[0], &answer, &[]).is_ok();
            println!("[power] I2C-HID: asked - {} device(s) told{}", answer[0], if told { "" } else { " (the asker had gone)" });
            let _ = taaj::close(handles[0]);
            continue;
        }
        // THERMAL (sysinfo-thermal-1, K243): `sysinfo` asks, through
        // power.watch, what the ACPI thermal zones say - each read now,
        // the answer on its channel, which is then closed. No ACPI (PSCI,
        // SBI) or no zone: a count of 0, which sysinfo says. Not logged
        // when answered: each `sysinfo` would add a line, and one written
        // while sysinfo prints its own can land inside them on the serial
        // console the boot tests read.
        // SAVINGS (m7-power-1, K247): `energy` asks, through power.watch,
        // what each power item saves - worked out now, the lines on its
        // channel, which is then closed. Not logged, as THERMAL is not.
        if n == 1 && message[0] == power::SAVINGS && count == 1 {
            let lines = firmware.as_ref().map(|f| f.savings(system)).unwrap_or_default();
            let mut out = alloc::vec![0u8; lines.len() + 8];
            let sent = protocols::power::SavingsLines { lines: lines.as_bytes() }.encode(&mut out);
            if sent.is_none_or(|n| taaj::send(handles[0], &out[..n], &[]).is_err()) {
                println!("[power] savings: asked, and the answer could not be sent");
            }
            let _ = taaj::close(handles[0]);
            continue;
        }
        // CAN_SUSPEND (desktop-basics-1): the display asks, through
        // power.watch, whether this machine can suspend - its menu shows
        // Sleep only where it can. One byte on the asker's channel, which
        // is then closed. Not logged: asked once a display start.
        if n == 1 && message[0] == power::CAN_SUSPEND && count == 1 {
            let can = firmware.as_ref().is_some_and(|f| f.can_suspend);
            let mut out = [0u8; 1];
            if let Some(n) = (protocols::power::SuspendAbility { can: u8::from(can) }).encode(&mut out) {
                let _ = taaj::send(handles[0], &out[..n], &[]);
            }
            let _ = taaj::close(handles[0]);
            continue;
        }
        if n == 1 && message[0] == power::THERMAL && count == 1 {
            let zones = firmware.as_mut().map(Firmware::zones_now).unwrap_or_default();
            let fans = firmware.as_ref().map(|f| f.fans_now()).unwrap_or_default();
            let answer = acpi_thermal::encode_thermal(&zones, &fans);
            if taaj::send(handles[0], &answer, &[]).is_err() {
                println!("[power] thermal: asked for the zones, and the asker had gone");
            }
            let _ = taaj::close(handles[0]);
            continue;
        }
        // PLATFORM_DEVICES (platform-dev-1): the gpio driver or i2chid,
        // on its own channel init passes on with `asker` written by init
        // (never power.watch: the review of platform-dev-1), asks which
        // ACPI-only controllers the kernel granted - each of its own kind
        // told with a copy of its device handle on the asker's channel,
        // which is then closed.
        if let (Some(asked), 1) = (protocols::power::PlatformDevices::decode(&message[..n]), count) {
            let mut told = 0;
            let theirs = firmware.as_ref().map_or(&[][..], |f| &f.granted[..]).iter().filter(|(granted, _)| ::devices::power::platform_told(asked.asker, granted.kind));
            for (granted, device) in theirs {
                let bytes = granted.encode();
                let mut out = alloc::vec![0u8; bytes.len() + 8];
                let Some(len) = protocols::power::PlatformDevice { controller: &bytes }.encode(&mut out) else { continue };
                let Ok(copy) = taaj::duplicate(*device, abi::rights::ALL) else { continue };
                if taaj::send(handles[0], &out[..len], &[copy]).is_ok() {
                    told += 1;
                } else {
                    let _ = taaj::close(copy);
                }
            }
            println!("[power] platform devices: asked by {} - {told} told", ::devices::power::platform_asker_name(asked.asker));
            let _ = taaj::close(handles[0]);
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
            let said = suspended(&way, firmware.as_mut(), sleep, requests, &mut watchers, settings.suspend_wait);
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
