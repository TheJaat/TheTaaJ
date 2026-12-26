//! Generations 11 and 12's mode setting on their combo PHY ports
//! (k217-kms-2, K217 step 2): Ice Lake's DDI A and B, Tiger Lake's A to C
//! - the ports with a "combo" PHY, which carry HDMI or DisplayPort from a
//! combo PLL. Written from Ice Lake's and Tiger Lake's public PRMs (Vol 2c
//! for each register, by its name in `regs::combo`; Vol 12 for the
//! sequences), not from another driver.
//!
//! Where it differs from generation 9 (`IntelDisplay::enable_steps`):
//!
//! - **the PLL**: DPLL0 or DPLL1, not DPLL_CTRL1's link rates - its power
//!   on first (POWER_ENABLE, then its state), its DCO and dividers
//!   (`pll::Combo`: HDMI's searched as the PRM says, DisplayPort's from an
//!   8100 MHz DCO), then on and locked;
//! - **the port's clock**: DPCLKA_CFGCR0 - the PLL chosen for the port,
//!   then (a second write, as Vol 12 asks) the port's clock let on;
//! - **power**: the port's I/O well (PWR_WELL_CTL_DDI2) and, for
//!   DisplayPort, its AUX well (PWR_WELL_CTL_AUX2); wells 2-3 for pipe B,
//!   2-4 for pipe C, each with its fuses (`pipe_wells_on`). Pipe A, its
//!   transcoder and the core are in well 1, already on;
//! - **the PHY's lanes**: PORT_CL_DW10's static power down - the lanes the
//!   link uses powered;
//! - **the drive levels**: a combo PHY's swing and pre-emphasis are its
//!   PORT_TX registers, from a table per link rate; they are not written
//!   here - the firmware's (or the PHY's own) are kept, and link training
//!   tells the sink so (`aux::Source::fixed`). A sink that needs a higher
//!   swing does not train, and the old screen is set again;
//! - **Tiger Lake's** DP_TP_CTL and DP_TP_STATUS are the transcoder's, not
//!   the port's; its TRANS_CLK_SEL and TRANS_DDI_FUNC_CTL name the port
//!   plus one, a bit lower;
//! - **the data buffer**: its first slice, 1024 blocks.
//!
//! Refused (with nothing written, by `IntelDisplay::check`): the Type-C
//! ports (Ice Lake's D-F, Tiger Lake's D-I - their PHY, its lanes shared
//! with Thunderbolt and USB through the FIA, is another sequence), a
//! laptop's panel (eDP: kept as the firmware set it), HDMI above 340 MHz
//! (that needs scrambling). Host-tested on the simulated engine; not yet
//! run on a real Ice Lake or Tiger Lake.

use super::{aux, edp_input, pll, regs, wait_for, watermark, Generation, IntelDisplay, Registers, BUFFER_US, LOCK_WAIT_US, PIPE_WAIT_US, WELL_WAIT_US};
use crate::kms::{ConnectorKind, CrtcState, Failed};
use regs::{combo, Transcoder};

/// DPLLn_ENABLE's read-only state bits (its lock and its power's state):
/// never written back.
const READ_ONLY: u32 = regs::PLL_LOCK | combo::POWER_STATE;

impl<R: Registers> IntelDisplay<R> {
    fn tiger_lake(&self) -> bool {
        self.generation == Generation::Twelve
    }

    /// The transcoder DDI `port` runs from, fed by `pipe`: Ice Lake's DDI A
    /// from the eDP transcoder, whatever it carries (i915's
    /// intel_ddi_compute_config: TRANSCODER_EDP for port A where the part
    /// has one); Tiger Lake has none, and every other port runs from the
    /// pipe's own (intel-followup-1).
    fn combo_transcoder(&self, port: u8, pipe: usize) -> Transcoder {
        if port == 0 && !self.tiger_lake() {
            Transcoder::Edp
        } else {
            Transcoder::for_pipe(pipe)
        }
    }

    /// DP_TP_CTL for DDI `port` driven by transcoder `t`.
    fn tp_ctl(&self, port: u8, t: Transcoder) -> u32 {
        if self.tiger_lake() {
            combo::tgl_dp_tp_ctl(t as u32)
        } else {
            regs::dp_tp_ctl(port)
        }
    }

    fn tp_status(&self, port: u8, t: Transcoder) -> u32 {
        if self.tiger_lake() {
            combo::tgl_dp_tp_status(t as u32)
        } else {
            regs::dp_tp_status(port)
        }
    }

    /// The combo PLL clocking DDI `port` now, if its clock is on and the
    /// choice is one of the two combo PLLs. A firmware's other value (2 or
    /// 3: no combo PLL of these parts) names nothing this driver may turn
    /// off - DPLLn_ENABLE past DPLL1 is another PLL's register (k217-kms-2's
    /// review).
    fn combo_pll_of(&mut self, port: u8) -> Option<u8> {
        let cfg = self.registers.read(combo::DPCLKA_CFGCR0);
        let pll = ((cfg & combo::clock_select_mask(port)) >> (2 * u32::from(port))) as u8;
        (cfg & combo::clock_off(port) == 0 && pll < combo::PLLS).then_some(pll)
    }

    /// Whether a combo port other than `port` is clocked by `pll`.
    fn combo_pll_shared(&mut self, pll: u8, port: u8) -> bool {
        let generation = self.generation;
        (0..generation.ports()).filter(|&p| p != port && generation.combo_port(p)).any(|p| self.combo_pll_of(p) == Some(pll))
    }

    /// A combo PLL no other port uses (DPLL0 first); None if both are.
    fn free_combo_pll(&mut self, port: u8) -> Option<u8> {
        (0..combo::PLLS).find(|&pll| !self.combo_pll_shared(pll, port))
    }

    /// A combo PLL off (Vol 12, "DPLL disable sequence"): disabled, its
    /// lock gone, its power let go.
    fn combo_pll_off(&mut self, pll: u8) {
        let r = &mut self.registers;
        let enable = r.read(combo::dpll_enable(pll)) & !READ_ONLY;
        r.write(combo::dpll_enable(pll), enable & !regs::PLL_ENABLE);
        let _ = wait_for(r, combo::dpll_enable(pll), regs::PLL_LOCK, 0, LOCK_WAIT_US);
        let enable = r.read(combo::dpll_enable(pll)) & !READ_ONLY;
        r.write(combo::dpll_enable(pll), enable & !combo::POWER_ENABLE);
        let _ = wait_for(r, combo::dpll_enable(pll), combo::POWER_STATE, 0, LOCK_WAIT_US);
    }

    /// A power well's request in `register` (PWR_WELL_CTL2, _DDI2, _AUX2),
    /// and its state waited for.
    fn well_on(&mut self, register: u32, well: u32) -> bool {
        let r = &mut self.registers;
        let ctl = r.read(register) & 0xAAAA_AAAA;
        r.write(register, ctl | regs::well_request(well));
        wait_for(r, register, regs::well_state(well), regs::well_state(well), WELL_WAIT_US)
    }

    /// The power wells `pipe` needs on generations 11-12, each after the
    /// one it hangs from, each's power gate fuses waited for (Linux's
    /// i915 power maps; k217-kms-2's review): Ice Lake's transcoders A-C
    /// and pipe B are in well 3, pipe C in well 4; Tiger Lake's transcoder
    /// and pipe A are in well 1 (on with the core), B in well 3, C in well
    /// 4. Well 3 needs well 2, well 4 well 3.
    fn pipe_wells_on(&mut self, pipe: usize) -> bool {
        let deepest = match (self.generation, pipe) {
            (Generation::Twelve, 0) => return true,
            (_, 0 | 1) => regs::WELL_3_ICL,
            _ => regs::WELL_4_ICL,
        };
        (regs::WELL_2_ICL..=deepest).all(|well| {
            self.well_on(regs::PWR_WELL_CTL2, well) && wait_for(&mut self.registers, regs::FUSE_STATUS, regs::fuse_pg_done(well + 1), regs::fuse_pg_done(well + 1), WELL_WAIT_US)
        })
    }

    /// Vol 12's enable sequence for HDMI or DisplayPort on a combo PHY port
    /// (see the module's comment).
    /// `chosen` is set to the combo PLL it takes as soon as it takes one,
    /// for `combo_release` if a later step fails.
    pub(super) fn combo_enable_steps(&mut self, pipe: usize, crtc: &CrtcState, chosen: &mut Option<u8>) -> Result<(), Failed> {
        let (Some(mode), Some(connector), Some(fb)) = (crtc.mode, crtc.connector, crtc.framebuffer) else { return Ok(()) };
        let output = self.outputs[connector].clone();
        let port = output.port;
        let t = self.combo_transcoder(port, pipe);
        let hdmi = matches!(output.kind, ConnectorKind::Hdmi | ConnectorKind::Dvi);
        let link = if hdmi { None } else { Some(self.link_for(&output, &mode).ok_or(Failed("more than the DisplayPort link carries"))?) };
        let reference = combo::reference_khz(self.registers.read(combo::DSSM));
        let settings = match link {
            Some((rate, _)) => pll::Combo::for_dp(rate, reference),
            None => pll::Combo::for_hdmi(mode.clock_khz, reference),
        }
        .ok_or(Failed("no clock the PLL can make"))?;
        let lanes = link.map_or(4, |(_, lanes)| lanes);

        // 1. Power: the pipe's wells; the port's I/O, its AUX.
        if !self.pipe_wells_on(pipe) {
            return Err(Failed("a display power well did not come on"));
        }
        if !self.well_on(combo::PWR_WELL_CTL_DDI2, u32::from(port)) || (link.is_some() && !self.well_on(combo::PWR_WELL_CTL_AUX2, u32::from(port))) {
            return Err(Failed("the port's power did not come on"));
        }

        // 2. The PLL: powered, set, on, locked.
        let id = self.free_combo_pll(port).ok_or(Failed("both combo PLLs are in use by other ports"))?;
        *chosen = Some(id);
        let tgl = self.tiger_lake();
        let r = &mut self.registers;
        let enable = r.read(combo::dpll_enable(id)) & !READ_ONLY;
        r.write(combo::dpll_enable(id), enable | combo::POWER_ENABLE);
        if !wait_for(r, combo::dpll_enable(id), combo::POWER_STATE, combo::POWER_STATE, LOCK_WAIT_US) {
            return Err(Failed("the display PLL's power did not come on"));
        }
        r.write(combo::cfgcr0(tgl, id), settings.cfgcr0());
        r.write(combo::cfgcr1(tgl, id), settings.cfgcr1());
        let _ = r.read(combo::cfgcr1(tgl, id));
        let enable = r.read(combo::dpll_enable(id)) & !READ_ONLY;
        r.write(combo::dpll_enable(id), enable | regs::PLL_ENABLE);
        if !wait_for(r, combo::dpll_enable(id), regs::PLL_LOCK, regs::PLL_LOCK, LOCK_WAIT_US) {
            return Err(Failed("the display PLL did not lock"));
        }

        // 3. The port's clock from it: the choice, then the clock on.
        let cfg = r.read(combo::DPCLKA_CFGCR0) & !combo::clock_select_mask(port);
        r.write(combo::DPCLKA_CFGCR0, cfg | combo::clock_select(port, id));
        r.write(combo::DPCLKA_CFGCR0, (cfg | combo::clock_select(port, id)) & !combo::clock_off(port));

        // 4. The PHY's lanes, and the transcoder's clock from the port.
        let dw10 = r.read(combo::port_cl_dw10(port)) & !combo::LANES_DOWN_MASK;
        r.write(combo::port_cl_dw10(port), dw10 | combo::lanes_down(lanes, output.board.lane_reversal));
        if let Some(select) = regs::trans_clk_sel(t) { r.write(select, self.generation.clk_sel_port(port)) }

        let syncs = if mode.h_sync_positive { regs::ddi_func::HSYNC_HIGH } else { 0 } | if mode.v_sync_positive { regs::ddi_func::VSYNC_HIGH } else { 0 };
        let (tp_ctl, tp_status) = (self.tp_ctl(port, t), self.tp_status(port, t));
        let port_bits = self.generation.func_port_bits(port);
        // The idle patterns' "done" is not reported for DDI A before
        // generation 12 (Linux's i915 waits for it on every other port).
        let idle_done = !(port == 0 && !tgl);
        let reversal = if output.board.lane_reversal { regs::buf::PORT_REVERSAL } else { 0 };
        let r = &mut self.registers;
        let func;
        if let Some((rate, lanes)) = link {
            let dp_func = regs::ddi_func::MODE_DP_SST | regs::ddi_func::lanes(lanes);
            // Tiger Lake: DP_TP_CTL is the transcoder's, and reaches the
            // port only through TRANS_DDI_FUNC_CTL's port select - so the
            // port, mode and lanes are set (not yet enabled) before the
            // port's buffer and training (Vol 12's DisplayPort enable
            // steps 7.a-7.b; i915's tgl_ddi_pre_enable_dp).
            if tgl {
                r.write(regs::trans_ddi_func_ctl(t), port_bits | dp_func | regs::ddi_func::BPC_8 | syncs);
            }
            let sink = output.sink.ok_or(Failed("no DisplayPort sink"))?;
            let enhanced = sink.enhanced_framing;
            let framing = if enhanced { regs::tp::ENHANCED_FRAMING } else { 0 };
            // 5. Training pattern 1 ready, the port's buffer on, the link
            // trained at the PHY's own levels, then idle patterns.
            r.write(tp_ctl, regs::tp::ENABLE | regs::tp::PATTERN_1 | framing);
            r.write(regs::ddi_buf_ctl(port), regs::buf::ENABLE | reversal | regs::buf::width(lanes));
            r.delay_us(BUFFER_US);
            aux::train(r, &mut ComboSource { tp_ctl, framing }, port, &sink, rate.bw_code, lanes).map_err(|_| Failed("the DisplayPort link did not train"))?;
            r.write(tp_ctl, regs::tp::ENABLE | regs::tp::IDLE | framing);
            if idle_done && !wait_for(r, tp_status, regs::TP_STATUS_IDLE_DONE, regs::TP_STATUS_IDLE_DONE, 2_000) {
                return Err(Failed("the DisplayPort idle patterns were not sent"));
            }
            let ((data_m, data_n), (link_m, link_n)) = pll::m_n(mode.clock_khz, 4, rate, lanes);
            r.write(regs::trans_data_m1(t), regs::DATA_M_TU_64 | data_m);
            r.write(regs::trans_data_n1(t), data_n);
            r.write(regs::trans_link_m1(t), link_m);
            r.write(regs::trans_link_n1(t), link_n);
            r.write(regs::trans_msa_misc(t), regs::MSA_MISC_8BPC_RGB);
            func = dp_func;
        } else {
            func = if output.kind == ConnectorKind::Hdmi { regs::ddi_func::MODE_HDMI } else { regs::ddi_func::MODE_DVI };
        }

        // 6. The timing, the pipe, the transcoder's port function.
        r.write(regs::trans_htotal(t), regs::pair(mode.width, mode.h_total));
        r.write(regs::trans_hblank(t), regs::pair(mode.width, mode.h_total));
        r.write(regs::trans_hsync(t), regs::pair(mode.h_sync_start, mode.h_sync_end));
        r.write(regs::trans_vtotal(t), regs::pair(mode.height, mode.v_total));
        r.write(regs::trans_vblank(t), regs::pair(mode.height, mode.v_total));
        r.write(regs::trans_vsync(t), regs::pair(mode.v_sync_start, mode.v_sync_end));
        r.write(regs::pipe_srcsz(pipe), regs::pair(mode.height, mode.width));
        r.write(regs::pipe_misc(pipe), regs::PIPE_MISC_8BPC);
        r.write(regs::trans_ddi_func_ctl(t), regs::ddi_func::ENABLE | port_bits | func | regs::ddi_func::BPC_8 | syncs | edp_input(t, pipe));

        // 7. The data buffer's first slice and the watermarks, the plane.
        let end = combo::DDB_BLOCKS - regs::CURSOR_BLOCKS;
        r.write(regs::plane_buf_cfg(pipe), (end - 1) << 16);
        r.write(regs::cur_buf_cfg(pipe), (combo::DDB_BLOCKS - 1) << 16 | end);
        r.write(regs::plane_wm(pipe, 0), regs::plane::WM_ENABLE | watermark(&mode, end));
        for level in 1..8 {
            r.write(regs::plane_wm(pipe, level), 0);
        }
        r.write(regs::plane_wm_trans(pipe), 0);
        self.plane_update(pipe, &mode, &fb);

        // 8. The transcoder on, and running.
        let r = &mut self.registers;
        r.write(regs::trans_conf(t), regs::TRANS_CONF_ENABLE);
        if !wait_for(r, regs::trans_conf(t), regs::TRANS_CONF_STATE, regs::TRANS_CONF_STATE, PIPE_WAIT_US) {
            return Err(Failed("the pipe did not start"));
        }

        // 9. Pixels on the link.
        if link.is_some() {
            let framing = if output.sink.is_some_and(|s| s.enhanced_framing) { regs::tp::ENHANCED_FRAMING } else { 0 };
            r.write(tp_ctl, regs::tp::ENABLE | regs::tp::NORMAL | framing);
            aux::finish(r, port).map_err(|_| Failed("the DisplayPort sink did not take the end of training"))?;
        } else {
            r.write(regs::ddi_buf_ctl(port), regs::buf::ENABLE | reversal | regs::buf::width(4));
        }
        Ok(())
    }

    /// Vol 12's disable sequence on generations 11-12: the plane, the
    /// transcoder, the scalers, the port function and clock, the port's
    /// buffer and training, its clock, and its combo PLL if no other port
    /// uses it - read from the registers, as generation 9's `disable`.
    pub(super) fn combo_disable(&mut self, pipe: usize) -> Result<(), Failed> {
        let t = self.transcoder_of(pipe);
        let r = &mut self.registers;
        r.write(regs::plane_ctl(pipe), 0);
        r.write(regs::plane_buf_cfg(pipe), 0);
        r.write(regs::cur_buf_cfg(pipe), 0);
        let surf = r.read(regs::plane_surf(pipe));
        r.write(regs::plane_surf(pipe), surf);
        self.wait_vblank(pipe);
        let r = &mut self.registers;
        let conf = r.read(regs::trans_conf(t));
        r.write(regs::trans_conf(t), conf & !(regs::TRANS_CONF_ENABLE | regs::TRANS_CONF_STATE));
        if !wait_for(r, regs::trans_conf(t), regs::TRANS_CONF_STATE, 0, PIPE_WAIT_US) {
            return Err(Failed("the pipe did not stop"));
        }
        for scaler in 0..2 {
            r.write(regs::ps_ctrl(pipe, scaler), 0);
            r.write(regs::ps_win_sz(pipe, scaler), 0);
        }
        let func = r.read(regs::trans_ddi_func_ctl(t));
        r.write(regs::trans_ddi_func_ctl(t), 0);
        if let Some(select) = regs::trans_clk_sel(t) { r.write(select, 0) }
        if func & regs::ddi_func::ENABLE == 0 {
            return Ok(());
        }
        let Some(port) = self.generation.func_port(func) else { return Ok(()) };
        self.combo_port_off(port, t);
        if !wait_for(&mut self.registers, regs::ddi_buf_ctl(port), regs::buf::IDLE, regs::buf::IDLE, u64::from(BUFFER_US) * 4) {
            return Err(Failed("the port's buffer did not go idle"));
        }
        self.combo_clock_off(port);
        Ok(())
    }

    /// DDI `port`'s buffer and training (from transcoder `t`) off.
    fn combo_port_off(&mut self, port: u8, t: Transcoder) {
        let tp_ctl = self.tp_ctl(port, t);
        let r = &mut self.registers;
        let buf = r.read(regs::ddi_buf_ctl(port));
        r.write(regs::ddi_buf_ctl(port), buf & !(regs::buf::ENABLE | regs::buf::IDLE));
        r.write(tp_ctl, 0);
    }

    /// DDI `port`'s clock gated, and its PLL off if no other port uses it.
    fn combo_clock_off(&mut self, port: u8) {
        if !self.generation.combo_port(port) {
            return;
        }
        let pll = self.combo_pll_of(port);
        let cfg = self.registers.read(combo::DPCLKA_CFGCR0);
        self.registers.write(combo::DPCLKA_CFGCR0, cfg | combo::clock_off(port));
        if let Some(pll) = pll.filter(|&pll| !self.combo_pll_shared(pll, port)) {
            self.combo_pll_off(pll);
        }
    }

    /// Everything `combo_enable_steps` may have turned on for `pipe` and
    /// DDI `port`, off (as generation 9's `release`; `chosen`: the PLL it
    /// took, None if it failed before taking one).
    pub(super) fn combo_release(&mut self, pipe: usize, port: u8, chosen: Option<u8>) {
        let t = self.combo_transcoder(port, pipe);
        let r = &mut self.registers;
        r.write(regs::plane_ctl(pipe), 0);
        let surf = r.read(regs::plane_surf(pipe));
        r.write(regs::plane_surf(pipe), surf);
        r.write(regs::trans_conf(t), 0);
        let _ = wait_for(r, regs::trans_conf(t), regs::TRANS_CONF_STATE, 0, PIPE_WAIT_US);
        r.write(regs::trans_ddi_func_ctl(t), 0);
        if let Some(select) = regs::trans_clk_sel(t) { r.write(select, 0) }
        self.combo_port_off(port, t);
        let _ = wait_for(&mut self.registers, regs::ddi_buf_ctl(port), regs::buf::IDLE, regs::buf::IDLE, u64::from(BUFFER_US) * 4);
        // The port's clock gated, and the PLL this enable chose off,
        // whether or not the port's clock got as far as using it - not one
        // the port's clock was on before (intel-followup-1).
        let cfg = self.registers.read(combo::DPCLKA_CFGCR0);
        self.registers.write(combo::DPCLKA_CFGCR0, cfg | combo::clock_off(port));
        if let Some(id) = chosen.filter(|&id| !self.combo_pll_shared(id, port)) {
            self.combo_pll_off(id);
        }
    }
}

/// The source side of link training on a combo PHY: the pattern in
/// DP_TP_CTL (the port's, or Tiger Lake's transcoder's); its drive level
/// fixed (see the module's comment).
struct ComboSource {
    tp_ctl: u32,
    framing: u32,
}

impl<R: Registers> aux::Source<R> for ComboSource {
    fn pattern(&mut self, r: &mut R, pattern: u32) {
        r.write(self.tp_ctl, regs::tp::ENABLE | pattern | self.framing);
    }
    fn level(&mut self, _r: &mut R, _entry: u8) {}
    fn fixed(&self) -> bool {
        true
    }
}
