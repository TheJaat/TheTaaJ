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
        let Some((id, mut kind)) = device.hid.iter().chain(device.cids.iter()).find_map(|id| Some((id, kind(id)?))) else { continue };
        // A bus the PSP drives too (where a PMIC or a VRM can sit) is
        // one whichever of its ids says so, before or after an I2C
        // controller's (the sixth review of platform-dev-1).
        if device.hid.iter().chain(device.cids.iter()).any(|id| designware::amd::SHARED_WITH_PSP.contains(&id.as_str())) {
            kind = Kind::PspI2c;
        }
        let memory = device
            .resources
            .iter()
            .filter_map(|r| match r {
                Resource::Memory { base, length, .. } if *length > 0 => Some((*base, *length)),
                // A memory address space (DWord or QWord) fixed at its
                // minimum: how firmware says registers above 4 GiB
                // (platform-dev-1). The translation is a bridge's; a
                // device's own registers have none.
                Resource::Address { kind: aml::resource::AddressKind::Memory, min, translation: 0, length, .. } if *length > 0 => Some((*min, *length)),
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

/// A string the firmware gave (a path, an id), fit for a log line
/// (review of k220-k245-1): a control byte - an escape that would move
/// the terminal's cursor or clear its screen, a newline that would fake
/// a line of its own - shown as `?`.
pub fn shown(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { '?' } else { c }).collect()
}

/// A controller in one line, for power's log.
pub fn describe(c: &Controller) -> String {
    let mut line = alloc::format!("{} ({}): {}", shown(&c.path), shown(&c.hid), describe_kind(c.kind));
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
    alloc::format!("{}'s interrupt: pin {:#x} of {} ({on}), {trigger}", shown(&p.device), p.pin, shown(&p.controller))
}

/// What power asks the kernel for one controller (platform-dev-1,
/// abi::device::PLATFORM): the hull of its memory ranges rounded out to
/// whole pages, its line, and where each range begins in the grant. The
/// kernel refuses it if the pages take in memory, another device's
/// registers or a line others hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub start: u64,
    pub size: u64,
    /// `abi::device::route(gsi, level, active_low)`, or NO_ROUTE.
    pub route: u64,
    /// Each memory range, as (offset from `start`, length), in the
    /// `_CRS`'s order: an Intel controller's communities.
    pub ranges: Vec<(u32, u32)>,
}

/// The largest grant power asks for: the kernel's PLATFORM_SIZE_MAX.
pub const ASK_SIZE_MAX: u64 = abi::device::PLATFORM_SIZE_MAX;

/// What to ask for `c`, if a driver here can drive it: AMD's GPIO and
/// I2C controllers, Intel's GPIO of a known layout - not the PSP's I2C,
/// nor a layout not known, nor a controller with no memory range or one
/// spread over more than ASK_SIZE_MAX. The pages asked are its `_CRS`
/// ranges' and nothing between them (the third review of
/// platform-dev-1): a controller whose ranges, rounded out to whole
/// pages, leave a page between them is not asked for, since one grant
/// of their hull would give that page too.
pub fn platform_ask(c: &Controller, page: u64) -> Option<Ask> {
    platform_ask_or_why(c, page).ok()
}

/// `platform_ask`, or why it is not asked for, as power says it.
pub fn platform_ask_or_why(c: &Controller, page: u64) -> Result<Ask, &'static str> {
    match c.kind {
        Kind::AmdGpio | Kind::IntelGpio(_) | Kind::AmdI2c { .. } => {}
        Kind::PspI2c | Kind::IntelGpioUnknown => return Err("not one a driver here drives"),
    }
    let wrong = "its memory ranges cannot be read";
    let first = c.memory.iter().map(|&(base, _)| base).min().ok_or("no memory range")?;
    let end = c.memory.iter().map(|&(base, length)| base.checked_add(length)).collect::<Option<Vec<_>>>().and_then(|ends| ends.into_iter().max()).ok_or(wrong)?;
    let start = first & !(page - 1);
    let end = end.checked_add(page - 1).ok_or(wrong)? & !(page - 1);
    if end - start > ASK_SIZE_MAX {
        return Err("its memory ranges spread over more than the kernel gives");
    }
    // Every page of the hull in some range's pages.
    let mut pages: Vec<(u64, u64)> = c.memory.iter().map(|&(base, length)| (base & !(page - 1), (base + length + page - 1) & !(page - 1))).collect();
    pages.sort_unstable();
    let mut covered = start;
    for (from, to) in pages {
        if from > covered {
            return Err("its memory ranges leave pages between them, which one grant would give too - not asked");
        }
        covered = covered.max(to);
    }
    let ranges = c.memory.iter().map(|&(base, length)| ((base - start) as u32, length as u32)).collect();
    let route = c.interrupt.map_or(abi::device::NO_ROUTE, |l| abi::device::route(l.gsi, l.level, l.active_low));
    Ok(Ask { start, size: end - start, route, ranges })
}

/// A controller power was granted, as told to its driver (gpio, i2chid)
/// on `abi::power::PLATFORM_DEVICES`'s channel, with the device's handle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Granted {
    /// `KIND_*`.
    pub kind: u8,
    /// An I2C controller's input clock in kHz; 0 for a GPIO controller.
    pub clock_khz: u32,
    pub hid: String,
    pub path: String,
    /// Its ranges in the grant's pages: (offset, length).
    pub ranges: Vec<(u32, u32)>,
    /// A GPIO controller's pins that HID-over-I2C devices interrupt on,
    /// each with its trigger.
    pub pins: Vec<(u16, Trigger)>,
}

pub const KIND_AMD_GPIO: u8 = 1;
pub const KIND_INTEL_GPIO: u8 = 2;
pub const KIND_AMD_I2C: u8 = 3;

impl Granted {
    /// For controller `c`, granted as `ask`, and the pins on it.
    pub fn of(c: &Controller, ask: &Ask, pins: &[PinInterrupt]) -> Granted {
        let (kind, clock_khz) = match c.kind {
            Kind::AmdGpio => (KIND_AMD_GPIO, 0),
            Kind::IntelGpio(_) => (KIND_INTEL_GPIO, 0),
            Kind::AmdI2c { clock_khz } => (KIND_AMD_I2C, clock_khz),
            Kind::PspI2c | Kind::IntelGpioUnknown => (0, 0),
        };
        let pins = pins.iter().filter(|p| p.controller == c.path).filter_map(|p| Some((p.pin, p.trigger?))).collect();
        Granted { kind, clock_khz, hid: c.hid.clone(), path: c.path.clone(), ranges: ask.ranges.clone(), pins }
    }

    /// Its bytes: kind, clock (4), then counted: ranges (8 each), pins
    /// (pin 2, level 1, polarity 1), the hid and the path (a length byte
    /// each).
    pub fn encode(&self) -> Vec<u8> {
        let mut b = alloc::vec![self.kind];
        b.extend_from_slice(&self.clock_khz.to_le_bytes());
        b.push(self.ranges.len().min(255) as u8);
        for &(offset, length) in self.ranges.iter().take(255) {
            b.extend_from_slice(&offset.to_le_bytes());
            b.extend_from_slice(&length.to_le_bytes());
        }
        b.push(self.pins.len().min(255) as u8);
        for &(pin, trigger) in self.pins.iter().take(255) {
            b.extend_from_slice(&pin.to_le_bytes());
            b.push(u8::from(trigger.level));
            b.push(match trigger.polarity {
                Polarity::High => 0,
                Polarity::Low => 1,
                Polarity::Both => 2,
            });
        }
        for text in [&self.hid, &self.path] {
            let bytes = &text.as_bytes()[..text.len().min(255)];
            b.push(bytes.len() as u8);
            b.extend_from_slice(bytes);
        }
        b
    }

    /// `encode`'s bytes read back; None for anything else.
    pub fn decode(b: &[u8]) -> Option<Granted> {
        let mut at = 0;
        let mut take = |n: usize| {
            let part = b.get(at..at + n)?;
            at += n;
            Some(part)
        };
        let kind = take(1)?[0];
        let clock_khz = u32::from_le_bytes(take(4)?.try_into().ok()?);
        let mut ranges = Vec::new();
        for _ in 0..take(1)?[0] {
            let range = take(8)?;
            ranges.push((u32::from_le_bytes(range[..4].try_into().ok()?), u32::from_le_bytes(range[4..].try_into().ok()?)));
        }
        let mut pins = Vec::new();
        for _ in 0..take(1)?[0] {
            let pin = take(4)?;
            let polarity = Polarity::from_acpi(pin[3])?;
            pins.push((u16::from_le_bytes([pin[0], pin[1]]), Trigger { level: pin[2] != 0, polarity }));
        }
        // No control byte: the drivers say these in their log lines.
        let mut text = || -> Option<String> {
            let n = take(1)?[0] as usize;
            core::str::from_utf8(take(n)?).ok().filter(|t| !t.chars().any(char::is_control)).map(String::from)
        };
        let (hid, path) = (text()?, text()?);
        (at == b.len() && matches!(kind, KIND_AMD_GPIO | KIND_INTEL_GPIO | KIND_AMD_I2C)).then_some(Granted { kind, clock_khz, hid, path, ranges, pins })
    }
}

/// gpio.pins (platform-dev-1), from i2chid to the gpio driver: "tell me
/// when pin P of controller C fires" - WATCH, the pin (2 bytes), the
/// controller's path - with the channel the news goes on. The gpio
/// driver sends FIRED on it each time the pin fires; for a level pin
/// the watcher answers SERVED once it has read its device, and the pin
/// is let through again. Anything else on the channel - an empty
/// message, gpio's way of asking whether the watcher is still there -
/// the watcher ignores.
pub const WATCH: u8 = b'W';
pub const FIRED: u8 = b'F';
pub const SERVED: u8 = b'S';

/// A WATCH request's bytes.
pub fn watch(pin: u16, controller: &str) -> Vec<u8> {
    let mut b = alloc::vec![WATCH];
    b.extend_from_slice(&pin.to_le_bytes());
    b.extend_from_slice(controller.as_bytes());
    b
}

/// A WATCH request read back: the pin and the controller's path.
pub fn watch_of(b: &[u8]) -> Option<(u16, &str)> {
    match b {
        [WATCH, low, high, path @ ..] if !path.is_empty() => Some((u16::from_le_bytes([*low, *high]), core::str::from_utf8(path).ok()?)),
        _ => None,
    }
}

/// The bytes of AMD's GPIO registers a driver reaches: the pins' (4
/// bytes each, up to 0x2DC) and the summary's (0x2F8-0x2FF):
/// hid::gpio::amd's SUMMARY_HIGH + 4.
pub const AMD_GPIO_SPAN: u64 = 0x300;

/// Whether a controller's registers, as `granted` says where they are in
/// its grant's pages, all lie in the `bar_size` bytes its device handle
/// maps (the review of platform-dev-1: AMD's offset was not checked).
/// AMD's from its first range's offset, AMD_GPIO_SPAN long; Intel's
/// each community's range.
pub fn registers_fit(granted: &Granted, bar_size: u64) -> bool {
    let fits = |offset: u32, length: u64| u64::from(offset).checked_add(length).is_some_and(|end| end <= bar_size);
    match granted.kind {
        KIND_AMD_GPIO => granted.ranges.first().is_some_and(|&(offset, _)| fits(offset, AMD_GPIO_SPAN)),
        _ => !granted.ranges.is_empty() && granted.ranges.iter().all(|&(offset, length)| fits(offset, u64::from(length))),
    }
}

/// The most watchers gpio keeps, and the most on one pin.
pub const WATCHERS_MAX: usize = 32;
pub const WATCHERS_PER_PIN: usize = 4;

/// Whether gpio takes a WATCH of `pin` on controller `path` ("*": any
/// controller's), with `watched` (path, pin) already: only a pin the
/// firmware says a HID-over-I2C device interrupts on - one power named
/// for a controller gpio drives (`served`: each one's path and pins) -
/// and within the caps.
pub fn may_watch(served: &[(&str, &[u16])], watched: &[(&str, u16)], path: &str, pin: u16) -> Result<(), &'static str> {
    if !served.iter().any(|(p, pins)| (path == "*" || *p == path) && pins.contains(&pin)) {
        return Err("not a pin the firmware gives a device's interrupt on");
    }
    if watched.len() >= WATCHERS_MAX {
        return Err("too many watchers");
    }
    if watched.iter().filter(|(p, n)| *p == path && *n == pin).count() >= WATCHERS_PER_PIN {
        return Err("too many watchers of that pin");
    }
    Ok(())
}

/// A WATCH taken or refused as `may_watch` says, on the watchers left
/// once those whose end is closed (`gone`) are taken out - before the
/// caps are counted, so that watchers that went away do not use them up
/// for good (the third review of platform-dev-1). The watchers taken out
/// come back, for their channels to be closed; the caller holds the
/// list locked throughout.
pub fn watch_pruned<H: Copy>(
    served: &[(&str, &[u16])],
    watchers: &mut Vec<(String, u16, H)>,
    mut gone: impl FnMut(H) -> bool,
    path: &str,
    pin: u16,
) -> (Result<(), &'static str>, Vec<H>) {
    let mut dead = Vec::new();
    watchers.retain(|&(_, _, channel)| {
        let alive = !gone(channel);
        if !alive {
            dead.push(channel);
        }
        alive
    });
    let watched: Vec<(&str, u16)> = watchers.iter().map(|(p, n, _)| (p.as_str(), *n)).collect();
    (may_watch(served, &watched, path, pin), dead)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i2c_hid;

    #[test]
    fn a_controllers_registers_must_lie_in_its_grant() {
        let amd = |offset: u32| Granted { kind: KIND_AMD_GPIO, clock_khz: 0, hid: "AMDI0030".into(), path: "\\_SB_.GPIO".into(), ranges: alloc::vec![(offset, 0x400)], pins: alloc::vec![] };
        assert!(registers_fit(&amd(0x500), 0x1000));
        assert!(registers_fit(&amd(0xD00), 0x1000), "0xD00 + 0x300 is the page's end");
        // The review of platform-dev-1: an offset past the page mapped.
        assert!(!registers_fit(&amd(0xE00), 0x1000));
        assert!(!registers_fit(&amd(u32::MAX), 0x1000));
        let mut none = amd(0);
        none.ranges.clear();
        assert!(!registers_fit(&none, 0x1000));
        let intel = |ranges: alloc::vec::Vec<(u32, u32)>| Granted { kind: KIND_INTEL_GPIO, clock_khz: 0, hid: "INT344B".into(), path: "\\_SB_.GPI0".into(), ranges, pins: alloc::vec![] };
        assert!(registers_fit(&intel(alloc::vec![(0, 0x1000), (0x1000, 0x1000)]), 0x2000));
        assert!(!registers_fit(&intel(alloc::vec![(0, 0x1000), (0x1800, 0x1000)]), 0x2000));
    }

    #[test]
    fn gpio_watches_only_the_firmwares_pins_and_not_too_many() {
        let pins: &[u16] = &[9, 0x2A];
        let served = [("\\_SB_.GPIO", pins)];
        assert_eq!(may_watch(&served, &[], "\\_SB_.GPIO", 9), Ok(()));
        assert_eq!(may_watch(&served, &[], "*", 0x2A), Ok(()));
        assert!(may_watch(&served, &[], "\\_SB_.GPIO", 10).is_err(), "a pin the firmware does not name");
        assert!(may_watch(&served, &[], "*", 10).is_err(), "nor any controller's");
        assert!(may_watch(&served, &[], "\\_SB_.GPI1", 9).is_err(), "a controller not driven");
        let four = [("*", 9u16); WATCHERS_PER_PIN];
        assert!(may_watch(&served, &four, "*", 9).is_err());
        assert_eq!(may_watch(&served, &four, "*", 0x2A), Ok(()));
        let many: alloc::vec::Vec<(&str, u16)> = (0..WATCHERS_MAX as u16).map(|n| ("x", n)).collect();
        assert!(may_watch(&served, &many, "*", 0x2A).is_err());
        assert_eq!(may_watch(&served, &many[1..], "*", 0x2A), Ok(()));
    }

    /// The third review: watchers whose end closed are taken out before
    /// the caps count - every one of the pin's four gone, a fifth taken;
    /// the list full of dead ones, a new one taken.
    #[test]
    fn watchers_that_went_away_do_not_use_up_the_caps() {
        let pins: &[u16] = &[9, 0x2A];
        let served = [("\\_SB_.GPIO", pins)];
        let mut watchers: alloc::vec::Vec<(String, u16, u32)> = (0..WATCHERS_PER_PIN as u32).map(|h| (String::from("*"), 9, h)).collect();
        let (got, dead) = watch_pruned(&served, &mut watchers, |_| true, "*", 9);
        assert_eq!(got, Ok(()));
        assert_eq!(dead, [0, 1, 2, 3]);
        assert!(watchers.is_empty());
        // Alive: still refused, nothing taken out.
        let mut watchers: alloc::vec::Vec<(String, u16, u32)> = (0..WATCHERS_PER_PIN as u32).map(|h| (String::from("*"), 9, h)).collect();
        let (got, dead) = watch_pruned(&served, &mut watchers, |_| false, "*", 9);
        assert!(got.is_err());
        assert!(dead.is_empty());
        assert_eq!(watchers.len(), WATCHERS_PER_PIN);
        // The whole list: all but one gone.
        let mut watchers: alloc::vec::Vec<(String, u16, u32)> = (0..WATCHERS_MAX as u32).map(|h| (alloc::format!("c{h}"), h as u16, h)).collect();
        let (got, dead) = watch_pruned(&served, &mut watchers, |h| h != 5, "*", 0x2A);
        assert_eq!(got, Ok(()));
        assert_eq!(dead.len(), WATCHERS_MAX - 1);
        assert_eq!(watchers, [(String::from("c5"), 5, 5)]);
    }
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

    /// tools/fake-ssdt.py's `--platform 0x100000000` (platform-dev-1):
    /// what power asks the kernel for in platform64-test - two it
    /// grants, three it must refuse.
    #[test]
    fn the_platform_tests_controllers_are_asked_for_by_whole_pages() {
        let mut aml = Interpreter::new();
        let mut dsdt = alloc::vec::Vec::from(&b"DSDT\0\0\0\0\x02\0TAAJ  TAAJFAKE\x01\0\0\0TAAJ\x01\0\0\0"[..]);
        let length = dsdt.len() as u32;
        dsdt[4..8].copy_from_slice(&length.to_le_bytes());
        let sum = dsdt.iter().fold(0u8, |s, &b| s.wrapping_add(b));
        dsdt[9] = 0u8.wrapping_sub(sum);
        aml.load(&dsdt, &mut Nothing).expect("the DSDT loads");
        aml.load(include_bytes!("../testdata/ssdt-platform.aml"), &mut Nothing).expect("the fake SSDT loads");
        let devices = aml.devices(&mut Nothing);
        let found = controllers(&devices);
        let asks: Vec<(&str, Option<(u64, u64, u64)>)> = found.iter().map(|c| (c.path.as_str(), platform_ask(c, 4096).map(|a| (a.start, a.size, a.route)))).collect();
        assert_eq!(
            asks,
            [
                ("\\_SB_.GPF0", Some((0xFEDC_4000, 0x1000, abi::device::route(5, false, false)))),
                ("\\_SB_.GPF1", Some((0xFEDC_4000, 0x1000, abi::device::NO_ROUTE))),
                ("\\_SB_.GPH0", Some((0x9000_0000, 0x1000, abi::device::NO_ROUTE))),
                ("\\_SB_.GPK0", Some((0xFEC0_0000, 0x1000, abi::device::NO_ROUTE))),
                ("\\_SB_.GPR0", Some((0x10_0000, 0x1000, abi::device::NO_ROUTE))),
                ("\\_SB_.I2CF", Some((0xFEDC_6000, 0x1000, abi::device::route(3, false, false)))),
            ],
            "in the namespace's order: GPF0 asked for before GPF1, in its page"
        );
        assert_eq!(found[0].interrupt, Some(Line { gsi: 5, level: false, active_low: false }));
        let (touchpads, problems) = i2c_hid::find_in(&mut aml, &mut Nothing, &devices);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!((touchpads[0].path.as_str(), touchpads[0].pci, touchpads[0].gpio), ("\\_SB_.I2CF.TPF0", None, Some(9)));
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
        // A pin named on a controller that is no GPIO controller (the
        // firmware's mistake): said as what it is, no pin count to check
        // (round2-fixes-1: coverage).
        assert!(describe_pin(&at(1, "\\_SB_.I2CA"), &found).contains("pin 0x1 of \\_SB_.I2CA (AMD's I2C controller, 150 MHz), level, active low"));
    }

    /// An HID-over-I2C device whose resources name no interrupt pin - a
    /// GpioIo only, a GpioInt with no pin - is not told to the gpio
    /// driver (round2-fixes-1: coverage of platform-dev-1).
    #[test]
    fn a_touchpad_with_no_interrupt_pin_is_not_watched() {
        let mut aml = loaded();
        let devices = aml.devices(&mut Nothing);
        let mut touchpad = devices.iter().find(|d| d.path == "\\_SB_.I2CA.TPD2").expect("TPD2").clone();
        assert_eq!(pin_interrupts(core::slice::from_ref(&touchpad)).len(), 1, "its pin, as found");
        touchpad.resources.retain(|r| !matches!(r, Resource::Gpio { interrupt: true, .. }));
        touchpad.resources.push(Resource::Gpio { interrupt: false, pins: alloc::vec![3], controller: "\\_SB_.GPO1".into(), level: true, polarity: 0 });
        touchpad.resources.push(Resource::Gpio { interrupt: true, pins: Vec::new(), controller: "\\_SB_.GPO1".into(), level: true, polarity: 0 });
        assert_eq!(pin_interrupts(&[touchpad]), []);
    }

    /// What a driver is told carries each polarity as the firmware's
    /// number (0 high, 1 low, 2 both) and reads back the same; a
    /// controller no driver here drives is told as no kind, which a
    /// driver refuses (round2-fixes-1: coverage of platform-dev-1).
    #[test]
    fn each_polarity_is_told_and_a_controller_no_driver_drives_is_not() {
        let trigger = |level, polarity| Trigger { level, polarity };
        let granted = Granted {
            kind: KIND_INTEL_GPIO,
            clock_khz: 0,
            hid: "INT344B".into(),
            path: "\\_SB_.GPO0".into(),
            ranges: alloc::vec![(0, 0x1000)],
            pins: alloc::vec![(1, trigger(true, Polarity::High)), (2, trigger(false, Polarity::Low)), (3, trigger(false, Polarity::Both))],
        };
        let bytes = granted.encode();
        // kind, clock (4), 1 range (1 + 8), 3 pins (1 + 3 x 4).
        let pins_at = 1 + 4 + 1 + 8 + 1;
        assert_eq!(&bytes[pins_at..pins_at + 12], &[1, 0, 1, 0, 2, 0, 0, 1, 3, 0, 0, 2]);
        assert_eq!(Granted::decode(&bytes), Some(granted));
        let ask = Ask { start: 0x1000, size: 0x1000, route: abi::device::NO_ROUTE, ranges: alloc::vec![(0, 0x100)] };
        for kind in [Kind::PspI2c, Kind::IntelGpioUnknown] {
            let c = Controller { path: "\\X".into(), hid: "H".into(), kind, memory: alloc::vec![(0x1000, 0x100)], interrupt: None };
            let told = Granted::of(&c, &ask, &[]);
            assert_eq!((told.kind, told.clock_khz), (0, 0));
            assert_eq!(Granted::decode(&told.encode()), None, "no driver takes it");
        }
    }

    #[test]
    fn power_asks_for_whole_pages_and_tells_the_driver_where_its_ranges_are() {
        let mut aml = loaded();
        let devices = aml.devices(&mut Nothing);
        let found = controllers(&devices);
        let pins = pin_interrupts(&devices);
        // AMD's GPIO: 0x400 bytes at 0xfed81500 - its page, offset 0x500.
        let amd = platform_ask(&found[1], 0x1000).unwrap();
        assert_eq!(amd, Ask { start: 0xFED8_1000, size: 0x1000, route: abi::device::route(7, true, true), ranges: alloc::vec![(0x500, 0x400)] });
        // Intel's three communities, 0xFDAD0000's 64 KiB between them not
        // one: not asked (the third review); side by side, their hull,
        // each community's offset.
        assert_eq!(platform_ask(&found[0], 0x1000), None);
        assert_eq!(platform_ask_or_why(&found[0], 0x1000), Err("its memory ranges leave pages between them, which one grant would give too - not asked"));
        let side_by_side = Controller { memory: alloc::vec![(0xFDAF_0000, 0x10000), (0xFDAE_0000, 0x10000), (0xFDAD_0000, 0x10000), (0xFDAC_0000, 0x10000)], ..found[0].clone() };
        let intel = platform_ask(&side_by_side, 0x1000).unwrap();
        assert_eq!((intel.start, intel.size), (0xFDAC_0000, 0x4_0000));
        assert_eq!(intel.ranges, [(0x3_0000, 0x10000), (0x2_0000, 0x10000), (0x1_0000, 0x10000), (0, 0x10000)]);
        // Two ranges in one page, or in pages side by side: asked; a page
        // apart: not.
        let odd = |kind, memory: Vec<(u64, u64)>| Controller { path: "\\X".into(), hid: "H".into(), kind, memory, interrupt: None };
        assert_eq!(platform_ask(&odd(Kind::AmdGpio, alloc::vec![(0x1500, 0x100), (0x1800, 0x100)]), 0x1000).map(|a| (a.start, a.size)), Some((0x1000, 0x1000)));
        assert_eq!(platform_ask(&odd(Kind::AmdGpio, alloc::vec![(0x2F00, 0x100), (0x1000, 0x1100)]), 0x1000).map(|a| (a.start, a.size)), Some((0x1000, 0x2000)));
        assert_eq!(platform_ask(&odd(Kind::AmdGpio, alloc::vec![(0x1000, 0x100), (0x3000, 0x100)]), 0x1000), None);
        // AMD's I2C: a page already.
        let i2c = platform_ask(&found[2], 0x1000).unwrap();
        assert_eq!((i2c.start, i2c.size, i2c.route), (0xFEDC_2000, 0x1000, abi::device::route(10, true, false)));
        // Not asked: the PSP's, a layout not known, no range, too spread.
        let odd = |kind, memory: Vec<(u64, u64)>| Controller { path: "\\X".into(), hid: "H".into(), kind, memory, interrupt: None };
        assert_eq!(platform_ask(&odd(Kind::PspI2c, alloc::vec![(0x1000, 0x1000)]), 0x1000), None);
        assert_eq!(platform_ask(&odd(Kind::IntelGpioUnknown, alloc::vec![(0x1000, 0x1000)]), 0x1000), None);
        assert_eq!(platform_ask(&odd(Kind::AmdGpio, Vec::new()), 0x1000), None);
        assert_eq!(platform_ask(&odd(Kind::AmdGpio, alloc::vec![(0x1000, 0x10), (0x1000 + ASK_SIZE_MAX, 0x10)]), 0x1000), None);
        assert_eq!(platform_ask(&odd(Kind::AmdGpio, alloc::vec![(u64::MAX - 4, 0x10)]), 0x1000), None, "a range that wraps");
        assert_eq!(platform_ask(&odd(Kind::AmdGpio, alloc::vec![(0x1000, 0x10)]), 0x1000).map(|a| a.route), Some(abi::device::NO_ROUTE));
        // What the GPIO driver is told: its pins, and back again.
        let granted = Granted::of(&found[1], &amd, &pins);
        assert_eq!(granted.pins, [(9, Trigger { level: false, polarity: Polarity::Both })], "TPD2's pin on GPO1");
        assert_eq!((granted.kind, granted.ranges.as_slice()), (KIND_AMD_GPIO, &[(0x500, 0x400)][..]));
        assert_eq!(Granted::decode(&granted.encode()), Some(granted.clone()));
        let told = Granted::of(&found[0], &intel, &pins);
        assert_eq!((told.kind, told.pins.as_slice(), told.hid.as_str()), (KIND_INTEL_GPIO, &[(0x55, Trigger { level: true, polarity: Polarity::Low })][..], "INT344B"));
        assert_eq!(Granted::decode(&told.encode()), Some(told));
        let i2c_told = Granted::of(&found[2], &i2c, &pins);
        assert_eq!((i2c_told.kind, i2c_told.clock_khz, i2c_told.pins.len()), (KIND_AMD_I2C, 150_000, 0));
        let bytes = i2c_told.encode();
        assert_eq!(Granted::decode(&bytes), Some(i2c_told));
        assert_eq!(Granted::decode(&bytes[..bytes.len() - 1]), None, "short");
        let mut long = bytes.clone();
        long.push(0);
        assert_eq!(Granted::decode(&long), None, "a byte past it");
        let mut unknown = bytes.clone();
        unknown[0] = 9;
        assert_eq!(Granted::decode(&unknown), None, "a kind not known");
    }

    /// review of k220-k245-1, bug 7: what the firmware names is said in
    /// the log without a byte that would act on the terminal.
    #[test]
    fn the_firmwares_names_are_said_without_control_bytes() {
        assert_eq!(shown("\\_SB_.GPO0"), "\\_SB_.GPO0");
        assert_eq!(shown("AMDI\u{1b}[2J0030\nfake"), "AMDI?[2J0030?fake");
        let c = Controller { path: "\\_SB_.\u{1b}[H".into(), hid: "AMDI0030\r".into(), kind: Kind::AmdGpio, memory: alloc::vec![(0xFED8_1500, 0x400)], interrupt: None };
        let line = describe(&c);
        assert!(!line.chars().any(char::is_control), "{line:?}");
        let mut granted = Granted::of(&c, &platform_ask(&c, 4096).unwrap(), &[]);
        assert!(Granted::decode(&granted.encode()).is_none(), "a control byte in what power tells a driver: refused");
        granted.path = "\\_SB_.GPO0".into();
        granted.hid = "AMDI0030".into();
        assert_eq!(Granted::decode(&granted.encode()), Some(granted));
    }

    #[test]
    fn a_watch_request_names_its_pin_and_controller() {
        assert_eq!(watch_of(&watch(9, "\\_SB_.GPO1")), Some((9, "\\_SB_.GPO1")));
        assert_eq!(watch_of(&watch(0x155, "X")), Some((0x155, "X")));
        assert_eq!(watch_of(&[WATCH, 1, 0]), None, "no controller");
        assert_eq!(watch_of(&[FIRED, 1, 0, b'X']), None, "not a WATCH");
        assert_eq!(watch_of(&[WATCH, 1, 0, 0xFF]), None, "a path that is not text");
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
        // Registers above 4 GiB, as a QWord memory range; not a bridge's
        // window (a translation), not I/O.
        let qword = |kind, translation| Resource::Address { kind, min: 0x1_0000_0500, max: 0x1_0000_08FF, translation, length: 0x400 };
        let device = aml::Device {
            path: "\\Z".into(),
            hid: Some("AMDI0030".into()),
            cids: Vec::new(),
            uid: None,
            adr: None,
            status: 0xF,
            resources: alloc::vec![qword(aml::resource::AddressKind::Memory, 0), qword(aml::resource::AddressKind::Memory, 0x1000), qword(aml::resource::AddressKind::Io, 0)],
            problems: Vec::new(),
        };
        assert_eq!(controllers(&[device])[0].memory, [(0x1_0000_0500, 0x400)]);
    }

    #[test]
    fn a_bus_the_psp_shares_is_never_asked_for_whichever_id_says_it() {
        let bus = |hid: &str, cids: &[&str]| aml::Device {
            path: "\\_SB_.I2CB".into(),
            hid: Some(hid.into()),
            cids: cids.iter().map(|&c| c.into()).collect(),
            uid: None,
            adr: None,
            status: 0xF,
            resources: alloc::vec![Resource::Memory { base: 0xFEDC_3000, length: 0x1000, writable: true }],
            problems: Vec::new(),
        };
        for device in [bus("AMDI0019", &[]), bus("AMDI0019", &["AMDI0010"]), bus("AMDI0010", &["AMDI0019"]), bus("NOPE0000", &["AMDI0010", "AMDI0019"])] {
            let found = controllers(&[device]);
            assert_eq!(found[0].kind, Kind::PspI2c);
            assert_eq!(platform_ask_or_why(&found[0], 0x1000).map(|a| a.start), Err("not one a driver here drives"));
        }
        // The FCH's own I2C controllers are asked for.
        for hid in ["AMDI0010", "AMD0010", "AMDI0510"] {
            let found = controllers(&[bus(hid, &[])]);
            assert!(matches!(found[0].kind, Kind::AmdI2c { .. }), "{hid}");
            assert_eq!(platform_ask(&found[0], 0x1000).map(|a| (a.start, a.size)), Some((0xFEDC_3000, 0x1000)), "{hid}");
        }
    }
}
