//! A laptop's panel, on eDP (k217-kms-2, K217 step 2): its power and
//! backlight, through the PCH's panel power sequencer and PWM - what an
//! S3 sleep leaves dark.
//!
//! At boot the firmware lights the panel and `igfx` keeps it so. After a
//! sleep the panel is off, the sequencer's delays are gone, and so is the
//! backlight's PWM: to show the screen again the driver powers the panel,
//! trains its link and turns the backlight on - Vol 12's "eDP Panel Power
//! Sequencing" and "Backlight Enabling Sequence" (Sunrise Point, the PCH
//! of generation 9):
//!
//! - **VDD** alone (`vdd_on`) - the panel's logic, enough for its AUX
//!   channel: forced on, then T3 waited for, so its EDID and DPCD can be
//!   read before anything is lit;
//! - **power** (`power_on`): the delays set (the eDP specification's
//!   longest, if the sleep cleared them), the target on, the sequencer
//!   waited for until the panel is on and no sequence runs; VDD's force
//!   then let go - the power target holds it;
//! - **backlight** (`backlight_on`), after the pipe sends pixels: the
//!   PWM's period and duty kept if they survived, else 200 Hz at full
//!   duty; the PWM on, then the sequencer's backlight bit;
//! - and off again in the reverse order (`backlight_off` before the
//!   pipe stops, `power_off` after its port), when a mode set fails.
//!
//! Two PCHs (k217-kms-2's review): Sunrise Point (with Skylake and Kaby
//! Lake) has PP_DIVISOR - the sequencer's reference divider and the power
//! cycle delay (T12) - and a backlight PWM counted in 16ths of its 24 MHz
//! clock, its period and duty in BLC_PWM_PCH_CTL2's two halves. Cannon
//! Point (with Coffee Lake and Comet Lake) has no PP_DIVISOR: T12 is in
//! PP_CONTROL's 8:4, the sequencer runs from the raw clock, and the PWM
//! counts whole raw clocks (19.2 or 24 MHz, SFUSE_STRAP's bit 8), its
//! period in 0xC8254 and its duty in 0xC8258, 32 bits each (Linux's i915:
//! intel_pps.c's "cycle delay moved from PP_DIVISOR to PP_CONTROL",
//! cnp_hz_to_pwm). Which PCH: its ISA bridge's id, as init hands it to igfx
//! (`Pch::of_isa_bridge`); the graphics' id only where that is not known.
//!
//! Every write to PP_CONTROL carries the unlock key in 31:16 (Vol 2c:
//! the sequencer's registers are locked otherwise; a PCH without the lock
//! ignores those bits). Nothing has run on a real panel: the hand test is
//! in docs/milestones/real-pc-list.md, Milestone 8.

use super::{regs, wait_for, Registers};
use crate::kms::Failed;
use regs::pp;

/// The platform controller hub the panel's sequencer and PWM are in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pch {
    /// Sunrise Point (and Kaby Point, which is the same to software).
    Spt,
    /// Cannon Point (and Comet Point).
    Cnp,
}

impl Pch {
    /// Coffee Lake's graphics (0x3E9x, 0x3EAx - Whiskey Lake's too - and
    /// Amber Lake's 0x87CA) and Comet Lake's (0x9Bxx) guess Cannon Point;
    /// Skylake's and Kaby Lake's Sunrise Point. Wrong for a Coffee Lake on
    /// a Z370 (Kaby Point) or a Comet Lake on H410/B460 (Comet Point V):
    /// `of_isa_bridge` first.
    /// The PCH whose ISA bridge (PCI class 06, subclass 01, Intel's) has
    /// device id `device`, as Linux's intel_pch_type reads it (the id's
    /// top nine bits): Sunrise Point 0xA100 and 0x9D00 (LP), Kaby Point
    /// 0xA280, and Comet Point V 0xA380 ("based on KBP") are Sunrise
    /// Point to software; Cannon Point 0xA300 and 0x9D80 (LP), Comet
    /// Point 0x0280 and 0x0680 are Cannon Point. None for another.
    pub fn of_isa_bridge(device: u16) -> Option<Pch> {
        match device & 0xFF80 {
            0xA100 | 0x9D00 | 0xA280 | 0xA380 => Some(Pch::Spt),
            0xA300 | 0x9D80 | 0x0280 | 0x0680 => Some(Pch::Cnp),
            _ => None,
        }
    }

    /// The PCH guessed from the graphics' own id, for a machine whose ISA
    /// bridge is not known (a virtual machine's, or none said: i915's
    /// intel_virt_detect_pch, the same table).
    pub fn of(device: u16) -> Pch {
        match device & 0xFF00 {
            0x3E00 | 0x9B00 => Pch::Cnp,
            _ if device == 0x87CA => Pch::Cnp,
            _ => Pch::Spt,
        }
    }
}

/// PP_CONTROL with `set` added and `clear` taken away, the key written.
fn control<R: Registers>(r: &mut R, set: u32, clear: u32) {
    let now = r.read(regs::PP_CONTROL) & !pp::KEY_MASK;
    r.write(regs::PP_CONTROL, pp::UNLOCK | (now & !clear) | set);
}

/// Whether the panel is powered (its sequencer says so).
pub fn powered<R: Registers>(r: &mut R) -> bool {
    r.read(regs::PP_STATUS) & pp::ON != 0
}

/// VDD forced on, for the panel's AUX channel; T3 waited for if it was
/// not on already. Whether it was off before (to be let go after).
pub fn vdd_on<R: Registers>(r: &mut R) -> bool {
    let was = r.read(regs::PP_CONTROL);
    if was & pp::FORCE_VDD != 0 || powered(r) {
        return false;
    }
    control(r, pp::FORCE_VDD, 0);
    r.delay_us(pp::VDD_US);
    true
}

/// VDD's force let go (the panel stays powered if its target is on).
pub fn vdd_off<R: Registers>(r: &mut R) {
    control(r, 0, pp::FORCE_VDD);
}

/// The panel powered (see the module's comment).
pub fn power_on<R: Registers>(r: &mut R, pch: Pch) -> Result<(), Failed> {
    if r.read(regs::PP_ON_DELAYS) == 0 {
        r.write(regs::PP_ON_DELAYS, pp::ON_DELAYS);
        r.write(regs::PP_OFF_DELAYS, pp::OFF_DELAYS);
        match pch {
            // The reference divider (from the 24 MHz raw clock) and T12:
            // both lost with the delays.
            Pch::Spt => r.write(regs::PP_DIVISOR, pp::REFERENCE_24MHZ | pp::CYCLE_500MS),
            Pch::Cnp => control(r, pp::CYCLE_500MS << pp::CNP_CYCLE_SHIFT, pp::CNP_CYCLE_MASK),
        }
    }
    // A power cycle delay still running ends first; then the target on.
    let idle = pp::SEQUENCE_MASK | pp::CYCLE_DELAY_ACTIVE;
    if !wait_for(r, regs::PP_STATUS, idle, 0, pp::WAIT_US) {
        return Err(Failed("the panel's power sequencer stayed busy"));
    }
    control(r, pp::TARGET_ON | pp::RESET, 0);
    if !wait_for(r, regs::PP_STATUS, pp::ON | pp::SEQUENCE_MASK, pp::ON, pp::WAIT_US) {
        return Err(Failed("the laptop's panel did not power up"));
    }
    control(r, 0, pp::FORCE_VDD);
    Ok(())
}

/// The backlight on (see the module's comment).
pub fn backlight_on<R: Registers>(r: &mut R, pch: Pch) {
    match pch {
        Pch::Spt => {
            let pwm = r.read(regs::BLC_PWM_PCH_CTL2);
            let (period, duty) = (pwm >> 16, pwm & 0xFFFF);
            if period == 0 || duty == 0 || duty > period {
                let period = if period == 0 { regs::BLC_PERIOD_200HZ } else { period };
                r.write(regs::BLC_PWM_PCH_CTL2, period << 16 | period);
            }
        }
        Pch::Cnp => {
            let (period, duty) = (r.read(regs::CNP_BLC_PWM_FREQ), r.read(regs::CNP_BLC_PWM_DUTY));
            if period == 0 || duty == 0 || duty > period {
                // 200 Hz in whole raw clocks.
                let period = if period == 0 { regs::cnp_rawclk_khz(r.read(regs::SFUSE_STRAP)) * 1000 / 200 } else { period };
                r.write(regs::CNP_BLC_PWM_FREQ, period);
                r.write(regs::CNP_BLC_PWM_DUTY, period);
            }
        }
    }
    let ctl1 = r.read(regs::BLC_PWM_PCH_CTL1);
    r.write(regs::BLC_PWM_PCH_CTL1, ctl1 | regs::BLC_PWM_ENABLE);
    control(r, pp::BACKLIGHT, 0);
}

/// The backlight off: the sequencer's bit, then the PWM - the first step
/// of taking a panel down, while its pipe still sends pixels.
pub fn backlight_off<R: Registers>(r: &mut R) {
    control(r, 0, pp::BACKLIGHT);
    let ctl1 = r.read(regs::BLC_PWM_PCH_CTL1);
    r.write(regs::BLC_PWM_PCH_CTL1, ctl1 & !regs::BLC_PWM_ENABLE);
}

/// The panel's power and VDD off - the last step, once its transcoder
/// and port have stopped (eDP's T10 runs from the end of valid video to
/// the power going; k217-kms-2's review). Not waited for beyond the
/// sequencer's own delays.
pub fn power_off<R: Registers>(r: &mut R) {
    control(r, 0, pp::TARGET_ON | pp::FORCE_VDD);
}
