//! Configuration windows (K14, device-config-1): a service file's
//!
//! ```text
//! config-window FUNCTION FIRST-LAST [if FACT | unless FACT]
//! ```
//!
//! asks init for a window on one PCI function's configuration space,
//! FIRST to LAST inclusive (the kernel's device::CONFIG_WINDOW, prt-2):
//! a handle that reads the function's configuration space and writes
//! that range alone - no BAR, no interrupt, no DMA. power needs one to
//! run the firmware's `_SRS`, which sets an interrupt link by writing a
//! chipset's PIRQ routing registers (Intel's: PIRQA-D at 0x60-0x63 on
//! the PIIX and the ICH, PIRQE-H at 0x68-0x6B on the ICH alone).
//!
//! FUNCTION is `BB:DD.F` (hexadecimal bus, device, function), or
//! `isa-bridge`: every Intel PCI-to-ISA bridge (vendor 8086, class 06,
//! subclass 01) - the PIIX's and the ICH's LPC bridge, where the PIRQ
//! routers are on a PC - wherever the machine has it. Intel's only: the
//! same registers of another maker's bridge mean other things (the
//! review of device-config-1). The range must be in the
//! device-specific registers, 0x40 to 0xFF: the standard header is
//! never a window's (the kernel refuses it too, and capabilities; a
//! line asking for the header is wrong here, before any boot).
//!
//! The windows reach the service on the channel it is granted as
//! `config.windows` (`grant config.windows receive`): one message for
//! each window made, `MESSAGE` long, with the window as its one handle,
//! all sent before the service starts. A function the machine does not
//! have, or a range the kernel refuses, gives no message: the service
//! reads until the channel is empty, and does without the rest.

use crate::Condition;

/// Most `config-window` lines in a file.
pub const WINDOWS_MAX: usize = 4;

/// The first register a window may begin at: after the standard header.
pub const FIRST_ALLOWED: u8 = 0x40;

/// Intel's PCI vendor number: `isa-bridge` names only its bridges.
pub const INTEL: u16 = 0x8086;

/// Which PCI function a line names.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Function {
    /// `BB:DD.F`.
    At { bus: u8, device: u8, function: u8 },
    /// `isa-bridge`: an Intel PCI-to-ISA bridge (vendor 8086, class 06,
    /// subclass 01).
    IsaBridge,
}

impl Function {
    /// Whether the function at `bus:device.function`, of `vendor`,
    /// `class` and `subclass`, is this one.
    pub fn matches(self, bus: u8, device: u8, function: u8, vendor: u16, class: u8, subclass: u8) -> bool {
        match self {
            Function::At { bus: b, device: d, function: f } => (b, d, f) == (bus, device, function),
            Function::IsaBridge => (vendor, class, subclass) == (INTEL, 0x06, 0x01),
        }
    }
}

/// A `config-window` line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Window<'a> {
    pub function: Function,
    /// The first register, and the last (inclusive).
    pub first: u8,
    pub last: u8,
    pub only: Option<Condition<'a>>,
}

impl Window<'_> {
    /// How many bytes: CONFIG_WINDOW's length.
    pub fn length(&self) -> u16 {
        u16::from(self.last) - u16::from(self.first) + 1
    }
}

/// Reads a line's words after `config-window` and before its condition.
pub(crate) fn window<'a>(words: &[&str], only: Option<Condition<'a>>) -> Result<Window<'a>, &'static str> {
    let [function, range] = words else { return Err("config-window FUNCTION FIRST-LAST") };
    let function = match *function {
        "isa-bridge" => Function::IsaBridge,
        address => at(address).ok_or("a function is BB:DD.F in hexadecimal (device to 1f, function to 7), or isa-bridge")?,
    };
    let (first, last) = range.split_once('-').ok_or("a range is FIRST-LAST")?;
    let (first, last) = (register(first)?, register(last)?);
    if first < FIRST_ALLOWED {
        return Err("a window begins at 0x40 or later: the standard header is never a window's");
    }
    if last < first {
        return Err("a range's last register is before its first");
    }
    Ok(Window { function, first, last, only })
}

/// `BB:DD.F`, hexadecimal.
fn at(address: &str) -> Option<Function> {
    let (bus, rest) = address.split_once(':')?;
    let (device, function) = rest.split_once('.')?;
    let hex = |word: &str, most: u8| {
        if word.is_empty() || word.len() > 2 || !word.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        u8::from_str_radix(word, 16).ok().filter(|&n| n <= most)
    };
    Some(Function::At { bus: hex(bus, 0xFF)?, device: hex(device, 0x1F)?, function: hex(function, 7)? })
}

/// A register: `0x` and one or two hexadecimal digits.
fn register(word: &str) -> Result<u8, &'static str> {
    let digits = word.strip_prefix("0x").ok_or("a register is written 0x40 to 0xff")?;
    if digits.is_empty() || digits.len() > 2 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("a register is written 0x40 to 0xff");
    }
    u8::from_str_radix(digits, 16).map_err(|_| "a register is written 0x40 to 0xff")
}

/// What init sends with each window: `config`, the function's bus,
/// device and function, then the first and last register.
pub const MESSAGE: usize = 11;
const PREFIX: &[u8; 6] = b"config";

/// The message for a window on `bus:device.function`, `first` to `last`.
pub fn encode(bus: u8, device: u8, function: u8, first: u8, last: u8) -> [u8; MESSAGE] {
    let mut message = [0u8; MESSAGE];
    message[..6].copy_from_slice(PREFIX);
    message[6..].copy_from_slice(&[bus, device, function, first, last]);
    message
}

/// A message read back: (bus, device, function, first, last). None for
/// any other message, or one whose range is not a window's.
pub fn decode(message: &[u8]) -> Option<(u8, u8, u8, u8, u8)> {
    let rest = message.strip_prefix(PREFIX)?;
    let &[bus, device, function, first, last] = rest else { return None };
    (device <= 0x1F && function <= 7 && first >= FIRST_ALLOWED && last >= first).then_some((bus, device, function, first, last))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{service, Condition};

    #[test]
    fn a_line_names_a_function_or_the_isa_bridge_and_a_range() {
        let read = service(
            "power",
            "config-window isa-bridge 0x60-0x6b\nconfig-window 00:1f.0 0x40-0x40\nconfig-window ff:1f.7 0xf0-0xff if power\ngrant config.windows receive\n",
        )
        .unwrap();
        assert_eq!(read.config_windows.len(), 3);
        assert_eq!(read.config_windows[0], Window { function: Function::IsaBridge, first: 0x60, last: 0x6b, only: None });
        assert_eq!(read.config_windows[0].length(), 12);
        assert_eq!(read.config_windows[1].function, Function::At { bus: 0, device: 0x1f, function: 0 });
        assert_eq!(read.config_windows[1].length(), 1);
        assert_eq!(read.config_windows[2].function, Function::At { bus: 0xff, device: 0x1f, function: 7 });
        assert_eq!(read.config_windows[2].only, Some(Condition { fact: "power", holds: true }));
        assert_eq!(read.config_windows[2].length(), 16);
    }

    #[test]
    fn a_window_over_the_header_or_out_of_range_is_refused_when_read() {
        for (text, why) in [
            ("config-window isa-bridge 0x3c-0x40", "a window begins at 0x40 or later: the standard header is never a window's"),
            ("config-window isa-bridge 0x00-0xff", "a window begins at 0x40 or later: the standard header is never a window's"),
            ("config-window isa-bridge 0x6b-0x60", "a range's last register is before its first"),
            ("config-window isa-bridge 0x60-0x100", "a register is written 0x40 to 0xff"),
            ("config-window isa-bridge 60-6b", "a register is written 0x40 to 0xff"),
            ("config-window isa-bridge 0x60", "a range is FIRST-LAST"),
            ("config-window isa-bridge 0x-0x6b", "a register is written 0x40 to 0xff"),
            ("config-window isa-bridge 0x+6-0x6b", "a register is written 0x40 to 0xff"),
            ("config-window +0:1f.0 0x60-0x6b", "a function is BB:DD.F in hexadecimal (device to 1f, function to 7), or isa-bridge"),
            ("config-window 00:+1.0 0x60-0x6b", "a function is BB:DD.F in hexadecimal (device to 1f, function to 7), or isa-bridge"),
            ("config-window 00:20.0 0x60-0x6b", "a function is BB:DD.F in hexadecimal (device to 1f, function to 7), or isa-bridge"),
            ("config-window 00:1f.8 0x60-0x6b", "a function is BB:DD.F in hexadecimal (device to 1f, function to 7), or isa-bridge"),
            ("config-window 100:1f.0 0x60-0x6b", "a function is BB:DD.F in hexadecimal (device to 1f, function to 7), or isa-bridge"),
            ("config-window lpc 0x60-0x6b", "a function is BB:DD.F in hexadecimal (device to 1f, function to 7), or isa-bridge"),
            ("config-window isa-bridge", "config-window FUNCTION FIRST-LAST"),
            ("config-window isa-bridge 0x60-0x6b extra", "config-window FUNCTION FIRST-LAST"),
        ] {
            let error = service("x", text).expect_err(text);
            assert_eq!((error.line, error.what), (1, why), "{text}");
        }
        let error = service("x", "config-window isa-bridge 0x60-0x63\n").expect_err("no grant");
        assert_eq!((error.line, error.what), (0, "asks for config windows, but is not granted config.windows"));
        assert!(service("x", "config-window isa-bridge 0x60-0x63\ngrant config.windows receive\n").is_ok());
        let five = "config-window isa-bridge 0x60-0x6b\n".repeat(WINDOWS_MAX + 1);
        let error = service("x", &five).expect_err("five");
        assert_eq!((error.line, error.what), (WINDOWS_MAX + 1, "at most 4 config-window lines"));
    }

    #[test]
    fn the_isa_bridge_is_any_intel_pci_to_isa_bridge_and_an_address_only_itself() {
        // Q35's ICH9 LPC bridge at 00:1f.0, the PIIX3/4's at 00:01.0.
        assert!(Function::IsaBridge.matches(0, 0x1f, 0, INTEL, 0x06, 0x01));
        assert!(Function::IsaBridge.matches(0, 0x01, 0, INTEL, 0x06, 0x01));
        assert!(!Function::IsaBridge.matches(0, 0x14, 3, 0x1022, 0x06, 0x01), "AMD's LPC bridge: its 0x60-0x6b are not PIRQ routers");
        assert!(!Function::IsaBridge.matches(0, 0x1f, 0, INTEL, 0x06, 0x04), "a PCI-to-PCI bridge");
        assert!(!Function::IsaBridge.matches(0, 0x1f, 3, INTEL, 0x0c, 0x05), "the SMBus beside it");
        let at = Function::At { bus: 0, device: 0x1f, function: 0 };
        assert!(at.matches(0, 0x1f, 0, 0x1234, 0x01, 0x06));
        assert!(!at.matches(0, 0x1f, 1, INTEL, 0x06, 0x01));
        assert!(!at.matches(1, 0x1f, 0, INTEL, 0x06, 0x01));
    }

    #[test]
    fn a_message_says_the_function_and_range_and_nothing_else_is_one() {
        let message = encode(0, 0x1f, 0, 0x60, 0x6b);
        assert_eq!(&message[..6], b"config");
        assert_eq!(decode(&message), Some((0, 0x1f, 0, 0x60, 0x6b)));
        assert_eq!(decode(&message[..10]), None, "short");
        assert_eq!(decode(b"sleep"), None);
        assert_eq!(decode(&encode(0, 0x20, 0, 0x60, 0x6b)), None, "no device 0x20");
        assert_eq!(decode(&encode(0, 0x1f, 8, 0x60, 0x6b)), None, "no function 8");
        assert_eq!(decode(&encode(0, 0x1f, 0, 0x3f, 0x6b)), None, "the header");
        assert_eq!(decode(&encode(0, 0x1f, 0, 0x6b, 0x60)), None, "backwards");
        let mut long = [0u8; MESSAGE + 1];
        long[..MESSAGE].copy_from_slice(&message);
        assert_eq!(decode(&long), None, "long");
    }
}
