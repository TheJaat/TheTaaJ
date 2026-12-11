//! The `power` protocol, version 2. Switching the machine off and resetting it (abi::power): between init and the power service, which only init can reach. init sends Off or Reset on the request channel; power sends Button there when the power button is pressed. On a second channel init sends a Description of how this machine is switched off. (init's own "power off" and "reboot" requests, and the kernel's "power" message to init, are init's protocol, not this one.) The power service does not serve Version yet. Version 2 (thermal-1, ec-1, gpe-1): Description grew with PowerInfo - the SSDTs, the EC's ports, the GPE blocks.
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

/// How the machine is switched off (abi::PowerInfo, 37 bytes), sent by init on power's second startup channel - not an answer. `kind` is 1 for ACPI, 2 for PSCI; `reset_from_fadt` is 1 or 0. Its handles depend on the fields, so none are listed here: for PSCI, the power handle; for ACPI, the DSDT's memory, then I/O ports for PM1a control, PM1b control if `pm1b_control` is not 0, the SMI command port if `smi_command` is not 0, and the reset port; then, if `sci` is not 0, PM1a's event ports, PM1b's if `pm1b_event` is not 0, and the SCI's interrupt line last.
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
        (at == message.len()).then_some(Description { kind, dsdt, dsdt_length, pm1a_control, pm1b_control, pm1_control_length, smi_command, acpi_enable, reset_port, reset_value, reset_from_fadt, pm1a_event, pm1b_event, pm1_event_length, sci, ssdts, ec_data, ec_command })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Version(Version),
    Off(Off),
    Reset(Reset),
    Button(Button),
    Route(Route),
}

impl Request {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &[u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Off::OP => Off::decode(message).map(Request::Off),
            Reset::OP => Reset::decode(message).map(Request::Reset),
            Button::OP => Button::decode(message).map(Request::Button),
            Route::OP => Route::decode(message).map(Request::Route),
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
        let sent = Routed { route: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Routed::decode(&out[..n]), Some(sent));
        assert_eq!(Routed::decode(&out[..n + 1]), None);
        let sent = Failed { why: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Failed::decode(&out[..n]), Some(sent));
        let sent = Description { kind: 7, dsdt: 0x1234_5678_9abc_def0, dsdt_length: 0x1234_5678, pm1a_control: 0x1234, pm1b_control: 0x1234, pm1_control_length: 7, smi_command: 0x1234, acpi_enable: 7, reset_port: 0x1234, reset_value: 7, reset_from_fadt: 7, pm1a_event: 0x1234, pm1b_event: 0x1234, pm1_event_length: 7, sci: 0x1234, ssdts: 7, ec_data: 0x1234, ec_command: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Description::decode(&out[..n]), Some(sent));
        assert_eq!(Description::decode(&out[..n + 1]), None);
    }
}
