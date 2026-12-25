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
//! - and off again in the reverse order (`off`), when a mode set fails.
//!
//! Every write to PP_CONTROL carries the unlock key in 31:16 (Vol 2c:
//! the sequencer's registers are locked otherwise; a PCH without the lock
//! ignores those bits). Nothing has run on a real panel: the hand test is
//! in docs/milestones/real-pc-list.md, Milestone 8.

use super::{regs, wait_for, Registers};
use crate::kms::Failed;
use regs::pp;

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
pub fn power_on<R: Registers>(r: &mut R) -> Result<(), Failed> {
    if r.read(regs::PP_ON_DELAYS) == 0 {
        r.write(regs::PP_ON_DELAYS, pp::ON_DELAYS);
        r.write(regs::PP_OFF_DELAYS, pp::OFF_DELAYS);
        let divisor = r.read(regs::PP_DIVISOR) & !0x1F;
        r.write(regs::PP_DIVISOR, divisor | pp::CYCLE_500MS);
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
pub fn backlight_on<R: Registers>(r: &mut R) {
    let pwm = r.read(regs::BLC_PWM_PCH_CTL2);
    let (period, duty) = (pwm >> 16, pwm & 0xFFFF);
    if period == 0 || duty == 0 || duty > period {
        let period = if period == 0 { regs::BLC_PERIOD_200HZ } else { period };
        r.write(regs::BLC_PWM_PCH_CTL2, period << 16 | period);
    }
    let ctl1 = r.read(regs::BLC_PWM_PCH_CTL1);
    r.write(regs::BLC_PWM_PCH_CTL1, ctl1 | regs::BLC_PWM_ENABLE);
    control(r, pp::BACKLIGHT, 0);
}

/// The backlight, then the panel's power and VDD, off; not waited for
/// beyond the sequencer's own delays.
pub fn off<R: Registers>(r: &mut R) {
    control(r, 0, pp::BACKLIGHT);
    let ctl1 = r.read(regs::BLC_PWM_PCH_CTL1);
    r.write(regs::BLC_PWM_PCH_CTL1, ctl1 & !regs::BLC_PWM_ENABLE);
    control(r, 0, pp::TARGET_ON | pp::FORCE_VDD);
}
