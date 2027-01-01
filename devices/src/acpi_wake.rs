//! Why the machine woke from a sleep state (wake-why-1, K18 step 2 of
//! s3-steps-1's plan). Two places say it, both read by `power` right
//! after the kernel's SUSPEND returns, before anything clears them:
//!
//! - **PM1 status** (the fixed events, `acpi::wake_status`): PWRBTN_STS,
//!   SLPBTN_STS, RTC_STS (the alarm), PCIEXP_WAKE_STS - and WAK_STS, set
//!   on every wake whatever woke it. Cleared before the sleep
//!   (`acpi::clear_wake_status`), so what is set is this wake's.
//! - **The GPE blocks' status** (`acpi_gpe::Gpes::set_status`): a wake
//!   GPE - the lid's, a USB controller's, a network card's - is named by
//!   the devices whose `_PRW` gives it (`acpi_power::Powered::wake`).
//!
//! What `reason` makes of them is said as one line, `[power] woke by:
//! ...`. In QEMU suspend64 wakes by the RTC's alarm, which sets WAK_STS
//! and RTC_STS: the line is `[power] woke by: the RTC alarm`.

use alloc::string::String;
use alloc::vec::Vec;

/// PM1 status's wake bits, as the `acpi` crate names them (`acpi::pm1`,
/// which power reads the registers with). `acpi` is only a dev-dependency
/// here, so they are repeated - and a test holds them equal.
pub mod pm1 {
    pub const POWER_BUTTON: u16 = 1 << 8;
    pub const SLEEP_BUTTON: u16 = 1 << 9;
    pub const RTC: u16 = 1 << 10;
    pub const PCIEXP_WAKE: u16 = 1 << 14;
    pub const WAKE: u16 = 1 << 15;
}

/// The fixed events that wake a machine, and how they are said.
const FIXED: [(u16, &str); 4] =
    [(pm1::POWER_BUTTON, "the power button"), (pm1::SLEEP_BUTTON, "the sleep button"), (pm1::RTC, "the RTC alarm"), (pm1::PCIEXP_WAKE, "a PCI Express wake")];

/// One GPE whose status was set after the wake.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gpe {
    pub number: u32,
    /// The devices whose `_PRW` names it (empty if none does).
    pub devices: Vec<String>,
    /// Enabled to wake the machine before the sleep. A GPE set but not
    /// armed is said too - it may have woken nothing, but it is there.
    pub armed: bool,
}

/// What woke the machine, as far as the hardware says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reason {
    /// PM1 status was read (no PM1 event block: nothing known of it).
    pub read_pm1: bool,
    /// WAK_STS: the hardware says it woke from a sleep state.
    pub woke: bool,
    /// The fixed events set, as said.
    pub fixed: Vec<&'static str>,
    /// The GPEs set: the armed ones first, then the rest, each by number.
    pub gpes: Vec<Gpe>,
}

/// What woke it: `pm1` PM1 status as read after the wake (None if there
/// is no PM1 event block), `set` the GPEs whose status was set,
/// `wakes` each device's wake GPE (its path, from `_PRW`), `armed` the
/// GPEs enabled to wake it before the sleep.
pub fn reason(pm1: Option<u16>, set: &[u32], wakes: &[(u32, String)], armed: &[u32]) -> Reason {
    let bits = pm1.unwrap_or(0);
    let fixed = FIXED.iter().filter(|(bit, _)| bits & bit != 0).map(|&(_, said)| said).collect();
    let mut gpes: Vec<Gpe> = set
        .iter()
        .map(|&number| Gpe {
            number,
            devices: wakes.iter().filter(|(gpe, _)| *gpe == number).map(|(_, path)| path.clone()).collect(),
            armed: armed.contains(&number),
        })
        .collect();
    // Armed first (stable: each kind in number order).
    gpes.sort_by_key(|g| !g.armed);
    Reason { read_pm1: pm1.is_some(), woke: bits & pm1::WAKE != 0, fixed, gpes }
}

impl Reason {
    /// The line's text after "woke by: ".
    pub fn describe(&self) -> String {
        let mut parts: Vec<String> = self.fixed.iter().map(|&s| String::from(s)).collect();
        for g in &self.gpes {
            let who = if g.devices.is_empty() { String::new() } else { alloc::format!(" ({})", g.devices.join(", ")) };
            let not = if g.armed { "" } else { ", not a wake GPE" };
            parts.push(alloc::format!("GPE {:#04x}{who}{not}", g.number));
        }
        let mut said = if parts.is_empty() {
            String::from(match (self.read_pm1, self.woke) {
                // WAK_STS with no event bit: a wake source with no status
                // of its own (QEMU's "other" wake, a firmware's own).
                (true, true) => "nothing it names (WAK_STS set, no event's status)",
                (true, false) => "nothing it names",
                (false, _) => "not known (no PM1 event block, no GPE set)",
            })
        } else {
            parts.join(", ")
        };
        if self.read_pm1 && !self.woke {
            // The kernel's SUSPEND came back, yet the hardware says no
            // wake from a sleep state: it never slept, or WAK_STS is not
            // kept by this chipset.
            said.push_str(" - and WAK_STS is clear");
        }
        said
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn the_bits_are_the_acpi_crates() {
        assert_eq!(
            [pm1::POWER_BUTTON, pm1::SLEEP_BUTTON, pm1::RTC, pm1::PCIEXP_WAKE, pm1::WAKE],
            [acpi::pm1::POWER_BUTTON, acpi::pm1::SLEEP_BUTTON, acpi::pm1::RTC, acpi::pm1::PCIEXP_WAKE, acpi::pm1::WAKE]
        );
    }

    fn wakes() -> Vec<(u32, String)> {
        vec![(0x0D, "\\_SB.PCI0.EHC1".into()), (0x0D, "\\_SB.PCI0.XHC".into()), (0x1B, "\\_SB.LID0".into())]
    }

    /// QEMU's RTC wake: WAK_STS and RTC_STS - the line suspend64 shows.
    #[test]
    fn the_rtc_alarm_is_said() {
        let r = reason(Some(pm1::WAKE | pm1::RTC), &[], &wakes(), &[0x0D, 0x1B]);
        assert_eq!(r.describe(), "the RTC alarm");
        assert!(r.woke);
    }

    #[test]
    fn a_wake_gpe_is_said_by_its_devices_and_armed_ones_come_first() {
        let r = reason(Some(pm1::WAKE), &[0x02, 0x0D, 0x1B], &wakes(), &[0x0D, 0x1B]);
        assert_eq!(r.gpes.iter().map(|g| g.number).collect::<Vec<_>>(), vec![0x0D, 0x1B, 0x02], "armed first, each kind in order");
        assert_eq!(r.describe(), "GPE 0x0d (\\_SB.PCI0.EHC1, \\_SB.PCI0.XHC), GPE 0x1b (\\_SB.LID0), GPE 0x02, not a wake GPE");
    }

    #[test]
    fn the_buttons_and_a_pcie_wake_are_said_with_a_gpe() {
        let r = reason(Some(pm1::WAKE | pm1::POWER_BUTTON | pm1::PCIEXP_WAKE | 1), &[0x1B], &wakes(), &[0x1B]);
        assert_eq!(r.describe(), "the power button, a PCI Express wake, GPE 0x1b (\\_SB.LID0)", "the timer's bit 0 is no wake");
        let r = reason(Some(pm1::WAKE | pm1::SLEEP_BUTTON), &[], &[], &[]);
        assert_eq!(r.describe(), "the sleep button");
    }

    #[test]
    fn nothing_named_and_nothing_known_are_told_apart() {
        assert_eq!(reason(Some(pm1::WAKE), &[], &wakes(), &[]).describe(), "nothing it names (WAK_STS set, no event's status)");
        assert_eq!(reason(None, &[], &wakes(), &[]).describe(), "not known (no PM1 event block, no GPE set)");
        assert_eq!(reason(None, &[0x1B], &wakes(), &[0x1B]).describe(), "GPE 0x1b (\\_SB.LID0)", "no PM1 block: the GPE alone, no WAK_STS remark");
        assert_eq!(reason(Some(pm1::RTC), &[], &[], &[]).describe(), "the RTC alarm - and WAK_STS is clear");
        assert_eq!(reason(Some(0), &[], &[], &[]).describe(), "nothing it names - and WAK_STS is clear");
    }
}
