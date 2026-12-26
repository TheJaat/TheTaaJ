//! The display core's start (k217-kms-2, K217 step 2): what an S3 sleep
//! takes away and the firmware does not give back.
//!
//! At boot the firmware's GOP starts the display core and lights a
//! screen; `igfx` keeps all of it. After an S3 sleep the whole display
//! engine is reset - power well 1, the core clock and its PLL, the data
//! buffer, every pipe, port and PLL - and the firmware's resume path
//! (unlike its boot) does not start it again: that is the OS driver's
//! work. So the `igfx` started again after the wake finds the core off
//! (`core_up`) and starts it (`start_core`) before it reads a monitor:
//! the AUX channels and GMBUS are in power well 1.
//!
//! Generation 9's sequence is Vol 12's "Sequences to Initialize Display"
//! (Skylake), in its order:
//!
//! 1. the PCH reset handshake on (NDE_RSTWRN_OPT);
//! 2. power gate 0's fuse distribution waited for; power well 1 and the
//!    misc I/O requested, their states and power gate 1's fuse
//!    distribution waited for;
//! 3. the core clock: DPLL0 at link rate 810 (its VCO at 8100 MHz) on
//!    and locked; the power controller asked to prepare (the mailbox's
//!    CDCLK command, data 3, until it answers ready); CDCLK_CTL written;
//!    the power controller told the new voltage level;
//! 4. the data buffer's power requested and its state waited for.
//!
//! The core clock chosen is the highest the part's fuses allow (DFSM):
//! it bounds every pipe's pixel clock, and nothing here saves power.
//!
//! Generations 11 and 12 start their core differently - the combo PHYs
//! calibrated first (procmon values per voltage and process, read from
//! fuses) and a CDCLK PLL of their own - which is not written in this
//! step: `start_core` refuses, and their screen stays dark after a sleep.
//! Each step is host-tested against the simulated engine (`tests.rs`).

use super::{regs, wait_for, Generation, Registers};
use crate::kms::Failed;

/// How long a well, the PLL or the buffer may take (Vol 12 gives 20 us,
/// 5 us and 10 us; given far longer).
const WAIT_US: u64 = 20_000;
/// How long the power controller may take to be ready for a core clock
/// change (Vol 12: "repeat for up to 3 ms").
const PCODE_READY_US: u64 = 3_000;
/// One mailbox command's answer.
const PCODE_ANSWER_US: u64 = 500;

/// Whether the display core is running: power well 1 on, the core clock's
/// PLL locked, the data buffer powered. What `igfx` checks before it
/// touches anything: at boot (the firmware started it) it is.
pub fn core_up<R: Registers>(r: &mut R, generation: Generation) -> bool {
    let (well, pll) = match generation {
        Generation::Nine => (regs::WELL_1, regs::LCPLL1_CTL),
        _ => (regs::WELL_1_ICL, regs::CDCLK_PLL_ENABLE),
    };
    r.read(regs::PWR_WELL_CTL2) & regs::well_state(well) != 0 && r.read(pll) & regs::PLL_LOCK != 0 && r.read(regs::DBUF_CTL) & regs::DBUF_POWER_STATE != 0
}

/// The highest core clock the part allows (its DFSM fuses).
pub fn cdclk_max<R: Registers>(r: &mut R) -> u32 {
    regs::dfsm_cdclk_max(r.read(regs::DFSM))
}

/// One power controller command: `data` with `command`, waited for; the
/// answer's data, or None if it was not answered.
fn pcode<R: Registers>(r: &mut R, command: u32, data: u32) -> Option<u32> {
    if r.read(regs::PCODE_MAILBOX) & regs::PCODE_READY != 0 {
        return None;
    }
    r.write(regs::PCODE_DATA, data);
    r.write(regs::PCODE_DATA1, 0);
    r.write(regs::PCODE_MAILBOX, regs::PCODE_READY | command);
    wait_for(r, regs::PCODE_MAILBOX, regs::PCODE_READY, 0, PCODE_ANSWER_US).then(|| r.read(regs::PCODE_DATA))
}

/// Starts a display core that is off (generation 9; see the module's
/// comment), at the highest core clock its fuses allow. The core clock,
/// in kHz. Nothing written to a core that is up.
pub fn start_core<R: Registers>(r: &mut R, generation: Generation) -> Result<u32, Failed> {
    if core_up(r, generation) {
        return Ok(regs::cdclk_khz(r.read(regs::CDCLK_CTL)));
    }
    if generation != Generation::Nine {
        return Err(Failed("this generation's display core start (its combo PHYs' calibration) is not written: the screen stays dark after a sleep"));
    }
    // 1. The PCH reset handshake.
    let option = r.read(regs::NDE_RSTWRN_OPT);
    r.write(regs::NDE_RSTWRN_OPT, option | regs::RST_PCH_HANDSHAKE_ENABLE);
    // 2. Power gate 0's fuses distributed first (Vol 12: "poll for
    // FUSE_STATUS PG0 distribution done" before power well 1 - i915 waits
    // for it in its well 1 enable); then power well 1 and the misc I/O;
    // then power gate 1's fuses.
    if !wait_for(r, regs::FUSE_STATUS, regs::fuse_pg_done(0), regs::fuse_pg_done(0), WAIT_US) {
        return Err(Failed("power gate 0's fuses were not distributed"));
    }
    let ctl = r.read(regs::PWR_WELL_CTL2) & 0xAAAA_AAAA;
    r.write(regs::PWR_WELL_CTL2, ctl | regs::well_request(regs::WELL_1) | regs::well_request(regs::WELL_MISC_IO));
    for well in [regs::WELL_1, regs::WELL_MISC_IO] {
        if !wait_for(r, regs::PWR_WELL_CTL2, regs::well_state(well), regs::well_state(well), WAIT_US) {
            return Err(Failed("display power well 1 did not come on"));
        }
    }
    if !wait_for(r, regs::FUSE_STATUS, regs::fuse_pg_done(1), regs::fuse_pg_done(1), WAIT_US) {
        return Err(Failed("power gate 1's fuses were not distributed"));
    }
    // 3. DPLL0 at 810 (VCO 8100 MHz), on and locked.
    let khz = cdclk_max(r);
    let ctrl1 = r.read(regs::DPLL_CTRL1) & !regs::dpll::mask(0);
    r.write(regs::DPLL_CTRL1, ctrl1 | regs::dpll::ctrl1(0, regs::DPLL0_LINK_810, false));
    let pll = r.read(regs::LCPLL1_CTL) & !regs::PLL_LOCK;
    r.write(regs::LCPLL1_CTL, pll | regs::PLL_ENABLE);
    if !wait_for(r, regs::LCPLL1_CTL, regs::PLL_LOCK, regs::PLL_LOCK, WAIT_US) {
        return Err(Failed("the core clock's PLL did not lock"));
    }
    // The power controller ready for the change, the clock, its voltage.
    let start = r.now_us();
    loop {
        if pcode(r, regs::PCODE_CDCLK_CONTROL, regs::PCODE_CDCLK_PREPARE).is_some_and(|answer| answer & regs::PCODE_CDCLK_READY != 0) {
            break;
        }
        if r.now_us().saturating_sub(start) > PCODE_READY_US {
            return Err(Failed("the power controller was not ready for the core clock"));
        }
        r.delay_us(100);
    }
    r.write(regs::CDCLK_CTL, regs::cdclk_select(khz) | regs::cdclk_decimal(khz));
    // A read: the write has landed before the controller is told.
    let _ = r.read(regs::CDCLK_CTL);
    if pcode(r, regs::PCODE_CDCLK_CONTROL, regs::cdclk_voltage(khz)).is_none() {
        return Err(Failed("the power controller did not take the core clock's voltage"));
    }
    // 4. The data buffer.
    let dbuf = r.read(regs::DBUF_CTL) & !regs::DBUF_POWER_STATE;
    r.write(regs::DBUF_CTL, dbuf | regs::DBUF_POWER_REQUEST);
    if !wait_for(r, regs::DBUF_CTL, regs::DBUF_POWER_STATE, regs::DBUF_POWER_STATE, WAIT_US) {
        return Err(Failed("the display's data buffer did not power up"));
    }
    Ok(khz)
}

/// What `ensure_core` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Core {
    /// It was running (the firmware's, at boot): nothing written.
    Up,
    /// It was off, and was started: its core clock, kHz.
    Started(u32),
    /// It is off on a generation whose start is not written (11-12):
    /// nothing written, and the driver goes on as before this step did -
    /// keeping whatever the firmware set (k217-kms-2's review: refusing
    /// to start at all took away what that driver could still do).
    NotStarted(&'static str),
}

/// The display core as `igfx` needs it at start: left alone if up,
/// started on generation 9, left off (and said so) on 11-12. An error
/// only when generation 9's start was tried and failed.
pub fn ensure_core<R: Registers>(r: &mut R, generation: Generation) -> Result<Core, Failed> {
    if core_up(r, generation) {
        return Ok(Core::Up);
    }
    if generation != Generation::Nine {
        return Ok(Core::NotStarted("this generation's display core start (its combo PHYs' calibration) is not written"));
    }
    start_core(r, generation).map(Core::Started)
}
