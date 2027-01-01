//! The `power` protocol, version 2. Switching the machine off and resetting it (abi::power): between init and the power service, which only init can reach. init sends Off or Reset on the request channel; power sends Button there when the power button is pressed, Hibernate when the lid asks for it, Woke after S3, and Batteries to answer Battery. On a second channel init sends a Description of how this machine is switched off. (init's own "power off" and "reboot" requests, and the kernel's "power" message to init, are init's protocol, not this one.) The power service does not serve Version yet. Version 2 (thermal-1, ec-1, gpe-1): Description grew with PowerInfo - the SSDTs, the EC's ports, the GPE blocks.
//!
//! Written by tools/idl from idl/power.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "power";
pub const VERSION: u16 = 2;

pub const OP_VERSION: u8 = 0;
pub const OP_OFF: u8 = 1;
pub const OP_RESET: u8 = 2;
pub const OP_BUTTON: u8 = 3;
pub const OP_ROUTE: u8 = 12;
pub const OP_ROUTE_PATH: u8 = 13;
pub const OP_HIBERNATE: u8 = 4;
pub const OP_WOKE: u8 = 5;
pub const OP_BATTERY: u8 = 6;
pub const OP_BATTERIES: u8 = 7;
pub const OP_WATCH: u8 = 8;
pub const OP_EVENT: u8 = 9;
pub const OP_HOLD: u8 = 10;
pub const OP_READY: u8 = 11;
pub const OP_I2C_HID: u8 = 14;
pub const OP_THERMAL: u8 = 15;
pub const OP_SAVINGS: u8 = 16;
pub const OP_PLATFORM_DEVICES: u8 = 17;
pub const OP_CAN_SUSPEND: u8 = 18;

/// The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    pub version: u16,
}

impl Version {
    pub const OP: u8 = 0;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.version)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let version = get_u16(message, &mut at)?;
        (at == message.len()).then_some(Version { version })
    }
}

/// Switch the machine off (ACPI S5, or PSCI SYSTEM_OFF). Answered only if it did not work: Failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Off;

impl Off {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Off)
    }
}

/// Reset the machine (ACPI's reset register or port 0xCF9, or PSCI SYSTEM_RESET). Answered only if it did not work: Failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reset;

impl Reset {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Reset)
    }
}

/// From power to init, unasked: the power button was pressed (K15). init switches off as for Off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Button;

impl Button {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Button)
    }
}

/// Where a PCI pin's interrupt arrives (K14), as the firmware's _PRT says: the bus, the slot (device number) and the pin (0-3 for INTA#-INTD#). Answered with Route, or with nothing (no fields) where the firmware says nothing. Whoever holds the device's handle tells the kernel (abi::device::ROUTE).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Route {
    pub bus: u8,
    pub device: u8,
    pub pin: u8,
}

impl Route {
    pub const OP: u8 = 12;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.bus)?;
        put_u8(out, &mut at, self.device)?;
        put_u8(out, &mut at, self.pin)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let bus = get_u8(message, &mut at)?;
        let device = get_u8(message, &mut at)?;
        let pin = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Route { bus, device, pin })
    }
}

/// Where a PCI pin's interrupt arrives, the bridges above it known (K14's bridges): the root bus; each PCI-to-PCI bridge from the root down, a byte each (device << 3 | function: the first on the root bus, each next on the bus behind the one before; at most abi::power::ROUTE_PATH_BRIDGES), as the kernel's device::PCI_PATH gives them; the slot on the bus behind the last; and the pin (0-3 for INTA#-INTD#). The nearest bridge with a _PRT of its own that has the slot's pin says where it goes, else the pin is swizzled on up, and at the root bus the root's _PRT says - as Route after the kernel's whole swizzle when no bridge has one. Answered as Route is: Routed, or nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoutePath<'a> {
    pub bus: u8,
    pub bridges: &'a [u8],
    pub device: u8,
    pub pin: u8,
}

impl<'a> RoutePath<'a> {
    pub const OP: u8 = 13;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.bus)?;
        put_bytes8(out, &mut at, self.bridges)?;
        put_u8(out, &mut at, self.device)?;
        put_u8(out, &mut at, self.pin)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let bus = get_u8(message, &mut at)?;
        let bridges = get_bytes8(message, &mut at)?;
        let device = get_u8(message, &mut at)?;
        let pin = get_u8(message, &mut at)?;
        (at == message.len()).then_some(RoutePath { bus, bridges, device, pin })
    }
}

/// Route's answer: abi::device::route(gsi, level, active_low) - the global system interrupt in the low 32 bits, bit 32 level-triggered, bit 33 active low.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Routed {
    pub route: u64,
}

impl Routed {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u64(out, &mut at, self.route)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let route = get_u64(message, &mut at)?;
        (at == message.len()).then_some(Routed { route })
    }
}

/// Why Off or Reset did not work, as text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failed<'a> {
    pub why: &'a str,
}

impl<'a> Failed<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_text(out, &mut at, self.why)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let why = get_text(message, &mut at)?;
        (at == message.len()).then_some(Failed { why })
    }
}

/// How the machine is switched off (abi::PowerInfo, 44 bytes), sent by init on power's second startup channel - not an answer. `kind` is 1 for ACPI, 2 for PSCI; `reset_from_fadt` is 1 or 0. Its handles depend on the fields, so none are listed here: for PSCI, the power handle; for ACPI, the DSDT's memory, then I/O ports for PM1a control, PM1b control if `pm1b_control` is not 0, the SMI command port if `smi_command` is not 0, and the reset port; then, if `sci` is not 0, PM1a's event ports, PM1b's if `pm1b_event` is not 0, and the SCI's interrupt line last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Description {
    pub kind: u8,
    pub dsdt: u64,
    pub dsdt_length: u32,
    pub pm1a_control: u16,
    pub pm1b_control: u16,
    pub pm1_control_length: u8,
    pub smi_command: u16,
    pub acpi_enable: u8,
    pub reset_port: u16,
    pub reset_value: u8,
    pub reset_from_fadt: u8,
    pub pm1a_event: u16,
    pub pm1b_event: u16,
    pub pm1_event_length: u8,
    pub sci: u16,
    pub ssdts: u8,
    pub ec_data: u16,
    pub ec_command: u16,
    pub gpe0_block: u16,
    pub gpe0_length: u8,
    pub gpe1_block: u16,
    pub gpe1_length: u8,
    pub gpe1_base: u8,
}

impl Description {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.kind)?;
        put_u64(out, &mut at, self.dsdt)?;
        put_u32(out, &mut at, self.dsdt_length)?;
        put_u16(out, &mut at, self.pm1a_control)?;
        put_u16(out, &mut at, self.pm1b_control)?;
        put_u8(out, &mut at, self.pm1_control_length)?;
        put_u16(out, &mut at, self.smi_command)?;
        put_u8(out, &mut at, self.acpi_enable)?;
        put_u16(out, &mut at, self.reset_port)?;
        put_u8(out, &mut at, self.reset_value)?;
        put_u8(out, &mut at, self.reset_from_fadt)?;
        put_u16(out, &mut at, self.pm1a_event)?;
        put_u16(out, &mut at, self.pm1b_event)?;
        put_u8(out, &mut at, self.pm1_event_length)?;
        put_u16(out, &mut at, self.sci)?;
        put_u8(out, &mut at, self.ssdts)?;
        put_u16(out, &mut at, self.ec_data)?;
        put_u16(out, &mut at, self.ec_command)?;
        put_u16(out, &mut at, self.gpe0_block)?;
        put_u8(out, &mut at, self.gpe0_length)?;
        put_u16(out, &mut at, self.gpe1_block)?;
        put_u8(out, &mut at, self.gpe1_length)?;
        put_u8(out, &mut at, self.gpe1_base)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let kind = get_u8(message, &mut at)?;
        let dsdt = get_u64(message, &mut at)?;
        let dsdt_length = get_u32(message, &mut at)?;
        let pm1a_control = get_u16(message, &mut at)?;
        let pm1b_control = get_u16(message, &mut at)?;
        let pm1_control_length = get_u8(message, &mut at)?;
        let smi_command = get_u16(message, &mut at)?;
        let acpi_enable = get_u8(message, &mut at)?;
        let reset_port = get_u16(message, &mut at)?;
        let reset_value = get_u8(message, &mut at)?;
        let reset_from_fadt = get_u8(message, &mut at)?;
        let pm1a_event = get_u16(message, &mut at)?;
        let pm1b_event = get_u16(message, &mut at)?;
        let pm1_event_length = get_u8(message, &mut at)?;
        let sci = get_u16(message, &mut at)?;
        let ssdts = get_u8(message, &mut at)?;
        let ec_data = get_u16(message, &mut at)?;
        let ec_command = get_u16(message, &mut at)?;
        let gpe0_block = get_u16(message, &mut at)?;
        let gpe0_length = get_u8(message, &mut at)?;
        let gpe1_block = get_u16(message, &mut at)?;
        let gpe1_length = get_u8(message, &mut at)?;
        let gpe1_base = get_u8(message, &mut at)?;
        (at == message.len()).then_some(Description { kind, dsdt, dsdt_length, pm1a_control, pm1b_control, pm1_control_length, smi_command, acpi_enable, reset_port, reset_value, reset_from_fadt, pm1a_event, pm1b_event, pm1_event_length, sci, ssdts, ec_data, ec_command, gpe0_block, gpe0_length, gpe1_block, gpe1_length, gpe1_base })
    }
}

/// From power to init, unasked (lid-1, suspend-1): the lid asks for the machine to be hibernated. init runs `hibernate image` once the user has said where its passphrase comes from; until then it says so and does nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hibernate;

impl Hibernate {
    pub const OP: u8 = 4;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Hibernate)
    }
}

/// From power to init, unasked (suspend-1): the machine is back from S3, where every device lost its state. init restarts every driver with a device, a DMA buffer or an interrupt line, and what uses them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Woke;

impl Woke {
    pub const OP: u8 = 5;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Woke)
    }
}

/// From init to power (battery-2), for the shell's `battery`: the batteries' state. power answers Batteries on the same channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery;

impl Battery {
    pub const OP: u8 = 6;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Battery)
    }
}

/// From power to init, the answer to Battery (battery-2), which init passes to the shell. `source`: 0 not known, 1 mains, 2 the battery. `count`: batteries in their bays. `percent`: of all of them together, 255 if not known. `state`: ACPI's _BST bits of any of them (1 discharging, 2 charging, 4 critical). `rate_mw`: their sum, 0 if not known. `minutes`: to empty when discharging, to full when charging, 0xFFFFFFFF if not known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Batteries {
    pub source: u8,
    pub count: u8,
    pub percent: u8,
    pub state: u8,
    pub rate_mw: u32,
    pub minutes: u32,
}

impl Batteries {
    pub const OP: u8 = 7;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.source)?;
        put_u8(out, &mut at, self.count)?;
        put_u8(out, &mut at, self.percent)?;
        put_u8(out, &mut at, self.state)?;
        put_u32(out, &mut at, self.rate_mw)?;
        put_u32(out, &mut at, self.minutes)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let source = get_u8(message, &mut at)?;
        let count = get_u8(message, &mut at)?;
        let percent = get_u8(message, &mut at)?;
        let state = get_u8(message, &mut at)?;
        let rate_mw = get_u32(message, &mut at)?;
        let minutes = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Batteries { source, count, percent, state, rate_mw, minutes })
    }
}

/// From a program on "power.watch" (K159), passed on by init to power as it is: told Event on `events` from now until it is closed - first the state as it is (each lid, the source, the batteries), then each change.
///
/// Its handles, in order: events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Watch;

impl Watch {
    pub const OP: u8 = 8;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Watch)
    }
}

/// From power to a watcher (K159). `kind`: 1 the power button pressed, 2 a lid (value 1 open, 0 closed), 3 the power source (value 1 mains, 2 the battery), 4 the batteries' charge (value the percent: at each step of 5, and at once at 10 and 5 on battery), 5 about to suspend, 6 back from suspend (value 1) or a suspend that did not happen (value 0), 7 a thermal zone at a trip point (value tenths of a degree Celsius), 8 whether the batteries charge (power-watch-1: value 1 charging, 0 not - on the battery, or on the mains and full or held below full; told after the charge, where one is known). `text`: a line to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Event<'a> {
    pub kind: u8,
    pub value: u32,
    pub text: &'a str,
}

impl<'a> Event<'a> {
    pub const OP: u8 = 9;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.kind)?;
        put_u32(out, &mut at, self.value)?;
        put_text(out, &mut at, self.text)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let kind = get_u8(message, &mut at)?;
        let value = get_u32(message, &mut at)?;
        let text = get_text(message, &mut at)?;
        (at == message.len()).then_some(Event { kind, value, text })
    }
}

/// From a watcher to power, on its watch channel (suspend-3, K158): wait for my Ready before each suspend. Sent once; power reads it when a suspend comes. `name`: what power calls it in its log if it does not answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hold<'a> {
    pub name: &'a str,
}

impl<'a> Hold<'a> {
    pub const OP: u8 = 10;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text(message, &mut at)?;
        (at == message.len()).then_some(Hold { name })
    }
}

/// From a watcher that holds, to power, after Event kind 5 (about to suspend): done - the machine may sleep. power waits 2 s at most for every holder's (abi::power::SUSPEND_WAIT_MS), then suspends anyway and says who did not answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ready;

impl Ready {
    pub const OP: u8 = 11;
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Ready)
    }
}

/// From a program on "power.watch" (i2c-hid-1, K220), passed on by init as Watch is: which HID-over-I2C devices (touchpads, touchscreens) the firmware describes. Answered on `answer` with I2cDevices, and the channel closed.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct I2cHid;

impl I2cHid {
    pub const OP: u8 = 14;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(I2cHid)
    }
}

/// I2cHid's answer: devices::i2c_hid::encode's bytes - a count, then each device's controller (PCI device and function, 0xFF 0xFF off PCI), flags (bit 0 a GPIO pin, bit 1 SSCN, bit 2 FMCN), address, speed in Hz, HID descriptor register, GPIO pin, the controller's SSCN and FMCN counts, and its path. A count of 0 where there are none, or no ACPI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct I2cDevices<'a> {
    pub devices: &'a [u8],
}

impl<'a> I2cDevices<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_bytes(out, &mut at, self.devices)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let devices = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(I2cDevices { devices })
    }
}

/// From a program on "power.watch" (sysinfo-thermal-1, K243), passed on by init as I2cHid is: what the firmware's ACPI thermal zones say, for `sysinfo`. power runs each zone's _TMP, _CRT, _HOT and _PSV when asked - not polled for this. Answered on `answer` with ThermalZones, and the channel closed.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thermal;

impl Thermal {
    pub const OP: u8 = 15;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Thermal)
    }
}

/// Thermal's answer: devices::acpi_thermal::encode_zones's bytes - a count (at most acpi_thermal::ZONES_TOLD_MAX), then each zone's path (a length byte, then its bytes) and four u32s, little-endian: its temperature (_TMP), critical (_CRT), hot (_HOT) and passive (_PSV) trips, in tenths of a kelvin as ACPI gives them, 0xFFFFFFFF where the firmware gives none or it could not be read. A count of 0 where there are none, or no ACPI. Then, only where power drives a fan (k243-sensors-1), devices::acpi_thermal::encode_thermal adds the fans: a count (1 to acpi_thermal::FANS_TOLD_MAX), then each fan's path (a length byte, then its bytes), a flags byte (bit 0 driven, bit 1 on, bit 2 variable speed, bit 3 percent) and two u32s, little-endian: its level (_FSL) and speed in RPM (_FST), 0xFFFFFFFF where not known. The field's layout grew; the message's did not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThermalZones<'a> {
    pub zones: &'a [u8],
}

impl<'a> ThermalZones<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_bytes(out, &mut at, self.zones)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let zones = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(ThermalZones { zones })
    }
}

/// From a program on "power.watch" (m7-power-1, K247), passed on by init as Thermal is: what each power item saves, for `energy`. power works it out when asked, from the kernel's idle-state counters and the firmware's _CST and _TSS powers (devices::savings). Answered on `answer` with SavingsLines, and the channel closed.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Savings;

impl Savings {
    pub const OP: u8 = 16;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Savings)
    }
}

/// Savings's answer: lines of text, each ended by a newline - an item each (the idle states, throttling, the speed cap, what is drawn), with a number only where a measured time and a firmware power stand behind it; empty where power has no firmware (no ACPI).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavingsLines<'a> {
    pub lines: &'a [u8],
}

impl<'a> SavingsLines<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_bytes(out, &mut at, self.lines)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let lines = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(SavingsLines { lines })
    }
}

/// From the gpio driver on its "platform.gpio" or i2chid on its "platform.i2c" (platform-dev-1) - channels init grants those two services alone, never in the registry, never power.watch - passed on by init: the controllers only the ACPI namespace describes that power asked the kernel for and was granted (abi::device::PLATFORM) - AMD's and Intel's GPIO controllers for the gpio driver, AMD's I2C controllers for i2chid. `asker`: 1 the gpio driver, 2 i2chid - written by init from the channel the request came on, whatever the program put there; power tells each asker its own kind of controller only. Answered on `answer` with one PlatformDevice per controller, each carrying a copy of its device handle, then the channel closed. 17: 15 and 16 are m7-power-1's THERMAL and SAVINGS.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlatformDevices {
    pub asker: u8,
}

impl PlatformDevices {
    pub const OP: u8 = 17;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.asker)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let asker = get_u8(message, &mut at)?;
        (at == message.len()).then_some(PlatformDevices { asker })
    }
}

/// PlatformDevices' answer, one per controller: devices::acpi_pins::Granted's bytes - its kind (1 AMD GPIO, 2 Intel GPIO, 3 AMD I2C), an I2C controller's clock in kHz, its ranges in the grant's pages (offset, length), a GPIO controller's pins HID-over-I2C devices interrupt on (pin, level, polarity), its _HID and its path - and its device handle (registers and its line, no DMA).
///
/// Its handles, in order: device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlatformDevice<'a> {
    pub controller: &'a [u8],
}

impl<'a> PlatformDevice<'a> {
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_bytes(out, &mut at, self.controller)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let controller = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(PlatformDevice { controller })
    }
}

/// From a program on "power.watch" (desktop-basics-1), passed on by init as Thermal is: can this machine suspend to RAM? For the desktop menu's Sleep, shown only where it can. Answered on `answer` with SuspendAbility, and the channel closed. 18: 17 is platform-dev-1's PlatformDevices.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanSuspend;

impl CanSuspend {
    pub const OP: u8 = 18;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(CanSuspend)
    }
}

/// CanSuspend's answer: 1 if S3 is there (the DSDT's \_S3 and the kernel's FACS), else 0 - 0 too where power has no firmware (no ACPI).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuspendAbility {
    pub can: u8,
}

impl SuspendAbility {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.can)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        let can = get_u8(message, &mut at)?;
        (at == message.len()).then_some(SuspendAbility { can })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    Off(Off),
    Reset(Reset),
    Button(Button),
    Route(Route),
    RoutePath(RoutePath<'a>),
    Hibernate(Hibernate),
    Woke(Woke),
    Battery(Battery),
    Batteries(Batteries),
    Watch(Watch),
    Event(Event<'a>),
    Hold(Hold<'a>),
    Ready(Ready),
    I2cHid(I2cHid),
    Thermal(Thermal),
    Savings(Savings),
    PlatformDevices(PlatformDevices),
    CanSuspend(CanSuspend),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Off::OP => Off::decode(message).map(Request::Off),
            Reset::OP => Reset::decode(message).map(Request::Reset),
            Button::OP => Button::decode(message).map(Request::Button),
            Route::OP => Route::decode(message).map(Request::Route),
            RoutePath::OP => RoutePath::decode(message).map(Request::RoutePath),
            Hibernate::OP => Hibernate::decode(message).map(Request::Hibernate),
            Woke::OP => Woke::decode(message).map(Request::Woke),
            Battery::OP => Battery::decode(message).map(Request::Battery),
            Batteries::OP => Batteries::decode(message).map(Request::Batteries),
            Watch::OP => Watch::decode(message).map(Request::Watch),
            Event::OP => Event::decode(message).map(Request::Event),
            Hold::OP => Hold::decode(message).map(Request::Hold),
            Ready::OP => Ready::decode(message).map(Request::Ready),
            I2cHid::OP => I2cHid::decode(message).map(Request::I2cHid),
            Thermal::OP => Thermal::decode(message).map(Request::Thermal),
            Savings::OP => Savings::decode(message).map(Request::Savings),
            PlatformDevices::OP => PlatformDevices::decode(message).map(Request::PlatformDevices),
            CanSuspend::OP => CanSuspend::decode(message).map(Request::CanSuspend),
            _ => None,
        }
    }
}

#[cfg(test)]
mod written_tests {
    use super::*;

    #[test]
    fn every_message_goes_out_and_comes_back() {
        let mut out = [0u8; 512];
        let sent = Version { version: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Version::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Version(sent)));
        assert_eq!(Version::decode(&out[..n + 1]), None);
        let sent = Off;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Off::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Off(sent)));
        assert_eq!(Off::decode(&out[..n + 1]), None);
        let sent = Reset;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Reset::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Reset(sent)));
        assert_eq!(Reset::decode(&out[..n + 1]), None);
        let sent = Button;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Button::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Button(sent)));
        assert_eq!(Button::decode(&out[..n + 1]), None);
        let sent = Route { bus: 7, device: 7, pin: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Route::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Route(sent)));
        assert_eq!(Route::decode(&out[..n + 1]), None);
        let sent = RoutePath { bus: 7, bridges: b"x", device: 7, pin: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(RoutePath::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::RoutePath(sent)));
        assert_eq!(RoutePath::decode(&out[..n + 1]), None);
        let sent = Routed { route: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Routed::decode(&out[..n]), Some(sent));
        assert_eq!(Routed::decode(&out[..n + 1]), None);
        let sent = Failed { why: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Failed::decode(&out[..n]), Some(sent));
        let sent = Description { kind: 7, dsdt: 0x1234_5678_9abc_def0, dsdt_length: 0x1234_5678, pm1a_control: 0x1234, pm1b_control: 0x1234, pm1_control_length: 7, smi_command: 0x1234, acpi_enable: 7, reset_port: 0x1234, reset_value: 7, reset_from_fadt: 7, pm1a_event: 0x1234, pm1b_event: 0x1234, pm1_event_length: 7, sci: 0x1234, ssdts: 7, ec_data: 0x1234, ec_command: 0x1234, gpe0_block: 0x1234, gpe0_length: 7, gpe1_block: 0x1234, gpe1_length: 7, gpe1_base: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Description::decode(&out[..n]), Some(sent));
        assert_eq!(Description::decode(&out[..n + 1]), None);
        let sent = Hibernate;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Hibernate::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Hibernate(sent)));
        assert_eq!(Hibernate::decode(&out[..n + 1]), None);
        let sent = Woke;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Woke::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Woke(sent)));
        assert_eq!(Woke::decode(&out[..n + 1]), None);
        let sent = Battery;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Battery::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Battery(sent)));
        assert_eq!(Battery::decode(&out[..n + 1]), None);
        let sent = Batteries { source: 7, count: 7, percent: 7, state: 7, rate_mw: 0x1234_5678, minutes: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Batteries::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Batteries(sent)));
        assert_eq!(Batteries::decode(&out[..n + 1]), None);
        let sent = Watch;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Watch::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Watch(sent)));
        assert_eq!(Watch::decode(&out[..n + 1]), None);
        let sent = Event { kind: 7, value: 0x1234_5678, text: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Event::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Event(sent)));
        let sent = Hold { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Hold::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Hold(sent)));
        let sent = Ready;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Ready::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Ready(sent)));
        assert_eq!(Ready::decode(&out[..n + 1]), None);
        let sent = I2cHid;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(I2cHid::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::I2cHid(sent)));
        assert_eq!(I2cHid::decode(&out[..n + 1]), None);
        let sent = I2cDevices { devices: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(I2cDevices::decode(&out[..n]), Some(sent));
        let sent = Thermal;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Thermal::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Thermal(sent)));
        assert_eq!(Thermal::decode(&out[..n + 1]), None);
        let sent = ThermalZones { zones: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(ThermalZones::decode(&out[..n]), Some(sent));
        let sent = Savings;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Savings::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Savings(sent)));
        assert_eq!(Savings::decode(&out[..n + 1]), None);
        let sent = SavingsLines { lines: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(SavingsLines::decode(&out[..n]), Some(sent));
        let sent = PlatformDevices { asker: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(PlatformDevices::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::PlatformDevices(sent)));
        assert_eq!(PlatformDevices::decode(&out[..n + 1]), None);
        let sent = PlatformDevice { controller: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(PlatformDevice::decode(&out[..n]), Some(sent));
        let sent = CanSuspend;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(CanSuspend::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::CanSuspend(sent)));
        assert_eq!(CanSuspend::decode(&out[..n + 1]), None);
        let sent = SuspendAbility { can: 7 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(SuspendAbility::decode(&out[..n]), Some(sent));
        assert_eq!(SuspendAbility::decode(&out[..n + 1]), None);
    }
}
