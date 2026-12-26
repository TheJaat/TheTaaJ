//! The display engine against a simulated register file (k217-kms-1).
//!
//! `Sim` answers as Vol 12 and Vol 2c say the hardware does - a
//! transcoder's state bit follows its enable, a PLL locks once enabled, a
//! power well's state follows its request, a DDI buffer is idle while
//! off, DisplayPort's idle patterns are "done" once asked for, a plane's
//! live surface becomes PLANE_SURF at a vertical blank - and has monitors
//! on GMBUS pins and DisplayPort sinks on AUX channels, a sink training
//! when driven at the swing it wants. It records every write, so a
//! sequence can be checked against the PRM's order and values.

use super::*;
use crate::kms::{Kms, NotSet};
use alloc::borrow::ToOwned;
use alloc::collections::BTreeMap;
use alloc::vec;

// --- Monitors ------------------------------------------------------------

const DTD_1080P: [u8; 18] = [0x02, 0x3A, 0x80, 0x18, 0x71, 0x38, 0x2D, 0x40, 0x58, 0x2C, 0x45, 0x00, 0x56, 0x50, 0x21, 0x00, 0x00, 0x1E];
const DTD_720P: [u8; 18] = [0x01, 0x1D, 0x00, 0x72, 0x51, 0xD0, 0x1E, 0x20, 0x6E, 0x28, 0x55, 0x00, 0x56, 0x50, 0x21, 0x00, 0x00, 0x1E];
const DTD_2160P60: [u8; 18] = [0x08, 0xE8, 0x00, 0x30, 0xF2, 0x70, 0x5A, 0x80, 0xB0, 0x58, 0x8A, 0x00, 0x56, 0x50, 0x21, 0x00, 0x00, 0x1E];

/// An EDID 1.4 with these detailed timings (the first preferred), and a
/// CTA block with HDMI's vendor block if `hdmi`.
fn edid_with(timings: &[[u8; 18]], hdmi: bool) -> Vec<u8> {
    let mut base = vec![0u8; 128];
    base[..8].copy_from_slice(&[0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0]);
    base[8..10].copy_from_slice(&[0x10, 0xAC]);
    base[18] = 1;
    base[19] = 4;
    base[20] = 0x80;
    for (n, t) in timings.iter().take(4).enumerate() {
        base[54 + 18 * n..72 + 18 * n].copy_from_slice(t);
    }
    // Unused descriptors: a dummy (tag 0x10).
    for n in timings.len().min(4)..4 {
        base[54 + 18 * n + 3] = 0x10;
    }
    base[126] = u8::from(hdmi);
    let sum = base[..127].iter().fold(0u8, |s, &b| s.wrapping_add(b));
    base[127] = 0u8.wrapping_sub(sum);
    if hdmi {
        let mut cta = vec![0u8; 128];
        cta[0] = 0x02;
        cta[1] = 3;
        cta[2] = 10;
        // HDMI's vendor block: tag 3, five bytes - the OUI, address 1.0.0.0.
        cta[4..10].copy_from_slice(&[0x65, 0x03, 0x0C, 0x00, 0x10, 0x00]);
        let sum = cta[..127].iter().fold(0u8, |s, &b| s.wrapping_add(b));
        cta[127] = 0u8.wrapping_sub(sum);
        base.extend_from_slice(&cta);
    }
    base
}

fn mode_of(dtd: &[u8; 18]) -> Mode {
    Mode::from_timing(&edid::DetailedTiming::parse(dtd).unwrap()).unwrap()
}

// --- The simulated display engine ----------------------------------------

/// A DisplayPort sink: its DPCD, its EDID, and how it trains.
#[derive(Clone)]
struct Sink {
    dpcd: BTreeMap<u32, u8>,
    edid: Vec<u8>,
    i2c_offset: usize,
    /// The swing it needs before its clock recovers (it asks for it).
    wants_swing: u8,
    /// It never recovers its clock.
    broken: bool,
    /// Defer the next native request once.
    defer: bool,
    /// It never recovers its clock and asks for swing 1, then 0, then 1
    /// ... (k217-kms-2's review: the same swing never asked twice).
    alternating: bool,
    /// How many times its adjust requests were read.
    adjust_reads: u32,
    /// The training pattern the source's port really sends it now (1 or
    /// 2; 0 none), worked out by `Sim` from DP_TP_CTL, the port's buffer
    /// and - on Tiger Lake - the transcoder routed to the port: a sink
    /// recovers its clock only from a pattern it receives.
    wire: u8,
    /// It says it takes training pattern 3, and at HBR2 its channels
    /// equalize only on it (DP 1.2: a source shall use TPS3 there).
    tps3: bool,
}

impl Sink {
    fn new(max_bw: u8, lanes: u8, edid: Vec<u8>) -> Sink {
        let mut dpcd = BTreeMap::new();
        dpcd.insert(0x000, 0x12);
        dpcd.insert(0x001, max_bw);
        dpcd.insert(0x002, lanes | 0x80);
        Sink { dpcd, edid, i2c_offset: 0, wants_swing: 0, broken: false, defer: false, alternating: false, adjust_reads: 0, wire: 0, tps3: false }
    }

    fn get(&self, address: u32) -> u8 {
        self.dpcd.get(&address).copied().unwrap_or(0)
    }

    /// The lanes' status and adjust requests, worked out from what the
    /// source set.
    fn status(&self, address: u32) -> u8 {
        let lanes = self.get(0x101) & 0x1F;
        let pattern = self.get(0x102) & 3;
        let swing = self.get(0x103) & 3;
        // Its rate: with MAX_LINK_RATE 0 (an eDP 1.4 rate table), only
        // LINK_BW_SET 0 and an index of a rate it lists; else a code no
        // higher than its own (an HBR3 sink: up to 0x1E).
        let rate = match self.get(0x001) {
            0 => {
                let i = u32::from(self.get(0x115));
                self.get(0x100) == 0 && i < 8 && (self.get(0x010 + 2 * i) != 0 || self.get(0x011 + 2 * i) != 0)
            }
            max => (1..=max).contains(&self.get(0x100)),
        };
        let cr = rate && !self.broken && !self.alternating && swing >= self.wants_swing && pattern != 0 && self.wire != 0;
        // Equalization on the pattern it was told and receives: 2, or 3
        // if it takes 3 - the only one an HBR2 link of a TPS3 sink locks to.
        let eq = pattern >= 2 && self.wire == pattern && (pattern == 2 || self.tps3) && !(self.tps3 && self.get(0x100) == 0x14 && pattern != 3);
        let nibble = if cr {
            if eq {
                0x7
            } else {
                0x1
            }
        } else {
            0
        };
        let two = |first: u8| -> u8 {
            let a = if first < lanes { nibble } else { 0 };
            let b = if first + 1 < lanes { nibble } else { 0 };
            a | b << 4
        };
        let adjust = if self.alternating { u8::from(self.adjust_reads % 2 == 1) } else { self.wants_swing.min(2) };
        match address {
            0x202 => two(0),
            0x203 => two(2),
            0x204 => u8::from(cr && eq),
            0x206 | 0x207 => adjust | adjust << 4,
            _ => self.get(address),
        }
    }

    /// An AUX request; the reply.
    fn request(&mut self, request: &[u8]) -> Vec<u8> {
        let command = request[0] >> 4;
        let address = u32::from(request[0] & 0xF) << 16 | u32::from(request[1]) << 8 | u32::from(request[2]);
        let length = if request.len() > 3 { usize::from(request[3]) + 1 } else { 0 };
        if command & 0x8 != 0 && core::mem::take(&mut self.defer) {
            return vec![0x20];
        }
        match command {
            0x9 => {
                if address == 0x206 {
                    self.adjust_reads += 1;
                }
                let mut reply = vec![0];
                reply.extend((0..length as u32).map(|k| self.status(address + k)));
                reply
            }
            0x8 => {
                for (k, &byte) in request[4..].iter().enumerate() {
                    self.dpcd.insert(address + k as u32, byte);
                }
                vec![0]
            }
            // I2C over AUX, to the EDID's address.
            0x0 | 0x4 if address == 0x50 => {
                if let Some(&offset) = request.get(4) {
                    self.i2c_offset = usize::from(offset);
                }
                vec![0]
            }
            0x1 | 0x5 if address == 0x50 => {
                let mut reply = vec![0];
                for _ in 0..length {
                    reply.push(self.edid.get(self.i2c_offset).copied().unwrap_or(0xFF));
                    self.i2c_offset += 1;
                }
                reply
            }
            // Nobody at another I2C address: NACK.
            _ => vec![0x40],
        }
    }
}

struct Sim {
    regs: BTreeMap<u32, u32>,
    writes: Vec<(u32, u32)>,
    now: u64,
    /// The next vertical blank, in simulated microseconds.
    next_vblank: u64,
    /// Monitors on GMBUS pin pairs.
    ddc: BTreeMap<u8, Vec<u8>>,
    gmbus: Vec<u8>,
    gmbus_nak: bool,
    gmbus_active: bool,
    sinks: BTreeMap<u8, Sink>,
    /// The power controller answers after this many reads of its mailbox
    /// (k217-kms-2): 0 at once.
    pcode_busy: u32,
    /// Every AUX request answered: when, on which port, its bytes.
    aux_log: Vec<(u64, u8, Vec<u8>)>,
    /// The generation it is (k217-kms-2's review): where DP_TP_CTL is,
    /// which power wells there are.
    generation: Generation,
    /// When power gate 0's fuses are distributed (0: at once).
    pg0_at: u64,
    /// Power well 1 was asked for before power gate 0's fuses were
    /// distributed: it never comes on.
    pw1_early: bool,
    /// When each DP_TP_CTL was set to the idle pattern.
    idle_at: BTreeMap<u32, u64>,
    /// The DP_TP_CTLs just set to idle, whose "done" is reported.
    idle_pending: Vec<u32>,
    /// DDI A's sink is a laptop's panel (its AUX needs VDD), not a socket.
    panel_on_a: bool,
    /// The ports whose lanes the board wires reversed: a sink there sees
    /// a link only with DDI_BUF_CTL's port reversal set.
    reversed: u8,
    /// The PCH: Cannon Point has no PP_DIVISOR, and its PWM's period and
    /// duty are two registers.
    pch: panel::Pch,
    /// Ports whose power well is off: their DDI_BUF_CTL reads all ones.
    unpowered: u16,
    /// What the hardware would not have taken, in the order done.
    violations: Vec<&'static str>,
}

/// How long a port takes to send its idle patterns.
const IDLE_US: u64 = 50;

const FRAME_US: u64 = 16_000;

impl Sim {
    fn new() -> Sim {
        let mut sim = Sim { regs: BTreeMap::new(), writes: vec![], now: 0, next_vblank: FRAME_US, ddc: BTreeMap::new(), gmbus: vec![], gmbus_nak: false, gmbus_active: false, sinks: BTreeMap::new(), pcode_busy: 0, aux_log: vec![], generation: Generation::Nine, pg0_at: 0, pw1_early: false, idle_at: BTreeMap::new(), idle_pending: vec![], violations: vec![], panel_on_a: true, reversed: 0, pch: panel::Pch::Spt, unpowered: 0 };
        // A 675 MHz core clock: (675 * 2) - 2.
        sim.regs.insert(regs::CDCLK_CTL, 1348);
        // The core the firmware started (k217-kms-2): power well 1 and the
        // misc I/O (generation 9's bits 29 and 1 - 11-12's well 1 is bit
        // 1 too), DPLL0 or 11-12's CDCLK PLL on, the data buffer powered.
        sim.regs.insert(regs::PWR_WELL_CTL2, regs::well_request(regs::WELL_1) | regs::well_request(regs::WELL_MISC_IO));
        sim.regs.insert(regs::LCPLL1_CTL, regs::PLL_ENABLE);
        sim.regs.insert(regs::CDCLK_PLL_ENABLE, regs::PLL_ENABLE);
        sim.regs.insert(regs::DBUF_CTL, regs::DBUF_POWER_REQUEST);
        sim
    }

    /// An S3 sleep and wake: every register reset (the monitors stay
    /// plugged in), the panel's sink powered down with its panel.
    fn sleep(&mut self) {
        self.regs.clear();
        self.writes.clear();
        for sink in self.sinks.values_mut() {
            sink.dpcd.retain(|&a, _| a < 0x100);
        }
    }

    /// Whether the panel's VDD is on (forced, or the panel powered).
    fn panel_vdd(&self) -> bool {
        self.get(regs::PP_CONTROL) & (regs::pp::FORCE_VDD | regs::pp::TARGET_ON) != 0
    }

    fn get(&self, offset: u32) -> u32 {
        self.regs.get(&offset).copied().unwrap_or(0)
    }

    fn set(&mut self, offset: u32, value: u32) {
        self.regs.insert(offset, value);
    }

    /// A vertical blank: every pipe's frame counter on, its armed plane
    /// surface live.
    fn vblank(&mut self) {
        for pipe in 0..PIPES {
            let count = self.get(regs::pipe_frmcnt(pipe)).wrapping_add(1);
            self.set(regs::pipe_frmcnt(pipe), count);
            let surf = self.get(regs::plane_surf(pipe));
            self.set(regs::plane_surflive(pipe), surf);
        }
    }

    fn pll_enabled(&self, id: u8) -> bool {
        let enable = if id == 0 { regs::LCPLL1_CTL } else { regs::dpll::enable(id) };
        self.get(enable) & regs::dpll::ENABLE != 0
    }

    /// The writes to `offset`, in order.
    fn writes_to(&self, offset: u32) -> Vec<u32> {
        self.writes.iter().filter(|(o, _)| *o == offset).map(|(_, v)| *v).collect()
    }

    /// The writes outside the GTT (whose 64-bit entries are many).
    fn register_writes(&self) -> Vec<(u32, u32)> {
        self.writes.iter().copied().filter(|(o, _)| *o < regs::GTT_OFFSET || *o >= 16 << 20).collect()
    }

    fn aux_send(&mut self, port: u8, ctl: u32) {
        let size = regs::aux::size_of(ctl);
        let mut request = Vec::new();
        for word in 0..size.div_ceil(4) {
            request.extend_from_slice(&self.get(regs::aux_data(port, word)).to_be_bytes());
        }
        request.truncate(size);
        // A panel's AUX (DDI A) answers only with its VDD on.
        let powered = port != 0 || !self.panel_on_a || self.panel_vdd();
        if powered && self.sinks.contains_key(&port) {
            self.aux_log.push((self.now, port, request.clone()));
        }
        let wire = self.wire(port);
        if let Some(sink) = self.sinks.get_mut(&port) {
            sink.wire = wire;
        }
        let reply = match self.sinks.get_mut(&port).filter(|_| powered) {
            Some(sink) => sink.request(&request),
            None => {
                self.set(regs::aux_ctl(port), regs::aux::DONE | regs::aux::TIMEOUT);
                return;
            }
        };
        let mut padded = reply.clone();
        padded.resize(20, 0);
        for word in 0..5 {
            let bytes = [padded[4 * word], padded[4 * word + 1], padded[4 * word + 2], padded[4 * word + 3]];
            self.set(regs::aux_data(port, word), u32::from_be_bytes(bytes));
        }
        self.set(regs::aux_ctl(port), regs::aux::DONE | regs::aux::size(reply.len()));
    }

    /// The training pattern DDI `port` sends (1, 2; 0 none): its buffer
    /// on, and the DP_TP_CTL that drives it enabled with a training
    /// pattern - the port's own before generation 12; on 12 a
    /// transcoder's, only if its TRANS_DDI_FUNC_CTL selects the port.
    fn wire(&self, port: u8) -> u8 {
        if !self.driven(port, (self.get(regs::ddi_buf_ctl(port)) >> 24 & 0xF) as u8) {
            return 0;
        }
        let tp = if self.generation == Generation::Twelve {
            (0..3).find(|&t| self.get(regs::trans_ddi_func_ctl(Transcoder::ALL[t as usize])) >> 27 & 0xF == u32::from(port) + 1).map(|t| self.get(regs::combo::tgl_dp_tp_ctl(t)))
        } else {
            Some(self.get(regs::dp_tp_ctl(port)))
        };
        match tp {
            Some(ctl) if ctl & regs::tp::ENABLE != 0 && ctl & regs::tp::PATTERN_MASK == regs::tp::PATTERN_1 => 1,
            Some(ctl) if ctl & regs::tp::ENABLE != 0 && ctl & regs::tp::PATTERN_MASK == regs::tp::PATTERN_2 => 2,
            Some(ctl) if ctl & regs::tp::ENABLE != 0 && ctl & regs::tp::PATTERN_MASK == regs::tp::PATTERN_3 => 3,
            _ => 0,
        }
    }

    /// Whether DDI `port`'s buffer sends a signal a monitor locks to, from
    /// translation entry `entry`: on, its lanes in the board's order, and
    /// - on generation 9 - the entry filled (DDI_BUF_TRANS: a sleep
    /// empties them all).
    fn driven(&self, port: u8, entry: u8) -> bool {
        let ctl = self.get(regs::ddi_buf_ctl(port));
        let reversed = self.reversed & 1 << port != 0;
        let filled = self.generation != Generation::Nine || self.get(buf_trans::trans_lo(port, entry)) != 0;
        // A combo PHY's lanes (generations 11-12): each the link uses
        // powered up in PORT_CL_DW10 - the link's lane i is the PHY's
        // 3 - i when reversed.
        let lanes = (ctl >> 1 & 7) as u8 + 1;
        let down = self.get(regs::combo::port_cl_dw10(port)) >> 4 & 0xF;
        let powered = self.generation == Generation::Nine || !self.combo_ports(port) || (0..lanes).all(|i| down & 1 << if reversed { 3 - i } else { i } == 0);
        ctl & regs::buf::ENABLE != 0 && (ctl & regs::buf::PORT_REVERSAL != 0) == reversed && filled && powered
    }

    /// Whether DDI `port` has a combo PHY on this generation.
    fn combo_ports(&self, port: u8) -> bool {
        self.generation != Generation::Nine && self.generation.combo_port(port)
    }

    /// Whether an HDMI monitor on DDI `port` shows a picture: the port
    /// driven from HDMI's entry 9.
    fn hdmi_signal(&self, port: u8) -> bool {
        let ctl = self.get(regs::ddi_buf_ctl(port));
        let entry = if self.generation == Generation::Nine { regs::buf::HDMI_ENTRY } else { (ctl >> 24 & 0xF) as u8 };
        (ctl >> 24 & 0xF) as u8 == entry && self.driven(port, entry)
    }

    /// Whether the panel's backlight shines: the sequencer's bit, the PWM
    /// on, a period and a duty (no more than the period) in the PCH's own
    /// registers.
    fn backlight_lit(&self) -> bool {
        let (period, duty) = match self.pch {
            panel::Pch::Spt => (self.get(regs::BLC_PWM_PCH_CTL2) >> 16, self.get(regs::BLC_PWM_PCH_CTL2) & 0xFFFF),
            panel::Pch::Cnp => (self.get(regs::CNP_BLC_PWM_FREQ), self.get(regs::CNP_BLC_PWM_DUTY)),
        };
        self.get(regs::PP_CONTROL) & regs::pp::BACKLIGHT != 0 && self.get(regs::BLC_PWM_PCH_CTL1) & regs::BLC_PWM_ENABLE != 0 && period != 0 && duty != 0 && duty <= period
    }

    /// Power well 1's PWR_WELL_CTL2 index: 14 on generation 9, 0 after.
    fn well_1(&self) -> u32 {
        if self.generation == Generation::Nine {
            regs::WELL_1
        } else {
            regs::WELL_1_ICL
        }
    }

    /// Whether a DP_TP_CTL's idle patterns have all been sent.
    fn idle_done(&self, tp_ctl: u32) -> bool {
        self.get(tp_ctl) & regs::tp::PATTERN_MASK == regs::tp::IDLE && self.idle_at.get(&tp_ctl).is_some_and(|&at| self.now >= at + IDLE_US)
    }

    /// The DP_TP_CTL registers, and whether each reports "idle done"
    /// (not DDI A's before generation 12).
    fn tp_ctl_reports(&self, offset: u32) -> Option<bool> {
        if (0..3).any(|t| regs::combo::tgl_dp_tp_ctl(t) == offset) {
            return Some(true);
        }
        (0..9u8).find(|&p| regs::dp_tp_ctl(p) == offset).map(|p| p != 0 || self.generation == Generation::Twelve)
    }

    fn port_of_aux(offset: u32) -> Option<u8> {
        (0..9u8).find(|&p| regs::aux_ctl(p) == offset)
    }
}

impl Registers for Sim {
    fn read(&mut self, offset: u32) -> u32 {
        self.now += 1;
        let stored = self.get(offset);
        for t in Transcoder::ALL {
            if offset == regs::trans_conf(t) {
                let on = stored & regs::TRANS_CONF_ENABLE != 0;
                return stored & !regs::TRANS_CONF_STATE | if on { regs::TRANS_CONF_STATE } else { 0 };
            }
        }
        for port in 0..9 {
            if offset == regs::ddi_buf_ctl(port) {
                // A port whose power well is off reads as all ones.
                if self.unpowered & 1 << port != 0 {
                    return u32::MAX;
                }
                return stored & !regs::buf::IDLE | if stored & regs::buf::ENABLE == 0 { regs::buf::IDLE } else { 0 };
            }
            if offset == regs::dp_tp_status(port) {
                // DDI A reports nothing before generation 12.
                let reports = port != 0 || self.generation == Generation::Twelve;
                return if reports && self.idle_done(regs::dp_tp_ctl(port)) { regs::TP_STATUS_IDLE_DONE } else { 0 };
            }
        }
        // Tiger Lake's transcoders' DP_TP_STATUS: idle done once asked.
        for t in 0..3 {
            if offset == regs::combo::tgl_dp_tp_status(t) {
                return if self.idle_done(regs::combo::tgl_dp_tp_ctl(t)) { regs::TP_STATUS_IDLE_DONE } else { 0 };
            }
        }
        match offset {
            regs::DPLL_STATUS => (0..4).filter(|&id| self.pll_enabled(id)).fold(0, |bits, id| bits | regs::dpll::locked(id)),
            regs::PWR_WELL_CTL2 => {
                let requests = stored & 0xAAAA_AAAA;
                let mut states = requests >> 1;
                if self.pw1_early {
                    states &= !regs::well_state(self.well_1());
                }
                // Generations 11-12: well 3 only with well 2, well 4 only
                // with well 3.
                if self.generation != Generation::Nine {
                    for well in regs::WELL_3_ICL..=regs::WELL_4_ICL {
                        if states & regs::well_state(well - 1) == 0 {
                            states &= !regs::well_state(well);
                        }
                    }
                }
                requests | states
            }
            regs::combo::PWR_WELL_CTL_DDI2 | regs::combo::PWR_WELL_CTL_AUX2 => {
                let requests = stored & 0xAAAA_AAAA;
                requests | requests >> 1
            }
            // A PLL's lock follows its enable, its power state its power
            // request (LCPLL1/2_CTL, WRPLL_CTL1/2; 11-12's DPLL0/1_ENABLE,
            // CDCLK_PLL_ENABLE).
            0x4_6010 | 0x4_6014 | 0x4_6040 | 0x4_6060 | regs::CDCLK_PLL_ENABLE => {
                let lock = if stored & regs::PLL_ENABLE != 0 { regs::PLL_LOCK } else { 0 };
                let power = if stored & regs::combo::POWER_ENABLE != 0 { regs::combo::POWER_STATE } else { 0 };
                stored & !(regs::PLL_LOCK | regs::combo::POWER_STATE) | lock | power
            }
            regs::DBUF_CTL => stored & !regs::DBUF_POWER_STATE | if stored & regs::DBUF_POWER_REQUEST != 0 { regs::DBUF_POWER_STATE } else { 0 },
            // The fuses downloaded; power gate 1's distributed once well 1
            // is on.
            // Power gate 0's after `pg0_at`; each other one's once its well
            // is on (generation 9's well 2 is gate 2; 11-12's well n gate n).
            regs::FUSE_STATUS => {
                let wells = self.read(regs::PWR_WELL_CTL2);
                let on = |well: u32| wells & regs::well_state(well) != 0;
                let mut done = regs::FUSE_DOWNLOAD_DONE;
                if self.now >= self.pg0_at {
                    done |= regs::fuse_pg_done(0);
                }
                if on(self.well_1()) {
                    done |= regs::fuse_pg_done(1);
                }
                if self.generation == Generation::Nine {
                    if on(regs::WELL_2) {
                        done |= regs::fuse_pg_done(2);
                    }
                } else {
                    for well in regs::WELL_2_ICL..=regs::WELL_4_ICL {
                        if on(well) {
                            done |= regs::fuse_pg_done(well + 1);
                        }
                    }
                }
                done
            }
            regs::PCODE_MAILBOX if stored & regs::PCODE_READY != 0 => {
                if self.pcode_busy > 0 {
                    self.pcode_busy -= 1;
                    return stored;
                }
                // Answered: "ready for the change" to a prepare request.
                if stored & 0xFF == regs::PCODE_CDCLK_CONTROL && self.get(regs::PCODE_DATA) == regs::PCODE_CDCLK_PREPARE {
                    self.set(regs::PCODE_DATA, regs::PCODE_CDCLK_READY);
                }
                self.set(offset, stored & !regs::PCODE_READY);
                stored & !regs::PCODE_READY
            }
            // The panel: on as soon as its target is (its delays aside).
            regs::PP_STATUS => {
                if self.get(regs::PP_CONTROL) & regs::pp::TARGET_ON != 0 {
                    regs::pp::ON
                } else {
                    0
                }
            }
            regs::GMBUS2 => {
                if self.gmbus_nak {
                    regs::gmbus::NAK
                } else if !self.gmbus.is_empty() {
                    regs::gmbus::HW_RDY | regs::gmbus::ACTIVE
                } else if self.gmbus_active {
                    // The last word taken: the STOP goes out.
                    self.gmbus_active = false;
                    regs::gmbus::ACTIVE
                } else {
                    0
                }
            }
            regs::GMBUS3 => {
                let take = self.gmbus.len().min(4);
                let mut word = [0u8; 4];
                for (k, byte) in self.gmbus.drain(..take).enumerate() {
                    word[k] = byte;
                }
                u32::from_le_bytes(word)
            }
            _ => stored,
        }
    }

    fn write(&mut self, offset: u32, value: u32) {
        self.now += 1;
        self.writes.push((offset, value));
        if let Some(port) = Sim::port_of_aux(offset) {
            if value & regs::aux::SEND_BUSY != 0 {
                self.aux_send(port, value);
            } else {
                // Status bits written back: cleared.
                let left = self.get(offset) & !(value & regs::aux::CLEAR);
                self.set(offset, left);
            }
            return;
        }
        if offset == regs::PP_DIVISOR && self.pch == panel::Pch::Cnp {
            self.violations.push("PP_DIVISOR written on Cannon Point, which has none");
        }
        // A panel's power cut while its link still runs: no T10.
        if offset == regs::PP_CONTROL && self.get(offset) & regs::pp::TARGET_ON != 0 && value & regs::pp::TARGET_ON == 0 {
            let running = self.get(regs::trans_conf(Transcoder::Edp)) & regs::TRANS_CONF_ENABLE != 0 || self.get(regs::ddi_buf_ctl(0)) & regs::buf::ENABLE != 0;
            if running {
                self.violations.push("the panel's power cut while its transcoder or port ran");
            }
        }
        if offset == regs::PWR_WELL_CTL2 {
            let pw1 = regs::well_request(self.well_1());
            if value & pw1 != 0 && self.get(offset) & pw1 == 0 && self.now < self.pg0_at {
                self.pw1_early = true;
            }
        }
        // A port sending its idle patterns is waited for (its DP_TP_STATUS
        // says when they are done) before anything else is written.
        for tp_ctl in core::mem::take(&mut self.idle_pending) {
            if !self.idle_done(tp_ctl) {
                self.violations.push("written to before the idle patterns were done");
            }
        }
        if let Some(reports) = self.tp_ctl_reports(offset) {
            if value & regs::tp::PATTERN_MASK == regs::tp::IDLE {
                self.idle_at.insert(offset, self.now);
                if reports {
                    self.idle_pending.push(offset);
                }
            }
        }
        match offset {
            regs::GMBUS1 if value & regs::gmbus::SW_RDY != 0 => {
                let pin = (self.get(regs::GMBUS0) & 7) as u8;
                let count = (value >> 16 & 0x1FF) as usize;
                let index = (value >> 8 & 0xFF) as usize;
                match self.ddc.get(&pin) {
                    Some(edid) if value >> 1 & 0x7F == 0x50 => {
                        self.gmbus = (index..index + count).map(|k| edid.get(k).copied().unwrap_or(0xFF)).collect();
                        self.gmbus_nak = false;
                        self.gmbus_active = true;
                    }
                    _ => self.gmbus_nak = true,
                }
            }
            regs::GMBUS1 if value & regs::gmbus::SW_CLR_INT != 0 => {
                self.gmbus_nak = false;
                self.gmbus.clear();
                self.gmbus_active = false;
            }
            _ => {}
        }
        self.set(offset, value);
    }

    fn delay_us(&mut self, us: u32) {
        self.now += u64::from(us);
        while self.now >= self.next_vblank {
            self.vblank();
            self.next_vblank += FRAME_US;
        }
    }

    fn now_us(&mut self) -> u64 {
        self.now
    }
}

const MEMORY: Memory = Memory { stolen_base: 0x7C00_0000, stolen_size: 64 << 20, aperture: 256 << 20 };

/// Whether `expected` happens in `writes` in that order (other writes
/// between them allowed); the first missing one if not.
fn in_order(writes: &[(u32, u32)], expected: &[(u32, u32)]) -> Result<(), (u32, u32)> {
    let mut at = 0;
    for &want in expected {
        match writes[at..].iter().position(|&w| w == want) {
            Some(k) => at += k + 1,
            None => return Err(want),
        }
    }
    Ok(())
}

// --- Ids, the VBT, clocks ---------------------------------------------------

#[test]
fn only_generation_9_to_12_built_in_graphics_are_taken() {
    assert_eq!(generation(0x8086, 0x3E9B), Some(Generation::Nine), "Coffee Lake's UHD 630");
    assert_eq!(generation(0x8086, 0x1916), Some(Generation::Nine), "Skylake's HD 520");
    assert_eq!(generation(0x8086, 0x9BC4), Some(Generation::Nine), "Comet Lake");
    assert_eq!(generation(0x8086, 0x8A52), Some(Generation::Eleven), "Ice Lake");
    assert_eq!(generation(0x8086, 0x9A49), Some(Generation::Twelve), "Tiger Lake");
    // Haswell, Broadwell, an Arc card, Alder Lake, Apollo Lake (another
    // display engine): not this driver's; nor another maker's id.
    for device in [0x0416, 0x1616, 0x5690, 0x4680, 0x5A85] {
        assert_eq!(generation(0x8086, device), None, "{device:04x}");
    }
    assert_eq!(generation(0x1002, 0x3E9B), None);
    // The device table: igfx for these, nothing for the others.
    let pci = |device| crate::Pci { vendor: 0x8086, device, class: 3, subclass: 0, interface: 0 };
    assert_eq!(crate::for_pci(&pci(0x3E9B)).map(|d| d.name), Some("igfx"));
    assert_eq!(crate::for_pci(&pci(0x9A49)).map(|d| (d.name, d.kind)), Some(("igfx", crate::Kind::Gpu)));
    assert_eq!(crate::for_pci(&pci(0x0416)).map(|d| d.name), None);
    // Not a display controller: the class is checked too.
    assert_eq!(crate::for_pci(&crate::Pci { class: 2, ..pci(0x3E9B) }).map(|d| d.name), None);
    assert!(all_ids().count() > 80);
    // Stolen memory's size: 32 MiB units, 4 MiB ones from 0xF0.
    assert_eq!(stolen_size(0x0100), 32 << 20);
    assert_eq!(stolen_size(0x0200), 64 << 20);
    assert_eq!(stolen_size(0xF000), 4 << 20);
    assert_eq!(stolen_size(0xF100), 8 << 20);
    assert_eq!(stolen_size(0x00C3), 0, "the GTT's bits are not the size");
}

#[test]
fn the_vbt_says_which_ports_are_wired_and_how() {
    let children = [
        vbt::child(0x78C6, vbt::dvo::DP_A, 0, 0),   // eDP, the panel
        vbt::child(0x60D2, vbt::dvo::HDMI_B, 5, 8), // HDMI
        vbt::child(0x68C6, vbt::dvo::DP_C, 0, 0),   // DisplayPort
        vbt::child(0x1022, 4, 0, 0),                // LVDS: not this driver's
        [0; 38],                                    // an empty slot
        vbt::child(0x60D6, vbt::dvo::DP_D, 6, 0),   // DP dual mode
    ];
    let table = vbt::build(&children);
    let outputs = vbt::outputs(&table).unwrap();
    let expect = |port, dp, hdmi, internal, ddc_pin, hdmi_level| vbt::Output { port, dp, hdmi, internal, ddc_pin, hdmi_level: Some(hdmi_level), lane_reversal: false, low_vswing: false };
    assert_eq!(
        outputs,
        vec![expect(0, true, false, true, 0, 0), expect(1, false, true, false, 5, 8), expect(2, true, false, false, 0, 0), expect(3, true, true, false, 6, 0)]
    );
    // Inside an OpRegion: its signature and its mailbox word.
    let mut opregion = vec![0u8; 0x2000];
    opregion[..16].copy_from_slice(crate::igd_opregion::SIGNATURE);
    opregion[0x58..0x5C].copy_from_slice(&vbt::MBOX_VBT.to_le_bytes());
    opregion[0x400..0x400 + table.len()].copy_from_slice(&table);
    assert_eq!(vbt::outputs(vbt::in_opregion(&opregion).unwrap()).unwrap(), outputs);
    let mut no_vbt = opregion.clone();
    no_vbt[0x58] = 0;
    assert_eq!(vbt::in_opregion(&no_vbt), None);
    // Broken tables: refused, never a read past them.
    assert_eq!(vbt::outputs(&table[..0x10]), Err(vbt::Error::NoVbt));
    let mut far_bdb = table.clone();
    far_bdb[0x1C..0x20].copy_from_slice(&0x4000u32.to_le_bytes());
    assert_eq!(vbt::outputs(&far_bdb), Err(vbt::Error::BadHeader));
    let mut small_children = table.clone();
    let at = small_children.windows(3).position(|w| w[0] == 2 && usize::from(w[1]) + usize::from(w[2]) * 256 == 5 + 38 * 6).unwrap();
    small_children[at + 3 + 4] = 12;
    assert_eq!(vbt::outputs(&small_children), Err(vbt::Error::NoOutputs));
    for cut in 0..table.len() {
        let _ = vbt::outputs(&table[..cut]);
        let mut wrong = table.clone();
        wrong[cut] ^= 0xFF;
        let _ = vbt::outputs(&wrong);
    }
}

#[test]
fn the_vbt_says_how_each_port_is_wired() {
    // A reversed DisplayPort socket, and a panel whose type (3) asks for
    // the low-voltage-swing tables: read from version 184 (reversal), 173
    // (the panel's levels), 158 (HDMI's level).
    let children = [vbt::child(0x78C6, vbt::dvo::DP_A, 0, 0), vbt::reversed(vbt::child(0x68C6, vbt::dvo::DP_C, 0, 0)), vbt::child(0x60D2, vbt::dvo::HDMI_B, 5, 3)];
    let outputs = vbt::outputs(&vbt::build_with(228, &children, &vbt::panel_blocks(3, 0))).unwrap();
    assert!(outputs[0].low_vswing && !outputs[0].lane_reversal);
    assert!(outputs[1].lane_reversal && !outputs[1].low_vswing, "only a panel has the panel's levels");
    assert_eq!(outputs[2].hdmi_level, Some(3));
    // Another nibble for type 3: the ordinary tables.
    let outputs = vbt::outputs(&vbt::build_with(228, &children, &vbt::panel_blocks(3, 1))).unwrap();
    assert!(!outputs[0].low_vswing);
    // Older tables: none of those fields read.
    let outputs = vbt::outputs(&vbt::build_with(183, &children, &vbt::panel_blocks(3, 0))).unwrap();
    assert!(outputs[0].low_vswing && !outputs[1].lane_reversal);
    let outputs = vbt::outputs(&vbt::build_with(172, &children, &vbt::panel_blocks(3, 0))).unwrap();
    assert!(!outputs[0].low_vswing && outputs[2].hdmi_level == Some(3));
    let outputs = vbt::outputs(&vbt::build_with(157, &children, &[])).unwrap();
    assert_eq!(outputs[2].hdmi_level, None);
    // A panel type past 15, a block 27 too short: not low swing.
    let mut blocks = vbt::panel_blocks(3, 0);
    blocks[0].1[0] = 16;
    assert!(!vbt::outputs(&vbt::build_with(228, &children, &blocks)).unwrap()[0].low_vswing);
    let mut blocks = vbt::panel_blocks(3, 0);
    blocks[1].1.truncate(210);
    assert!(!vbt::outputs(&vbt::build_with(228, &children, &blocks)).unwrap()[0].low_vswing);
    // A broken block after the outputs' block: the outputs still read.
    let mut table = vbt::build_with(228, &children, &vbt::panel_blocks(3, 0));
    let n = table.len();
    // (Block 27, last: its id 215 bytes from the end, its length after.)
    assert_eq!(table[n - 215], 27);
    table[n - 214..n - 212].copy_from_slice(&0x7FFFu16.to_le_bytes());
    let outputs = vbt::outputs(&table).unwrap();
    assert!(outputs.len() == 3 && !outputs[0].low_vswing);
    for cut in 0..table.len() {
        let _ = vbt::outputs(&table[..cut]);
    }
    // The tables by part: Skylake's desktop, a Kaby Lake U (Coffee Lake
    // U's too), a Comet Lake desktop, an Amber Lake Y.
    use buf_trans::Part;
    assert_eq!((Part::of(0x1912), Part::of(0x1916), Part::of(0x191E)), (Part::SkylakeHs, Part::SkylakeU, Part::SkylakeY));
    assert_eq!((Part::of(0x3EA0), Part::of(0x9BC5), Part::of(0x87C0), Part::of(0x3E92)), (Part::KabyU, Part::KabyHs, Part::KabyY, Part::KabyHs));
    assert_eq!((buf_trans::dp_entries(0, Part::SkylakeU.edp_low_vswing()), buf_trans::dp_entries(1, Part::SkylakeU.edp_low_vswing())), (10, 9));
    assert_eq!((buf_trans::trans_lo(1, 9), buf_trans::trans_hi(0, 0)), (0x64E60 + 72, 0x64E04));
}

#[test]
fn hdmis_clock_is_made_by_the_wrpll() {
    // 148.5 MHz (1080p60): AFE 742.5 MHz, P = 12 (2, 3, 2), DCO 8910 MHz
    // near 9000 - 371.25 reference clocks: integer 371, fraction 0x2000.
    let p = pll::Wrpll::for_hdmi(148_500).unwrap();
    assert_eq!((p.dco_hz, p.central_mhz, p.p0, p.p1, p.p2), (8_910_000_000, 9000, 2, 3, 2));
    assert_eq!(p.cfgcr1(), 0x8040_0173);
    assert_eq!(p.cfgcr2(), 3 << 8 | 1 << 7 | 1 << 5 | 1 << 2 | 1);
    // 74.25 MHz (720p60): P = 24 (2, 6, 2), the same DCO.
    let p = pll::Wrpll::for_hdmi(74_250).unwrap();
    assert_eq!((p.p0, p.p1, p.p2, p.cfgcr1()), (2, 6, 2, 0x8040_0173));
    assert_eq!(p.cfgcr2(), 6 << 8 | 1 << 7 | 1 << 5 | 1 << 2 | 1);
    // Every clock from 25 to 300 MHz: a DCO within +1% / -6% of its
    // central frequency, dividers the PLL has, the clock itself made.
    for clock in (25_000..=300_000).step_by(250) {
        let p = pll::Wrpll::for_hdmi(clock).unwrap_or_else(|| panic!("{clock} kHz"));
        let central = u64::from(p.central_mhz) * 1_000_000;
        assert!(p.dco_hz <= central + central / 100 && p.dco_hz >= central - central * 6 / 100, "{clock}: {p:?}");
        assert!([1, 2, 3, 7].contains(&p.p0) && [1, 2, 3, 5].contains(&p.p2) && p.p1 >= 1, "{clock}: {p:?}");
        assert_eq!(p.clock_khz(), clock);
    }
    // The limits are strict, as Linux's skl_wrpll_try_divider (deviation
    // < 100 above, < 600 below, in 0.01%; intel-followup-1): 25.972 MHz
    // with P 70 is exactly 1.00% over 9000 MHz, so P 64's 1.05% under 8400
    // is taken; 197.38 MHz with P 8 exactly 6.00% under 8400, so P 9's
    // 1.31% under 9000 (an odd divider: no even one fits); 323.2 MHz with
    // P 6 exactly 1.00% over 9600, and nothing else fits.
    let p = pll::Wrpll::for_hdmi(25_972).unwrap();
    assert_eq!((p.p0 * p.p1 * p.p2, p.central_mhz), (64, 8400));
    let p = pll::Wrpll::for_hdmi(197_380).unwrap();
    assert_eq!((p.p0 * p.p1 * p.p2, p.central_mhz), (9, 9000));
    assert_eq!(pll::Wrpll::for_hdmi(323_200), None);
    // DisplayPort's M/N: 1080p60 over four HBR lanes, over two RBR ones.
    assert_eq!(pll::m_n(148_500, 4, pll::HBR, 4), ((18022, 0x8000), (18022, 0x8000)));
    assert_eq!(pll::m_n(148_500, 4, pll::RBR, 2).0, (60074, 0x8000));
    assert!(pll::link_carries(148_500, 4, pll::RBR, 4) && !pll::link_carries(148_500, 4, pll::RBR, 2));
    assert_eq!(pll::rate_for_bw_code(0x14), Some(pll::HBR2));
}

// --- EDID over GMBUS and AUX ----------------------------------------------

#[test]
fn an_hdmi_monitors_edid_is_read_over_gmbus() {
    let mut sim = Sim::new();
    let edid = edid_with(&[DTD_1080P, DTD_720P], true);
    sim.ddc.insert(5, edid.clone());
    let (bytes, n) = gmbus::edid(&mut sim, 5).unwrap();
    assert_eq!(&bytes[..n], &edid[..]);
    // The PRM's command: software ready, index-wait-stop, 128 bytes, the
    // EDID's offset, address 0x50, read.
    let command = regs::gmbus::SW_RDY | 7 << 25 | 128 << 16 | 0x50 << 1 | 1;
    assert_eq!(sim.writes_to(regs::GMBUS1), vec![command, command | 128 << 8]);
    assert_eq!(sim.writes_to(regs::GMBUS0), vec![5, 0, 5, 0], "the pins chosen, then let go");
    // Nobody on pins 4: a NAK, cleared, nothing read.
    sim.writes.clear();
    assert_eq!(gmbus::edid(&mut sim, 4), None);
    assert_eq!(sim.writes_to(regs::GMBUS1)[1..], [regs::gmbus::SW_CLR_INT, 0]);
    assert_eq!(sim.writes_to(regs::GMBUS0).last(), Some(&0));
}

#[test]
fn a_displayport_sinks_dpcd_and_edid_are_read_over_aux() {
    let mut sim = Sim::new();
    let edid = edid_with(&[DTD_1080P], false);
    let mut sink = Sink::new(0x14, 4, edid.clone());
    sink.defer = true;
    sim.sinks.insert(2, sink);
    // Deferred once, then answered.
    assert_eq!(aux::sink(&mut sim, 2), Some(aux::Sink { revision: 0x12, max_bw_code: 0x14, max_lanes: 4, enhanced_framing: true, aux_rd_interval: 0, tps3: false, rate_index: None }));
    let (bytes, n) = aux::edid(&mut sim, 2).unwrap();
    assert_eq!(&bytes[..n], &edid[..]);
    // A request's bytes as the data registers hold them: a native read of
    // fifteen bytes at 0 (up to TRAINING_AUX_RD_INTERVAL) is 90 00 00 0E,
    // the first byte in the first register's top byte; the control
    // register says 4 bytes.
    let first = sim.writes.iter().position(|&(o, _)| o == regs::aux_data(2, 0)).unwrap();
    assert_eq!(sim.writes[first], (regs::aux_data(2, 0), 0x9000_000E));
    let send = sim.writes.iter().find(|&&(o, v)| o == regs::aux_ctl(2) && v & regs::aux::SEND_BUSY != 0).unwrap().1;
    assert_eq!(regs::aux::size_of(send), 4);
    // Writes go where asked.
    aux::write(&mut sim, 2, 0x100, &[0x0A, 0x84]).unwrap();
    assert_eq!((sim.sinks[&2].get(0x100), sim.sinks[&2].get(0x101)), (0x0A, 0x84));
    // No sink on DDI B: nothing.
    assert_eq!(aux::sink(&mut sim, 1), None);
}

/// A source for `aux::train` alone: its levels recorded.
struct Levels(Vec<u8>, bool);

impl aux::Source<Sim> for Levels {
    fn pattern(&mut self, r: &mut Sim, pattern: u32) {
        r.write(regs::dp_tp_ctl(2), regs::tp::ENABLE | pattern);
    }
    fn level(&mut self, _r: &mut Sim, entry: u8) {
        self.0.push(entry);
    }
    fn fixed(&self) -> bool {
        self.1
    }
}

/// Link training against `sink` on DDI C, four RBR lanes: its result,
/// the levels driven and the lanes' status reads.
fn train_alone(sink: Sink, fixed: bool) -> (Result<(), aux::TrainingFailed>, Vec<u8>, usize, Sim) {
    let mut sim = Sim::new();
    sim.sinks.insert(2, sink);
    sim.set(regs::ddi_buf_ctl(2), regs::buf::ENABLE | regs::buf::width(4));
    for (entry, &(lo, hi)) in buf_trans::Part::SkylakeHs.dp().iter().enumerate() {
        sim.set(buf_trans::trans_lo(2, entry as u8), lo);
        sim.set(buf_trans::trans_hi(2, entry as u8), hi);
    }
    let caps = aux::sink(&mut sim, 2).unwrap();
    let mut source = Levels(vec![], fixed);
    let result = aux::train(&mut sim, &mut source, 2, &caps, 0x06, 4);
    let reads = sim.aux_log.iter().filter(|(_, _, q)| q[0] >> 4 == 0x9 && q[1] == 0x02 && q[2] == 0x02).count();
    (result, source.0, reads, sim)
}

#[test]
fn clock_recovery_ends_whatever_the_sink_asks() {
    // A sink asking for swing 1, 0, 1, ... and never recovering: before
    // the review the count of tries at one swing restarted each time and
    // training never ended. Now DPCD 1.2's 80 tries in all ...
    let mut sink = Sink::new(0x06, 4, vec![]);
    sink.alternating = true;
    let (result, levels, reads, _) = train_alone(sink.clone(), false);
    assert_eq!(result, Err(aux::TrainingFailed::ClockRecovery));
    assert_eq!(reads, 80);
    assert!(levels.windows(2).all(|w| w[0] != w[1]), "it did drive what was asked: {levels:?}");
    // ... and DPCD 1.4's 10.
    sink.dpcd.insert(0x000, 0x14);
    assert_eq!(train_alone(sink, false).2, 10);
    // A sink asking for more swing than the source has: the maximum
    // driven once, its status read, and that is the end - not five more
    // tries at the same level.
    let mut sink = Sink::new(0x06, 4, vec![]);
    sink.wants_swing = 3;
    let (result, levels, reads, _) = train_alone(sink, false);
    assert_eq!(result, Err(aux::TrainingFailed::ClockRecovery));
    assert_eq!((levels, reads), (vec![0, aux::level_entry(2, 0).unwrap()], 2));
    // A source at a fixed level (a combo PHY) that does not recover the
    // clock at once: told "maximum reached" with the second setting, so
    // one more read and the end.
    let mut sink = Sink::new(0x06, 4, vec![]);
    sink.wants_swing = 1;
    let (result, _, reads, _) = train_alone(sink, true);
    assert_eq!((result, reads), (Err(aux::TrainingFailed::ClockRecovery), 2));
    // The same swing five times: the end (swing 1 asked, never enough) -
    // swing 0 first, then swing 1 set five times, each read.
    let mut sink = Sink::new(0x06, 4, vec![]);
    sink.wants_swing = 1;
    sink.broken = true;
    let (_, levels, reads, _) = train_alone(sink, false);
    assert_eq!((levels, reads), (vec![0, 4, 4, 4, 4, 4], 6));
}

#[test]
fn training_waits_the_sinks_read_interval() {
    // TRAINING_AUX_RD_INTERVAL 2: 8 ms before each status read, in both
    // phases (DPCD 1.2). Without it 100 us and 400 us.
    let gaps = |interval: u8, revision: u8| {
        let mut sink = Sink::new(0x06, 4, vec![]);
        sink.dpcd.insert(0x000, revision);
        sink.dpcd.insert(0x00E, interval);
        let (result, _, _, sim) = train_alone(sink, false);
        assert_eq!(result, Ok(()));
        // The time from each pattern's setting to the next status read.
        let mut out = vec![];
        let mut set = None;
        for (at, _, q) in &sim.aux_log {
            let address = u32::from(q[1]) << 8 | u32::from(q[2]);
            if q[0] >> 4 == 0x8 && address == 0x102 {
                set = Some(*at);
            } else if q[0] >> 4 == 0x9 && address == 0x202 {
                if let Some(t) = set.take() {
                    out.push(at - t);
                }
            }
        }
        out
    };
    let g = gaps(2, 0x12);
    assert!(g.len() == 2 && g.iter().all(|&us| (8_000..9_000).contains(&us)), "{g:?}");
    let g = gaps(0, 0x12);
    assert!(g[0] >= 100 && g[0] < 1_000 && g[1] >= 400 && g[1] < 1_000, "{g:?}");
    // DPCD 1.4: clock recovery 100 us whatever, equalization the interval.
    let g = gaps(2, 0x14);
    assert!(g[0] < 1_000 && (8_000..9_000).contains(&g[1]), "{g:?}");
}

// --- Machines ---------------------------------------------------------------

/// A laptop: its panel on eDP (DDI A) lit by the firmware at 1920x1080 on
/// the eDP transcoder from pipe A, the plane showing the GOP's framebuffer
/// at 32 MiB in the GTT; an HDMI socket on DDI B with a monitor.
fn laptop() -> (Sim, Vec<vbt::Output>) {
    let mut sim = Sim::new();
    let panel = edid_with(&[DTD_1080P], false);
    sim.sinks.insert(0, Sink::new(0x0A, 4, panel));
    sim.ddc.insert(5, edid_with(&[DTD_1080P, DTD_720P], true));
    let t = Transcoder::Edp;
    let m = mode_of(&DTD_1080P);
    sim.set(regs::trans_conf(t), regs::TRANS_CONF_ENABLE);
    sim.set(regs::trans_ddi_func_ctl(t), regs::ddi_func::ENABLE | regs::ddi_func::MODE_DP_SST | regs::ddi_func::lanes(4) | regs::ddi_func::HSYNC_HIGH | regs::ddi_func::VSYNC_HIGH);
    firmware_timing(&mut sim, t, &m);
    sim.set(regs::ddi_buf_ctl(0), regs::buf::ENABLE | regs::buf::A_4_LANES | regs::buf::width(4));
    // The panel powered by the firmware, its backlight on.
    sim.set(regs::PP_CONTROL, regs::pp::TARGET_ON | regs::pp::RESET | regs::pp::BACKLIGHT);
    firmware_plane(&mut sim, 0, 1920, 1080, 32 << 20);
    let outputs = vbt::outputs(&vbt::build(&[vbt::child(0x78C6, vbt::dvo::DP_A, 0, 0), vbt::child(0x60D2, vbt::dvo::HDMI_B, 5, 8)])).unwrap();
    (sim, outputs)
}

/// A desktop: an HDMI monitor on DDI B lit by the firmware at 1080p from
/// pipe A, clocked by PLL 1; a DisplayPort monitor on DDI C, dark.
fn desktop() -> (Sim, Vec<vbt::Output>) {
    let mut sim = Sim::new();
    sim.ddc.insert(5, edid_with(&[DTD_1080P, DTD_720P, DTD_2160P60], true));
    sim.sinks.insert(2, Sink::new(0x14, 4, edid_with(&[DTD_1080P, DTD_720P], false)));
    let t = Transcoder::A;
    let m = mode_of(&DTD_1080P);
    sim.set(regs::trans_conf(t), regs::TRANS_CONF_ENABLE);
    sim.set(regs::trans_ddi_func_ctl(t), regs::ddi_func::ENABLE | regs::ddi_func::port(1) | regs::ddi_func::MODE_HDMI | regs::ddi_func::HSYNC_HIGH | regs::ddi_func::VSYNC_HIGH);
    sim.set(regs::trans_clk_sel(t).unwrap(), regs::clk_sel_port(1));
    firmware_timing(&mut sim, t, &m);
    sim.set(regs::ddi_buf_ctl(1), regs::buf::ENABLE | regs::buf::translation(9));
    sim.set(regs::DPLL_CTRL2, regs::dpll::select(1, 1) | regs::dpll::select_override(1) | regs::dpll::clock_off(2) | regs::dpll::clock_off(3) | regs::dpll::clock_off(4));
    sim.set(regs::dpll::enable(1), regs::dpll::ENABLE);
    let wells = sim.get(regs::PWR_WELL_CTL2);
    sim.set(regs::PWR_WELL_CTL2, wells | regs::well_request(regs::WELL_2) | regs::well_request(2));
    firmware_plane(&mut sim, 0, 1920, 1080, 0);
    let outputs = vbt::outputs(&vbt::build(&[vbt::child(0x60D2, vbt::dvo::HDMI_B, 5, 8), vbt::child(0x68C6, vbt::dvo::DP_C, 0, 0)])).unwrap();
    (sim, outputs)
}

fn firmware_timing(sim: &mut Sim, t: Transcoder, m: &Mode) {
    sim.set(regs::trans_htotal(t), regs::pair(m.width, m.h_total));
    sim.set(regs::trans_hblank(t), regs::pair(m.width, m.h_total));
    sim.set(regs::trans_hsync(t), regs::pair(m.h_sync_start, m.h_sync_end));
    sim.set(regs::trans_vtotal(t), regs::pair(m.height, m.v_total));
    sim.set(regs::trans_vblank(t), regs::pair(m.height, m.v_total));
    sim.set(regs::trans_vsync(t), regs::pair(m.v_sync_start, m.v_sync_end));
}

fn firmware_plane(sim: &mut Sim, pipe: usize, width: u32, height: u32, surf: u32) {
    sim.set(regs::plane_ctl(pipe), regs::plane::ENABLE | regs::plane::FORMAT_XRGB8888);
    sim.set(regs::plane_stride(pipe), width * 4 / 64);
    sim.set(regs::plane_size(pipe), regs::pair(width, height));
    sim.set(regs::plane_surf(pipe), surf);
    sim.set(regs::plane_surflive(pipe), surf);
}

fn device(machine: (Sim, Vec<vbt::Output>), generation: Generation) -> Kms<IntelDisplay<Sim>> {
    let (mut sim, outputs) = machine;
    let found = probe(&mut sim, generation, panel::Pch::Spt, Some(&outputs));
    let display = IntelDisplay::new(sim, generation, found, MEMORY);
    let now = display.shown().clone();
    Kms::new(display, now)
}

fn refused(kms: &mut Kms<IntelDisplay<Sim>>, state: State) -> &'static str {
    kms.backend_mut().registers.writes.clear();
    let why = match kms.apply(state) {
        Err(NotSet::Refused(why)) => why.why(),
        other => panic!("not refused: {other:?}"),
    };
    assert!(kms.backend().registers.writes.is_empty(), "a refusal wrote {:x?}", kms.backend().registers.writes);
    why
}

#[test]
fn the_outputs_are_found_and_the_firmwares_mode_read() {
    let kms = device(laptop(), Generation::Nine);
    let display = kms.backend();
    let names: Vec<_> = display.outputs.iter().map(|o| core::str::from_utf8(&o.name()).unwrap().trim().to_owned()).collect();
    assert_eq!(names, ["eDP-A", "HDMI-B"]);
    assert_eq!(display.outputs[0].sink.map(|s| s.max_lanes), Some(4));
    assert!(display.outputs.iter().all(|o| o.monitor.is_some()));
    assert_eq!(display.cdclk_khz, 675_000);
    // The panel's mode as the EDID's (with its clock), its plane at 0.
    let fw = display.shown().crtcs[0];
    assert_eq!(fw.mode, Some(mode_of(&DTD_1080P)));
    assert_eq!((fw.connector, fw.plane), (Some(0), Some(0)));
    assert_eq!(fw.framebuffer, Some(Framebuffer { memory: 0, address: 32 << 20, width: 1920, height: 1080, pitch: 7680, format: Format::Xrgb8888 }));
    assert!(!display.shown().crtcs[1].active() && !display.shown().crtcs[2].active());
    // Without a VBT: the ports tried - eDP on A, HDMI on B where the
    // straps say it is wired (C and D are not).
    let (mut sim, _) = laptop();
    sim.set(regs::SFUSE_STRAP, regs::strap_present(1));
    let found = probe(&mut sim, Generation::Nine, panel::Pch::Spt, None);
    assert_eq!(found.iter().map(|o| (o.port, o.kind)).collect::<Vec<_>>(), [(0, ConnectorKind::Edp), (1, ConnectorKind::Hdmi)]);
    // A firmware timing no EDID has is added to the connector's modes.
    let (mut sim, outputs) = laptop();
    sim.sinks.get_mut(&0).unwrap().edid = edid_with(&[DTD_720P], false);
    let found = probe(&mut sim, Generation::Nine, panel::Pch::Spt, Some(&outputs));
    let display = IntelDisplay::new(sim, Generation::Nine, found, MEMORY);
    let read = display.shown().crtcs[0].mode.unwrap();
    assert_eq!((read.clock_khz, read.width, read.h_total), (0, 1920, 2200));
    assert_eq!(display.resources().connectors[0].modes[0], read);
}

#[test]
fn the_panel_keeps_its_mode_and_gets_a_framebuffer_of_ours() {
    let mut kms = device(laptop(), Generation::Nine);
    kms.backend_mut().registers.writes.clear();
    let m = mode_of(&DTD_1080P);
    let state = kms.backend().screen(0, 0, m);
    assert_eq!(kms.apply(state.clone()), Ok(()));
    let sim = &kms.backend().registers;
    // Only the GTT and the plane: no clock, no port, no transcoder touched.
    let gtt = |page: u64| regs::GTT_OFFSET + 8 * page as u32;
    let pages = (7680u64 * 1080).div_ceil(4096);
    assert_eq!(sim.get(gtt(0)), 0x7C00_0000 | 1);
    assert_eq!(sim.get(gtt(pages - 1)), (0x7C00_0000 + (pages as u32 - 1) * 4096) | 1);
    assert_eq!(sim.get(gtt(pages)), 0, "one page past the framebuffer");
    let plane = [
        (regs::plane_ctl(0), regs::plane::ENABLE | regs::plane::FORMAT_XRGB8888),
        (regs::plane_stride(0), 120),
        (regs::plane_pos(0), 0),
        (regs::plane_size(0), (1080 - 1) << 16 | (1920 - 1)),
        (regs::plane_offset(0), 0),
        (regs::plane_surf(0), 0),
    ];
    assert_eq!(sim.register_writes(), [&[(regs::GFX_FLSH_CNTL, 1)][..], &plane].concat());
    assert_eq!(kms.current(), &state);
    // Another mode on the panel, the HDMI monitor beside it or in its
    // place: refused, the panel left alone.
    let hdmi_720 = kms.backend().screen(0, 1, mode_of(&DTD_720P));
    let panel = "the laptop's panel keeps the firmware's mode: its power and link are not driven in this step";
    assert_eq!(refused(&mut kms, hdmi_720), panel);
    let mut two = kms.backend().screen(0, 0, m);
    two.crtcs[1] = kms.backend().screen(1, 1, mode_of(&DTD_720P)).crtcs[1];
    assert_eq!(refused(&mut kms, two), "one screen at a time in this step");
    assert_eq!(refused(&mut kms, State::off(PIPES)), panel);
}

#[test]
fn a_whole_hdmi_mode_set_follows_the_prms_sequences() {
    let mut kms = device(desktop(), Generation::Nine);
    kms.backend_mut().registers.writes.clear();
    let m = mode_of(&DTD_720P);
    assert_eq!(kms.backend().pipe_for_new_screen(), 0);
    let state = kms.backend().screen(0, 0, m);
    assert_eq!(kms.apply(state.clone()), Ok(()));
    let sim = &kms.backend().registers;
    let t = Transcoder::A;
    let others_off = regs::dpll::clock_off(2) | regs::dpll::clock_off(3) | regs::dpll::clock_off(4);
    let pll1_for_b = regs::dpll::select(1, 1) | regs::dpll::select_override(1);
    // Vol 12's disable sequence for the firmware's HDMI output.
    let disable = [
        (regs::plane_ctl(0), 0),
        (regs::plane_buf_cfg(0), 0),
        (regs::plane_surf(0), 0),
        (regs::trans_conf(t), 0),
        (regs::ps_ctrl(0, 0), 0),
        (regs::trans_ddi_func_ctl(t), 0),
        (regs::trans_clk_sel(t).unwrap(), 0),
        (regs::ddi_buf_ctl(1), regs::buf::translation(9)),
        (regs::DPLL_CTRL2, pll1_for_b | regs::dpll::clock_off(1) | others_off),
        (regs::dpll::enable(1), 0),
    ];
    // Then its enable sequence for 720p.
    let wrpll = pll::Wrpll::for_hdmi(74_250).unwrap();
    let enable = [
        // The wells the firmware had on kept (1 and the misc I/O with 2
        // and DDI B's), the requests written again.
        (regs::PWR_WELL_CTL2, regs::well_request(regs::WELL_1) | regs::well_request(regs::WELL_MISC_IO) | regs::well_request(regs::WELL_2) | regs::well_request(2)),
        (regs::DPLL_CTRL1, (1 | 1 << 5) << 6),
        (regs::dpll::cfgcr1(1), wrpll.cfgcr1()),
        (regs::dpll::cfgcr2(1), wrpll.cfgcr2()),
        (regs::dpll::enable(1), regs::dpll::ENABLE),
        (regs::DPLL_CTRL2, pll1_for_b | others_off),
        (regs::trans_clk_sel(t).unwrap(), 2 << 29),
        (regs::trans_htotal(t), 1649 << 16 | 1279),
        (regs::trans_hblank(t), 1649 << 16 | 1279),
        (regs::trans_hsync(t), 1429 << 16 | 1389),
        (regs::trans_vtotal(t), 749 << 16 | 719),
        (regs::trans_vblank(t), 749 << 16 | 719),
        (regs::trans_vsync(t), 729 << 16 | 724),
        (regs::pipe_srcsz(0), 1279 << 16 | 719),
        (regs::trans_ddi_func_ctl(t), regs::ddi_func::ENABLE | 1 << 28 | regs::ddi_func::MODE_HDMI | 3 << 16),
        (regs::plane_buf_cfg(0), 887 << 16),
        (regs::cur_buf_cfg(0), 895 << 16 | 888),
        (regs::plane_wm(0, 0), regs::plane::WM_ENABLE | 13),
        (regs::plane_ctl(0), regs::plane::ENABLE | regs::plane::FORMAT_XRGB8888),
        (regs::plane_stride(0), 80),
        (regs::plane_size(0), 719 << 16 | 1279),
        (regs::plane_surf(0), 0),
        (regs::trans_conf(t), regs::TRANS_CONF_ENABLE),
        (regs::ddi_buf_ctl(1), regs::buf::ENABLE | regs::buf::translation(9)),
    ];
    let writes = sim.register_writes();
    assert_eq!(in_order(&writes, &[&disable[..], &enable].concat()), Ok(()));
    // The state, read back from the registers, is the one set.
    assert_eq!(kms.current(), &state);
    let again = kms.backend_mut().read_state();
    assert_eq!(again.crtcs[0].mode.map(|m| (m.width, m.height, m.h_total, m.v_total)), Some((1280, 720, 1650, 750)));
    assert_eq!(again.crtcs[0].connector, Some(0));
}

#[test]
fn a_whole_displayport_mode_set_trains_the_link() {
    let mut kms = device(desktop(), Generation::Nine);
    // The sink wants swing 1 before its clock recovers.
    kms.backend_mut().registers.sinks.get_mut(&2).unwrap().wants_swing = 1;
    kms.backend_mut().registers.writes.clear();
    let state = kms.backend().screen(0, 1, mode_of(&DTD_1080P));
    assert_eq!(kms.apply(state.clone()), Ok(()));
    let sim = &kms.backend().registers;
    let t = Transcoder::A;
    // 1080p's 594 MB/s fit four RBR lanes (648 MB/s): RBR, the slowest.
    let enable = [
        (regs::DPLL_CTRL1, (1 | 2 << 1) << 6),
        (regs::dpll::enable(1), regs::dpll::ENABLE),
        (regs::trans_clk_sel(t).unwrap(), 3 << 29),
        (regs::dp_tp_ctl(2), regs::tp::ENABLE | regs::tp::PATTERN_1 | regs::tp::ENHANCED_FRAMING),
        (regs::ddi_buf_ctl(2), regs::buf::ENABLE | regs::buf::width(4)),
        // Clock recovery at swing 1 (entry 4), as the sink asked.
        (regs::ddi_buf_ctl(2), regs::buf::ENABLE | regs::buf::width(4) | regs::buf::translation(4)),
        (regs::dp_tp_ctl(2), regs::tp::ENABLE | regs::tp::PATTERN_2 | regs::tp::ENHANCED_FRAMING),
        (regs::dp_tp_ctl(2), regs::tp::ENABLE | regs::tp::IDLE | regs::tp::ENHANCED_FRAMING),
        (regs::trans_data_m1(t), regs::DATA_M_TU_64 | 30037),
        (regs::trans_data_n1(t), 0x8000),
        (regs::trans_link_m1(t), 30037),
        (regs::trans_link_n1(t), 0x8000),
        (regs::trans_msa_misc(t), regs::MSA_MISC_8BPC_RGB),
        (regs::trans_ddi_func_ctl(t), regs::ddi_func::ENABLE | 2 << 28 | regs::ddi_func::MODE_DP_SST | 3 << 16 | 3 << 1),
        (regs::plane_surf(0), 0),
        (regs::trans_conf(t), regs::TRANS_CONF_ENABLE),
        (regs::dp_tp_ctl(2), regs::tp::ENABLE | regs::tp::NORMAL | regs::tp::ENHANCED_FRAMING),
    ];
    assert_eq!(in_order(&sim.register_writes(), &enable), Ok(()));
    let sink = &sim.sinks[&2];
    // The sink told: RBR, four lanes with enhanced framing, powered,
    // trained at swing 1, training over.
    assert_eq!((sink.get(0x100), sink.get(0x101), sink.get(0x600), sink.get(0x103) & 3, sink.get(0x102)), (0x06, 0x84, 1, 1, 0));
    assert_eq!(kms.current(), &state);
}

#[test]
fn a_link_that_does_not_train_leaves_the_old_screen() {
    let mut kms = device(desktop(), Generation::Nine);
    kms.backend_mut().registers.sinks.get_mut(&2).unwrap().broken = true;
    let before = kms.current().clone();
    let state = kms.backend().screen(0, 1, mode_of(&DTD_1080P));
    assert_eq!(kms.apply(state), Err(NotSet::Failed { why: Failed("the DisplayPort link did not train"), restored: true }));
    // The HDMI monitor's 1080p again, the DisplayPort port let go.
    assert_eq!(kms.current(), &before);
    let sim = &mut kms.backend_mut().registers;
    assert_eq!(sim.get(regs::trans_ddi_func_ctl(Transcoder::A)) & regs::ddi_func::PORT_MASK, 1 << 28);
    assert!(sim.read(regs::trans_conf(Transcoder::A)) & regs::TRANS_CONF_STATE != 0);
    assert_eq!(sim.get(regs::ddi_buf_ctl(2)) & regs::buf::ENABLE, 0);
    assert_eq!(sim.get(regs::dp_tp_ctl(2)), 0);
    assert_ne!(sim.get(regs::DPLL_CTRL2) & regs::dpll::clock_off(2), 0);
    // DDI A - what a transcoder whose function is off would name on
    // generation 9 - never touched: on a laptop it is the panel's.
    assert!(sim.writes_to(regs::ddi_buf_ctl(0)).is_empty() && sim.writes_to(regs::dp_tp_ctl(0)).is_empty());
    assert!(sim.writes_to(regs::DPLL_CTRL2).iter().all(|v| v & regs::dpll::select_override(0) == 0));
}

#[test]
fn a_transcoder_found_without_its_port_lets_no_port_go() {
    // The firmware's HDMI output read, then its transcoder's function
    // found off when the mode is changed (something else turned it off):
    // the field's 0 would read as DDI A, the panel's on a laptop - it is
    // not let go.
    let mut kms = device(desktop(), Generation::Nine);
    kms.backend_mut().registers.set(regs::trans_ddi_func_ctl(Transcoder::A), 0);
    kms.backend_mut().registers.writes.clear();
    let state = kms.backend().screen(0, 0, mode_of(&DTD_720P));
    assert_eq!(kms.apply(state), Ok(()));
    let sim = &kms.backend().registers;
    assert!(sim.writes_to(regs::ddi_buf_ctl(0)).is_empty() && sim.writes_to(regs::dp_tp_ctl(0)).is_empty());
    assert!(sim.writes_to(regs::DPLL_CTRL2).iter().all(|v| v & regs::dpll::clock_off(0) == 0));
}

#[test]
fn what_the_hardware_cannot_do_is_refused_with_nothing_written() {
    let mut kms = device(desktop(), Generation::Nine);
    // 4K60 over HDMI: 594 MHz, past HDMI's 300 - and, below 594, past the
    // core clock.
    let uhd = kms.backend().screen(0, 0, mode_of(&DTD_2160P60));
    assert_eq!(refused(&mut kms, uhd.clone()), "its pixel clock is over HDMI's 300 MHz on this generation");
    kms.backend_mut().cdclk_khz = 540_000;
    assert_eq!(refused(&mut kms, uhd), "its pixel clock is over the display's core clock");
    // A core clock of 144 MHz: 720p's 74.25 fits, 1080p's 148.5 does not.
    kms.backend_mut().cdclk_khz = 144_000;
    let hdmi_720 = kms.backend().screen(0, 0, mode_of(&DTD_720P));
    assert_eq!(kms.apply(hdmi_720), Ok(()));
    let dp = kms.backend().screen(0, 1, mode_of(&DTD_1080P));
    assert_eq!(refused(&mut kms, dp), "its pixel clock is over the display's core clock");
    kms.backend_mut().cdclk_khz = 675_000;
    // A one-lane RBR sink: 1080p does not fit.
    let narrow = aux::Sink { revision: 0x12, max_bw_code: 0x06, max_lanes: 1, enhanced_framing: false, aux_rd_interval: 0, tps3: false, rate_index: None };
    kms.backend_mut().outputs[1].sink = Some(narrow);
    let dp = kms.backend().screen(0, 1, mode_of(&DTD_1080P));
    assert_eq!(refused(&mut kms, dp), "more than the DisplayPort link carries");
    // A framebuffer past the 56 MiB of stolen memory that may be used.
    let mut far = kms.backend().screen(0, 0, mode_of(&DTD_1080P));
    far.crtcs[0].framebuffer.as_mut().unwrap().address = 54 << 20;
    assert_eq!(refused(&mut kms, far), "more than the graphics memory the firmware set aside");
    // No stolen memory known.
    kms.backend_mut().memory.stolen_base = 0;
    let any = kms.backend().screen(0, 0, mode_of(&DTD_1080P));
    assert_eq!(refused(&mut kms, any), "more than the graphics memory the firmware set aside");
}

/// The desktop as a Tiger Lake: its firmware's HDMI output on DDI B is
/// clocked by combo PLL 0 (DPCLKA_CFGCR0: B's clock on, from PLL 0; A's
/// and C's off), the reference clock 24 MHz.
fn tiger_lake_desktop() -> (Sim, Vec<vbt::Output>) {
    let (mut sim, outputs) = desktop();
    sim.generation = Generation::Twelve;
    sim.set(regs::combo::DPCLKA_CFGCR0, regs::combo::clock_off(0) | regs::combo::clock_off(2) | regs::combo::clock_select(1, 0));
    sim.set(regs::combo::dpll_enable(0), regs::PLL_ENABLE | regs::combo::POWER_ENABLE);
    (sim, outputs)
}

#[test]
fn generations_11_and_12_set_modes_on_their_combo_ports() {
    // Tiger Lake's port field is 30:27, the port plus one: the desktop's
    // HDMI on DDI B is 2 << 27 there - the same bits as generation 9's
    // 1 << 28, read the other way.
    let (mut sim, outputs) = tiger_lake_desktop();
    sim.set(regs::plane_surf(0), 32 << 20);
    let mut kms = device((sim, outputs), Generation::Twelve);
    assert_eq!(kms.current().crtcs[0].connector, Some(0));
    // Its own mode with a framebuffer of ours: done, the plane alone.
    let same = kms.backend().screen(0, 0, mode_of(&DTD_1080P));
    kms.backend_mut().registers.writes.clear();
    assert_eq!(kms.apply(same), Ok(()));
    let writes = kms.backend().registers.register_writes();
    assert!(!writes.is_empty() && writes.iter().all(|&(o, _)| (0x7_0180..0x7_0280).contains(&o) || o == regs::GFX_FLSH_CNTL), "{writes:x?}");
    // Another mode on the same HDMI monitor: a whole mode set, Vol 12's
    // combo PHY sequences.
    kms.backend_mut().registers.writes.clear();
    let state = kms.backend().screen(0, 0, mode_of(&DTD_720P));
    assert_eq!(kms.apply(state.clone()), Ok(()));
    let t = Transcoder::A;
    let combo = |off: u32, select: u32| off | select;
    let disable = [
        (regs::plane_ctl(0), 0),
        (regs::trans_conf(t), 0),
        (regs::trans_ddi_func_ctl(t), 0),
        (regs::trans_clk_sel(t).unwrap(), 0),
        (regs::ddi_buf_ctl(1), regs::buf::translation(9)),
        (regs::combo::tgl_dp_tp_ctl(0), 0),
        // DDI B's clock gated, then its PLL off: no other port uses it.
        (regs::combo::DPCLKA_CFGCR0, combo(regs::combo::clock_off(0) | regs::combo::clock_off(1) | regs::combo::clock_off(2), 0)),
        (regs::combo::dpll_enable(0), regs::combo::POWER_ENABLE),
        (regs::combo::dpll_enable(0), 0),
    ];
    // 74.25 MHz: AFE 371.25 MHz, divider 24 (P 2, Q 6, K 2), DCO 8910 MHz
    // - 371.25 reference clocks of 24 MHz.
    let settings = pll::Combo::for_hdmi(74_250, 24_000).unwrap();
    assert_eq!((settings.p, settings.q, settings.k, settings.dco_khz), (2, 6, 2, 8_910_000));
    assert_eq!((settings.cfgcr0(), settings.cfgcr1()), (0x2000 << 10 | 371, 6 << 10 | 1 << 9 | 2 << 6 | 1 << 2 | 3));
    let enable = [
        (regs::combo::PWR_WELL_CTL_DDI2, regs::well_request(1)),
        (regs::combo::dpll_enable(0), regs::combo::POWER_ENABLE),
        (regs::combo::cfgcr0(true, 0), settings.cfgcr0()),
        (regs::combo::cfgcr1(true, 0), settings.cfgcr1()),
        (regs::combo::dpll_enable(0), regs::combo::POWER_ENABLE | regs::PLL_ENABLE),
        // The PLL chosen for DDI B, then its clock let on.
        (regs::combo::DPCLKA_CFGCR0, combo(regs::combo::clock_off(0) | regs::combo::clock_off(1) | regs::combo::clock_off(2), 0)),
        (regs::combo::DPCLKA_CFGCR0, combo(regs::combo::clock_off(0) | regs::combo::clock_off(2), 0)),
        (regs::combo::port_cl_dw10(1), 0),
        // Tiger Lake's TRANS_CLK_SEL: DDI B plus one in 31:28.
        (regs::trans_clk_sel(t).unwrap(), 2 << 28),
        (regs::trans_htotal(t), 1649 << 16 | 1279),
        (regs::trans_vsync(t), 729 << 16 | 724),
        (regs::trans_ddi_func_ctl(t), regs::ddi_func::ENABLE | 2 << 27 | regs::ddi_func::MODE_HDMI | 3 << 16),
        // The data buffer's first slice: 1024 blocks, 8 the cursor's.
        (regs::plane_buf_cfg(0), 1015 << 16),
        (regs::cur_buf_cfg(0), 1023 << 16 | 1016),
        (regs::plane_surf(0), 0),
        (regs::trans_conf(t), regs::TRANS_CONF_ENABLE),
        (regs::ddi_buf_ctl(1), regs::buf::ENABLE | regs::buf::width(4)),
    ];
    let writes = kms.backend().registers.register_writes();
    assert_eq!(in_order(&writes, &[&disable[..], &enable].concat()), Ok(()));
    // Nothing of generation 9's clocks touched.
    assert!(writes.iter().all(|&(o, _)| o != regs::DPLL_CTRL1 && o != regs::DPLL_CTRL2), "{writes:x?}");
    assert_eq!(kms.current(), &state);
    let again = kms.backend_mut().read_state();
    assert_eq!(again.crtcs[0].mode.map(|m| (m.width, m.height)), Some((1280, 720)));
    // Generation 12's own port field read: DDI C would be 3 << 27.
    assert_eq!(Generation::Twelve.func_port(regs::ddi_func::ENABLE | 3 << 27), Some(2));
    assert_eq!(Generation::Twelve.func_port(regs::ddi_func::ENABLE), None);
    assert_eq!(Generation::Nine.func_port(regs::ddi_func::ENABLE | 2 << 28), Some(2));
    assert_eq!((Generation::Eleven.func_port_bits(1), Generation::Eleven.clk_sel_port(1)), (1 << 28, 2 << 29));
}

#[test]
fn a_tiger_lake_displayport_link_trains_at_the_phys_own_level() {
    let mut kms = device(tiger_lake_desktop(), Generation::Twelve);
    kms.backend_mut().registers.writes.clear();
    // DDI C, combo on Tiger Lake: 1080p over four RBR lanes.
    let state = kms.backend().screen(0, 1, mode_of(&DTD_1080P));
    assert_eq!(kms.apply(state.clone()), Ok(()));
    let t = Transcoder::A;
    // RBR: AFE 810 MHz from an 8100 MHz DCO - divider 10 (P 5, K 2);
    // 337.5 reference clocks. DDI B's old PLL 0 is free again: chosen.
    let settings = pll::Combo::for_dp(pll::RBR, 24_000).unwrap();
    assert_eq!((settings.p, settings.q, settings.k), (5, 1, 2));
    assert_eq!((settings.cfgcr0(), settings.cfgcr1()), (0x4000 << 10 | 337, 1 << 10 | 2 << 6 | 4 << 2 | 3));
    let tp = regs::combo::tgl_dp_tp_ctl(0);
    let framing = regs::tp::ENHANCED_FRAMING;
    let enable = [
        (regs::combo::PWR_WELL_CTL_DDI2, regs::well_request(2)),
        (regs::combo::cfgcr0(true, 0), settings.cfgcr0()),
        (regs::combo::cfgcr1(true, 0), settings.cfgcr1()),
        (regs::trans_clk_sel(t).unwrap(), 3 << 28),
        // The transcoder routed to DDI C (port, mode, lanes; not enabled)
        // before its DP_TP_CTL - the transcoder's on Tiger Lake - can
        // train the port.
        (regs::trans_ddi_func_ctl(t), 3 << 27 | regs::ddi_func::MODE_DP_SST | 3 << 16 | 3 << 1),
        (tp, regs::tp::ENABLE | regs::tp::PATTERN_1 | framing),
        (regs::ddi_buf_ctl(2), regs::buf::ENABLE | regs::buf::width(4)),
        (tp, regs::tp::ENABLE | regs::tp::PATTERN_2 | framing),
        (tp, regs::tp::ENABLE | regs::tp::IDLE | framing),
        (regs::trans_data_m1(t), regs::DATA_M_TU_64 | 30037),
        (regs::trans_ddi_func_ctl(t), regs::ddi_func::ENABLE | 3 << 27 | regs::ddi_func::MODE_DP_SST | 3 << 16 | 3 << 1),
        (regs::trans_conf(t), regs::TRANS_CONF_ENABLE),
        (tp, regs::tp::ENABLE | regs::tp::NORMAL | framing),
    ];
    let writes = kms.backend().registers.register_writes();
    assert_eq!(in_order(&writes, &enable), Ok(()));
    // The port's own DP_TP_CTL (generation 9's place) never written; the
    // idle patterns waited for.
    assert!(kms.backend().registers.writes_to(regs::dp_tp_ctl(2)).is_empty());
    assert!(kms.backend().registers.violations.is_empty(), "{:?}", kms.backend().registers.violations);
    // The sink told level 0 with both maximums reached.
    let sink = &kms.backend().registers.sinks[&2];
    assert_eq!((sink.get(0x103), sink.get(0x102)), (regs_lane_max(), 0));
    assert_eq!(kms.current(), &state);
}

#[test]
fn pipes_b_and_c_get_their_power_wells_on_ice_and_tiger_lake() {
    // The wells each pipe asked for, in order, on each generation: Tiger
    // Lake's pipe A none (well 1), B wells 2-3, C 2-4; Ice Lake's A and B
    // wells 2-3 (its transcoders are in well 3), C 2-4.
    for (generation, pipe, wells) in [
        (Generation::Twelve, 0, &[][..]),
        (Generation::Twelve, 1, &[regs::WELL_2_ICL, regs::WELL_3_ICL][..]),
        (Generation::Twelve, 2, &[regs::WELL_2_ICL, regs::WELL_3_ICL, regs::WELL_4_ICL][..]),
        (Generation::Eleven, 0, &[regs::WELL_2_ICL, regs::WELL_3_ICL][..]),
        (Generation::Eleven, 2, &[regs::WELL_2_ICL, regs::WELL_3_ICL, regs::WELL_4_ICL][..]),
    ] {
        let (mut sim, outputs) = tiger_lake_desktop();
        sim.generation = generation;
        // Only the firmware's well 1 and misc I/O.
        sim.set(regs::PWR_WELL_CTL2, regs::well_request(regs::WELL_1) | regs::well_request(regs::WELL_MISC_IO));
        let mut kms = device((sim, outputs), generation);
        kms.backend_mut().registers.writes.clear();
        let state = kms.backend().screen(pipe, 0, mode_of(&DTD_720P));
        assert_eq!(kms.apply(state), Ok(()), "{generation:?} pipe {pipe}");
        let sim = &kms.backend().registers;
        let asked: Vec<u32> = sim.writes_to(regs::PWR_WELL_CTL2).iter().map(|v| (0..5).rev().find(|&w| v & regs::well_request(w) != 0 && w != 0).unwrap_or(0)).filter(|&w| w != 0).collect();
        assert_eq!(asked, wells, "{generation:?} pipe {pipe}: each well after the one it needs");
        // A well whose parent is off does not come on: the mode set fails
        // (the old screen back) rather than run a pipe without power.
    }
    // Well 3 asked without well 2 never comes on in the simulated engine.
    let mut sim = Sim::new();
    sim.generation = Generation::Twelve;
    sim.set(regs::PWR_WELL_CTL2, regs::well_request(regs::WELL_3_ICL));
    assert_eq!(sim.read(regs::PWR_WELL_CTL2) & regs::well_state(regs::WELL_3_ICL), 0);
}

#[test]
fn a_firmwares_pll_choice_past_the_combo_plls_is_not_turned_off() {
    // DDI B's clock from "PLL 2" - not a combo PLL; DPLL_ENABLE's next
    // register is another PLL's. The mode change gates DDI B's clock and
    // leaves that register alone.
    let (mut sim, outputs) = tiger_lake_desktop();
    sim.set(regs::combo::DPCLKA_CFGCR0, regs::combo::clock_off(0) | regs::combo::clock_off(2) | regs::combo::clock_select(1, 2));
    let mut kms = device((sim, outputs), Generation::Twelve);
    kms.backend_mut().registers.writes.clear();
    let state = kms.backend().screen(0, 0, mode_of(&DTD_720P));
    assert_eq!(kms.apply(state), Ok(()));
    let sim = &kms.backend().registers;
    assert!(sim.writes_to(regs::combo::dpll_enable(2)).is_empty() && sim.writes_to(regs::combo::dpll_enable(3)).is_empty());
    // Both combo PLLs taken by other ports: the enable fails, nothing of
    // theirs touched, the old screen set again.
    let (mut sim, outputs) = tiger_lake_desktop();
    // DDI A on PLL 0 with the firmware's B, DDI C on PLL 1: B's new mode
    // has neither once B lets PLL 0 go (A keeps it).
    sim.set(regs::combo::DPCLKA_CFGCR0, regs::combo::clock_select(0, 0) | regs::combo::clock_select(1, 0) | regs::combo::clock_select(2, 1));
    let mut kms = device((sim, outputs), Generation::Twelve);
    let state = kms.backend().screen(0, 0, mode_of(&DTD_720P));
    kms.backend_mut().registers.writes.clear();
    // (Nor can the old mode come back: it too needs a PLL of its own.)
    assert_eq!(kms.apply(state), Err(NotSet::Failed { why: Failed("both combo PLLs are in use by other ports"), restored: false }));
    let sim = &kms.backend().registers;
    assert!(sim.writes_to(regs::combo::dpll_enable(0)).is_empty() && sim.writes_to(regs::combo::dpll_enable(1)).is_empty(), "another port's PLL touched");
}

#[test]
fn a_tiger_lake_displayport_socket_on_ddi_a_waits_for_its_idle_patterns() {
    // Generation 12 reports DDI A's idle patterns (its DP_TP_CTL is the
    // transcoder's): waited for there too. A VBT's DP_A that is not
    // internal is a socket, not a panel.
    let (mut sim, _) = tiger_lake_desktop();
    sim.sinks.insert(0, Sink::new(0x0A, 4, edid_with(&[DTD_1080P], false)));
    sim.panel_on_a = false;
    let outputs = vbt::outputs(&vbt::build(&[vbt::child(0x60D2, vbt::dvo::HDMI_B, 5, 8), vbt::child(0x68C6, vbt::dvo::DP_A, 0, 0)])).unwrap();
    let mut kms = device((sim, outputs), Generation::Twelve);
    assert_eq!(kms.backend().outputs[1].kind, ConnectorKind::DisplayPort);
    let state = kms.backend().screen(0, 1, mode_of(&DTD_1080P));
    assert_eq!(kms.apply(state), Ok(()));
    let sim = &kms.backend().registers;
    assert!(sim.violations.is_empty(), "{:?}", sim.violations);
    // Generation 9's DDI A reports none: not waited for there (a wait
    // would time out), and its panel still lights - see
    // a_laptops_panel_is_lit_again_after_a_sleep.
}

/// TRAINING_LANE0_SET for a fixed level: swing 0, pre-emphasis 0, both
/// maximums reached (bits 2 and 5).
fn regs_lane_max() -> u8 {
    aux::dpcd::MAX_SWING_REACHED | aux::dpcd::MAX_PRE_EMPHASIS_REACHED
}

#[test]
fn a_sink_that_wants_more_swing_than_a_combo_phy_gives_keeps_the_old_screen() {
    let mut kms = device(tiger_lake_desktop(), Generation::Twelve);
    kms.backend_mut().registers.sinks.get_mut(&2).unwrap().wants_swing = 1;
    let before = kms.current().clone();
    let state = kms.backend().screen(0, 1, mode_of(&DTD_1080P));
    assert_eq!(kms.apply(state), Err(NotSet::Failed { why: Failed("the DisplayPort link did not train"), restored: true }));
    assert_eq!(kms.current(), &before);
    let sim = &mut kms.backend_mut().registers;
    // DDI C let go: its buffer, its training, its clock; HDMI on B again.
    assert_eq!(sim.get(regs::ddi_buf_ctl(2)) & regs::buf::ENABLE, 0);
    assert_eq!(sim.get(regs::combo::tgl_dp_tp_ctl(0)) & regs::tp::PATTERN_MASK, regs::tp::NORMAL & 0, "transcoder A's training let go before HDMI");
    assert_ne!(sim.get(regs::combo::DPCLKA_CFGCR0) & regs::combo::clock_off(2), 0);
    assert_eq!(sim.get(regs::combo::DPCLKA_CFGCR0) & regs::combo::clock_off(1), 0);
    assert_eq!(sim.get(regs::trans_ddi_func_ctl(Transcoder::A)) & (0xF << 27), 2 << 27);
}

#[test]
fn what_generations_11_and_12_cannot_do_is_refused() {
    let mut kms = device(tiger_lake_desktop(), Generation::Twelve);
    // 4K60 over HDMI: 594 MHz needs scrambling.
    let uhd = kms.backend().screen(0, 0, mode_of(&DTD_2160P60));
    assert_eq!(refused(&mut kms, uhd), "its pixel clock is over HDMI's 340 MHz without scrambling");
    // A Type-C port (DDI D on Tiger Lake; Ice Lake's from C).
    kms.backend_mut().outputs[1].port = 3;
    let dp = kms.backend().screen(0, 1, mode_of(&DTD_1080P));
    assert_eq!(refused(&mut kms, dp), "a Type-C port's PHY is not driven in this step");
    assert!(Generation::Eleven.combo_port(1) && !Generation::Eleven.combo_port(2));
    assert!(Generation::Twelve.combo_port(2) && !Generation::Twelve.combo_port(3));
    assert!(Generation::Nine.combo_port(4));
}

#[test]
fn combo_plls_make_every_clock_asked() {
    // 1080p's 148.5 MHz: AFE 742.5 MHz, divider 12 (P 2, Q 3, K 2).
    let p = pll::Combo::for_hdmi(148_500, 24_000).unwrap();
    assert_eq!((p.p, p.q, p.k, p.dco_khz), (2, 3, 2, 8_910_000));
    // DisplayPort's rates from 8100 MHz: RBR 10, HBR 6, HBR2 3.
    for (rate, (pp, k)) in [(pll::RBR, (5, 2)), (pll::HBR, (3, 2)), (pll::HBR2, (3, 1))] {
        let c = pll::Combo::for_dp(rate, 24_000).unwrap();
        assert_eq!((c.dco_khz, c.p, c.q, c.k), (8_100_000, pp, 1, k), "{rate:?}");
        assert_eq!(c.afe_khz(), u64::from(rate.symbol_khz) * 5);
    }
    // A 19.2 MHz reference (or 38.4, halved): 8100 / 19.2 = 421.875.
    let c = pll::Combo::for_dp(pll::HBR, 19_200).unwrap();
    assert_eq!(c.cfgcr0(), 0x7000 << 10 | 421);
    assert_eq!(regs::combo::reference_khz(2 << 29), 19_200);
    assert_eq!(regs::combo::reference_khz(0), 24_000);
    // Every HDMI clock from 25 to 340 MHz: a DCO in range, Q only with
    // K 2, the clock itself made. 250.25 MHz, between the even dividers 6
    // (too few) and 8 (too many), takes the odd 7 (P 7, K 1); 340 MHz the
    // odd 5 - without the odd ones (before the review) neither was made.
    for clock in [25_175, 74_250, 108_000, 148_500, 162_000, 241_500, 297_000] {
        assert!(pll::Combo::for_hdmi(clock, 24_000).is_some(), "{clock}");
    }
    let c = pll::Combo::for_hdmi(250_250, 24_000).unwrap();
    assert_eq!((c.p, c.q, c.k, c.dco_khz), (7, 1, 1, 8_758_750));
    let c = pll::Combo::for_hdmi(340_000, 24_000).unwrap();
    assert_eq!((c.p, c.q, c.k), (5, 1, 1));
    // 9 is P 3 with K 3 (i915's split of 9, 15, 21).
    let c = pll::Combo::for_hdmi(200_000, 24_000).unwrap();
    assert_eq!((c.p * c.q * c.k, c.p, c.k), (9, 3, 3));
    let mut made = 0;
    for clock in (25_000..=340_000).step_by(250) {
        let fits = pll::COMBO_DIVIDERS.iter().any(|&d| (7_998_000..=10_000_000).contains(&(u64::from(clock) * 5 * u64::from(d))));
        let Some(c) = pll::Combo::for_hdmi(clock, 24_000) else {
            assert!(!fits, "{clock} kHz");
            continue;
        };
        made += 1;
        assert!((7_998_000..=10_000_000).contains(&c.dco_khz), "{clock}: {c:?}");
        assert!([2, 3, 5, 7].contains(&c.p) && [1, 2, 3].contains(&c.k) && (c.q == 1 || c.k == 2), "{clock}: {c:?}");
        assert_eq!(c.afe_khz(), u64::from(clock) * 5, "{clock}");
    }
    // All 1261 (1168 before the odd dividers).
    assert_eq!(made, 1261);
}

// --- After a sleep (k217-kms-2) ----------------------------------------------

/// A driver started again after an S3 sleep: the core started, the panel's
/// VDD on for its AUX, the outputs found, the display read (nothing
/// running). As `igfx`'s start does it.
fn woken(mut sim: Sim, outputs: &[vbt::Output], generation: Generation) -> Kms<IntelDisplay<Sim>> {
    assert!(!bringup::core_up(&mut sim, generation));
    bringup::start_core(&mut sim, generation).unwrap();
    let vdd = panel::vdd_on(&mut sim);
    let found = probe(&mut sim, generation, panel::Pch::Spt, Some(outputs));
    if vdd && !found.iter().any(|o| o.kind == ConnectorKind::Edp) {
        panel::vdd_off(&mut sim);
    }
    let mut display = IntelDisplay::new(sim, generation, found, MEMORY);
    if vdd && display.outputs.iter().any(|o| o.kind == ConnectorKind::Edp) {
        display.vdd_forced();
    }
    let now = display.shown().clone();
    Kms::new(display, now)
}

#[test]
fn a_panels_forced_vdd_is_let_go_when_no_mode_comes() {
    let (mut sim, outputs) = laptop();
    sim.sleep();
    let mut kms = woken(sim, &outputs, Generation::Nine);
    let deadline = kms.backend().vdd_deadline().unwrap();
    // Not before its time.
    assert!(!kms.backend_mut().release_idle_vdd());
    assert!(kms.backend().registers.panel_vdd());
    let now = kms.backend().registers.now;
    kms.backend_mut().registers.delay_us((deadline - now) as u32);
    assert!(kms.backend_mut().release_idle_vdd());
    assert!(!kms.backend().registers.panel_vdd(), "VDD let go");
    assert_eq!(kms.backend().vdd_deadline(), None);
    // The panel still lights later: its power target brings VDD back.
    assert_eq!(kms.apply(kms_screen(&kms, 0, 0, &DTD_1080P)), Ok(()));
    assert!(kms.backend().registers.backlight_lit());
    // Lit at once: nothing left to let go, ever.
    let (mut sim, outputs) = laptop();
    sim.sleep();
    let mut kms = woken(sim, &outputs, Generation::Nine);
    assert_eq!(kms.apply(kms_screen(&kms, 0, 0, &DTD_1080P)), Ok(()));
    assert_eq!(kms.backend().vdd_deadline(), None);
    kms.backend_mut().registers.delay_us(20_000_000);
    assert!(!kms.backend_mut().release_idle_vdd());
    assert!(kms.backend().registers.panel_vdd(), "the lit panel's power holds VDD");
}

#[test]
fn the_display_core_is_started_again_after_a_sleep() {
    let (mut sim, outputs) = desktop();
    sim.sleep();
    // The core off: nothing can be shown before it is started.
    let mut cold = device((sim, outputs.clone()), Generation::Nine);
    assert!(!cold.backend().core_up);
    let any = kms_screen(&cold, 0, 0, &DTD_720P);
    assert_eq!(refused(&mut cold, any), "the display core is off (a sleep left it so, and it was not started again)");
    // Started: Vol 12's order, the highest core clock the fuses allow.
    let (mut sim, _) = desktop();
    sim.sleep();
    sim.pcode_busy = 3;
    assert_eq!(bringup::start_core(&mut sim, Generation::Nine), Ok(675_000));
    let start = [
        (regs::NDE_RSTWRN_OPT, regs::RST_PCH_HANDSHAKE_ENABLE),
        (regs::PWR_WELL_CTL2, regs::well_request(regs::WELL_1) | regs::well_request(regs::WELL_MISC_IO)),
        (regs::DPLL_CTRL1, 1 | 2 << 1),
        (regs::LCPLL1_CTL, regs::PLL_ENABLE),
        (regs::PCODE_DATA, regs::PCODE_CDCLK_PREPARE),
        (regs::PCODE_MAILBOX, regs::PCODE_READY | regs::PCODE_CDCLK_CONTROL),
        (regs::CDCLK_CTL, 3 << 26 | 1348),
        // The voltage for 675 MHz: level 3.
        (regs::PCODE_DATA, 3),
        (regs::PCODE_MAILBOX, regs::PCODE_READY | regs::PCODE_CDCLK_CONTROL),
        (regs::DBUF_CTL, regs::DBUF_POWER_REQUEST),
    ];
    assert_eq!(in_order(&sim.writes, &start), Ok(()));
    assert!(bringup::core_up(&mut sim, Generation::Nine));
    // Up: started again, nothing written.
    sim.writes.clear();
    assert_eq!(bringup::start_core(&mut sim, Generation::Nine), Ok(675_000));
    assert!(sim.writes.is_empty());
    // A part fused to 450 MHz: that clock, voltage level 1.
    let (mut sim, _) = desktop();
    sim.sleep();
    sim.set(regs::DFSM, 2 << 23);
    assert_eq!(bringup::start_core(&mut sim, Generation::Nine), Ok(450_000));
    assert_eq!(sim.writes_to(regs::CDCLK_CTL), [898]);
    assert_eq!(sim.writes_to(regs::PCODE_DATA).last(), Some(&1));
    // A power controller that never says ready: the clock not changed.
    let (mut sim, _) = desktop();
    sim.sleep();
    sim.pcode_busy = u32::MAX;
    assert_eq!(bringup::start_core(&mut sim, Generation::Nine), Err(Failed("the power controller was not ready for the core clock")));
    assert!(sim.writes_to(regs::CDCLK_CTL).is_empty());
    // Generations 11-12: not written - refused, nothing touched.
    let (mut sim, _) = desktop();
    sim.sleep();
    assert!(bringup::start_core(&mut sim, Generation::Twelve).is_err());
    assert!(sim.writes.is_empty());
    // ... and igfx goes on, as before this step, rather than stop
    // (k217-kms-2's review): `ensure_core` says so, writing nothing.
    assert!(matches!(bringup::ensure_core(&mut sim, Generation::Twelve), Ok(bringup::Core::NotStarted(_))));
    assert!(sim.writes.is_empty());
    assert_eq!(bringup::ensure_core(&mut desktop().0, Generation::Nine), Ok(bringup::Core::Up));
    // A firmware's running screen is a running core, whatever the core's
    // own bits read: its plane is still ours to change.
    let (mut sim, outputs) = tiger_lake_desktop();
    sim.set(regs::CDCLK_PLL_ENABLE, 0);
    let mut kms = device((sim, outputs), Generation::Twelve);
    assert!(kms.backend().core_up);
    assert_eq!(kms.apply(kms_screen(&kms, 0, 0, &DTD_1080P)), Ok(()));
    // Power gate 0's fuses distributed late: power well 1 waits for them
    // (asked before, it would never come on).
    let (mut sim, _) = desktop();
    sim.sleep();
    sim.pg0_at = sim.now + 1_000;
    assert_eq!(bringup::start_core(&mut sim, Generation::Nine), Ok(675_000));
    assert!(!sim.pw1_early);
}

fn kms_screen(kms: &Kms<IntelDisplay<Sim>>, pipe: usize, connector: usize, dtd: &[u8; 18]) -> State {
    kms.backend().screen(pipe, connector, mode_of(dtd))
}

#[test]
fn an_hdmi_screen_comes_back_after_a_sleep() {
    let mut kms = device(desktop(), Generation::Nine);
    assert_eq!(kms.apply(kms_screen(&kms, 0, 0, &DTD_720P)), Ok(()));
    let outputs = desktop().1;
    let mut sim = kms.into_backend().registers;
    sim.sleep();
    let mut kms = woken(sim, &outputs, Generation::Nine);
    assert!(kms.current().active().next().is_none(), "nothing runs after the sleep");
    // The same mode asked again: a whole enable, no disable before it.
    let state = kms_screen(&kms, 0, 0, &DTD_720P);
    assert_eq!(kms.apply(state.clone()), Ok(()));
    let sim = &kms.backend().registers;
    let t = Transcoder::A;
    let enable = [
        (regs::dpll::enable(1), regs::dpll::ENABLE),
        (regs::trans_clk_sel(t).unwrap(), 2 << 29),
        (regs::trans_ddi_func_ctl(t), regs::ddi_func::ENABLE | 1 << 28 | regs::ddi_func::MODE_HDMI | 3 << 16),
        (regs::plane_surf(0), 0),
        (regs::trans_conf(t), regs::TRANS_CONF_ENABLE),
        (regs::ddi_buf_ctl(1), regs::buf::ENABLE | regs::buf::translation(9)),
    ];
    assert_eq!(in_order(&sim.register_writes(), &enable), Ok(()));
    assert!(sim.writes_to(regs::ps_ctrl(0, 0)).is_empty(), "nothing disabled: nothing ran");
    // The GTT written again: the sleep lost it.
    assert_eq!(sim.get(regs::GTT_OFFSET), 0x7C00_0000 | 1);
    // HDMI's drive level written again into entry 9 (the sleep emptied
    // it): the VBT's level 8 of Skylake's HDMI table.
    assert_eq!((sim.get(buf_trans::trans_lo(1, 9)), sim.get(buf_trans::trans_hi(1, 9))), (0x8000_3015, 0xCD));
    assert!(sim.hdmi_signal(1));
    assert_eq!(kms.current(), &state);
}

#[test]
fn a_displayport_screen_comes_back_after_a_sleep_with_its_drive_tables() {
    // DisplayPort on DDI C, its lanes reversed on the board (the VBT says
    // so), on a Kaby Lake U: lit, slept, lit again.
    let (mut sim, _) = desktop();
    sim.reversed = 1 << 2;
    let outputs = vbt::outputs(&vbt::build(&[vbt::child(0x60D2, vbt::dvo::HDMI_B, 5, 8), vbt::reversed(vbt::child(0x68C6, vbt::dvo::DP_C, 0, 0))])).unwrap();
    let mut kms = device((sim, outputs.clone()), Generation::Nine);
    kms.backend_mut().part = buf_trans::Part::KabyU;
    assert_eq!(kms.apply(kms_screen(&kms, 0, 1, &DTD_1080P)), Ok(()));
    let mut sim = kms.into_backend().registers;
    sim.sleep();
    let mut kms = woken(sim, &outputs, Generation::Nine);
    kms.backend_mut().part = buf_trans::Part::KabyU;
    let state = kms_screen(&kms, 0, 1, &DTD_1080P);
    assert_eq!(kms.apply(state.clone()), Ok(()));
    let sim = &kms.backend().registers;
    // Entries 0-8 of Kaby Lake U's DisplayPort table; entry 9 (HDMI's on
    // DDI C) untouched.
    for (entry, &(lo, hi)) in buf_trans::Part::KabyU.dp().iter().enumerate() {
        assert_eq!((sim.get(buf_trans::trans_lo(2, entry as u8)), sim.get(buf_trans::trans_hi(2, entry as u8))), (lo, hi), "entry {entry}");
    }
    assert!(sim.writes_to(buf_trans::trans_lo(2, 9)).is_empty());
    // Every DDI_BUF_CTL write with the port reversal.
    assert!(sim.writes_to(regs::ddi_buf_ctl(2)).iter().all(|v| v & regs::buf::PORT_REVERSAL != 0));
    assert_eq!(kms.current(), &state);
    // Without the VBT's word the sink sees no link: it does not train.
    let (mut sim, outputs) = desktop();
    sim.reversed = 1 << 2;
    let mut kms = device((sim, outputs), Generation::Nine);
    let dp = kms_screen(&kms, 0, 1, &DTD_1080P);
    assert_eq!(kms.apply(dp), Err(NotSet::Failed { why: Failed("the DisplayPort link did not train"), restored: true }));
}

#[test]
fn a_laptops_panel_is_lit_again_after_a_sleep() {
    let (mut sim, outputs) = laptop();
    // The panel offers 720p too: only its own mode lights it.
    sim.sinks.get_mut(&0).unwrap().edid = edid_with(&[DTD_1080P, DTD_720P], false);
    sim.sleep();
    // Without VDD its AUX does not answer: no panel found.
    let mut dark = sim_clone(&sim);
    bringup::start_core(&mut dark, Generation::Nine).unwrap();
    assert!(probe(&mut dark, Generation::Nine, panel::Pch::Spt, Some(&outputs)).iter().all(|o| o.kind != ConnectorKind::Edp));
    let mut kms = woken(sim, &outputs, Generation::Nine);
    assert_eq!(kms.backend().outputs[0].kind, ConnectorKind::Edp);
    assert!(kms.backend().registers.panel_vdd(), "VDD kept on for the mode set");
    let other = kms_screen(&kms, 0, 0, &DTD_720P);
    assert_eq!(refused(&mut kms, other), "the laptop's panel is lit only at its own mode");
    kms.backend_mut().registers.writes.clear();
    let state = kms_screen(&kms, 0, 0, &DTD_1080P);
    assert_eq!(kms.apply(state.clone()), Ok(()));
    let sim = &kms.backend().registers;
    let t = Transcoder::Edp;
    let unlock = regs::pp::UNLOCK;
    let lit = [
        // The sequencer's delays, lost in the sleep: the spec's longest.
        (regs::PP_ON_DELAYS, regs::pp::ON_DELAYS),
        (regs::PP_OFF_DELAYS, regs::pp::OFF_DELAYS),
        (regs::PP_CONTROL, unlock | regs::pp::FORCE_VDD | regs::pp::TARGET_ON | regs::pp::RESET),
        (regs::PP_CONTROL, unlock | regs::pp::TARGET_ON | regs::pp::RESET),
        // DDI A from PLL 1, four lanes (A's strap), trained.
        (regs::DPLL_CTRL2, regs::dpll::select(0, 1) | regs::dpll::select_override(0)),
        (regs::dp_tp_ctl(0), regs::tp::ENABLE | regs::tp::PATTERN_1 | regs::tp::ENHANCED_FRAMING),
        (regs::ddi_buf_ctl(0), regs::buf::ENABLE | regs::buf::A_4_LANES | regs::buf::width(4)),
        (regs::dp_tp_ctl(0), regs::tp::ENABLE | regs::tp::PATTERN_2 | regs::tp::ENHANCED_FRAMING),
        // The eDP transcoder's timing and function, pipe A always on.
        (regs::trans_htotal(t), 2199 << 16 | 1919),
        (regs::trans_ddi_func_ctl(t), regs::ddi_func::ENABLE | regs::ddi_func::MODE_DP_SST | 3 << 16 | 3 << 1),
        (regs::plane_surf(0), 0),
        (regs::trans_conf(t), regs::TRANS_CONF_ENABLE),
        (regs::dp_tp_ctl(0), regs::tp::ENABLE | regs::tp::NORMAL | regs::tp::ENHANCED_FRAMING),
        // The backlight: 200 Hz at full duty, the PWM on, then the bit.
        (regs::BLC_PWM_PCH_CTL2, 7500 << 16 | 7500),
        (regs::BLC_PWM_PCH_CTL1, regs::BLC_PWM_ENABLE),
        (regs::PP_CONTROL, unlock | regs::pp::TARGET_ON | regs::pp::RESET | regs::pp::BACKLIGHT),
    ];
    assert_eq!(in_order(&sim.register_writes(), &lit), Ok(()));
    // No transcoder clock for the eDP transcoder: it runs from DDI A's.
    assert!(sim.writes.iter().all(|&(o, _)| !(0x4_6140..0x4_6150).contains(&o)));
    // Sunrise Point: PP_DIVISOR's reference divider (24 MHz: 1199) and
    // T12 (500 ms: 5, plus one); the backlight shines.
    assert_eq!(sim.writes_to(regs::PP_DIVISOR), [1199 << 8 | 6]);
    assert!(sim.backlight_lit());
    assert_eq!(kms.current(), &state);
    // DDI A's entries from the ordinary DisplayPort table (this VBT asks
    // for no low swing): its nine, though A could select a tenth.
    assert_eq!(sim.writes_to(buf_trans::trans_lo(0, 0)), [0x0000_2016]);
    assert!(sim.writes_to(buf_trans::trans_lo(0, 9)).is_empty(), "Skylake's DisplayPort table has nine");
    // Lit, the panel keeps that mode (as the firmware's).
    let other = kms_screen(&kms, 0, 0, &DTD_720P);
    assert_eq!(refused(&mut kms, other), "the laptop's panel keeps the firmware's mode: its power and link are not driven in this step");
    // A panel whose VBT asks for low voltage swing: the eDP table, ten.
    let (mut sim, _) = laptop();
    let low = vbt::outputs(&vbt::build_with(228, &[vbt::child(0x78C6, vbt::dvo::DP_A, 0, 0), vbt::child(0x60D2, vbt::dvo::HDMI_B, 5, 8)], &vbt::panel_blocks(2, 0))).unwrap();
    sim.sleep();
    let mut kms = woken(sim, &low, Generation::Nine);
    assert_eq!(kms.apply(kms_screen(&kms, 0, 0, &DTD_1080P)), Ok(()));
    let sim = &kms.backend().registers;
    assert_eq!(sim.get(buf_trans::trans_lo(0, 0)), 0x0000_0018);
    assert_eq!((sim.get(buf_trans::trans_lo(0, 9)), sim.get(buf_trans::trans_hi(0, 9))), (0x0000_0018, 0xDF));
    // The backlight's own period, when it survived, is kept.
    let (mut sim, outputs) = laptop();
    sim.sleep();
    sim.set(regs::BLC_PWM_PCH_CTL2, 1000 << 16 | 400);
    let mut kms = woken(sim, &outputs, Generation::Nine);
    assert_eq!(kms.apply(kms_screen(&kms, 0, 0, &DTD_1080P)), Ok(()));
    assert!(kms.backend().registers.writes_to(regs::BLC_PWM_PCH_CTL2).is_empty());
}

#[test]
fn a_cannon_point_laptops_panel_is_lit_by_its_own_registers() {
    // A Coffee Lake laptop (Cannon Point): T12 in PP_CONTROL, no
    // PP_DIVISOR; the backlight's 200 Hz in whole raw clocks - 24 MHz
    // here (SFUSE_STRAP's bit 8), so 120000 - in its own two registers.
    assert_eq!((panel::Pch::of(0x3E9B), panel::Pch::of(0x9BC4), panel::Pch::of(0x87CA)), (panel::Pch::Cnp, panel::Pch::Cnp, panel::Pch::Cnp));
    assert_eq!((panel::Pch::of(0x1916), panel::Pch::of(0x5917), panel::Pch::of(0x87C0)), (panel::Pch::Spt, panel::Pch::Spt, panel::Pch::Spt));
    for (strap, period) in [(regs::SFUSE_STRAP_RAW_24MHZ, 120_000), (0, 96_000)] {
        let (mut sim, outputs) = laptop();
        sim.pch = panel::Pch::Cnp;
        sim.sleep();
        sim.set(regs::SFUSE_STRAP, strap);
        let mut kms = woken(sim, &outputs, Generation::Nine);
        kms.backend_mut().pch = panel::Pch::Cnp;
        assert_eq!(kms.apply(kms_screen(&kms, 0, 0, &DTD_1080P)), Ok(()));
        let sim = &kms.backend().registers;
        assert!(sim.violations.is_empty(), "{:?}", sim.violations);
        assert_eq!(sim.get(regs::PP_CONTROL) & regs::pp::CNP_CYCLE_MASK, 6 << 4);
        assert_eq!((sim.get(regs::CNP_BLC_PWM_FREQ), sim.get(regs::CNP_BLC_PWM_DUTY)), (period, period));
        assert!(sim.backlight_lit());
    }
    // Its PWM's own period, kept when it survived.
    let (mut sim, outputs) = laptop();
    sim.pch = panel::Pch::Cnp;
    sim.sleep();
    sim.set(regs::CNP_BLC_PWM_FREQ, 50_000);
    sim.set(regs::CNP_BLC_PWM_DUTY, 20_000);
    let mut kms = woken(sim, &outputs, Generation::Nine);
    kms.backend_mut().pch = panel::Pch::Cnp;
    assert_eq!(kms.apply(kms_screen(&kms, 0, 0, &DTD_1080P)), Ok(()));
    assert!(kms.backend().registers.writes_to(regs::CNP_BLC_PWM_FREQ).is_empty());
}

fn sim_clone(sim: &Sim) -> Sim {
    Sim { regs: sim.regs.clone(), writes: vec![], now: sim.now, next_vblank: sim.next_vblank, ddc: sim.ddc.clone(), gmbus: vec![], gmbus_nak: false, gmbus_active: false, sinks: sim.sinks.clone(), pcode_busy: 0, aux_log: vec![], generation: sim.generation, pg0_at: sim.pg0_at, pw1_early: false, idle_at: BTreeMap::new(), idle_pending: vec![], violations: vec![], panel_on_a: true, reversed: 0, pch: panel::Pch::Spt, unpowered: 0 }
}

#[test]
fn a_panel_whose_link_does_not_train_is_switched_off_again() {
    let (mut sim, outputs) = laptop();
    sim.sleep();
    let mut kms = woken(sim, &outputs, Generation::Nine);
    kms.backend_mut().registers.sinks.get_mut(&0).unwrap().broken = true;
    let state = kms_screen(&kms, 0, 0, &DTD_1080P);
    assert_eq!(kms.apply(state), Err(NotSet::Failed { why: Failed("the DisplayPort link did not train"), restored: true }));
    let sim = &mut kms.backend_mut().registers;
    // Backlight, power and VDD off; DDI A and the eDP transcoder let go.
    assert_eq!(sim.get(regs::PP_CONTROL) & (regs::pp::TARGET_ON | regs::pp::BACKLIGHT | regs::pp::FORCE_VDD), 0);
    assert_eq!(sim.get(regs::ddi_buf_ctl(0)) & regs::buf::ENABLE, 0);
    assert_eq!(sim.get(regs::trans_ddi_func_ctl(Transcoder::Edp)), 0);
    // In eDP's order: the backlight first, the power once the link
    // stopped.
    assert!(sim.violations.is_empty(), "{:?}", sim.violations);
    assert!(kms.current().active().next().is_none());
}

#[test]
fn a_flip_waits_for_the_vertical_blank() {
    let mut kms = device(laptop(), Generation::Nine);
    let first = kms.backend().screen(0, 0, mode_of(&DTD_1080P));
    assert_eq!(kms.apply(first.clone()), Ok(()));
    // A second buffer at 16 MiB (256 KiB aligned): mapped, then armed.
    let second = Framebuffer { address: 16 << 20, ..first.crtcs[0].framebuffer.unwrap() };
    kms.backend_mut().registers.writes.clear();
    assert_eq!(kms.flip(0, second), Ok(()));
    let sim = &kms.backend().registers;
    assert_eq!(sim.get(regs::GTT_OFFSET + 8 * 4096), (0x7C00_0000 + (16 << 20)) | 1);
    assert_eq!(sim.register_writes(), [(regs::GFX_FLSH_CNTL, 1), (regs::plane_surf(0), 16 << 20)]);
    assert!(kms.flip_pending(0), "no vertical blank yet");
    kms.backend_mut().registers.vblank();
    assert!(!kms.flip_pending(0));
    assert_eq!(kms.current().crtcs[0].framebuffer, Some(second));
    // Not aligned for a linear surface: refused before anything.
    let crooked = Framebuffer { address: (16 << 20) + 4096, ..second };
    assert_eq!(kms.flip(0, crooked), Err(crate::kms::FlipRefused::NotSameShape));
}

// --- k217-kms-2's second review ------------------------------------------------

#[test]
fn a_reversed_narrow_link_on_a_combo_phy_powers_its_own_lanes() {
    // Tiger Lake's DDI C wired reversed (the VBT says so): a sink of one
    // lane, then of two. The link's lane 0 is the PHY's lane 3, so the
    // lanes left powered are 3 (one) and 3-2 (two); powering 1-3 or 2-3
    // down, as for an unreversed port, left the link dark.
    for (lanes, down) in [(1u8, 0x7u32), (2, 0x3)] {
        let (mut sim, _) = tiger_lake_desktop();
        sim.reversed = 1 << 2;
        sim.sinks.insert(2, Sink::new(0x14, lanes, edid_with(&[DTD_1080P, DTD_720P], false)));
        let outputs = vbt::outputs(&vbt::build(&[vbt::child(0x60D2, vbt::dvo::HDMI_B, 5, 8), vbt::reversed(vbt::child(0x68C6, vbt::dvo::DP_C, 0, 0))])).unwrap();
        let mut kms = device((sim, outputs), Generation::Twelve);
        assert_eq!(kms.apply(kms_screen(&kms, 0, 1, &DTD_720P)), Ok(()), "{lanes} lane(s)");
        let sim = &kms.backend().registers;
        assert_eq!(sim.get(regs::combo::port_cl_dw10(2)) & regs::combo::LANES_DOWN_MASK, down << 4, "{lanes} lane(s)");
        assert!(sim.get(regs::ddi_buf_ctl(2)) & regs::buf::PORT_REVERSAL != 0);
    }
    // Not reversed: 1-3 and 2-3 down, as before.
    assert_eq!((regs::combo::lanes_down(1, false), regs::combo::lanes_down(2, false), regs::combo::lanes_down(4, true)), (0xE << 4, 0xC << 4, 0));
}

#[test]
fn the_firmwares_lane_reversal_is_kept_without_the_vbts_word() {
    // The firmware lit nothing on DDI C but left its buffer's reversal
    // set; the VBT (or its absence) says nothing of it: kept all the same.
    let (mut sim, outputs) = desktop();
    sim.reversed = 1 << 2;
    sim.set(regs::ddi_buf_ctl(2), regs::buf::PORT_REVERSAL);
    let mut kms = device((sim, outputs), Generation::Nine);
    assert!(kms.backend().outputs[1].board.lane_reversal);
    assert_eq!(kms.apply(kms_screen(&kms, 0, 1, &DTD_1080P)), Ok(()));
    assert!(kms.backend().registers.writes_to(regs::ddi_buf_ctl(2)).iter().all(|v| v & regs::buf::PORT_REVERSAL != 0));
    // A port read as all ones (its power well off) says nothing.
    let (mut sim, outputs) = desktop();
    sim.unpowered = 1 << 2;
    let found = probe(&mut sim, Generation::Nine, panel::Pch::Spt, Some(&outputs));
    assert!(found.iter().all(|o| !o.board.lane_reversal));
}

#[test]
fn cannon_points_gmbus_pins_are_its_own() {
    // A Coffee Lake desktop (Cannon Point): its HDMI monitor on DDI B
    // answers on GMBUS pin 1, not Sunrise Point's 5 - without a VBT, and
    // with one whose HDMI_D says pin 3 (Cannon Point's pin 4, i915's
    // cnp_ddc_pin_map) and whose HDMI_B says 1.
    let (mut sim, _) = desktop();
    let edid = sim.ddc.remove(&5).unwrap();
    sim.ddc.insert(1, edid.clone());
    sim.set(regs::SFUSE_STRAP, regs::strap_present(1));
    let found = probe(&mut sim, Generation::Nine, panel::Pch::Cnp, None);
    assert_eq!(found.iter().map(|o| (o.port, o.kind, o.ddc_pin)).collect::<Vec<_>>(), [(1, ConnectorKind::Hdmi, 1)]);
    let (mut sim, _) = desktop();
    sim.ddc.remove(&5);
    sim.ddc.insert(1, edid.clone());
    sim.ddc.insert(4, edid);
    let outputs = vbt::outputs(&vbt::build(&[vbt::child(0x60D2, vbt::dvo::HDMI_B, 1, 8), vbt::child(0x60D2, vbt::dvo::HDMI_D, 3, 8)])).unwrap();
    let found = probe(&mut sim, Generation::Nine, panel::Pch::Cnp, Some(&outputs));
    assert_eq!(found.iter().map(|o| (o.port, o.ddc_pin)).collect::<Vec<_>>(), [(1, 1), (3, 4)]);
    // Sunrise Point's own numbers, unchanged.
    assert_eq!((Generation::Nine.ddc_pin(panel::Pch::Spt, 1), Generation::Nine.vbt_ddc_pin(panel::Pch::Spt, 3)), (5, 3));
    assert_eq!((Generation::Nine.vbt_ddc_pin(panel::Pch::Cnp, 4), Generation::Nine.vbt_ddc_pin(panel::Pch::Cnp, 5)), (3, 0));
    // The PCH by its ISA bridge: a Z370 (Kaby Point) and an H410 (Comet
    // Point V) are Sunrise Point; a Z390 and a Comet Lake U's Cannon.
    use panel::Pch;
    assert_eq!((Pch::of_isa_bridge(0xA2C9), Pch::of_isa_bridge(0xA3C8), Pch::of_isa_bridge(0xA305), Pch::of_isa_bridge(0x0284)), (Some(Pch::Spt), Some(Pch::Spt), Some(Pch::Cnp), Some(Pch::Cnp)));
    assert_eq!((Pch::of_isa_bridge(0x9D4E), Pch::of_isa_bridge(0x9D84), Pch::of_isa_bridge(0x0685), Pch::of_isa_bridge(0x7000)), (Some(Pch::Spt), Some(Pch::Cnp), Some(Pch::Cnp), None));
}

#[test]
fn an_hbr2_sink_that_takes_pattern_3_equalizes_on_it() {
    // Two lanes: 1080p (32 bits a pixel) needs HBR2. The sink says it takes pattern 3, and
    // at HBR2 locks only to it.
    let (mut sim, outputs) = desktop();
    let mut sink = Sink::new(0x14, 2, edid_with(&[DTD_1080P, DTD_720P], false));
    sink.tps3 = true;
    sink.dpcd.insert(0x002, 2 | 0x80 | 0x40);
    sim.sinks.insert(2, sink);
    let mut kms = device((sim, outputs), Generation::Nine);
    assert_eq!(kms.backend().outputs[1].sink.map(|s| s.tps3), Some(true));
    assert_eq!(kms.apply(kms_screen(&kms, 0, 1, &DTD_1080P)), Ok(()));
    let sim = &kms.backend().registers;
    assert!(sim.writes_to(regs::dp_tp_ctl(2)).iter().any(|v| v & regs::tp::PATTERN_MASK == regs::tp::PATTERN_3));
    assert_eq!(sim.sinks[&2].get(0x100), 0x14);
    // A sink without it: pattern 2, as before.
    let mut kms = device(desktop(), Generation::Nine);
    assert_eq!(kms.apply(kms_screen(&kms, 0, 1, &DTD_1080P)), Ok(()));
    assert!(kms.backend().registers.writes_to(regs::dp_tp_ctl(2)).iter().all(|v| v & regs::tp::PATTERN_MASK != regs::tp::PATTERN_3));
}

// --- k217-kms-2's third review ---------------------------------------------------

#[test]
fn an_hbr3_sink_and_an_edp_rate_table_get_the_rates_they_take() {
    // An HBR3 monitor (MAX_LINK_RATE 0x1E): every rate here is below it,
    // and 1080p goes out at the slowest that carries it. Before, 0x1E was
    // no known code, the sink had no rate, and no mode could be set.
    let (mut sim, outputs) = desktop();
    sim.sinks.insert(2, Sink::new(0x1E, 4, edid_with(&[DTD_1080P, DTD_720P], false)));
    let mut kms = device((sim, outputs), Generation::Nine);
    assert_eq!(kms.apply(kms_screen(&kms, 0, 1, &DTD_1080P)), Ok(()));
    assert_eq!(kms.backend().registers.sinks[&2].get(0x100), 0x06, "four RBR lanes carry it");
    // An eDP 1.4 panel on DDI A: MAX_LINK_RATE 0, its rates in a table -
    // 1.62, 2.16 (not made here), 2.7 and 5.4 Gbps at 0, 1, 2, 3. Two
    // lanes: 1080p needs HBR2, chosen by its index (3), LINK_BW_SET 0.
    let (mut sim, outputs) = laptop();
    sim.sleep();
    let mut panel = Sink::new(0x00, 2, edid_with(&[DTD_1080P], false));
    for (i, rate) in [8100u16, 10800, 13500, 27000].iter().enumerate() {
        let [lo, hi] = rate.to_le_bytes();
        panel.dpcd.insert(0x010 + 2 * i as u32, lo);
        panel.dpcd.insert(0x011 + 2 * i as u32, hi);
    }
    sim.sinks.insert(0, panel);
    let mut kms = woken(sim, &outputs, Generation::Nine);
    assert_eq!(kms.backend().outputs[0].sink.and_then(|s| s.rate_index), Some([Some(0), Some(2), Some(3)]));
    assert_eq!(kms.apply(kms_screen(&kms, 0, 0, &DTD_1080P)), Ok(()));
    let sink = &kms.backend().registers.sinks[&0];
    assert_eq!((sink.get(0x100), sink.get(0x115)), (0, 3));
    // TPS3 is a DPCD 1.2 feature: a 1.1 sink's bit 6 is not read as it.
    let (mut sim, _) = desktop();
    let mut old = Sink::new(0x0A, 4, edid_with(&[DTD_1080P], false));
    old.dpcd.insert(0x000, 0x11);
    old.dpcd.insert(0x002, 4 | 0x80 | 0x40);
    sim.sinks.insert(2, old);
    assert_eq!(aux::sink(&mut sim, 2).map(|s| s.tps3), Some(false));
}

// --- Timeouts, refusals and rarely taken paths (coverage-floors-1) ----------

mod engine_failures {
    use super::*;
    use alloc::boxed::Box;

    /// The simulated engine with one fault: `hook` sees each read first and
    /// may answer it itself (a bit stuck, a status that never comes).
    struct Faulty {
        sim: Sim,
        hook: Box<dyn FnMut(&mut Sim, u32) -> Option<u32>>,
    }

    impl Faulty {
        fn new(sim: Sim) -> Faulty {
            Faulty { sim, hook: Box::new(|_, _| None) }
        }

        fn with(sim: Sim, hook: impl FnMut(&mut Sim, u32) -> Option<u32> + 'static) -> Faulty {
            Faulty { sim, hook: Box::new(hook) }
        }
    }

    impl Registers for Faulty {
        fn read(&mut self, offset: u32) -> u32 {
            match (self.hook)(&mut self.sim, offset) {
                Some(value) => {
                    self.sim.now += 1;
                    value
                }
                None => self.sim.read(offset),
            }
        }
        fn write(&mut self, offset: u32, value: u32) {
            self.sim.write(offset, value);
        }
        fn delay_us(&mut self, us: u32) {
            self.sim.delay_us(us);
        }
        fn now_us(&mut self) -> u64 {
            self.sim.now
        }
    }

    /// A read of `offset` with `bits` always clear.
    fn without(offset: u32, bits: u32) -> impl FnMut(&mut Sim, u32) -> Option<u32> {
        move |sim, o| (o == offset).then(|| sim.read(o) & !bits)
    }

    /// A read of `offset` with `bits` always set.
    fn with_bits(offset: u32, bits: u32) -> impl FnMut(&mut Sim, u32) -> Option<u32> {
        move |sim, o| (o == offset).then(|| sim.read(o) | bits)
    }

    /// A machine's display behind a `Faulty` whose fault starts later.
    fn faulty_device(machine: (Sim, Vec<vbt::Output>), generation: Generation) -> Kms<IntelDisplay<Faulty>> {
        let (mut sim, outputs) = machine;
        let found = probe(&mut sim, generation, panel::Pch::Spt, Some(&outputs));
        let display = IntelDisplay::new(Faulty::new(sim), generation, found, MEMORY);
        let now = display.shown().clone();
        Kms::new(display, now)
    }

    /// The desktop asked for 720p on its HDMI monitor with `hook` in place:
    /// the failure, and the device.
    fn hdmi_720_with(hook: impl FnMut(&mut Sim, u32) -> Option<u32> + 'static) -> (Result<(), NotSet>, Kms<IntelDisplay<Faulty>>) {
        let mut kms = faulty_device(desktop(), Generation::Nine);
        kms.backend_mut().registers.hook = Box::new(hook);
        let state = kms.backend().screen(0, 0, mode_of(&DTD_720P));
        (kms.apply(state), kms)
    }

    /// A display core an S3 sleep turned off.
    fn slept() -> Sim {
        let mut sim = Sim::new();
        sim.sleep();
        sim
    }

    // --- GMBUS ---

    /// A read past the EDID's 8-bit index is refused as such - not a
    /// success with nothing read - and touches nothing; a read of nothing
    /// is a success that starts no cycle. The last byte the index reaches
    /// is read.
    #[test]
    fn a_gmbus_read_past_the_8_bit_index_starts_no_cycle() {
        let mut sim = Sim::new();
        let edid = edid_with(&[DTD_1080P], true);
        sim.ddc.insert(5, edid.clone());
        let mut out = [0xAAu8; 100];
        assert_eq!(gmbus::read_edid(&mut sim, 5, 200, &mut out), Err(gmbus::Error::PastIndex));
        assert!(out.iter().all(|&b| b == 0xAA));
        assert!(sim.writes.is_empty(), "{:?}", sim.writes);
        assert_eq!(gmbus::read_edid(&mut sim, 5, 0, &mut []), Ok(()));
        // Only the pins left unselected.
        assert_eq!(sim.writes, [(regs::GMBUS0, 0)]);
        let mut last = [0u8; 1];
        assert_eq!(gmbus::read_edid(&mut sim, 5, 255, &mut last), Ok(()));
        assert_eq!(last[0], edid[255]);
        assert_eq!(gmbus::read_edid(&mut sim, 5, 255, &mut [0u8; 2]), Err(gmbus::Error::PastIndex));
    }

    /// A controller whose data never comes (no NAK, no HW_RDY) times out,
    /// and the stuck cycle is cleared with SW_CLR_INT before the pins are
    /// let go.
    #[test]
    fn a_gmbus_read_whose_data_never_comes_times_out_and_is_cleared() {
        let mut sim = Sim::new();
        sim.ddc.insert(5, edid_with(&[DTD_1080P], false));
        let mut r = Faulty::with(sim, |_, o| (o == regs::GMBUS2).then_some(0));
        let mut out = [0u8; 8];
        assert_eq!(gmbus::read_edid(&mut r, 5, 0, &mut out), Err(gmbus::Error::Timeout));
        assert!(r.sim.now > 50_000, "waited out the 50 ms");
        let tail: Vec<_> = r.sim.writes.iter().rev().take(3).rev().copied().collect();
        assert_eq!(tail, [(regs::GMBUS1, regs::gmbus::SW_CLR_INT), (regs::GMBUS1, 0), (regs::GMBUS0, 0)]);
    }

    /// The bytes read, but the bus never going idle after the STOP: a
    /// timeout, not a success with the bytes.
    #[test]
    fn a_gmbus_bus_that_stays_active_after_the_stop_times_out() {
        let mut sim = Sim::new();
        let edid = edid_with(&[DTD_1080P], false);
        sim.ddc.insert(5, edid.clone());
        let mut r = Faulty::with(sim, with_bits(regs::GMBUS2, regs::gmbus::ACTIVE));
        let mut out = [0u8; 8];
        assert_eq!(gmbus::read_edid(&mut r, 5, 0, &mut out), Err(gmbus::Error::Timeout));
        // The data words did arrive before the wait.
        assert_eq!(out[..], edid[..8]);
        assert!(r.sim.writes.contains(&(regs::GMBUS1, regs::gmbus::SW_CLR_INT)));
    }

    /// A monitor with no extension block is read as its 128 bytes alone:
    /// one cycle, not two.
    #[test]
    fn an_edid_without_an_extension_is_read_in_one_cycle() {
        let mut sim = Sim::new();
        let edid = edid_with(&[DTD_1080P], false);
        sim.ddc.insert(5, edid.clone());
        let (bytes, n) = gmbus::edid(&mut sim, 5).unwrap();
        assert_eq!(n, 128);
        assert_eq!(bytes[..128], edid[..]);
        let commands = sim.writes_to(regs::GMBUS1).iter().filter(|&&v| v & regs::gmbus::SW_RDY != 0).count();
        assert_eq!(commands, 1);
    }

    /// An extension the monitor says it has but does not answer for keeps
    /// the base block: the monitor is still found.
    #[test]
    fn an_edid_whose_extension_naks_keeps_its_base_block() {
        let mut sim = Sim::new();
        let edid = edid_with(&[DTD_1080P], true);
        sim.ddc.insert(5, edid.clone());
        // A NAK once the command asks for index 128.
        let mut r = Faulty::with(sim, |sim, o| (o == regs::GMBUS2 && sim.get(regs::GMBUS1) >> 8 & 0xFF == 128).then_some(regs::gmbus::NAK));
        let (bytes, n) = gmbus::edid(&mut r, 5).unwrap();
        assert_eq!(n, 128);
        assert_eq!(bytes[..128], edid[..128]);
        assert!(bytes[128..].iter().all(|&b| b == 0));
        assert_eq!(r.sim.get(regs::GMBUS0), 0, "pins let go");
    }

    // --- The display core's start ---

    /// Each of generation 9's start steps that never completes ends the
    /// start with its own reason.
    #[test]
    fn each_display_core_start_step_that_never_completes_says_which() {
        let start = |hook: Box<dyn FnMut(&mut Sim, u32) -> Option<u32>>| {
            let mut r = Faulty { sim: slept(), hook };
            bringup::start_core(&mut r, Generation::Nine)
        };
        let mut late = slept();
        late.pg0_at = u64::MAX;
        assert_eq!(bringup::start_core(&mut late, Generation::Nine), Err(Failed("power gate 0's fuses were not distributed")));
        assert!(late.writes_to(regs::PWR_WELL_CTL2).is_empty(), "well 1 never asked for before the fuses");
        assert_eq!(start(Box::new(without(regs::PWR_WELL_CTL2, regs::well_state(regs::WELL_1)))), Err(Failed("display power well 1 did not come on")));
        assert_eq!(start(Box::new(without(regs::FUSE_STATUS, regs::fuse_pg_done(1)))), Err(Failed("power gate 1's fuses were not distributed")));
        assert_eq!(start(Box::new(without(regs::LCPLL1_CTL, regs::PLL_LOCK))), Err(Failed("the core clock's PLL did not lock")));
        assert_eq!(start(Box::new(without(regs::DBUF_CTL, regs::DBUF_POWER_STATE))), Err(Failed("the display's data buffer did not power up")));
    }

    /// The power controller ready for the change but never taking the new
    /// voltage: the start fails after CDCLK_CTL is written.
    #[test]
    fn a_power_controller_that_never_takes_the_voltage_fails_the_start() {
        // A part fused at 540 MHz: voltage level 2, not the prepare command's 3.
        let mut sim = slept();
        sim.set(regs::DFSM, 1 << 23);
        let mut r = Faulty::with(sim, |sim, o| {
            let stored = sim.get(regs::PCODE_MAILBOX);
            (o == regs::PCODE_MAILBOX && stored & regs::PCODE_READY != 0 && sim.get(regs::PCODE_DATA) == 2).then_some(stored)
        });
        assert_eq!(bringup::start_core(&mut r, Generation::Nine), Err(Failed("the power controller did not take the core clock's voltage")));
        assert!(!r.sim.writes_to(regs::CDCLK_CTL).is_empty());
        assert!(r.sim.writes_to(regs::DBUF_CTL).is_empty(), "the data buffer not asked for");
    }

    /// The core clock is the highest the fuses allow: CDCLK_CTL's select
    /// and decimal fields and the voltage told follow Vol 12's table.
    #[test]
    fn the_core_clock_follows_the_parts_fuses() {
        // DFSM code, kHz, CDCLK_CTL select, voltage level.
        for (fuse, khz, select, voltage) in [(0, 675_000, 3, 3), (1, 540_000, 1, 2), (2, 450_000, 0, 1), (3, 337_500, 2, 0)] {
            let mut sim = slept();
            sim.set(regs::DFSM, fuse << 23);
            assert_eq!(bringup::cdclk_max(&mut sim), khz);
            assert_eq!(bringup::start_core(&mut sim, Generation::Nine), Ok(khz));
            assert_eq!(sim.writes_to(regs::CDCLK_CTL), [select << 26 | (khz / 500 - 2)], "{khz} kHz");
            assert_eq!(regs::cdclk_khz(sim.get(regs::CDCLK_CTL)), khz);
            assert_eq!(sim.writes_to(regs::PCODE_DATA), [regs::PCODE_CDCLK_PREPARE, voltage], "the voltage told at {khz} kHz");
        }
    }

    /// `ensure_core` starts a generation 9 core a sleep turned off, and
    /// says the clock it started it at.
    #[test]
    fn ensure_core_starts_a_slept_generation_9_core() {
        let mut sim = slept();
        assert_eq!(bringup::ensure_core(&mut sim, Generation::Nine), Ok(bringup::Core::Started(675_000)));
        assert!(bringup::core_up(&mut sim, Generation::Nine));
        sim.writes.clear();
        assert_eq!(bringup::ensure_core(&mut sim, Generation::Nine), Ok(bringup::Core::Up));
        assert!(sim.writes.is_empty());
        let mut late = slept();
        late.pg0_at = u64::MAX;
        assert_eq!(bringup::ensure_core(&mut late, Generation::Nine), Err(Failed("power gate 0's fuses were not distributed")));
    }

    // --- The panel's power ---

    /// VDD already forced, or the panel already powered: nothing written
    /// and nothing to let go later.
    #[test]
    fn vdd_is_not_forced_again_when_it_is_already_on() {
        let mut sim = Sim::new();
        sim.set(regs::PP_CONTROL, regs::pp::FORCE_VDD);
        assert!(!panel::vdd_on(&mut sim));
        let mut lit = Sim::new();
        lit.set(regs::PP_CONTROL, regs::pp::TARGET_ON);
        assert!(!panel::vdd_on(&mut lit));
        assert!(sim.writes.is_empty() && lit.writes.is_empty());
    }

    /// Delays the firmware left are kept; a sequencer that stays busy, or
    /// a panel that never comes up, fails the power on with its reason.
    #[test]
    fn a_panel_that_stays_busy_or_dark_fails_to_power_on() {
        let mut sim = Sim::new();
        sim.set(regs::PP_ON_DELAYS, 0x1234);
        assert_eq!(panel::power_on(&mut sim, panel::Pch::Spt), Ok(()));
        assert!(sim.writes_to(regs::PP_ON_DELAYS).is_empty() && sim.writes_to(regs::PP_DIVISOR).is_empty(), "the firmware's delays kept");
        let mut busy = Faulty::with(Sim::new(), |_, o| (o == regs::PP_STATUS).then_some(regs::pp::CYCLE_DELAY_ACTIVE));
        assert_eq!(panel::power_on(&mut busy, panel::Pch::Spt), Err(Failed("the panel's power sequencer stayed busy")));
        assert_eq!(busy.sim.get(regs::PP_CONTROL) & regs::pp::TARGET_ON, 0, "never told to power up");
        let mut dark = Faulty::with(Sim::new(), |_, o| (o == regs::PP_STATUS).then_some(0));
        assert_eq!(panel::power_on(&mut dark, panel::Pch::Spt), Err(Failed("the laptop's panel did not power up")));
    }

    // --- The VBT ---

    /// Children on DDI E are port 4; children on ports this driver does
    /// not drive (LVDS, CRT, MIPI ...) are skipped, and a table of only
    /// those has no outputs.
    #[test]
    fn vbt_children_on_other_ports_are_skipped() {
        const LVDS: u8 = 5;
        let table = vbt::build(&[vbt::child(0x60D2, LVDS, 5, 0), vbt::child(0x60D2, vbt::dvo::HDMI_B, 5, 8), vbt::child(0x68C6, vbt::dvo::DP_E, 0, 0)]);
        let outputs = vbt::outputs(&table).unwrap();
        assert_eq!(outputs.iter().map(|o| (o.port, o.dp, o.hdmi)).collect::<Vec<_>>(), [(1, false, true), (4, true, false)]);
        assert_eq!(vbt::outputs(&vbt::build(&[vbt::child(0x60D2, LVDS, 5, 0)])), Err(vbt::Error::NoOutputs));
    }

    /// An OpRegion with its signature but no VBT mailbox, one too short
    /// for its header, or one without its signature, has no VBT.
    #[test]
    fn an_opregion_without_its_vbt_mailbox_has_no_vbt() {
        let mut opregion = vec![0u8; 0x2000];
        opregion[..16].copy_from_slice(crate::igd_opregion::SIGNATURE);
        opregion[0x58..0x5C].copy_from_slice(&(!vbt::MBOX_VBT).to_le_bytes());
        assert_eq!(vbt::in_opregion(&opregion), None);
        assert_eq!(vbt::in_opregion(&opregion[..0x40]), None);
        let mut unsigned = opregion.clone();
        unsigned[0] ^= 0xFF;
        unsigned[0x58..0x5C].copy_from_slice(&vbt::MBOX_VBT.to_le_bytes());
        assert_eq!(vbt::in_opregion(&unsigned), None, "no OpRegion signature");
        opregion[0x58..0x5C].copy_from_slice(&vbt::MBOX_VBT.to_le_bytes());
        assert_eq!(vbt::in_opregion(&opregion).map(<[u8]>::len), Some(0x1800));
    }

    // --- Tables ---

    /// Transcoders and pipes map one to one but for the eDP transcoder,
    /// which has no pipe of its own.
    #[test]
    fn every_transcoder_but_edps_has_its_own_pipe() {
        assert_eq!(Transcoder::ALL.map(Transcoder::pipe), [Some(0), Some(1), Some(2), None]);
        for pipe in 0..PIPES {
            assert_eq!(Transcoder::for_pipe(pipe).pipe(), Some(pipe));
        }
    }

    /// The generation's number (what `igfx` prints), its stolen memory's
    /// BDSM register, and whole mode sets on every generation.
    #[test]
    fn each_generation_says_its_number_and_where_stolen_memory_is() {
        assert_eq!([Generation::Nine, Generation::Eleven, Generation::Twelve].map(Generation::number), [9, 11, 12]);
        assert_eq!(bdsm_offset(Generation::Nine), (0x5C, false));
        assert_eq!(bdsm_offset(Generation::Eleven), (0xC0, true));
        assert_eq!(bdsm_offset(Generation::Twelve), (0xC0, true));
        assert!([Generation::Nine, Generation::Eleven, Generation::Twelve].iter().all(|g| g.modeset()));
    }

    /// The default DDC pins of each PCH: Sunrise Point's B 5, C 4, D 6;
    /// Cannon Point's B 1, C 2, D 4; Tiger Lake's Type-C ports from 9.
    #[test]
    fn each_pchs_default_ddc_pins_are_its_own() {
        use panel::Pch::{Cnp, Spt};
        assert_eq!([1, 2, 3].map(|p| Generation::Nine.ddc_pin(Spt, p)), [5, 4, 6]);
        assert_eq!([1, 2, 3].map(|p| Generation::Nine.ddc_pin(Cnp, p)), [1, 2, 4]);
        assert_eq!(Generation::Nine.ddc_pin(Spt, 0), 0, "DDI A has no DDC");
        assert_eq!((0..9).map(|p| Generation::Twelve.ddc_pin(Spt, p)).collect::<Vec<_>>(), [1, 2, 3, 9, 10, 11, 12, 13, 14]);
        assert_eq!((0..6).map(|p| Generation::Eleven.ddc_pin(Spt, p)).collect::<Vec<_>>(), [1, 2, 9, 10, 11, 12]);
    }

    // --- Probing ---

    /// An HDMI port the VBT lists, with no monitor answering on its pins,
    /// is not an output.
    #[test]
    fn an_hdmi_port_with_no_monitor_answering_is_not_an_output() {
        let (mut sim, outputs) = desktop();
        sim.ddc.clear();
        let found = probe(&mut sim, Generation::Nine, panel::Pch::Spt, Some(&outputs));
        assert_eq!(found.iter().map(|o| (o.port, o.kind)).collect::<Vec<_>>(), [(2, ConnectorKind::DisplayPort)]);
        assert!(sim.writes.contains(&(regs::GMBUS1, regs::gmbus::SW_CLR_INT)), "the NAK cleared");
    }

    /// A combo port's AUX power well already requested is not requested
    /// again; one not requested is.
    #[test]
    fn a_combo_ports_aux_well_already_requested_is_left_alone() {
        let (mut sim, outputs) = tiger_lake_desktop();
        sim.set(regs::combo::PWR_WELL_CTL_AUX2, regs::well_request(2));
        let found = probe(&mut sim, Generation::Twelve, panel::Pch::Spt, Some(&outputs));
        assert!(found.iter().any(|o| o.port == 2 && o.kind == ConnectorKind::DisplayPort));
        assert!(sim.writes_to(regs::combo::PWR_WELL_CTL_AUX2).is_empty());
        let (mut sim, outputs) = tiger_lake_desktop();
        probe(&mut sim, Generation::Twelve, panel::Pch::Spt, Some(&outputs));
        assert_eq!(sim.writes_to(regs::combo::PWR_WELL_CTL_AUX2), [regs::well_request(2)]);
    }

    // --- The panel's idle VDD ---

    /// A forced VDD something else already let go is not written again
    /// when its time comes; the deadline is gone either way.
    #[test]
    fn a_forced_vdd_already_let_go_is_not_written_again() {
        let (mut sim, outputs) = laptop();
        sim.sleep();
        let mut kms = woken(sim, &outputs, Generation::Nine);
        let deadline = kms.backend().vdd_deadline().unwrap();
        let sim = &mut kms.backend_mut().registers;
        let control = sim.get(regs::PP_CONTROL);
        sim.set(regs::PP_CONTROL, control & !regs::pp::FORCE_VDD);
        let now = sim.now;
        sim.delay_us((deadline - now) as u32);
        sim.writes.clear();
        assert!(!kms.backend_mut().release_idle_vdd());
        assert_eq!(kms.backend().vdd_deadline(), None);
        assert!(kms.backend().registers.writes_to(regs::PP_CONTROL).is_empty());
    }

    // --- Refusals ---

    /// A 15 MHz timing: under TMDS's 25 MHz, no PLL divider makes it.
    const DTD_15MHZ: [u8; 18] = [0xDC, 0x05, 0x00, 0x72, 0x51, 0xD0, 0x1E, 0x20, 0x6E, 0x28, 0x55, 0x00, 0x56, 0x50, 0x21, 0x00, 0x00, 0x1E];

    /// A firmware timing no EDID lists (its mode has no clock), or a
    /// timing the monitor offers but no PLL can make, is refused before
    /// anything is written - on generation 9 and on Tiger Lake.
    #[test]
    fn modes_without_a_clock_the_hardware_makes_are_refused() {
        // The firmware lit 1080p; the monitor lists only 720p and 15 MHz.
        let (mut sim, outputs) = desktop();
        sim.ddc.insert(5, edid_with(&[DTD_720P, DTD_15MHZ], true));
        let mut kms = device((sim, outputs), Generation::Nine);
        let read = kms.backend().shown().crtcs[0].mode.unwrap();
        assert!(!read.timed());
        // Off its pipe: a whole mode set, which needs the clock.
        let state = kms.backend().screen(1, 0, read);
        assert_eq!(refused(&mut kms, state), "no pixel clock is known for this mode");
        let state = kms.backend().screen(0, 0, mode_of(&DTD_15MHZ));
        assert_eq!(refused(&mut kms, state), "no clock the PLL can make");
        let (mut sim, outputs) = tiger_lake_desktop();
        sim.ddc.insert(5, edid_with(&[DTD_720P, DTD_15MHZ], true));
        let mut kms = device((sim, outputs), Generation::Twelve);
        let state = kms.backend().screen(0, 0, mode_of(&DTD_15MHZ));
        assert_eq!(refused(&mut kms, state), "no clock the PLL can make");
    }

    /// A dark laptop panel on generation 11 is not lit: its power and
    /// link are not driven there.
    #[test]
    fn a_dark_panel_on_generation_11_is_not_lit() {
        let (mut sim, outputs) = laptop();
        sim.generation = Generation::Eleven;
        sim.set(regs::trans_conf(Transcoder::Edp), 0);
        let mut kms = device((sim, outputs), Generation::Eleven);
        assert_eq!(kms.backend().outputs[0].kind, ConnectorKind::Edp);
        assert!(!kms.backend().shown().crtcs[0].active());
        let state = kms_screen(&kms, 0, 0, &DTD_1080P);
        assert_eq!(refused(&mut kms, state), "the laptop's panel keeps the firmware's mode: its power and link are not driven in this step");
    }

    /// A flip to a buffer past the memory the firmware set aside fails in
    /// the backend, with nothing mapped or armed.
    #[test]
    fn a_flip_past_the_stolen_memory_is_refused() {
        let mut kms = device(laptop(), Generation::Nine);
        let first = kms.backend().screen(0, 0, mode_of(&DTD_1080P));
        assert_eq!(kms.apply(first.clone()), Ok(()));
        // 64 MiB stolen, 8 kept: a 1080p buffer at 52 MiB ends past 56.
        let far = Framebuffer { address: 52 << 20, ..first.crtcs[0].framebuffer.unwrap() };
        kms.backend_mut().registers.writes.clear();
        assert_eq!(kms.flip(0, far), Err(crate::kms::FlipRefused::Failed(Failed("more than the graphics memory the firmware set aside"))));
        assert!(kms.backend().registers.writes.is_empty());
        assert!(!kms.flip_pending(0));
    }

    // --- Commits ---

    /// A plane change on a pipe whose frame counter never moves still
    /// completes once the vertical blank wait gives up.
    #[test]
    fn a_plane_change_completes_when_the_vertical_blank_never_comes() {
        let mut kms = faulty_device(laptop(), Generation::Nine);
        kms.backend_mut().registers.hook = Box::new(|_, o| (o == regs::pipe_frmcnt(0)).then_some(7));
        let before = kms.backend().registers.sim.now;
        let state = kms.backend().screen(0, 0, mode_of(&DTD_1080P));
        assert_eq!(kms.apply(state.clone()), Ok(()));
        assert!(kms.backend().registers.sim.now - before > PIPE_WAIT_US, "the wait ran its course");
        assert_eq!(kms.current(), &state);
    }

    /// A step of generation 9's enable that never completes fails the mode
    /// set with its reason, and the old screen is set again (on pipe A,
    /// PLL 1 and transcoder A, which the faults leave alone).
    #[test]
    fn each_enable_step_that_never_completes_says_which() {
        let fails = |hook: Box<dyn FnMut(&mut Sim, u32) -> Option<u32>>, connector: usize| {
            let mut kms = faulty_device(desktop(), Generation::Nine);
            kms.backend_mut().registers.hook = hook;
            let before = kms.current().clone();
            let mode = if connector == 0 { mode_of(&DTD_720P) } else { mode_of(&DTD_1080P) };
            let state = kms.backend().screen(1, connector, mode);
            let result = kms.apply(state);
            (result, kms.current() == &before)
        };
        let failed = |why| (Err(NotSet::Failed { why: Failed(why), restored: true }), true);
        // Well 2 is on already for the firmware's screen: DDI C's I/O well.
        assert_eq!(fails(Box::new(without(regs::PWR_WELL_CTL2, regs::well_state(regs::well_ddi_io(2)))), 1), failed("a display power well did not come on"));
        // The PLL (1, freed by the old screen) never locking at the new
        // screen's 74.25 MHz, but at the old one's 148.5 again.
        // (The same DCO makes both: the dividers tell them apart.)
        let new_clock = pll::Wrpll::for_hdmi(74_250).unwrap().cfgcr2();
        assert_ne!(new_clock, pll::Wrpll::for_hdmi(148_500).unwrap().cfgcr2());
        let at_new_clock = move |sim: &mut Sim, o: u32| (o == regs::DPLL_STATUS && sim.get(regs::dpll::cfgcr2(1)) == new_clock).then(|| sim.read(o) & !regs::dpll::locked(1));
        assert_eq!(fails(Box::new(at_new_clock), 0), failed("the display PLL did not lock"));
        assert_eq!(fails(Box::new(without(regs::dp_tp_status(2), regs::TP_STATUS_IDLE_DONE)), 1), failed("the DisplayPort idle patterns were not sent"));
        // The fuses block the old screen's enable too: not restored, and said so.
        assert_eq!(fails(Box::new(without(regs::FUSE_STATUS, regs::fuse_pg_done(2))), 0).0, Err(NotSet::Failed { why: Failed("power gate 2's fuses were not distributed"), restored: false }));
        assert_eq!(fails(Box::new(without(regs::trans_conf(Transcoder::B), regs::TRANS_CONF_STATE)), 0), failed("the pipe did not start"));
    }

    /// The firmware's transcoder that never stops fails the change before
    /// its port or clock is touched.
    #[test]
    fn a_transcoder_that_never_stops_fails_the_change() {
        let (result, kms) = hdmi_720_with(with_bits(regs::trans_conf(Transcoder::A), regs::TRANS_CONF_STATE));
        match result {
            Err(NotSet::Failed { why, .. }) => assert_eq!(why, Failed("the pipe did not stop")),
            other => panic!("not failed: {other:?}"),
        }
        let sim = &kms.backend().registers.sim;
        assert!(sim.writes_to(regs::ddi_buf_ctl(1)).iter().all(|&v| v & regs::buf::ENABLE != 0), "DDI B never turned off");
    }

    /// The firmware's port whose buffer never goes idle fails the change
    /// while the old output is being turned off.
    #[test]
    fn a_port_buffer_that_never_goes_idle_fails_the_change() {
        let (result, kms) = hdmi_720_with(without(regs::ddi_buf_ctl(1), regs::buf::IDLE));
        match result {
            Err(NotSet::Failed { why, .. }) => assert_eq!(why, Failed("the port's buffer did not go idle")),
            other => panic!("not failed: {other:?}"),
        }
        // The PLL left alone: the port was not let go.
        assert!(kms.backend().registers.sim.writes_to(regs::dpll::enable(1)).iter().all(|&v| v & regs::dpll::ENABLE != 0));
    }

    /// A PLL another port still uses is not turned off when the firmware's
    /// output on it goes.
    #[test]
    fn a_pll_another_port_still_uses_is_kept_running() {
        let (mut sim, outputs) = desktop();
        // DDI C on PLL 1 too, its clock on.
        let ctrl2 = sim.get(regs::DPLL_CTRL2) & !regs::dpll::clock_off(2);
        sim.set(regs::DPLL_CTRL2, ctrl2 | regs::dpll::select(2, 1) | regs::dpll::select_override(2));
        let mut kms = device((sim, outputs), Generation::Nine);
        kms.backend_mut().registers.writes.clear();
        // The new screen on pipe B: PLL 2, so PLL 1 is not touched at all.
        let state = kms.backend().screen(1, 0, mode_of(&DTD_720P));
        assert_eq!(kms.apply(state), Ok(()));
        let sim = &kms.backend().registers;
        assert!(sim.writes_to(regs::dpll::enable(1)).is_empty(), "PLL 1 kept for DDI C");
        assert_eq!(sim.get(regs::DPLL_CTRL2) & regs::dpll::select_mask(1), regs::dpll::select(1, 2), "DDI B moved to PLL 2");
        assert!(sim.pll_enabled(1) && sim.pll_enabled(2));
    }

    /// A desktop's DisplayPort socket on DDI A, lit by the firmware through
    /// the eDP transcoder: changing its mode turns off the eDP transcoder
    /// (it has no clock select) and its training, and leaves the core
    /// clock's PLL it ran from alone.
    #[test]
    fn a_displayport_socket_on_ddi_a_is_turned_off_through_the_edp_transcoder() {
        let mut sim = Sim::new();
        sim.panel_on_a = false;
        sim.sinks.insert(0, Sink::new(0x0A, 4, edid_with(&[DTD_1080P, DTD_720P], false)));
        let t = Transcoder::Edp;
        sim.set(regs::trans_conf(t), regs::TRANS_CONF_ENABLE);
        sim.set(regs::trans_ddi_func_ctl(t), regs::ddi_func::ENABLE | regs::ddi_func::MODE_DP_SST | regs::ddi_func::lanes(4) | regs::ddi_func::HSYNC_HIGH | regs::ddi_func::VSYNC_HIGH);
        firmware_timing(&mut sim, t, &mode_of(&DTD_1080P));
        sim.set(regs::ddi_buf_ctl(0), regs::buf::ENABLE | regs::buf::A_4_LANES | regs::buf::width(4));
        sim.set(regs::dp_tp_ctl(0), regs::tp::ENABLE | regs::tp::NORMAL);
        // DDI A on its hardware default (DPLL0, the core clock's): no
        // software select override.
        sim.set(regs::DPLL_CTRL2, regs::dpll::clock_off(1) | regs::dpll::clock_off(2) | regs::dpll::clock_off(3) | regs::dpll::clock_off(4));
        firmware_plane(&mut sim, 0, 1920, 1080, 0);
        let outputs = vbt::outputs(&vbt::build(&[vbt::child(0x68C6, vbt::dvo::DP_A, 0, 0)])).unwrap();
        let mut kms = device((sim, outputs), Generation::Nine);
        assert_eq!(kms.backend().outputs[0].kind, ConnectorKind::DisplayPort);
        assert_eq!(kms.current().crtcs[0].connector, Some(0));
        kms.backend_mut().registers.writes.clear();
        let state = kms.backend().screen(0, 0, mode_of(&DTD_720P));
        assert_eq!(kms.apply(state), Ok(()));
        let sim = &kms.backend().registers;
        let disable = [(regs::trans_conf(t), 0), (regs::trans_ddi_func_ctl(t), 0), (regs::dp_tp_ctl(0), 0)];
        assert_eq!(in_order(&sim.register_writes(), &disable), Ok(()));
        assert_eq!(regs::trans_clk_sel(t), None, "the eDP transcoder has no clock select");
        for other in [Transcoder::A, Transcoder::B, Transcoder::C] {
            assert!(sim.writes_to(regs::trans_clk_sel(other).unwrap()).is_empty(), "{other:?}'s clock select written");
        }
        assert!(sim.writes_to(regs::LCPLL1_CTL).is_empty(), "the core clock's PLL left running");
        // The new mode goes back on through the eDP transcoder too (as
        // Linux's i915 does: DDI A has no other), fed by pipe A, sending
        // DisplayPort to DDI A; transcoder A is never turned on.
        let func = sim.get(regs::trans_ddi_func_ctl(t));
        assert_eq!(func & (regs::ddi_func::ENABLE | regs::ddi_func::MODE_MASK | regs::ddi_func::EDP_INPUT_MASK), regs::ddi_func::ENABLE | regs::ddi_func::MODE_DP_SST);
        assert_eq!(Generation::Nine.func_port(func), Some(0));
        assert_ne!(sim.get(regs::trans_conf(t)) & regs::TRANS_CONF_ENABLE, 0);
        assert!(sim.writes_to(regs::trans_conf(Transcoder::A)).iter().all(|&v| v & regs::TRANS_CONF_ENABLE == 0), "transcoder A turned on");
        assert!(sim.writes_to(regs::trans_ddi_func_ctl(Transcoder::A)).is_empty());
        let read = kms.backend_mut().read_state();
        assert_eq!((read.crtcs[0].connector, read.crtcs[0].mode.map(|m| m.width)), (Some(0), Some(1280)));
    }

    /// A laptop's panel lit on pipe B or C after a sleep: the eDP
    /// transcoder fed by that pipe, and read back on it.
    #[test]
    fn a_panel_lit_on_pipe_b_or_c_feeds_the_edp_transcoder_from_it() {
        for (pipe, input) in [(1, 5 << 12), (2, 6 << 12)] {
            let (mut sim, outputs) = laptop();
            sim.sleep();
            let mut kms = woken(sim, &outputs, Generation::Nine);
            let state = kms_screen(&kms, pipe, 0, &DTD_1080P);
            assert_eq!(kms.apply(state), Ok(()), "pipe {pipe}");
            let func = kms.backend().registers.get(regs::trans_ddi_func_ctl(Transcoder::Edp));
            assert_eq!(func & regs::ddi_func::EDP_INPUT_MASK, input);
            let read = kms.backend_mut().read_state();
            assert_eq!(read.crtcs[pipe].connector, Some(0));
            assert!(!read.crtcs[0].active());
            assert!(kms.backend().registers.backlight_lit());
        }
    }

    /// A PLL that never locks is turned off again even though the port's
    /// clock never got as far as choosing it. DDI D keeps PLL 1, so DDI
    /// C's new screen takes PLL 2, which locks only once enabled a second
    /// time: between the two (the failed try, the old screen set again on
    /// it) it is let go.
    #[test]
    fn a_pll_that_never_locks_is_let_go_though_no_port_chose_it() {
        let (mut sim, outputs) = desktop();
        let ctrl2 = sim.get(regs::DPLL_CTRL2) & !regs::dpll::clock_off(3);
        sim.set(regs::DPLL_CTRL2, ctrl2 | regs::dpll::select(3, 1) | regs::dpll::select_override(3));
        let mut kms = faulty_device((sim, outputs), Generation::Nine);
        let tries = |sim: &Sim| sim.writes_to(regs::dpll::enable(2)).iter().filter(|&&v| v & regs::dpll::ENABLE != 0).count();
        kms.backend_mut().registers.hook = Box::new(move |sim, o| (o == regs::DPLL_STATUS && tries(sim) < 2).then(|| sim.read(o) & !regs::dpll::locked(2)));
        let before = kms.current().clone();
        let state = kms.backend().screen(1, 1, mode_of(&DTD_1080P));
        assert_eq!(kms.apply(state), Err(NotSet::Failed { why: Failed("the display PLL did not lock"), restored: true }));
        assert_eq!(kms.current(), &before);
        let sim = &kms.backend().registers.sim;
        let on: Vec<bool> = sim.writes_to(regs::dpll::enable(2)).iter().map(|&v| v & regs::dpll::ENABLE != 0).collect();
        assert_eq!(on, [true, false, true], "PLL 2: tried, let go, then the old screen's");
        assert!(sim.pll_enabled(1), "DDI D's PLL turned off");
    }

    /// The PLL the failed enable chose is the one let go, not one the
    /// port's clock was left on before (intel-followup-1): DDI C's clock
    /// left on PLL 3 with no transcoder, its new screen takes PLL 1 (freed
    /// by the old screen), which does not lock the first time. PLL 1 is
    /// turned off between the try and the old screen; PLL 3 never written.
    #[test]
    fn a_failed_enable_lets_go_the_pll_it_chose_not_the_ports_old_one() {
        let (mut sim, outputs) = desktop();
        let ctrl2 = sim.get(regs::DPLL_CTRL2) & !regs::dpll::clock_off(2);
        sim.set(regs::DPLL_CTRL2, ctrl2 | regs::dpll::select(2, 3) | regs::dpll::select_override(2));
        sim.set(regs::dpll::enable(3), regs::dpll::ENABLE);
        let mut kms = faulty_device((sim, outputs), Generation::Nine);
        let tries = |sim: &Sim| sim.writes_to(regs::dpll::enable(1)).iter().filter(|&&v| v & regs::dpll::ENABLE != 0).count();
        kms.backend_mut().registers.hook = Box::new(move |sim, o| (o == regs::DPLL_STATUS && tries(sim) < 2).then(|| sim.read(o) & !regs::dpll::locked(1)));
        let before = kms.current().clone();
        let state = kms.backend().screen(1, 1, mode_of(&DTD_1080P));
        assert_eq!(kms.apply(state), Err(NotSet::Failed { why: Failed("the display PLL did not lock"), restored: true }));
        assert_eq!(kms.current(), &before);
        let sim = &kms.backend().registers.sim;
        let on: Vec<bool> = sim.writes_to(regs::dpll::enable(1)).iter().map(|&v| v & regs::dpll::ENABLE != 0).collect();
        // The old screen's disable, the try, let go, the old screen again.
        assert_eq!(on, [false, true, false, true], "PLL 1");
        assert!(sim.writes_to(regs::dpll::enable(3)).is_empty(), "PLL 3, not chosen, written");
        assert!(sim.pll_enabled(3));
    }

    /// The same on a combo PHY: Tiger Lake's DDI C clock left on combo
    /// PLL 1, its DisplayPort screen takes PLL 0 (freed by the old HDMI
    /// screen), which does not lock the first time: PLL 0 let go, PLL 1
    /// never written.
    #[test]
    fn a_failed_combo_enable_lets_go_the_pll_it_chose_not_the_ports_old_one() {
        let (mut sim, outputs) = tiger_lake_desktop();
        sim.set(regs::combo::DPCLKA_CFGCR0, regs::combo::clock_off(0) | regs::combo::clock_select(1, 0) | regs::combo::clock_select(2, 1));
        sim.set(regs::combo::dpll_enable(1), regs::PLL_ENABLE | regs::combo::POWER_ENABLE);
        let mut kms = faulty_device((sim, outputs), Generation::Twelve);
        let tries = |sim: &Sim| sim.writes_to(regs::combo::dpll_enable(0)).iter().filter(|&&v| v & regs::PLL_ENABLE != 0).count();
        let lock = regs::combo::dpll_enable(0);
        kms.backend_mut().registers.hook = Box::new(move |sim, o| (o == lock && tries(sim) < 2).then(|| sim.read(o) & !regs::PLL_LOCK));
        let before = kms.current().clone();
        let state = kms.backend().screen(0, 1, mode_of(&DTD_1080P));
        assert_eq!(kms.apply(state), Err(NotSet::Failed { why: Failed("the display PLL did not lock"), restored: true }));
        assert_eq!(kms.current(), &before);
        let sim = &kms.backend().registers.sim;
        let on: Vec<bool> = sim.writes_to(regs::combo::dpll_enable(0)).iter().map(|&v| v & regs::PLL_ENABLE != 0).collect();
        assert_eq!(on.iter().filter(|&&on| on).count(), 2, "PLL 0 tried, then the old screen's: {on:?}");
        let tried = on.iter().position(|&on| on).unwrap();
        assert!(on[tried + 1..].iter().take_while(|&&on| !on).count() > 0, "PLL 0 not let go after its try: {on:?}");
        assert!(sim.writes_to(regs::combo::dpll_enable(1)).is_empty(), "PLL 1, not chosen, written");
        // DDI C's clock gated by the release.
        assert_ne!(sim.get(regs::combo::DPCLKA_CFGCR0) & regs::combo::clock_off(2), 0);
    }
}

// --- Failures, refusals and the remaining tables (coverage-floors-1) ------

mod port_failures {
    use super::*;

    /// `Sim` with some register bits held: what a part that never answers
    /// (a well that stays off, a PLL that never locks) reads as.
    struct Stuck {
        sim: Sim,
        /// (offset, mask, value): `offset` reads with `mask`'s bits as `value`.
        holds: Vec<(u32, u32, u32)>,
    }

    impl Registers for Stuck {
        fn read(&mut self, offset: u32) -> u32 {
            let mut v = self.sim.read(offset);
            for &(o, mask, value) in &self.holds {
                if o == offset {
                    v = v & !mask | value;
                }
            }
            v
        }
        fn write(&mut self, offset: u32, value: u32) {
            self.sim.write(offset, value);
        }
        fn delay_us(&mut self, us: u32) {
            self.sim.delay_us(us);
        }
        fn now_us(&mut self) -> u64 {
            self.sim.now_us()
        }
    }

    fn stuck_device(machine: (Sim, Vec<vbt::Output>), generation: Generation) -> Kms<IntelDisplay<Stuck>> {
        let (sim, outputs) = machine;
        let mut r = Stuck { sim, holds: vec![] };
        let found = probe(&mut r, generation, panel::Pch::Spt, Some(&outputs));
        let display = IntelDisplay::new(r, generation, found, MEMORY);
        let now = display.shown().clone();
        Kms::new(display, now)
    }

    /// Tiger Lake's desktop with `hold` from now on, and the writes cleared.
    fn tiger_lake_holding(holds: &[(u32, u32, u32)]) -> Kms<IntelDisplay<Stuck>> {
        let mut kms = stuck_device(tiger_lake_desktop(), Generation::Twelve);
        kms.backend_mut().registers.holds.extend_from_slice(holds);
        kms.backend_mut().registers.sim.writes.clear();
        kms
    }

    fn failure(kms: &mut Kms<IntelDisplay<Stuck>>, state: State) -> (&'static str, bool) {
        match kms.apply(state) {
            Err(NotSet::Failed { why, restored }) => (why.0, restored),
            other => panic!("not failed: {other:?}"),
        }
    }

    /// DisplayPort 1080p from DDI C on pipe `pipe`.
    fn dp_on(kms: &Kms<IntelDisplay<Stuck>>, pipe: usize) -> State {
        kms.backend().screen(pipe, 1, mode_of(&DTD_1080P))
    }

    #[test]
    fn a_power_well_pipe_b_needs_that_never_comes_on_fails_and_the_old_screen_returns() {
        let mut kms = tiger_lake_holding(&[(regs::PWR_WELL_CTL2, regs::well_state(regs::WELL_2_ICL), 0)]);
        let before = kms.current().clone();
        let state = dp_on(&kms, 1);
        assert_eq!(failure(&mut kms, state), ("a display power well did not come on", true));
        // Pipe A (Tiger Lake's well 1) needs none: the HDMI screen is back.
        assert_eq!(kms.current(), &before);
        // Nothing of the port's was turned on before the well failed.
        assert!(kms.backend().registers.sim.writes_to(regs::combo::PWR_WELL_CTL_DDI2).iter().all(|v| v & regs::well_request(2) == 0));
    }

    #[test]
    fn a_ports_io_or_aux_power_that_never_comes_on_fails_the_mode_set() {
        // The I/O well of DDI C stays off.
        let mut kms = tiger_lake_holding(&[(regs::combo::PWR_WELL_CTL_DDI2, regs::well_state(2), 0)]);
        let before = kms.current().clone();
        let state = dp_on(&kms, 0);
        assert_eq!(failure(&mut kms, state), ("the port's power did not come on", true));
        assert_eq!(kms.current(), &before);
        // Its I/O comes on but its AUX well stays off: DisplayPort needs both.
        let mut kms = tiger_lake_holding(&[(regs::combo::PWR_WELL_CTL_AUX2, regs::well_state(2), 0)]);
        let state = dp_on(&kms, 0);
        assert_eq!(failure(&mut kms, state), ("the port's power did not come on", true));
        let sim = &kms.backend().registers.sim;
        assert!(sim.writes_to(regs::combo::PWR_WELL_CTL_DDI2).iter().any(|v| v & regs::well_request(2) != 0));
        assert!(sim.writes_to(regs::combo::PWR_WELL_CTL_AUX2).iter().any(|v| v & regs::well_request(2) != 0));
        // DisplayPort's PLL settings never written: only the old HDMI
        // screen's, when it was set again.
        let dp = pll::Combo::for_dp(pll::RBR, 24_000).unwrap().cfgcr1();
        assert!(!sim.writes_to(regs::combo::cfgcr1(true, 0)).contains(&dp));
    }

    #[test]
    fn a_combo_pll_whose_power_never_comes_on_fails_and_is_let_go() {
        let mut kms = tiger_lake_holding(&[(regs::combo::dpll_enable(0), regs::combo::POWER_STATE, 0)]);
        let state = dp_on(&kms, 0);
        // The old HDMI screen needs the same PLL: it cannot come back.
        assert_eq!(failure(&mut kms, state), ("the display PLL's power did not come on", false));
        let sim = &kms.backend().registers.sim;
        // Its power asked for, then let go again; never set or enabled.
        let enables = sim.writes_to(regs::combo::dpll_enable(0));
        assert!(enables.contains(&regs::combo::POWER_ENABLE), "{enables:x?}");
        assert_eq!(enables.last(), Some(&0));
        assert!(enables.iter().all(|v| v & regs::PLL_ENABLE == 0), "{enables:x?}");
        assert!(sim.writes_to(regs::combo::cfgcr0(true, 0)).is_empty());
    }

    #[test]
    fn a_combo_pll_that_never_locks_is_turned_off_though_no_port_uses_it_yet() {
        let mut kms = tiger_lake_holding(&[(regs::combo::dpll_enable(0), regs::PLL_LOCK, 0)]);
        let state = dp_on(&kms, 0);
        assert_eq!(failure(&mut kms, state), ("the display PLL did not lock", false));
        let sim = &kms.backend().registers.sim;
        // Set and enabled ...
        let settings = pll::Combo::for_dp(pll::RBR, 24_000).unwrap();
        assert_eq!(sim.writes_to(regs::combo::cfgcr1(true, 0)).first(), Some(&settings.cfgcr1()));
        let enables = sim.writes_to(regs::combo::dpll_enable(0));
        assert!(enables.contains(&(regs::combo::POWER_ENABLE | regs::PLL_ENABLE)), "{enables:x?}");
        // ... but DDI C's clock never chosen from it: the release finds it
        // by its enable bits, and turns it and its power off.
        assert!(sim.writes_to(regs::combo::DPCLKA_CFGCR0).iter().all(|v| v & regs::combo::clock_off(2) != 0));
        assert_eq!(&enables[enables.len() - 2..], &[regs::combo::POWER_ENABLE, 0]);
        assert_eq!(sim.get(regs::combo::dpll_enable(0)) & (regs::PLL_ENABLE | regs::combo::POWER_ENABLE), 0);
    }

    #[test]
    fn displayport_idle_patterns_never_reported_sent_fail_the_mode_set() {
        let mut kms = tiger_lake_holding(&[(regs::combo::tgl_dp_tp_status(0), regs::TP_STATUS_IDLE_DONE, 0)]);
        let before = kms.current().clone();
        let state = dp_on(&kms, 0);
        assert_eq!(failure(&mut kms, state), ("the DisplayPort idle patterns were not sent", true));
        assert_eq!(kms.current(), &before);
        let sim = &kms.backend().registers.sim;
        // The link had trained; no M/N written after the failed wait, and
        // DDI C's buffer let go.
        assert!(sim.writes_to(regs::trans_data_n1(Transcoder::A)).is_empty());
        assert_eq!(sim.get(regs::ddi_buf_ctl(2)) & regs::buf::ENABLE, 0);
    }

    #[test]
    fn a_transcoder_that_never_starts_fails_the_mode_set() {
        let a = regs::trans_conf(Transcoder::A);
        let mut kms = tiger_lake_holding(&[(a, regs::TRANS_CONF_STATE, 0)]);
        let state = kms.backend().screen(0, 0, mode_of(&DTD_720P));
        assert_eq!(failure(&mut kms, state), ("the pipe did not start", false));
        let sim = &kms.backend().registers.sim;
        // Asked to start, then (the release) to stop; HDMI's buffer not on.
        let confs = sim.writes_to(a);
        assert!(confs.contains(&regs::TRANS_CONF_ENABLE));
        assert_eq!(confs.last(), Some(&0));
        assert_eq!(sim.get(regs::ddi_buf_ctl(1)) & regs::buf::ENABLE, 0);
    }

    #[test]
    fn a_transcoder_that_never_stops_fails_before_its_port_is_let_go() {
        let a = regs::trans_conf(Transcoder::A);
        let mut kms = tiger_lake_holding(&[(a, regs::TRANS_CONF_STATE, regs::TRANS_CONF_STATE)]);
        let state = kms.backend().screen(0, 0, mode_of(&DTD_720P));
        let (why, _) = failure(&mut kms, state);
        assert_eq!(why, "the pipe did not stop");
        // The disable stopped at the transcoder: its scalers, its port and
        // DDI B's PLL untouched.
        let sim = &kms.backend().registers.sim;
        assert!(sim.writes_to(regs::ps_ctrl(0, 0)).is_empty());
        assert!(sim.writes_to(regs::combo::dpll_enable(0)).iter().all(|v| v & regs::combo::POWER_ENABLE != 0));
    }

    #[test]
    fn a_port_buffer_that_never_goes_idle_fails_before_its_clock_is_gated() {
        let mut kms = tiger_lake_holding(&[(regs::ddi_buf_ctl(1), regs::buf::IDLE, 0)]);
        let state = kms.backend().screen(0, 0, mode_of(&DTD_720P));
        let (why, _) = failure(&mut kms, state);
        assert_eq!(why, "the port's buffer did not go idle");
        let sim = &kms.backend().registers.sim;
        // Its buffer asked off, but DDI B's clock never gated nor its PLL off.
        assert!(sim.writes_to(regs::ddi_buf_ctl(1)).iter().any(|v| v & regs::buf::ENABLE == 0));
        assert!(sim.writes_to(regs::combo::DPCLKA_CFGCR0).iter().all(|v| v & regs::combo::clock_off(1) == 0));
    }

    #[test]
    fn a_tiger_lake_transcoder_found_without_its_port_lets_no_port_go() {
        // As generation 9's: something turned the function off before the
        // mode change - no port read from its 0, no PLL let go.
        let mut kms = stuck_device(tiger_lake_desktop(), Generation::Twelve);
        kms.backend_mut().registers.sim.set(regs::trans_ddi_func_ctl(Transcoder::A), 0);
        kms.backend_mut().registers.sim.writes.clear();
        let state = kms.backend().screen(0, 0, mode_of(&DTD_720P));
        assert_eq!(kms.apply(state), Ok(()));
        let sim = &kms.backend().registers.sim;
        assert!(sim.writes_to(regs::ddi_buf_ctl(0)).is_empty());
        assert!(sim.writes_to(regs::combo::tgl_dp_tp_ctl(0)).is_empty(), "no training let go");
        assert!(sim.writes_to(regs::combo::dpll_enable(0)).iter().all(|v| v & regs::combo::POWER_ENABLE != 0), "DDI B's PLL kept");
        // The transcoder's clock is let go all the same.
        assert_eq!(sim.writes_to(regs::trans_clk_sel(Transcoder::A).unwrap()).first(), Some(&0));
    }

    #[test]
    fn a_transcoder_found_on_a_type_c_port_lets_its_buffer_go_but_no_combo_clock() {
        // The firmware's transcoder A found sending to DDI D (a Type-C
        // port: 4 << 27) at the mode change: its buffer and training are
        // let go, but DPCLKA_CFGCR0 has no clock of D's to gate.
        let mut kms = stuck_device(tiger_lake_desktop(), Generation::Twelve);
        let func = regs::ddi_func::ENABLE | 4 << 27 | regs::ddi_func::MODE_HDMI;
        kms.backend_mut().registers.sim.set(regs::trans_ddi_func_ctl(Transcoder::A), func);
        kms.backend_mut().registers.sim.writes.clear();
        let state = kms.backend().screen(0, 0, mode_of(&DTD_720P));
        assert_eq!(kms.apply(state), Ok(()));
        let sim = &kms.backend().registers.sim;
        assert!(!sim.writes_to(regs::ddi_buf_ctl(3)).is_empty());
        // Only the enable's two writes: the PLL's choice, the clock on.
        assert_eq!(sim.writes_to(regs::combo::DPCLKA_CFGCR0).len(), 2);
    }

    /// Ice Lake: a DisplayPort socket on DDI A (its sink answering without
    /// a panel's VDD), the firmware's HDMI on DDI B from PLL 0.
    fn ice_lake_desktop() -> (Sim, Vec<vbt::Output>) {
        let (mut sim, _) = desktop();
        sim.generation = Generation::Eleven;
        sim.sinks.clear();
        sim.sinks.insert(0, Sink::new(0x0A, 4, edid_with(&[DTD_1080P], false)));
        sim.panel_on_a = false;
        sim.set(regs::combo::DPCLKA_CFGCR0, regs::combo::clock_off(0) | regs::combo::clock_select(1, 0));
        sim.set(regs::combo::dpll_enable(0), regs::PLL_ENABLE | regs::combo::POWER_ENABLE);
        let outputs = vbt::outputs(&vbt::build(&[vbt::child(0x60D2, vbt::dvo::HDMI_B, 5, 8), vbt::child(0x68C6, vbt::dvo::DP_A, 0, 0)])).unwrap();
        (sim, outputs)
    }

    #[test]
    fn an_ice_lake_displayport_link_trains_on_the_ports_own_dp_tp_ctl() {
        let mut kms = device(ice_lake_desktop(), Generation::Eleven);
        assert_eq!(kms.backend().outputs[1].kind, ConnectorKind::DisplayPort);
        kms.backend_mut().registers.writes.clear();
        let state = kms.backend().screen(0, 1, mode_of(&DTD_1080P));
        assert_eq!(kms.apply(state.clone()), Ok(()));
        assert_eq!(kms.current(), &state);
        let sim = &kms.backend().registers;
        assert!(sim.violations.is_empty(), "{:?}", sim.violations);
        // DDI A's own DP_TP_CTL, ending on the normal pixels; none of Tiger
        // Lake's transcoder ones.
        assert_eq!(sim.get(regs::dp_tp_ctl(0)) & regs::tp::PATTERN_MASK, regs::tp::NORMAL & regs::tp::PATTERN_MASK);
        assert!((0..3).all(|t| sim.writes_to(regs::combo::tgl_dp_tp_ctl(t)).is_empty()));
        // DDI A runs from Ice Lake's eDP transcoder, socket or panel
        // (i915's TRANSCODER_EDP for port A; intel-followup-1): transcoder
        // A only let go by the firmware's HDMI's disable. The function is
        // not set ahead of training (Tiger Lake's step): the one enabled
        // write, its input pipe A's (0).
        assert_eq!(sim.writes_to(regs::trans_ddi_func_ctl(Transcoder::A)), [0]);
        let funcs = sim.writes_to(regs::trans_ddi_func_ctl(Transcoder::Edp));
        assert_eq!(funcs.len(), 1, "{funcs:x?}");
        assert_ne!(funcs[0] & regs::ddi_func::ENABLE, 0);
        assert_eq!(funcs[0] & regs::ddi_func::MODE_MASK, regs::ddi_func::MODE_DP_SST);
        assert_eq!(funcs[0] & regs::ddi_func::EDP_INPUT_MASK, 0);
        assert_ne!(sim.get(regs::trans_conf(Transcoder::Edp)) & regs::TRANS_CONF_ENABLE, 0);
        assert_eq!(sim.get(regs::trans_conf(Transcoder::A)) & regs::TRANS_CONF_ENABLE, 0);
        // The sink trained and was told training is over.
        assert_eq!(sim.sinks[&0].get(0x102), 0);
        assert_eq!(sim.sinks[&0].get(0x100), 0x06);
    }

    /// Ice Lake's DDI A on pipe B: the eDP transcoder fed by pipe B (input
    /// 5), read back on pipe B; Tiger Lake's DDI A runs from the pipe's own
    /// transcoder (it has no eDP one). A failed enable on Ice Lake's DDI A
    /// lets the eDP transcoder go, not transcoder B.
    #[test]
    fn ice_lakes_ddi_a_runs_from_the_edp_transcoder_tiger_lakes_from_the_pipes() {
        let mut kms = device(ice_lake_desktop(), Generation::Eleven);
        let state = kms.backend().screen(1, 1, mode_of(&DTD_1080P));
        assert_eq!(kms.apply(state), Ok(()));
        let sim = &kms.backend().registers;
        assert_eq!(sim.get(regs::trans_ddi_func_ctl(Transcoder::Edp)) & regs::ddi_func::EDP_INPUT_MASK, 5 << 12);
        assert!(sim.writes_to(regs::trans_conf(Transcoder::B)).iter().all(|&v| v & regs::TRANS_CONF_ENABLE == 0));
        let read = kms.backend_mut().read_state();
        assert_eq!(read.crtcs[1].connector, Some(1));
        // And off again from the eDP transcoder.
        let off = kms.backend().screen(0, 0, mode_of(&DTD_1080P));
        assert_eq!(kms.apply(off), Ok(()));
        let sim = &kms.backend().registers;
        assert_eq!(sim.get(regs::trans_conf(Transcoder::Edp)) & regs::TRANS_CONF_ENABLE, 0);
        assert_eq!(sim.get(regs::trans_ddi_func_ctl(Transcoder::Edp)), 0);

        // A link that does not train on Ice Lake's DDI A: the eDP
        // transcoder let go, the old HDMI screen back on transcoder A.
        let mut kms = device(ice_lake_desktop(), Generation::Eleven);
        kms.backend_mut().registers.sinks.get_mut(&0).unwrap().wants_swing = 1;
        let state = kms.backend().screen(0, 1, mode_of(&DTD_1080P));
        assert_eq!(kms.apply(state), Err(NotSet::Failed { why: Failed("the DisplayPort link did not train"), restored: true }));
        let sim = &kms.backend().registers;
        assert_eq!(sim.writes_to(regs::trans_ddi_func_ctl(Transcoder::Edp)).last(), Some(&0));
        assert_eq!(sim.get(regs::trans_conf(Transcoder::Edp)) & regs::TRANS_CONF_ENABLE, 0);
        assert_ne!(sim.get(regs::trans_conf(Transcoder::A)) & regs::TRANS_CONF_ENABLE, 0);

        // Tiger Lake: transcoder A for DDI A on pipe A, the eDP one never.
        let (mut sim, _) = tiger_lake_desktop();
        sim.sinks.insert(0, Sink::new(0x0A, 4, edid_with(&[DTD_1080P], false)));
        sim.panel_on_a = false;
        let outputs = vbt::outputs(&vbt::build(&[vbt::child(0x60D2, vbt::dvo::HDMI_B, 5, 8), vbt::child(0x68C6, vbt::dvo::DP_A, 0, 0)])).unwrap();
        let mut kms = device((sim, outputs), Generation::Twelve);
        kms.backend_mut().registers.writes.clear();
        let state = kms.backend().screen(0, 1, mode_of(&DTD_1080P));
        assert_eq!(kms.apply(state), Ok(()));
        let sim = &kms.backend().registers;
        assert!(sim.writes_to(regs::trans_ddi_func_ctl(Transcoder::Edp)).is_empty() && sim.writes_to(regs::trans_conf(Transcoder::Edp)).is_empty());
        assert_eq!(Generation::Twelve.func_port(sim.get(regs::trans_ddi_func_ctl(Transcoder::A))), Some(0));
    }

    // --- The AUX channel's refusals ------------------------------------

    /// A bare AUX channel on DDI B: `answer` gives a request's reply (None:
    /// the controller's timeout); it can be left busy.
    struct Wire<F: FnMut(&[u8]) -> Option<Vec<u8>>> {
        regs: BTreeMap<u32, u32>,
        now: u64,
        answer: F,
        /// SEND_BUSY never clears once a request is sent.
        stuck_busy: bool,
        /// Every request sent.
        sent: Vec<Vec<u8>>,
    }

    const PORT: u8 = 1;

    fn wire<F: FnMut(&[u8]) -> Option<Vec<u8>>>(answer: F) -> Wire<F> {
        Wire { regs: BTreeMap::new(), now: 0, answer, stuck_busy: false, sent: vec![] }
    }

    impl<F: FnMut(&[u8]) -> Option<Vec<u8>>> Registers for Wire<F> {
        fn read(&mut self, offset: u32) -> u32 {
            self.now += 1;
            self.regs.get(&offset).copied().unwrap_or(0)
        }
        fn write(&mut self, offset: u32, value: u32) {
            self.now += 1;
            let ctl = regs::aux_ctl(PORT);
            if offset != ctl {
                self.regs.insert(offset, value);
                return;
            }
            if value & regs::aux::SEND_BUSY == 0 {
                let left = self.regs.get(&ctl).copied().unwrap_or(0) & !(value & regs::aux::CLEAR);
                self.regs.insert(ctl, left);
                return;
            }
            let size = regs::aux::size_of(value);
            let mut request = Vec::new();
            for word in 0..size.div_ceil(4) {
                request.extend_from_slice(&self.regs.get(&regs::aux_data(PORT, word)).copied().unwrap_or(0).to_be_bytes());
            }
            request.truncate(size);
            self.sent.push(request.clone());
            if self.stuck_busy {
                self.regs.insert(ctl, regs::aux::SEND_BUSY);
                return;
            }
            match (self.answer)(&request) {
                None => {
                    self.regs.insert(ctl, regs::aux::DONE | regs::aux::TIMEOUT);
                }
                Some(reply) => {
                    let mut padded = reply.clone();
                    padded.resize(20, 0);
                    for word in 0..5 {
                        let bytes = [padded[4 * word], padded[4 * word + 1], padded[4 * word + 2], padded[4 * word + 3]];
                        self.regs.insert(regs::aux_data(PORT, word), u32::from_be_bytes(bytes));
                    }
                    self.regs.insert(ctl, regs::aux::DONE | regs::aux::size(reply.len()));
                }
            }
        }
        fn delay_us(&mut self, us: u32) {
            self.now += u64::from(us);
        }
        fn now_us(&mut self) -> u64 {
            self.now
        }
    }

    #[test]
    fn an_aux_channel_left_busy_by_the_firmware_sends_nothing() {
        let mut w = wire(|_| Some(vec![0]));
        w.regs.insert(regs::aux_ctl(PORT), regs::aux::SEND_BUSY);
        let mut out = [0u8; 4];
        assert_eq!(aux::read(&mut w, PORT, aux::dpcd::REVISION, &mut out), Err(aux::Error::NoReply));
        assert!(w.sent.is_empty(), "sent while busy: {:x?}", w.sent);
    }

    #[test]
    fn an_aux_request_never_completed_is_tried_seven_times_then_given_up() {
        let mut w = wire(|_| Some(vec![0]));
        w.stuck_busy = true;
        assert_eq!(aux::write(&mut w, PORT, aux::dpcd::SET_POWER, &[aux::dpcd::POWER_D0]), Err(aux::Error::NoReply));
        // The first leaves it busy: the six after it find it so and send nothing.
        assert_eq!(w.sent.len(), 1);
        // A controller that times out each time: sent all seven times.
        let mut w = wire(|_| None);
        assert_eq!(aux::write(&mut w, PORT, aux::dpcd::SET_POWER, &[aux::dpcd::POWER_D0]), Err(aux::Error::NoReply));
        assert_eq!(w.sent.len(), 7);
    }

    #[test]
    fn an_empty_aux_reply_is_short_and_not_sent_again() {
        let mut w = wire(|_| Some(vec![]));
        let mut out = [0u8; 2];
        assert_eq!(aux::read(&mut w, PORT, aux::dpcd::REVISION, &mut out), Err(aux::Error::Short));
        assert_eq!(w.sent.len(), 1);
    }

    #[test]
    fn a_native_nack_refuses_and_a_reply_with_too_few_bytes_is_short() {
        let mut w = wire(|_| Some(vec![0x10]));
        assert_eq!(aux::write(&mut w, PORT, aux::dpcd::SET_POWER, &[aux::dpcd::POWER_D0]), Err(aux::Error::Nack));
        assert_eq!(w.sent, vec![vec![0x80, 0x06, 0x00, 0x00, 0x01]]);
        // Four bytes asked, two given.
        let mut w = wire(|_| Some(vec![0x00, 0x12, 0x0A]));
        let mut out = [0u8; 4];
        assert_eq!(aux::read(&mut w, PORT, aux::dpcd::REVISION, &mut out), Err(aux::Error::Short));
        assert_eq!(out, [0; 4], "nothing copied from a short reply");
        assert_eq!(w.sent.len(), 1);
    }

    #[test]
    fn a_dpcd_with_no_revision_or_an_odd_lane_count_is_no_sink() {
        let caps = |revision: u8, lanes: u8| {
            move |q: &[u8]| {
                let mut reply = vec![0, revision, 0x0A, lanes];
                reply.resize(1 + usize::from(q[3]) + 1, 0);
                Some(reply)
            }
        };
        assert_eq!(aux::sink(&mut wire(caps(0x00, 4)), PORT), None);
        assert_eq!(aux::sink(&mut wire(caps(0x12, 3)), PORT), None);
        assert_eq!(aux::sink(&mut wire(caps(0x12, 0)), PORT), None);
        let sink = aux::sink(&mut wire(caps(0x12, 2 | 0x80)), PORT).unwrap();
        assert_eq!((sink.max_lanes, sink.max_bw_code, sink.enhanced_framing), (2, 0x0A, true));
    }

    #[test]
    fn an_edid_with_an_extension_block_is_read_whole_over_aux() {
        let edid = edid_with(&[DTD_1080P], true);
        assert_eq!(edid.len(), 256);
        let mut sim = Sim::new();
        sim.sinks.insert(2, Sink::new(0x0A, 4, edid.clone()));
        let (bytes, length) = aux::edid(&mut sim, 2).unwrap();
        assert_eq!(length, 256);
        assert_eq!(&bytes[..], &edid[..]);
    }

    #[test]
    fn levels_past_the_translation_entries_have_no_entry() {
        let all: Vec<_> = (0..4).flat_map(|s| (0..4).map(move |p| ((s, p), aux::level_entry(s, p)))).filter_map(|(k, e)| e.map(|e| (k, e))).collect();
        assert_eq!(all, vec![((0, 0), 0), ((0, 1), 1), ((0, 2), 2), ((0, 3), 3), ((1, 0), 4), ((1, 1), 5), ((1, 2), 6), ((2, 0), 7), ((2, 1), 8)]);
        assert_eq!(aux::level_entry(1, 3), None);
        assert_eq!(aux::level_entry(2, 2), None);
        assert_eq!(aux::level_entry(3, 0), None);
    }

    /// A training source on any registers: the entries driven.
    struct Driven(Vec<u8>);

    impl<R> aux::Source<R> for Driven {
        fn pattern(&mut self, _r: &mut R, _pattern: u32) {}
        fn level(&mut self, _r: &mut R, entry: u8) {
            self.0.push(entry);
        }
    }

    /// A scripted DisplayPort sink's DPCD: writes kept; the lanes' status
    /// from `status(lane set, pattern)` (CR nibble, EQ nibble, aligned);
    /// every lane asking `adjust`.
    fn scripted(status: impl Fn(u8, u8) -> (u8, bool), adjust: u8) -> impl FnMut(&[u8]) -> Option<Vec<u8>> {
        let mut dpcd: BTreeMap<u32, u8> = BTreeMap::new();
        move |q: &[u8]| {
            let address = u32::from(q[0] & 0xF) << 16 | u32::from(q[1]) << 8 | u32::from(q[2]);
            match q[0] >> 4 {
                0x8 => {
                    for (k, &b) in q[4..].iter().enumerate() {
                        dpcd.insert(address + k as u32, b);
                    }
                    Some(vec![0])
                }
                0x9 => {
                    let lane = dpcd.get(&0x103).copied().unwrap_or(0);
                    let pattern = dpcd.get(&0x102).copied().unwrap_or(0) & 3;
                    let (nibble, aligned) = status(lane, pattern);
                    let mut reply = vec![0];
                    for k in 0..=u32::from(q[3]) {
                        reply.push(match address + k {
                            0x202 | 0x203 => nibble | nibble << 4,
                            0x204 => u8::from(aligned),
                            0x206 | 0x207 => adjust | adjust << 4,
                            _ => 0,
                        });
                    }
                    Some(reply)
                }
                _ => Some(vec![0x10]),
            }
        }
    }

    fn rbr_sink() -> aux::Sink {
        aux::Sink { revision: 0x12, max_bw_code: 0x0A, max_lanes: 4, enhanced_framing: false, aux_rd_interval: 0, tps3: false, rate_index: None }
    }

    #[test]
    fn a_pre_emphasis_asked_past_the_swings_entries_is_lowered_to_the_last_it_has() {
        // Swing 2 with pre-emphasis 3 asked (nibble 0b1110): the entries
        // have swing 2 only to pre-emphasis 1 - entry 8 is driven, and
        // the sink, satisfied at swing 2, trains.
        let swing2 = |lane: u8, pattern: u8| match (lane & 3, lane >> 3 & 3, pattern) {
            (2, 1, 2) => (0x7, true),
            (2, _, _) => (0x1, false),
            _ => (0x0, false),
        };
        let mut w = wire(scripted(swing2, 0b1110));
        let mut source = Driven(vec![]);
        assert_eq!(aux::train(&mut w, &mut source, PORT, &rbr_sink(), 0x06, 4), Ok(()));
        assert_eq!(source.0, vec![0, 8]);
        // TRAINING_LANE0_SET told: swing 2, pre-emphasis 1, both maximums.
        let told: Vec<_> = w.sent.iter().filter(|q| q[0] == 0x80 && q[1] == 0x01 && q[2] == 0x03).map(|q| q[4]).collect();
        assert_eq!(told, vec![2 | 1 << 3 | aux::dpcd::MAX_SWING_REACHED | aux::dpcd::MAX_PRE_EMPHASIS_REACHED]);
    }

    #[test]
    fn channels_that_never_equalize_fail_after_five_tries_at_the_level_asked() {
        // Clock recovered at once; equalization never, the sink asking
        // swing 1 each time.
        let never = |_: u8, _: u8| (0x1, false);
        let mut w = wire(scripted(never, 0b0001));
        let mut source = Driven(vec![]);
        assert_eq!(aux::train(&mut w, &mut source, PORT, &rbr_sink(), 0x06, 4), Err(aux::TrainingFailed::Equalization));
        assert_eq!(source.0, vec![0, 4, 4, 4, 4, 4]);
        let status_reads = w.sent.iter().filter(|q| q[0] == 0x90 && q[1] == 0x02 && q[2] == 0x02).count();
        assert_eq!(status_reads, 1 + 5);
    }

    #[test]
    fn a_rate_its_table_does_not_list_fails_before_the_link_is_set() {
        // An eDP 1.4 panel listing HBR alone, asked for RBR.
        let sink = aux::Sink { max_bw_code: 0, rate_index: Some([None, Some(1), None]), ..rbr_sink() };
        assert!(!sink.takes(0x06) && sink.takes(0x0A));
        let mut w = wire(scripted(|_, _| (0x7, true), 0));
        let mut source = Driven(vec![]);
        assert_eq!(aux::train(&mut w, &mut source, PORT, &sink, 0x06, 4), Err(aux::TrainingFailed::ClockRecovery));
        // Only the power-up was sent: no LINK_BW_SET, nothing driven.
        assert_eq!(w.sent, vec![vec![0x80, 0x06, 0x00, 0x00, aux::dpcd::POWER_D0]]);
        assert!(source.0.is_empty());
    }

    // --- Clocks ----------------------------------------------------------

    #[test]
    fn wrpll_cfgcr2_encodes_each_divider_and_central_frequency() {
        // (clock kHz, P0, P1, P2, central MHz, DPLL_CFGCR2).
        let cases = [
            (25_175, 2, 19, 2, 9600, 0x13A4), // VGA: KDIV 1 (P2 2), central 0
            (297_000, 2, 1, 3, 9000, 0x145),  // KDIV 2 (P2 3), QDIV off
            (162_000, 2, 1, 5, 8400, 0x107),  // KDIV 0 (P2 5), central 3
            (54_000, 3, 5, 2, 8400, 0x5AB),   // PDIV 2 (P0 3)
            (113_750, 7, 1, 2, 8400, 0x133),  // PDIV 4 (P0 7)
            (74_250, 2, 6, 2, 9000, 0x6A5),
        ];
        for (clock, p0, p1, p2, central, cfgcr2) in cases {
            let w = pll::Wrpll::for_hdmi(clock).unwrap();
            assert_eq!((w.p0, w.p1, w.p2, w.central_mhz), (p0, p1, p2, central), "{clock} kHz");
            assert_eq!(w.cfgcr2(), cfgcr2, "{clock} kHz");
            assert_eq!(w.clock_khz(), clock, "{clock} kHz");
        }
        // P2 1: 242.5 MHz's divider 7 is P0 alone (KDIV 3).
        let w = pll::Wrpll::for_hdmi(242_500).unwrap();
        assert_eq!((w.p0, w.p1, w.p2), (7, 1, 1));
        assert_eq!(w.cfgcr2() >> 5 & 3, 3);
    }

    /// DPLLn_CFGCR2 read back as the hardware reads it - PDIV, QDIV and
    /// KDIV decoded to P0, P1 and P2 - divides the DCO down to the clock
    /// asked, for every clock the WRPLL makes from 20 to 700 MHz; and the
    /// clocks only divider 5 made (P0 5, which PDIV cannot say) are refused.
    #[test]
    fn wrpll_cfgcr2_decodes_back_to_the_divider_for_every_clock() {
        let mut used = alloc::collections::BTreeSet::new();
        for clock in (20_000..=700_000u32).step_by(250) {
            let Some(w) = pll::Wrpll::for_hdmi(clock) else { continue };
            let cfgcr2 = w.cfgcr2();
            let (p0, p1, p2) = (pll::p0_of(cfgcr2 >> 2 & 7), cfgcr2 >> 8 & 0xFF, pll::p2_of(cfgcr2 >> 5 & 3));
            assert_eq!((p0, p1, p2), (w.p0, w.p1, w.p2), "{clock} kHz: {cfgcr2:#x}");
            assert_eq!(cfgcr2 >> 7 & 1, u32::from(p1 != 1), "{clock} kHz: QDIV mode");
            let p = p0 * p1 * p2;
            assert!(pll::DIVIDERS.iter().any(|d| d.0 == p), "{clock} kHz: divider {p}");
            assert_eq!(w.dco_hz / u64::from(p) / 5, u64::from(clock) * 1000, "{clock} kHz");
            used.insert(p);
        }
        // The dividers 20-700 MHz needs, even ones and the odd 3, 7, 9.
        assert!(used.len() > 30 && used.contains(&3) && used.contains(&7) && !used.contains(&5), "{used:?}");
        assert_eq!(pll::Wrpll::for_hdmi(340_000), None);
        assert!((323_000..=395_000).step_by(1000).any(|clock| pll::Wrpll::for_hdmi(clock).is_none()));
        // Every row's codes decode to its own factors.
        for (p, pdiv, p1, kdiv) in pll::DIVIDERS {
            assert_eq!(pll::p0_of(pdiv) * p1 * pll::p2_of(kdiv), p);
        }
        // PDIV's and KDIV's codes as the PRM lists them; 0 for the codes
        // it does not have (PDIV has no 5).
        assert_eq!((0..8).map(pll::p0_of).collect::<Vec<_>>(), [1, 2, 3, 0, 7, 0, 0, 0]);
        assert_eq!((0..5).map(pll::p2_of).collect::<Vec<_>>(), [5, 2, 3, 1, 0]);
    }

    #[test]
    fn combo_dp_settings_exist_only_for_rates_that_divide_its_dco() {
        // eDP's intermediate 2.16 and 2.43 Gbps: 8100 MHz is no whole
        // multiple of their AFE clocks; a rate of 0 is none.
        let rate = |symbol_khz: u32| pll::LinkRate { symbol_khz, code: 0, bw_code: 0 };
        assert_eq!(pll::Combo::for_dp(rate(216_000), 24_000), None);
        assert_eq!(pll::Combo::for_dp(rate(243_000), 24_000), None);
        assert_eq!(pll::Combo::for_dp(rate(0), 24_000), None);
        // HBR3's 8.1 Gbps: divider 2, P alone.
        let hbr3 = pll::Combo::for_dp(rate(810_000), 24_000).unwrap();
        assert_eq!((hbr3.p, hbr3.q, hbr3.k, hbr3.afe_khz()), (2, 1, 1, 4_050_000));
        // No reference clock: nothing to give the DCO in units of.
        assert_eq!(pll::Combo::for_dp(pll::HBR, 0), None);
    }

    #[test]
    fn combo_cfgcr1_encodes_kdiv_3_and_pdiv_7() {
        // 200 MHz: AFE 1000 MHz, divider 9 = P 3 with K 3 (KDIV 4).
        let c = pll::Combo::for_hdmi(200_000, 24_000).unwrap();
        assert_eq!((c.p, c.q, c.k, c.dco_khz), (3, 1, 3, 9_000_000));
        assert_eq!(c.cfgcr1(), 1 << 10 | 4 << 6 | 2 << 2 | 3);
        // 257 MHz: AFE 1285 MHz, divider 7 alone in range = P 7 (PDIV 8).
        let c = pll::Combo::for_hdmi(257_000, 24_000).unwrap();
        assert_eq!((c.p, c.q, c.k, c.dco_khz), (7, 1, 1, 8_995_000));
        assert_eq!(c.cfgcr1(), 1 << 10 | 1 << 6 | 8 << 2 | 3);
        assert_eq!(c.afe_khz(), 1_285_000);
    }

    // --- Buffer translations -------------------------------------------

    #[test]
    fn each_parts_translation_tables_are_its_own() {
        use buf_trans::Part;
        let parts = [(0x1912, Part::SkylakeHs), (0x1916, Part::SkylakeU), (0x191E, Part::SkylakeY), (0x5912, Part::KabyHs), (0x5916, Part::KabyU), (0x591E, Part::KabyY)];
        for (id, part) in parts {
            assert_eq!(Part::of(id), part, "{id:#x}");
            assert_eq!((part.dp().len(), part.edp_low_vswing().len(), part.hdmi().len()), (9, 10, 11), "{part:?}");
        }
        // DisplayPort: six tables, no two alike.
        for (i, (_, a)) in parts.iter().enumerate() {
            for (_, b) in &parts[i + 1..] {
                assert_ne!(a.dp(), b.dp(), "{a:?} and {b:?}");
            }
        }
        assert_eq!(Part::SkylakeY.dp()[0], (0x0000_0018, 0xA2));
        assert_eq!(Part::KabyHs.dp()[7], (0x0000_2016, 0x97));
        assert_eq!(Part::KabyY.dp()[3], (0x8000_800F, 0xC0));
        // eDP low swing and HDMI: Kaby Lake's Y uses Skylake Y's, which
        // differ from the other parts'.
        assert_eq!(Part::KabyY.edp_low_vswing(), Part::SkylakeY.edp_low_vswing());
        assert_ne!(Part::SkylakeY.edp_low_vswing(), Part::SkylakeU.edp_low_vswing());
        assert_eq!(Part::SkylakeY.edp_low_vswing()[1], (0x0000_4013, 0xAB));
        assert_eq!(Part::KabyY.hdmi(), Part::SkylakeY.hdmi());
        assert_ne!(Part::SkylakeY.hdmi(), Part::KabyHs.hdmi());
        assert_eq!(Part::SkylakeY.hdmi()[1], (0x0000_5012, 0xDF));
    }
}

// --- Generation 9's PLL choice (coverage-floors-2) -------------------------

mod pll_choice {
    use super::*;

    /// The desktop with DDI C's clock kept on PLL `id` by the firmware.
    fn desktop_with_ddi_c_on(id: u8) -> Kms<IntelDisplay<Sim>> {
        let (mut sim, outputs) = desktop();
        let ctrl2 = sim.get(regs::DPLL_CTRL2) & !regs::dpll::clock_off(2);
        sim.set(regs::DPLL_CTRL2, ctrl2 | regs::dpll::select(2, id) | regs::dpll::select_override(2));
        sim.set(regs::dpll::enable(id), regs::dpll::ENABLE);
        let mut kms = device((sim, outputs), Generation::Nine);
        kms.backend_mut().registers.writes.clear();
        kms
    }

    /// A PLL another port runs from is never taken: DDI C kept on PLL 2,
    /// a new screen on pipe B (whose PLL was 2 by number) takes PLL 1,
    /// freed by the old screen, and PLL 2 is not written at all.
    #[test]
    fn a_new_screen_takes_a_pll_no_other_port_uses() {
        let mut kms = desktop_with_ddi_c_on(2);
        let state = kms.backend().screen(1, 0, mode_of(&DTD_720P));
        assert_eq!(kms.apply(state), Ok(()));
        let sim = &kms.backend().registers;
        for register in [regs::dpll::enable(2), regs::dpll::cfgcr1(2), regs::dpll::cfgcr2(2)] {
            assert!(sim.writes_to(register).is_empty(), "PLL 2 written under DDI C: {register:#x}");
        }
        let ctrl2 = sim.get(regs::DPLL_CTRL2);
        assert_eq!(ctrl2 & regs::dpll::select_mask(1), regs::dpll::select(1, 1), "DDI B on PLL 1");
        assert_eq!(ctrl2 & regs::dpll::select_mask(2), regs::dpll::select(2, 2), "DDI C still on PLL 2");
        assert!(sim.pll_enabled(1) && sim.pll_enabled(2));
    }

    /// PLL 1 kept by DDI C: the screen on pipe A takes PLL 2, the next
    /// free one.
    #[test]
    fn the_first_free_pll_is_taken() {
        let mut kms = desktop_with_ddi_c_on(1);
        let state = kms.backend().screen(0, 0, mode_of(&DTD_720P));
        assert_eq!(kms.apply(state), Ok(()));
        let sim = &kms.backend().registers;
        assert_eq!(sim.get(regs::DPLL_CTRL2) & regs::dpll::select_mask(1), regs::dpll::select(1, 2));
        assert!(sim.writes_to(regs::dpll::cfgcr1(1)).is_empty(), "PLL 1 reprogrammed under DDI C");
        assert!(sim.pll_enabled(1));
    }

    /// All three PLLs run other ports (C, D and E): the screen cannot be
    /// lit, and nothing of theirs is touched.
    #[test]
    fn no_free_pll_fails_and_touches_none() {
        let (mut sim, outputs) = desktop();
        let mut ctrl2 = sim.get(regs::DPLL_CTRL2);
        for (port, id) in [(2, 1), (3, 2), (4, 3)] {
            ctrl2 = ctrl2 & !regs::dpll::clock_off(port) & !regs::dpll::select_mask(port) | regs::dpll::select(port, id) | regs::dpll::select_override(port);
            sim.set(regs::dpll::enable(id), regs::dpll::ENABLE);
        }
        // DDI B's firmware clock is from PLL 1 as well (shared with C).
        sim.set(regs::DPLL_CTRL2, ctrl2);
        let mut kms = device((sim, outputs), Generation::Nine);
        let before = kms.current().clone();
        kms.backend_mut().registers.writes.clear();
        let state = kms.backend().screen(1, 0, mode_of(&DTD_720P));
        // The old screen needs a PLL of its own again too: not restored,
        // and said so; what the driver keeps as current is the old.
        assert_eq!(kms.apply(state), Err(NotSet::Failed { why: Failed("all three display PLLs are in use by other ports"), restored: false }));
        assert_eq!(kms.current(), &before);
        let sim = &kms.backend().registers;
        for id in 1..=3 {
            assert!(sim.writes_to(regs::dpll::cfgcr1(id)).is_empty(), "PLL {id} reprogrammed");
            assert!(sim.writes_to(regs::dpll::enable(id)).iter().all(|&v| v & regs::dpll::ENABLE != 0), "PLL {id} turned off");
        }
    }
}
