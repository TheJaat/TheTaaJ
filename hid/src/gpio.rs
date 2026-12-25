//! A chipset's GPIO pin controller, for the interrupts its pins raise
//! (K220, k220-k245-1): a laptop's I2C touchpad tells that it has a
//! report by pulling a GPIO pin (its `GpioInt` in ACPI), not through the
//! I2C controller. The pin controller has one interrupt line of its own
//! (an I/O APIC input: its `_CRS`'s `Interrupt`), shared by every pin set
//! to interrupt; which pins fired is in its status registers.
//!
//! What is here is the pin controller's side, on its registers, as
//! Linux's pinctrl-amd and pinctrl-intel drive them:
//!
//!   - `configure`: a pin set to interrupt as its `GpioInt` says (edge or
//!     level, active high, low or both edges), its stale status cleared,
//!     its interrupt let through;
//!   - `fired`: on the controller's interrupt, the pins that raised it -
//!     each acknowledged, and a level-triggered pin held off (masked)
//!     until its device has been served, or it would fire again at once;
//!     a pin firing that nobody set up is switched off, as Linux does,
//!     rather than let it fire for ever;
//!   - `served`: a level-triggered pin's device dealt with (the touchpad's
//!     report read, so it let go of the pin): let through again.
//!
//! The controllers are ACPI-only devices: their registers and interrupt
//! are in the namespace (devices::acpi_pins finds them), with no PCI
//! function to hand to a driver. Handing such a device to a driver needs
//! the kernel (no way yet: k220-k245-1's Not done), so this is host-
//! tested on simulated controllers only.

/// A pin controller's registers (or one Intel community's), mapped.
pub trait Registers {
    fn read(&mut self, offset: usize) -> u32;
    fn write(&mut self, offset: usize, value: u32);
}

/// Which way a pin interrupts: `GpioInt`'s polarity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Polarity {
    /// Active high, or a rising edge.
    High,
    /// Active low, or a falling edge.
    Low,
    /// Both edges (an edge-triggered pin only).
    Both,
}

impl Polarity {
    /// From `GpioInt`'s interrupt flags, bits 1-2: 0 high, 1 low, 2
    /// both; 3 is reserved.
    pub fn from_acpi(bits: u8) -> Option<Polarity> {
        match bits {
            0 => Some(Polarity::High),
            1 => Some(Polarity::Low),
            2 => Some(Polarity::Both),
            _ => None,
        }
    }
}

/// How a pin interrupts, as its `GpioInt` says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trigger {
    /// Level-triggered (else edge).
    pub level: bool,
    pub polarity: Polarity,
}

/// Why a pin could not be set to interrupt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// No such pin on this controller.
    NoSuchPin,
    /// "Both" asked of a level-triggered pin: there is no such thing.
    BothLevels,
    /// Intel: the pad is the firmware's (its HOSTSW_OWN bit is 0, "ACPI
    /// mode") - its status would never be set for the host.
    FirmwaresPad,
    /// Intel: the pad is not a GPIO input (a native function, or its
    /// input switched off).
    NotAnInput,
    /// Intel: the firmware locked the pad's configuration, and it is not
    /// set as asked.
    Locked,
}

impl Refused {
    pub fn describe(self) -> &'static str {
        match self {
            Refused::NoSuchPin => "no such pin on the controller",
            Refused::BothLevels => "both levels asked of a level-triggered pin",
            Refused::FirmwaresPad => "the pad is the firmware's (ACPI mode)",
            Refused::NotAnInput => "the pad is not a GPIO input",
            Refused::Locked => "the pad's configuration is locked otherwise",
        }
    }
}

/// The most pins a controller has here (AMD's 184, Sunrise Point-LP's
/// 152).
pub const PINS_MAX: u16 = 256;

/// A set of pins.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Pins([u64; PINS_MAX as usize / 64]);

impl Pins {
    fn has(&self, pin: u16) -> bool {
        self.0.get(usize::from(pin) / 64).is_some_and(|w| w & (1 << (pin % 64)) != 0)
    }
    fn set(&mut self, pin: u16, on: bool) {
        let at = usize::from(pin) / 64;
        if at >= self.0.len() {
            return;
        }
        if on {
            self.0[at] |= 1 << (pin % 64);
        } else {
            self.0[at] &= !(1 << (pin % 64));
        }
    }
}

/// AMD's FCH GPIO controller (`AMDI0030`; Linux's pinctrl-amd): one
/// 32-bit register a pin, pin n at 4n, holding its trigger, its
/// interrupt's enable and mask and its status; and a summary of which
/// groups of four pins have an interrupt waiting.
pub mod amd {
    use super::*;

    /// Its ACPI IDs.
    pub const IDS: &[&str] = &["AMDI0030", "AMD0030", "AMDI0031"];
    /// The pins the summary covers: 46 bits of four pins each.
    pub const PINS: u16 = 46 * 4;
    /// The register where pin 63's would be: the controller's own
    /// (WAKE_INT_MASTER_REG) - there is no pin 63.
    pub const MASTER: usize = 0xFC;
    /// Written to MASTER after the pins are dealt with: the end of the
    /// interrupt, so the controller can raise its line again.
    pub const EOI: u32 = 1 << 29;
    /// The summary: bits 0-31, then 32-45.
    pub const SUMMARY_LOW: usize = 0x2F8;
    pub const SUMMARY_HIGH: usize = 0x2FC;

    /// A pin's register.
    pub const LEVEL_TRIGGER: u32 = 1 << 8;
    pub const ACTIVE_SHIFT: u32 = 9;
    pub const ACTIVE_MASK: u32 = 3 << ACTIVE_SHIFT;
    pub const INTERRUPT_ENABLE: u32 = 1 << 11;
    /// Set: the interrupt is let through ("mask off" in AMD's words).
    pub const INTERRUPT_UNMASKED: u32 = 1 << 12;
    /// The interrupt's and the wake's status: write 1 to clear.
    pub const INTERRUPT_STATUS: u32 = 1 << 28;
    pub const WAKE_STATUS: u32 = 1 << 29;
    pub const PENDING: u32 = INTERRUPT_STATUS | WAKE_STATUS;

    pub struct Amd<R: Registers> {
        registers: R,
        /// The pins set up here, and which of them are level-triggered.
        ours: Pins,
        levels: Pins,
    }

    fn register(pin: u16) -> usize {
        usize::from(pin) * 4
    }

    impl<R: Registers> Amd<R> {
        pub fn new(registers: R) -> Amd<R> {
            Amd { registers, ours: Pins::default(), levels: Pins::default() }
        }

        pub fn registers(&mut self) -> &mut R {
            &mut self.registers
        }

        /// `pin` set to interrupt as `trigger` says.
        pub fn configure(&mut self, pin: u16, trigger: Trigger) -> Result<(), Refused> {
            if pin >= PINS || register(pin) == MASTER {
                return Err(Refused::NoSuchPin);
            }
            let active = match (trigger.level, trigger.polarity) {
                (true, Polarity::Both) => return Err(Refused::BothLevels),
                (_, Polarity::High) => 0,
                (_, Polarity::Low) => 1,
                (false, Polarity::Both) => 2,
            };
            let at = register(pin);
            let mut value = self.registers.read(at) & !(LEVEL_TRIGGER | ACTIVE_MASK | PENDING);
            if trigger.level {
                value |= LEVEL_TRIGGER;
            }
            value |= active << ACTIVE_SHIFT;
            // First with the interrupt off and the stale status cleared
            // (1s written to it), then let through: a status left from the
            // firmware's time is not taken for a report.
            self.registers.write(at, (value & !(INTERRUPT_ENABLE | INTERRUPT_UNMASKED)) | PENDING);
            self.registers.write(at, value | INTERRUPT_ENABLE | INTERRUPT_UNMASKED);
            self.ours.set(pin, true);
            self.levels.set(pin, trigger.level);
            Ok(())
        }

        /// The pins that raised the controller's interrupt, each given
        /// to `out`; each acknowledged, a level-triggered one masked until
        /// `served`; then the end of the interrupt.
        pub fn fired(&mut self, out: &mut dyn FnMut(u16)) {
            let summary = u64::from(self.registers.read(SUMMARY_LOW)) | u64::from(self.registers.read(SUMMARY_HIGH)) << 32;
            let summary = summary & ((1 << (PINS / 4)) - 1);
            for group in (0..PINS / 4).filter(|g| summary & (1 << g) != 0) {
                for pin in group * 4..group * 4 + 4 {
                    let at = register(pin);
                    if at == MASTER {
                        continue;
                    }
                    let value = self.registers.read(at);
                    if value & PENDING == 0 || value & INTERRUPT_UNMASKED == 0 {
                        continue;
                    }
                    let mut value = value;
                    if !self.ours.has(pin) {
                        // Nobody's: switched off, or it would fire for ever.
                        value &= !(INTERRUPT_ENABLE | INTERRUPT_UNMASKED);
                    } else {
                        out(pin);
                        if self.levels.has(pin) {
                            value &= !INTERRUPT_UNMASKED;
                        }
                    }
                    // The status bits read as 1 are written back as 1: cleared.
                    self.registers.write(at, value);
                }
            }
            let master = self.registers.read(MASTER);
            self.registers.write(MASTER, master | EOI);
        }

        /// A level-triggered pin's device served: its interrupt let
        /// through again. Nothing for an edge-triggered one.
        pub fn served(&mut self, pin: u16) {
            if self.ours.has(pin) && self.levels.has(pin) {
                let at = register(pin);
                // What it latched while held off is cleared first (1s
                // written): a level let go of meanwhile is no interrupt,
                // and one still held sets the status again at once.
                let value = self.registers.read(at);
                self.registers.write(at, value | PENDING | INTERRUPT_UNMASKED);
            }
        }
    }
}

/// Intel's PCH GPIO controllers (Linux's pinctrl-intel): several
/// "communities", each a memory range of its own in the `_CRS`, in
/// order. A community's pads are in groups (24 or 32 pads), each group
/// with an interrupt status and enable register (a bit a pad); each pad
/// has its configuration registers (PADCFG0, PADCFG1 ...) from the
/// community's PADBAR on, 8 bytes a pad, or 16 on a controller whose
/// revision has PADCFG2 (debounce).
///
/// Only the chipsets whose layout is in CHIPSETS are driven: the pins
/// ACPI names map to pads differently on each (Sunrise Point's are the
/// pads' own numbers; Cannon Point's and later have gaps of their own).
pub mod intel {
    use super::*;

    /// A community: its first and last pad (by ACPI's pin numbers).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Community {
        pub first: u16,
        pub last: u16,
    }

    /// A chipset's controller.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Chipset {
        pub ids: &'static [&'static str],
        pub name: &'static str,
        /// Its communities, in the `_CRS`'s order.
        pub communities: &'static [Community],
        /// Pads in a group.
        pub group: u16,
        /// The registers, from a community's start: the pads' lock (two
        /// a group: PADCFGLOCK, PADCFGLOCKTX), host ownership, interrupt
        /// status and enable (one a group each).
        pub padcfglock: usize,
        pub hostsw_own: usize,
        pub is: usize,
        pub ie: usize,
    }

    /// Sunrise Point-LP (Skylake-U and Kaby Lake-U laptops): Linux's
    /// pinctrl-sunrisepoint, `sptlp_communities`.
    pub const SUNRISE_POINT_LP: Chipset = Chipset {
        ids: &["INT344B"],
        name: "Sunrise Point-LP",
        communities: &[Community { first: 0, last: 47 }, Community { first: 48, last: 119 }, Community { first: 120, last: 151 }],
        group: 24,
        padcfglock: 0xA0,
        hostsw_own: 0xD0,
        is: 0x100,
        ie: 0x120,
    };

    /// Every chipset known here.
    pub const CHIPSETS: &[Chipset] = &[SUNRISE_POINT_LP];

    /// The chipset whose controller has ACPI ID `hid`.
    pub fn chipset(hid: &str) -> Option<&'static Chipset> {
        CHIPSETS.iter().find(|c| c.ids.contains(&hid))
    }

    /// A community's own registers.
    pub const REVID: usize = 0x00;
    pub const PADBAR: usize = 0x0C;
    /// REVID's bits 16-31 from this revision on: PADCFG2, 16 bytes a pad.
    pub const REVISION_PADCFG2: u32 = 0x94;

    /// PADCFG0.
    pub const RXEVCFG_SHIFT: u32 = 25;
    pub const RXEVCFG_MASK: u32 = 3 << RXEVCFG_SHIFT;
    pub const RXEVCFG_LEVEL: u32 = 0;
    pub const RXEVCFG_EDGE: u32 = 1;
    pub const RXEVCFG_BOTH: u32 = 3;
    pub const RXINV: u32 = 1 << 23;
    pub const PMODE_MASK: u32 = 7 << 10;
    pub const GPIORXDIS: u32 = 1 << 9;

    /// The most communities a chipset has here.
    pub const COMMUNITIES_MAX: usize = 6;

    struct Mapped<R> {
        registers: R,
        padbar: usize,
        stride: usize,
    }

    pub struct Intel<R: Registers> {
        chipset: &'static Chipset,
        communities: [Option<Mapped<R>>; COMMUNITIES_MAX],
        ours: Pins,
        levels: Pins,
    }

    impl<R: Registers> Intel<R> {
        /// The controller, from its communities' registers in the
        /// `_CRS`'s order, each with the bytes mapped for it (its range's
        /// length). None if there are not as many as the chipset has, or
        /// if a community's registers - the groups' and the pads', at the
        /// controller's own PADBAR - are not all inside its range.
        pub fn new(chipset: &'static Chipset, communities: impl IntoIterator<Item = (R, usize)>) -> Option<Intel<R>> {
            let mut mapped: [Option<Mapped<R>>; COMMUNITIES_MAX] = Default::default();
            let mut count = 0;
            for (mut registers, length) in communities {
                let slot = mapped.get_mut(count)?;
                let range = chipset.communities.get(count)?;
                let padbar = registers.read(PADBAR) as usize;
                let stride = if registers.read(REVID) >> 16 >= REVISION_PADCFG2 { 16 } else { 8 };
                let pads = usize::from(range.last - range.first) + 1;
                let groups = pads.div_ceil(usize::from(chipset.group));
                // PADBAR is read from the device: the last pad's
                // configuration must end inside the range, as must the
                // last group's lock pair and status and enable words.
                let pads_end = padbar.checked_add(pads.checked_mul(stride)?)?;
                let groups_end = [chipset.padcfglock + groups * 8, chipset.hostsw_own + groups * 4, chipset.is + groups * 4, chipset.ie + groups * 4];
                if pads_end > length || groups_end.iter().any(|&end| end > length) || padbar < REVID + 4 {
                    return None;
                }
                *slot = Some(Mapped { registers, padbar, stride });
                count += 1;
            }
            (count == chipset.communities.len()).then_some(Intel { chipset, communities: mapped, ours: Pins::default(), levels: Pins::default() })
        }

        /// Community `n`'s registers.
        pub fn community(&mut self, n: usize) -> Option<&mut R> {
            Some(&mut self.communities.get_mut(n)?.as_mut()?.registers)
        }

        /// The community, the group and the bit of `pin`.
        fn place(&self, pin: u16) -> Option<(usize, usize, u32, usize)> {
            let n = self.chipset.communities.iter().position(|c| (c.first..=c.last).contains(&pin))?;
            let pad = pin - self.chipset.communities[n].first;
            Some((n, usize::from(pad / self.chipset.group), u32::from(pad % self.chipset.group), usize::from(pad)))
        }

        /// `pin` set to interrupt as `trigger` says.
        pub fn configure(&mut self, pin: u16, trigger: Trigger) -> Result<(), Refused> {
            let (n, group, bit, pad) = self.place(pin).ok_or(Refused::NoSuchPin)?;
            let wanted = match (trigger.level, trigger.polarity) {
                (true, Polarity::Both) => return Err(Refused::BothLevels),
                (true, Polarity::High) => RXEVCFG_LEVEL << RXEVCFG_SHIFT,
                (true, Polarity::Low) => RXEVCFG_LEVEL << RXEVCFG_SHIFT | RXINV,
                (false, Polarity::High) => RXEVCFG_EDGE << RXEVCFG_SHIFT,
                (false, Polarity::Low) => RXEVCFG_EDGE << RXEVCFG_SHIFT | RXINV,
                (false, Polarity::Both) => RXEVCFG_BOTH << RXEVCFG_SHIFT,
            };
            let chipset = self.chipset;
            let Some(c) = self.communities[n].as_mut() else { return Err(Refused::NoSuchPin) };
            if c.registers.read(chipset.hostsw_own + group * 4) & (1 << bit) == 0 {
                return Err(Refused::FirmwaresPad);
            }
            let at = c.padbar + pad * c.stride;
            let config = c.registers.read(at);
            if config & (PMODE_MASK | GPIORXDIS) != 0 {
                return Err(Refused::NotAnInput);
            }
            if config & (RXEVCFG_MASK | RXINV) != wanted {
                if c.registers.read(chipset.padcfglock + group * 8) & (1 << bit) != 0 {
                    return Err(Refused::Locked);
                }
                c.registers.write(at, (config & !(RXEVCFG_MASK | RXINV)) | wanted);
            }
            // A stale status cleared (1 written), then let through.
            c.registers.write(chipset.is + group * 4, 1 << bit);
            let enabled = c.registers.read(chipset.ie + group * 4);
            c.registers.write(chipset.ie + group * 4, enabled | 1 << bit);
            self.ours.set(pin, true);
            self.levels.set(pin, trigger.level);
            Ok(())
        }

        /// The pins that raised the controller's interrupt, each given
        /// to `out`; each acknowledged, a level-triggered one masked until
        /// `served`. A pad enabled here by nobody (the firmware's leftover)
        /// that fires is switched off.
        pub fn fired(&mut self, out: &mut dyn FnMut(u16)) {
            let chipset = self.chipset;
            for (n, c) in self.communities.iter_mut().enumerate().filter_map(|(n, c)| Some((n, c.as_mut()?))) {
                let range = chipset.communities[n];
                let pads = u32::from(range.last - range.first) + 1;
                let groups = pads.div_ceil(u32::from(chipset.group));
                for group in 0..groups {
                    // The group's own pads: its first `group` bits, fewer
                    // in a community's last group. A bit past them is no
                    // pad here - read as one it would be the next
                    // group's, or the next community's first.
                    let in_group = (pads - group * u32::from(chipset.group)).min(u32::from(chipset.group));
                    let valid = if in_group >= 32 { u32::MAX } else { (1u32 << in_group) - 1 };
                    let group = group as usize;
                    let enabled = c.registers.read(chipset.ie + group * 4);
                    let pending = c.registers.read(chipset.is + group * 4) & enabled & valid;
                    // An enable past the pads (the firmware's, or a
                    // device's nonsense) switched off: nobody's.
                    let mut keep = enabled & valid;
                    if pending != 0 {
                        c.registers.write(chipset.is + group * 4, pending);
                    }
                    for bit in (0..in_group).filter(|b| pending & (1 << b) != 0) {
                        let pin = range.first + group as u16 * chipset.group + bit as u16;
                        debug_assert!(pin <= range.last);
                        if !self.ours.has(pin) {
                            keep &= !(1 << bit);
                        } else {
                            out(pin);
                            if self.levels.has(pin) {
                                keep &= !(1 << bit);
                            }
                        }
                    }
                    if keep != enabled {
                        c.registers.write(chipset.ie + group * 4, keep);
                    }
                }
            }
        }

        /// A level-triggered pin's device served: let through again.
        pub fn served(&mut self, pin: u16) {
            if !(self.ours.has(pin) && self.levels.has(pin)) {
                return;
            }
            let Some((n, group, bit, _)) = self.place(pin) else { return };
            let (is, ie) = (self.chipset.is + group * 4, self.chipset.ie + group * 4);
            let Some(c) = self.communities[n].as_mut() else { return };
            // What it latched while held off cleared first: a level let go
            // of meanwhile is no interrupt; one still held is set again.
            c.registers.write(is, 1 << bit);
            let enabled = c.registers.read(ie);
            c.registers.write(ie, enabled | 1 << bit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::amd::{self, Amd};
    use super::intel::{self, Intel};
    use super::*;
    use std::collections::BTreeMap;
    use std::vec::Vec;

    /// AMD's controller, simulated: each pin's register, its line, and
    /// the status the line sets as its trigger says.
    struct AmdSim {
        regs: BTreeMap<usize, u32>,
        lines: [bool; amd::PINS as usize],
        eois: u32,
    }

    impl AmdSim {
        fn new() -> AmdSim {
            AmdSim { regs: BTreeMap::new(), lines: [true; amd::PINS as usize], eois: 0 }
        }
        fn pin(&self, pin: u16) -> u32 {
            self.regs.get(&(usize::from(pin) * 4)).copied().unwrap_or(0)
        }
        fn active(&self, pin: u16, value: u32) -> bool {
            match (value & amd::ACTIVE_MASK) >> amd::ACTIVE_SHIFT {
                0 => self.lines[usize::from(pin)],
                _ => !self.lines[usize::from(pin)],
            }
        }
        /// The line driven: an edge or a level sets the status.
        fn drive(&mut self, pin: u16, high: bool) {
            let was = self.lines[usize::from(pin)];
            self.lines[usize::from(pin)] = high;
            let value = self.pin(pin);
            if value & amd::INTERRUPT_ENABLE == 0 {
                return;
            }
            let fires = if value & amd::LEVEL_TRIGGER != 0 {
                self.active(pin, value)
            } else {
                match (value & amd::ACTIVE_MASK) >> amd::ACTIVE_SHIFT {
                    0 => !was && high,
                    1 => was && !high,
                    _ => was != high,
                }
            };
            if fires {
                self.regs.insert(usize::from(pin) * 4, value | amd::INTERRUPT_STATUS);
            }
        }
    }

    impl Registers for AmdSim {
        fn read(&mut self, offset: usize) -> u32 {
            if offset == amd::SUMMARY_LOW || offset == amd::SUMMARY_HIGH {
                let mut summary = 0u64;
                for pin in 0..amd::PINS {
                    let value = self.pin(pin);
                    if usize::from(pin) * 4 != amd::MASTER && value & amd::PENDING != 0 && value & amd::INTERRUPT_UNMASKED != 0 {
                        summary |= 1 << (pin / 4);
                    }
                }
                return if offset == amd::SUMMARY_LOW { summary as u32 } else { (summary >> 32) as u32 };
            }
            self.regs.get(&offset).copied().unwrap_or(0)
        }
        fn write(&mut self, offset: usize, value: u32) {
            if offset == amd::MASTER {
                if value & amd::EOI != 0 {
                    self.eois += 1;
                }
                return;
            }
            let pin = (offset / 4) as u16;
            let old = self.regs.get(&offset).copied().unwrap_or(0);
            // The status bits: write 1 to clear.
            let status = old & amd::PENDING & !(value & amd::PENDING);
            let mut new = (value & !amd::PENDING) | status;
            // A level still held sets it again at once.
            if new & amd::LEVEL_TRIGGER != 0 && new & amd::INTERRUPT_ENABLE != 0 && self.active(pin, new) {
                new |= amd::INTERRUPT_STATUS;
            }
            self.regs.insert(offset, new);
        }
    }

    fn fired_amd(c: &mut Amd<AmdSim>) -> Vec<u16> {
        let mut out = Vec::new();
        c.fired(&mut |pin| out.push(pin));
        out
    }

    const EDGE_LOW: Trigger = Trigger { level: false, polarity: Polarity::Low };
    const LEVEL_LOW: Trigger = Trigger { level: true, polarity: Polarity::Low };

    #[test]
    fn acpis_polarity_bits() {
        assert_eq!(Polarity::from_acpi(0), Some(Polarity::High));
        assert_eq!(Polarity::from_acpi(1), Some(Polarity::Low));
        assert_eq!(Polarity::from_acpi(2), Some(Polarity::Both));
        assert_eq!(Polarity::from_acpi(3), None);
        assert!(Refused::Locked.describe().contains("locked"));
    }

    #[test]
    fn an_amd_pin_is_set_as_its_gpioint_says_its_old_status_cleared() {
        let mut sim = AmdSim::new();
        // The firmware left a status, an edge trigger and a pull-up (bit 20).
        sim.regs.insert(9 * 4, amd::INTERRUPT_STATUS | 1 << 20 | amd::LEVEL_TRIGGER);
        let mut c = Amd::new(sim);
        c.configure(9, EDGE_LOW).unwrap();
        let value = c.registers().pin(9);
        assert_eq!(value & amd::LEVEL_TRIGGER, 0, "edge");
        assert_eq!((value & amd::ACTIVE_MASK) >> amd::ACTIVE_SHIFT, 1, "falling");
        assert_eq!(value & (amd::INTERRUPT_ENABLE | amd::INTERRUPT_UNMASKED), amd::INTERRUPT_ENABLE | amd::INTERRUPT_UNMASKED);
        assert_eq!(value & amd::PENDING, 0, "the stale status cleared");
        assert_ne!(value & 1 << 20, 0, "the pull-up kept");
        assert!(fired_amd(&mut c).is_empty(), "nothing fired yet");
        c.configure(10, Trigger { level: true, polarity: Polarity::High }).unwrap();
        assert_eq!(c.registers().pin(10) & (amd::LEVEL_TRIGGER | amd::ACTIVE_MASK), amd::LEVEL_TRIGGER);
        c.configure(11, Trigger { level: false, polarity: Polarity::Both }).unwrap();
        assert_eq!((c.registers().pin(11) & amd::ACTIVE_MASK) >> amd::ACTIVE_SHIFT, 2);
    }

    #[test]
    fn amd_refuses_pins_it_has_not() {
        let mut c = Amd::new(AmdSim::new());
        assert_eq!(c.configure(63, EDGE_LOW), Err(Refused::NoSuchPin), "pin 63's place is the controller's");
        assert_eq!(c.configure(amd::PINS, EDGE_LOW), Err(Refused::NoSuchPin));
        assert_eq!(c.configure(amd::PINS - 1, EDGE_LOW), Ok(()));
        assert_eq!(c.configure(3, Trigger { level: true, polarity: Polarity::Both }), Err(Refused::BothLevels));
        assert!(c.registers().regs.get(&(63 * 4)).is_none() && c.registers().pin(3) == 0, "nothing written for a refusal");
    }

    #[test]
    fn an_amd_edge_fires_once_and_is_acknowledged() {
        let mut c = Amd::new(AmdSim::new());
        c.configure(9, EDGE_LOW).unwrap();
        c.configure(130, EDGE_LOW).unwrap();
        c.registers().drive(9, false);
        c.registers().drive(130, false);
        assert_eq!(fired_amd(&mut c), [9, 130], "a pin above 32 groups (the summary's high word) too");
        assert_eq!(c.registers().eois, 1, "the end of the interrupt");
        assert_eq!(c.registers().pin(9) & amd::PENDING, 0, "acknowledged");
        assert_ne!(c.registers().pin(9) & amd::INTERRUPT_UNMASKED, 0, "an edge stays let through");
        assert!(fired_amd(&mut c).is_empty(), "once");
        c.served(9);
        assert!(fired_amd(&mut c).is_empty());
        c.registers().drive(9, true);
        c.registers().drive(9, false);
        assert_eq!(fired_amd(&mut c), [9], "the next edge");
    }

    #[test]
    fn an_amd_level_is_held_off_until_its_device_is_served() {
        let mut c = Amd::new(AmdSim::new());
        c.configure(5, LEVEL_LOW).unwrap();
        c.registers().drive(5, false);
        assert_eq!(fired_amd(&mut c), [5]);
        assert_eq!(c.registers().pin(5) & amd::INTERRUPT_UNMASKED, 0, "masked while the device is served");
        assert!(fired_amd(&mut c).is_empty(), "held low, but masked: no storm");
        // Served while still held (more to read): it fires again.
        c.served(5);
        assert_ne!(c.registers().pin(5) & amd::INTERRUPT_UNMASKED, 0);
        assert_eq!(fired_amd(&mut c), [5]);
        // Let go of, then served: quiet.
        c.registers().drive(5, true);
        c.served(5);
        assert!(fired_amd(&mut c).is_empty());
        assert_ne!(c.registers().pin(5) & amd::INTERRUPT_ENABLE, 0, "still enabled");
    }

    #[test]
    fn an_amd_pin_nobody_set_up_is_switched_off_when_it_fires() {
        let mut sim = AmdSim::new();
        sim.regs.insert(20 * 4, amd::INTERRUPT_ENABLE | amd::INTERRUPT_UNMASKED | amd::LEVEL_TRIGGER | 1 << amd::ACTIVE_SHIFT);
        let mut c = Amd::new(sim);
        c.configure(21, EDGE_LOW).unwrap();
        c.registers().drive(20, false);
        assert!(fired_amd(&mut c).is_empty(), "not ours: not given");
        assert_eq!(c.registers().pin(20) & (amd::INTERRUPT_ENABLE | amd::INTERRUPT_UNMASKED), 0, "switched off");
        assert_eq!(c.registers().pin(21) & amd::INTERRUPT_ENABLE, amd::INTERRUPT_ENABLE, "ours untouched");
        // served() is nothing for a pin not ours, or an edge.
        let before = c.registers().pin(20);
        c.served(20);
        c.served(21);
        assert_eq!(c.registers().pin(20), before);
    }

    /// One Intel community, simulated: its registers, its pads' lines,
    /// and the status a pad's event configuration sets.
    struct Community {
        regs: BTreeMap<usize, u32>,
        lines: BTreeMap<usize, bool>,
        chipset: &'static intel::Chipset,
    }

    const PADBAR: usize = 0x400;

    impl Community {
        fn new(revision: u32) -> Community {
            let mut regs = BTreeMap::new();
            regs.insert(intel::REVID, revision << 16);
            regs.insert(intel::PADBAR, PADBAR as u32);
            // Every pad the host's, a GPIO input (PMODE 0, RX on).
            for group in 0..4 {
                regs.insert(intel::SUNRISE_POINT_LP.hostsw_own + group * 4, 0x00FF_FFFF);
            }
            Community { regs, lines: BTreeMap::new(), chipset: &intel::SUNRISE_POINT_LP }
        }
        fn stride(&self) -> usize {
            if self.regs[&intel::REVID] >> 16 >= intel::REVISION_PADCFG2 {
                16
            } else {
                8
            }
        }
        fn config(&self, pad: usize) -> u32 {
            self.regs.get(&(PADBAR + pad * self.stride())).copied().unwrap_or(0)
        }
        fn get(&self, offset: usize) -> u32 {
            self.regs.get(&offset).copied().unwrap_or(0)
        }
        fn active(&self, pad: usize) -> bool {
            let high = self.lines.get(&pad).copied().unwrap_or(true);
            high != (self.config(pad) & intel::RXINV != 0)
        }
        fn drive(&mut self, pad: usize, high: bool) {
            let was = self.active(pad);
            self.lines.insert(pad, high);
            let now = self.active(pad);
            let fires = match (self.config(pad) & intel::RXEVCFG_MASK) >> intel::RXEVCFG_SHIFT {
                intel::RXEVCFG_LEVEL => now,
                intel::RXEVCFG_EDGE => !was && now,
                intel::RXEVCFG_BOTH => was != now,
                _ => false,
            };
            if fires {
                let group = pad / 24;
                let is = self.chipset.is + group * 4;
                let value = self.get(is) | 1 << (pad % 24);
                self.regs.insert(is, value);
            }
        }
    }

    impl Registers for Community {
        fn read(&mut self, offset: usize) -> u32 {
            self.get(offset)
        }
        fn write(&mut self, offset: usize, value: u32) {
            let (is, ie) = (self.chipset.is, self.chipset.ie);
            if (is..is + 16).contains(&offset) {
                // Write 1 to clear; a level still active sets it again.
                let mut left = self.get(offset) & !value;
                let group = (offset - is) / 4;
                for bit in 0..24 {
                    let pad = group * 24 + bit;
                    if (self.config(pad) & intel::RXEVCFG_MASK) >> intel::RXEVCFG_SHIFT == intel::RXEVCFG_LEVEL && self.active(pad) && self.lines.contains_key(&pad) {
                        left |= 1 << bit;
                    }
                }
                self.regs.insert(offset, left);
            } else {
                let _ = ie;
                self.regs.insert(offset, value);
            }
        }
    }

    /// What `_CRS` gives each community here: a page.
    const MAPPED: usize = 0x1000;

    fn controller(revision: u32) -> Intel<Community> {
        Intel::new(&intel::SUNRISE_POINT_LP, [(Community::new(revision), MAPPED), (Community::new(revision), MAPPED), (Community::new(revision), MAPPED)]).unwrap()
    }

    fn fired_intel(c: &mut Intel<Community>) -> Vec<u16> {
        let mut out = Vec::new();
        c.fired(&mut |pin| out.push(pin));
        out
    }

    /// Pin 0x55 (85): community 1 (from pad 48), its pad 37 - group 1,
    /// bit 13.
    const PIN: u16 = 0x55;
    const PAD: usize = 37;

    fn sim(c: &mut Intel<Community>, n: usize) -> &mut Community {
        c.community(n).unwrap()
    }

    #[test]
    fn intels_chipsets_are_known_by_their_acpi_id() {
        assert_eq!(intel::chipset("INT344B").map(|c| c.name), Some("Sunrise Point-LP"));
        assert_eq!(intel::chipset("INT34BB"), None, "a layout not known here");
        assert!(Intel::new(&intel::SUNRISE_POINT_LP, [(Community::new(0x93), MAPPED), (Community::new(0x93), MAPPED)]).is_none(), "a community short");
        let seven = (0..7).map(|_| (Community::new(0x93), MAPPED));
        assert!(Intel::new(&intel::SUNRISE_POINT_LP, seven).is_none(), "too many");
    }

    #[test]
    fn an_intel_pad_is_set_as_its_gpioint_says() {
        for revision in [0x93, 0x94] {
            let mut c = controller(revision);
            let stride = if revision == 0x94 { 16 } else { 8 };
            sim(&mut c, 1).regs.insert(intel::SUNRISE_POINT_LP.is + 4, 1 << 13 | 1 << 2);
            c.configure(PIN, LEVEL_LOW).unwrap();
            let s = sim(&mut c, 1);
            let config = s.get(PADBAR + PAD * stride);
            assert_eq!(config & intel::RXEVCFG_MASK, 0, "level");
            assert_ne!(config & intel::RXINV, 0, "active low");
            assert_eq!(s.get(intel::SUNRISE_POINT_LP.ie + 4), 1 << 13, "let through");
            assert_eq!(s.get(intel::SUNRISE_POINT_LP.is + 4), 1 << 2, "its stale status cleared, no other");
            assert_eq!(s.get(PADBAR + PAD * (24 - stride)), 0, "the stride the revision says (revision {revision:#x})");
        }
        let mut c = controller(0x93);
        c.configure(2, Trigger { level: false, polarity: Polarity::Both }).unwrap();
        assert_eq!((sim(&mut c, 0).config(2) & intel::RXEVCFG_MASK) >> intel::RXEVCFG_SHIFT, intel::RXEVCFG_BOTH);
        c.configure(150, Trigger { level: false, polarity: Polarity::High }).unwrap();
        assert_eq!(sim(&mut c, 2).config(30) & (intel::RXEVCFG_MASK | intel::RXINV), intel::RXEVCFG_EDGE << intel::RXEVCFG_SHIFT);
        assert_eq!(sim(&mut c, 2).get(intel::SUNRISE_POINT_LP.ie + 4), 1 << 6, "pad 30: group 1, bit 6");
    }

    #[test]
    fn intel_refuses_pads_that_are_not_the_hosts_inputs() {
        let mut c = controller(0x93);
        assert_eq!(c.configure(152, EDGE_LOW), Err(Refused::NoSuchPin));
        assert_eq!(c.configure(PIN, Trigger { level: true, polarity: Polarity::Both }), Err(Refused::BothLevels));
        // The firmware's (ACPI mode).
        sim(&mut c, 1).regs.insert(intel::SUNRISE_POINT_LP.hostsw_own + 4, 0x00FF_FFFF & !(1 << 13));
        assert_eq!(c.configure(PIN, LEVEL_LOW), Err(Refused::FirmwaresPad));
        sim(&mut c, 1).regs.insert(intel::SUNRISE_POINT_LP.hostsw_own + 4, 0x00FF_FFFF);
        // A native function; the input off.
        sim(&mut c, 1).regs.insert(PADBAR + PAD * 8, 1 << 10);
        assert_eq!(c.configure(PIN, LEVEL_LOW), Err(Refused::NotAnInput));
        sim(&mut c, 1).regs.insert(PADBAR + PAD * 8, intel::GPIORXDIS);
        assert_eq!(c.configure(PIN, LEVEL_LOW), Err(Refused::NotAnInput));
        // Locked: refused if it is not set as asked, taken if it is.
        sim(&mut c, 1).regs.insert(PADBAR + PAD * 8, 0);
        sim(&mut c, 1).regs.insert(intel::SUNRISE_POINT_LP.padcfglock + 8, 1 << 13);
        assert_eq!(c.configure(PIN, LEVEL_LOW), Err(Refused::Locked));
        assert_eq!(sim(&mut c, 1).get(intel::SUNRISE_POINT_LP.ie + 4), 0, "nothing let through for a refusal");
        sim(&mut c, 1).regs.insert(PADBAR + PAD * 8, intel::RXINV);
        assert_eq!(c.configure(PIN, LEVEL_LOW), Ok(()));
        // Another group's lock is not this pad's.
        let mut c = controller(0x93);
        sim(&mut c, 1).regs.insert(intel::SUNRISE_POINT_LP.padcfglock, 1 << 13);
        assert_eq!(c.configure(PIN, LEVEL_LOW), Ok(()));
    }

    #[test]
    fn an_intel_level_is_held_off_until_served_and_an_edge_is_not() {
        let mut c = controller(0x93);
        c.configure(PIN, LEVEL_LOW).unwrap();
        c.configure(3, EDGE_LOW).unwrap();
        sim(&mut c, 1).drive(PAD, false);
        sim(&mut c, 0).drive(3, false);
        assert_eq!(fired_intel(&mut c), [3, PIN]);
        assert_eq!(sim(&mut c, 1).get(intel::SUNRISE_POINT_LP.ie + 4) & 1 << 13, 0, "the level masked");
        assert_eq!(sim(&mut c, 0).get(intel::SUNRISE_POINT_LP.ie), 1 << 3, "the edge not");
        assert_eq!(sim(&mut c, 0).get(intel::SUNRISE_POINT_LP.is), 0, "acknowledged");
        assert!(fired_intel(&mut c).is_empty(), "held low but masked");
        c.served(PIN);
        assert_eq!(fired_intel(&mut c), [PIN], "still held: again");
        sim(&mut c, 1).drive(PAD, true);
        c.served(PIN);
        assert!(fired_intel(&mut c).is_empty());
        assert_eq!(sim(&mut c, 1).get(intel::SUNRISE_POINT_LP.ie + 4), 1 << 13);
        c.served(3);
        assert_eq!(sim(&mut c, 0).get(intel::SUNRISE_POINT_LP.ie), 1 << 3, "nothing for an edge");
    }

    #[test]
    fn an_intel_pad_nobody_set_up_is_switched_off_when_it_fires() {
        let mut c = controller(0x93);
        c.configure(PIN, LEVEL_LOW).unwrap();
        // The firmware left pad 40 (group 1, bit 16) enabled, an edge.
        let s = sim(&mut c, 1);
        s.regs.insert(PADBAR + 40 * 8, intel::RXEVCFG_EDGE << intel::RXEVCFG_SHIFT);
        let ie = s.get(intel::SUNRISE_POINT_LP.ie + 4);
        s.regs.insert(intel::SUNRISE_POINT_LP.ie + 4, ie | 1 << 16);
        s.drive(40, false);
        s.drive(40, true);
        assert!(fired_intel(&mut c).is_empty());
        assert_eq!(sim(&mut c, 1).get(intel::SUNRISE_POINT_LP.ie + 4), 1 << 13, "switched off; ours kept");
        // A status on a pad not enabled is not looked at.
        sim(&mut c, 1).regs.insert(intel::SUNRISE_POINT_LP.is + 4, 1 << 20);
        assert!(fired_intel(&mut c).is_empty());
        assert_eq!(sim(&mut c, 1).get(intel::SUNRISE_POINT_LP.is + 4), 1 << 20, "not acknowledged either");
    }

    /// review of k220-k245-1, bug 7: a group has 24 pads, its registers
    /// 32 bits - bits 24-31 (and those past a community's last pad) are
    /// no pad of this group, and read as pins they are the next group's
    /// or the next community's.
    #[test]
    fn an_intel_status_bit_past_a_groups_pads_is_no_pin() {
        let mut c = controller(0x93);
        // Pin 48: community 1's first pad - and what community 0's group
        // 1, bit 24, would be taken for.
        c.configure(48, EDGE_LOW).unwrap();
        let s = sim(&mut c, 0);
        s.regs.insert(intel::SUNRISE_POINT_LP.ie + 4, 1 << 24);
        s.regs.insert(intel::SUNRISE_POINT_LP.is + 4, 1 << 24);
        assert!(fired_intel(&mut c).is_empty(), "no pad: not pin 48");
        assert_eq!(sim(&mut c, 0).get(intel::SUNRISE_POINT_LP.ie + 4), 0, "no pad's enable left on");
        // Community 2 (pads 120-151): group 1 has 8 pads; bit 8 is none.
        c.configure(144, EDGE_LOW).unwrap();
        let s = sim(&mut c, 2);
        let ie = s.get(intel::SUNRISE_POINT_LP.ie + 4);
        s.regs.insert(intel::SUNRISE_POINT_LP.ie + 4, ie | 1 << 8);
        s.regs.insert(intel::SUNRISE_POINT_LP.is + 4, 1 << 8 | 1 << 0);
        assert_eq!(fired_intel(&mut c), [144], "pad 24 of community 2 alone");
        assert_eq!(sim(&mut c, 2).get(intel::SUNRISE_POINT_LP.ie + 4), 1 << 0);
    }

    /// review of k220-k245-1, bug 7: PADBAR is the controller's word; the
    /// pads' registers it points at must be inside what `_CRS` mapped.
    #[test]
    fn an_intel_community_whose_pads_lie_past_its_range_is_refused() {
        let short = |padbar: u32, length: usize| {
            let mut far = Community::new(0x94);
            far.regs.insert(intel::PADBAR, padbar);
            Intel::new(&intel::SUNRISE_POINT_LP, [(Community::new(0x94), MAPPED), (far, length), (Community::new(0x94), MAPPED)]).is_none()
        };
        assert!(!short(PADBAR as u32, MAPPED), "the test's own: inside");
        // Community 1: 72 pads of 16 bytes from PADBAR.
        assert!(short(0xF00, MAPPED), "pads past the range's end");
        assert!(short(u32::MAX, MAPPED), "an overflow");
        assert!(short(PADBAR as u32, 0x100), "even the groups' registers past it");
        assert!(!short(PADBAR as u32, PADBAR + 72 * 16), "exactly to the end");
        assert!(short(PADBAR as u32, PADBAR + 72 * 16 - 1), "one byte short");
    }
}
