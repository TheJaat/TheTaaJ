//! The controllers only the ACPI namespace describes, for a laptop's
//! touchpad (K220, k220-k245-1): the GPIO pin controller its interrupt
//! is on, and AMD's I2C controllers. Neither is a PCI function: each is
//! a device in the namespace whose `_CRS` gives its registers (one
//! memory range, or one a community on Intel's GPIO) and its interrupt
//! (an I/O APIC input).
//!
//! `power` runs the interpreter and says what it finds (`controllers`,
//! `pin_interrupts`), so that a laptop's log tells what a driver would
//! need. Handing such a device to a driver needs the kernel - a device
//! handle for a memory range and an interrupt line only the firmware
//! names - which TheTaaJ has no way to do yet (k220-k245-1's Not done);
//! the drivers' side is hid::gpio and hid::designware::amd, host-tested.

use alloc::string::String;
use alloc::vec::Vec;
use aml::resource::Resource;
use hid::designware;
use hid::gpio::{amd, intel, Polarity, Trigger};

/// What a controller is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// AMD's I2C controller, and its input clock in kHz (the highest
    /// assumed where none is known).
    AmdI2c { clock_khz: u32 },
    /// AMD's I2C controller the PSP drives too: not for a driver here.
    PspI2c,
    /// AMD's GPIO controller.
    AmdGpio,
    /// Intel's GPIO controller, of a chipset whose layout is known.
    IntelGpio(&'static intel::Chipset),
    /// Intel's GPIO controller, of a chipset whose layout is not.
    IntelGpioUnknown,
}

/// Intel's GPIO controllers whose layout hid::gpio::intel does not have
/// (Sunrise Point-H, Cannon Point, Tiger Lake, Alder Lake, Meteor Lake):
/// named in the log as such.
pub const INTEL_GPIO_OTHERS: &[&str] = &["INT345D", "INT34BB", "INT3450", "INT34C5", "INT34C6", "INTC1055", "INTC1056", "INTC1057", "INTC1083"];

/// An interrupt line: the global system interrupt, and its trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub gsi: u32,
    pub level: bool,
    pub active_low: bool,
}

/// A controller found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Controller {
    pub path: String,
    pub hid: String,
    pub kind: Kind,
    /// Its memory ranges, in the `_CRS`'s order: (base, length).
    pub memory: Vec<(u64, u64)>,
    /// Its interrupt: the first line of the first interrupt descriptor.
    pub interrupt: Option<Line>,
}

/// What a controller is, by its `_HID` (or a `_CID`).
pub fn kind(id: &str) -> Option<Kind> {
    if designware::amd::is_i2c(id) {
        Some(Kind::AmdI2c { clock_khz: designware::amd::clock_khz(id) })
    } else if designware::amd::SHARED_WITH_PSP.contains(&id) {
        Some(Kind::PspI2c)
    } else if amd::IDS.contains(&id) {
        Some(Kind::AmdGpio)
    } else if let Some(chipset) = intel::chipset(id) {
        Some(Kind::IntelGpio(chipset))
    } else if INTEL_GPIO_OTHERS.contains(&id) {
        Some(Kind::IntelGpioUnknown)
    } else {
        None
    }
}

/// The controllers among `devices` that are there (`_STA`'s present
/// bit).
pub fn controllers(devices: &[aml::Device]) -> Vec<Controller> {
    let mut found = Vec::new();
    for device in devices.iter().filter(|d| d.status & 1 != 0) {
        let Some((id, kind)) = device.hid.iter().chain(device.cids.iter()).find_map(|id| Some((id, kind(id)?))) else { continue };
        let memory = device
            .resources
            .iter()
            .filter_map(|r| match r {
                Resource::Memory { base, length, .. } if *length > 0 => Some((*base, *length)),
                _ => None,
            })
            .collect();
        let interrupt = device.resources.iter().find_map(|r| match r {
            Resource::Irq { lines, level, active_low, .. } => lines.first().map(|&gsi| Line { gsi, level: *level, active_low: *active_low }),
            _ => None,
        });
        found.push(Controller { path: device.path.clone(), hid: id.clone(), kind, memory, interrupt });
    }
    found
}

/// A HID-over-I2C device's interrupt pin: its first `GpioInt`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinInterrupt {
    /// The device's path.
    pub device: String,
    pub pin: u16,
    /// The pin controller's path, as the namespace names it.
    pub controller: String,
    /// None if its polarity is the reserved value.
    pub trigger: Option<Trigger>,
}

/// The interrupt pins of the HID-over-I2C devices among `devices` that
/// are there.
pub fn pin_interrupts(devices: &[aml::Device]) -> Vec<PinInterrupt> {
    let mut found = Vec::new();
    for device in devices.iter().filter(|d| crate::i2c_hid::wanted(d)) {
        let first = device.resources.iter().find_map(|r| match r {
            Resource::Gpio { interrupt: true, pins, controller, level, polarity } => Some((pins.first().copied()?, controller, *level, *polarity)),
            _ => None,
        });
        if let Some((pin, controller, level, polarity)) = first {
            let trigger = Polarity::from_acpi(polarity).map(|polarity| Trigger { level, polarity });
            found.push(PinInterrupt { device: device.path.clone(), pin, controller: crate::i2c_hid::full_path(controller), trigger });
        }
    }
    found
}

/// What a kind is, in words.
pub fn describe_kind(kind: Kind) -> String {
    match kind {
        Kind::AmdI2c { clock_khz } => alloc::format!("AMD's I2C controller, {} MHz", clock_khz / 1000),
        Kind::PspI2c => "AMD's I2C controller shared with the PSP (not for a driver here)".into(),
        Kind::AmdGpio => "AMD's GPIO controller".into(),
        Kind::IntelGpio(chipset) => alloc::format!("Intel's GPIO controller ({})", chipset.name),
        Kind::IntelGpioUnknown => "Intel's GPIO controller (a layout not known here)".into(),
    }
}

/// A controller in one line, for power's log.
pub fn describe(c: &Controller) -> String {
    let mut line = alloc::format!("{} ({}): {}", c.path, c.hid, describe_kind(c.kind));
    let mut memory = c.memory.iter().map(|&(base, length)| alloc::format!("{base:#x} ({length:#x} bytes)"));
    match memory.next() {
        Some(first) => {
            line.push_str(" at ");
            line.push_str(&first);
            for more in memory {
                line.push_str(", ");
                line.push_str(&more);
            }
        }
        None => line.push_str(", no memory range"),
    }
    match c.interrupt {
        Some(l) => line.push_str(&alloc::format!("; GSI {} ({}, active {})", l.gsi, if l.level { "level" } else { "edge" }, if l.active_low { "low" } else { "high" })),
        None => line.push_str("; no interrupt"),
    }
    if let Kind::IntelGpio(chipset) = c.kind {
        if c.memory.len() != chipset.communities.len() {
            line.push_str(&alloc::format!(" - {} memory ranges where {} has {} communities", c.memory.len(), chipset.name, chipset.communities.len()));
        }
    }
    line
}

/// A device's interrupt pin in one line, with what its controller is
/// (from `controllers`) and whether that controller can take it.
pub fn describe_pin(p: &PinInterrupt, controllers: &[Controller]) -> String {
    let trigger = match p.trigger {
        Some(Trigger { level, polarity }) => alloc::format!(
            "{}, {}",
            if level { "level" } else { "edge" },
            match (level, polarity) {
                (true, Polarity::High) => "active high",
                (true, Polarity::Low) => "active low",
                (false, Polarity::High) => "rising",
                (false, Polarity::Low) => "falling",
                (_, Polarity::Both) => "both edges",
            }
        ),
        None => "a reserved polarity".into(),
    };
    let on = match controllers.iter().find(|c| c.path == p.controller) {
        Some(c) => {
            let fits = match c.kind {
                Kind::AmdGpio => p.pin < amd::PINS && usize::from(p.pin) * 4 != amd::MASTER,
                Kind::IntelGpio(chipset) => chipset.communities.iter().any(|r| (r.first..=r.last).contains(&p.pin)),
                _ => true,
            };
            alloc::format!("{}{}", describe_kind(c.kind), if fits { "" } else { " - which has no such pin" })
        }
        None => "a controller not found".into(),
    };
    alloc::format!("{}'s interrupt: pin {:#x} of {} ({on}), {trigger}", p.device, p.pin, p.controller)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i2c_hid;
    use aml::{Error, Host, Interpreter};

    struct Nothing;
    impl Host for Nothing {
        fn read(&mut self, space: u8, _: u64, _: u8) -> Result<u64, Error> {
            Err(Error::Host(space))
        }
        fn write(&mut self, space: u8, _: u64, _: u8, _: u64) -> Result<(), Error> {
            Err(Error::Host(space))
        }
    }

    /// A DSDT with only \_SB_.PCI0, and tools/fake-ssdt.py's table
    /// (`--touchpad 1 --pins 1`).
    fn loaded() -> Interpreter {
        let mut aml = Interpreter::new();
        let mut dsdt = alloc::vec::Vec::from(&b"DSDT\0\0\0\0\x02\0TAAJ  TAAJFAKE\x01\0\0\0TAAJ\x01\0\0\0"[..]);
        dsdt.extend_from_slice(b"\x10\x0D\\_SB_\x5B\x82\x05PCI0");
        dsdt[37] = 13;
        let length = dsdt.len() as u32;
        dsdt[4..8].copy_from_slice(&length.to_le_bytes());
        let sum = dsdt.iter().fold(0u8, |s, &b| s.wrapping_add(b));
        dsdt[9] = 0u8.wrapping_sub(sum);
        aml.load(&dsdt, &mut Nothing).expect("the DSDT loads");
        aml.load(include_bytes!("../testdata/ssdt-pins.aml"), &mut Nothing).expect("the fake SSDT loads");
        aml
    }

    #[test]
    fn the_controllers_only_acpi_describes_are_found_with_their_resources() {
        let mut aml = loaded();
        let devices = aml.devices(&mut Nothing);
        let found = controllers(&devices);
        let level_high = |gsi| Some(Line { gsi, level: true, active_low: false });
        let level_low = |gsi| Some(Line { gsi, level: true, active_low: true });
        assert_eq!(
            found,
            [
                Controller {
                    path: "\\_SB_.GPO0".into(),
                    hid: "INT344B".into(),
                    kind: Kind::IntelGpio(&intel::SUNRISE_POINT_LP),
                    memory: alloc::vec![(0xFDAF_0000, 0x10000), (0xFDAE_0000, 0x10000), (0xFDAC_0000, 0x10000)],
                    interrupt: level_low(14),
                },
                Controller { path: "\\_SB_.GPO1".into(), hid: "AMDI0030".into(), kind: Kind::AmdGpio, memory: alloc::vec![(0xFED8_1500, 0x400)], interrupt: level_low(7) },
                Controller { path: "\\_SB_.I2CA".into(), hid: "AMDI0010".into(), kind: Kind::AmdI2c { clock_khz: 150_000 }, memory: alloc::vec![(0xFEDC_2000, 0x1000)], interrupt: level_high(10) },
            ],
            "in the namespace's order; GPO2 is switched off; the PCI controller I2C1 is not one of them"
        );
        assert_eq!(describe(&found[2]), "\\_SB_.I2CA (AMDI0010): AMD's I2C controller, 150 MHz at 0xfedc2000 (0x1000 bytes); GSI 10 (level, active high)");
        assert_eq!(describe(&found[1]), "\\_SB_.GPO1 (AMDI0030): AMD's GPIO controller at 0xfed81500 (0x400 bytes); GSI 7 (level, active low)");
        assert_eq!(
            describe(&found[0]),
            "\\_SB_.GPO0 (INT344B): Intel's GPIO controller (Sunrise Point-LP) at 0xfdaf0000 (0x10000 bytes), 0xfdae0000 (0x10000 bytes), 0xfdac0000 (0x10000 bytes); GSI 14 (level, active low)"
        );
        // The touchpad on AMD's controller: found by i2c_hid, not on PCI.
        let (touchpads, problems) = i2c_hid::find_in(&mut aml, &mut Nothing, &devices);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(touchpads.len(), 2);
        assert_eq!((touchpads[0].path.as_str(), touchpads[0].pci, touchpads[0].address, touchpads[0].speed), ("\\_SB_.I2CA.TPD2", None, 0x2C, 1_000_000));
        assert_eq!((touchpads[0].descriptor_register, touchpads[0].gpio, touchpads[0].fast), (1, Some(9), None));
        assert_eq!(touchpads[1].path, "\\_SB_.PCI0.I2C1.TPD0");
    }

    #[test]
    fn a_touchpads_interrupt_pin_is_told_with_its_controller_and_trigger() {
        let mut aml = loaded();
        let devices = aml.devices(&mut Nothing);
        let pins = pin_interrupts(&devices);
        assert_eq!(
            pins,
            [
                PinInterrupt { device: "\\_SB_.I2CA.TPD2".into(), pin: 9, controller: "\\_SB_.GPO1".into(), trigger: Some(Trigger { level: false, polarity: Polarity::Both }) },
                PinInterrupt { device: "\\_SB_.PCI0.I2C1.TPD0".into(), pin: 0x55, controller: "\\_SB_.GPO0".into(), trigger: Some(Trigger { level: true, polarity: Polarity::Low }) },
            ],
            "TPD1 is switched off"
        );
        let found = controllers(&devices);
        assert_eq!(describe_pin(&pins[1], &found), "\\_SB_.PCI0.I2C1.TPD0's interrupt: pin 0x55 of \\_SB_.GPO0 (Intel's GPIO controller (Sunrise Point-LP)), level, active low");
        assert_eq!(describe_pin(&pins[0], &found), "\\_SB_.I2CA.TPD2's interrupt: pin 0x9 of \\_SB_.GPO1 (AMD's GPIO controller), edge, both edges");
        // Pins the controller has not; a controller not found.
        let at = |pin, controller: &str| PinInterrupt { pin, controller: controller.into(), ..pins[1].clone() };
        assert!(describe_pin(&at(152, "\\_SB_.GPO0"), &found).contains("(Sunrise Point-LP) - which has no such pin)"));
        assert!(!describe_pin(&at(151, "\\_SB_.GPO0"), &found).contains("no such pin"));
        assert!(describe_pin(&at(63, "\\_SB_.GPO1"), &found).contains("which has no such pin"), "AMD's pin 63 is the controller's register");
        assert!(describe_pin(&at(amd::PINS, "\\_SB_.GPO1"), &found).contains("which has no such pin"));
        assert!(!describe_pin(&at(62, "\\_SB_.GPO1"), &found).contains("no such pin"));
        assert!(describe_pin(&at(1, "\\_SB_.GPO9"), &found).contains("(a controller not found)"));
        let reserved = PinInterrupt { trigger: None, ..pins[1].clone() };
        assert!(describe_pin(&reserved, &found).ends_with("a reserved polarity"));
        let rising = PinInterrupt { trigger: Some(Trigger { level: false, polarity: Polarity::High }), ..pins[1].clone() };
        assert!(describe_pin(&rising, &found).ends_with("edge, rising"));
        let falling = PinInterrupt { trigger: Some(Trigger { level: false, polarity: Polarity::Low }), ..pins[1].clone() };
        assert!(describe_pin(&falling, &found).ends_with("edge, falling"));
        let high = PinInterrupt { trigger: Some(Trigger { level: true, polarity: Polarity::High }), ..pins[1].clone() };
        assert!(describe_pin(&high, &found).ends_with("level, active high"));
    }

    #[test]
    fn controllers_are_known_by_id_and_odd_ones_said_as_such() {
        assert_eq!(kind("AMDI0010"), Some(Kind::AmdI2c { clock_khz: 150_000 }));
        assert_eq!(kind("AMDI0019"), Some(Kind::PspI2c));
        assert_eq!(kind("AMD0030"), Some(Kind::AmdGpio));
        assert_eq!(kind("INT34BB"), Some(Kind::IntelGpioUnknown));
        assert_eq!(kind("PNP0C50"), None);
        assert_eq!(kind("INT33C2"), None, "Intel's ACPI-only I2C controllers: not here");
        let odd = |kind, memory: Vec<(u64, u64)>, interrupt| describe(&Controller { path: "\\X".into(), hid: "H".into(), kind, memory, interrupt });
        assert_eq!(odd(Kind::PspI2c, Vec::new(), None), "\\X (H): AMD's I2C controller shared with the PSP (not for a driver here), no memory range; no interrupt");
        assert_eq!(
            odd(Kind::IntelGpio(&intel::SUNRISE_POINT_LP), alloc::vec![(1, 2)], Some(Line { gsi: 3, level: false, active_low: false })),
            "\\X (H): Intel's GPIO controller (Sunrise Point-LP) at 0x1 (0x2 bytes); GSI 3 (edge, active high) - 1 memory ranges where Sunrise Point-LP has 3 communities"
        );
        assert_eq!(odd(Kind::IntelGpioUnknown, alloc::vec![(1, 2)], None), "\\X (H): Intel's GPIO controller (a layout not known here) at 0x1 (0x2 bytes); no interrupt");
        // A memory range of length 0 is no range; a _CID names one too.
        let device = aml::Device {
            path: "\\Y".into(),
            hid: Some("NOPE0000".into()),
            cids: alloc::vec!["AMDI0030".into()],
            uid: None,
            adr: None,
            status: 0xF,
            resources: alloc::vec![Resource::Memory { base: 5, length: 0, writable: true }, Resource::Irq { lines: Vec::new(), level: true, active_low: false, shared: false }],
            problems: Vec::new(),
        };
        assert_eq!(controllers(&[device]), [Controller { path: "\\Y".into(), hid: "AMDI0030".into(), kind: Kind::AmdGpio, memory: Vec::new(), interrupt: None }]);
    }
}
