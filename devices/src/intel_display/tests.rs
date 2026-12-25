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
}

impl Sink {
    fn new(max_bw: u8, lanes: u8, edid: Vec<u8>) -> Sink {
        let mut dpcd = BTreeMap::new();
        dpcd.insert(0x000, 0x12);
        dpcd.insert(0x001, max_bw);
        dpcd.insert(0x002, lanes | 0x80);
        Sink { dpcd, edid, i2c_offset: 0, wants_swing: 0, broken: false, defer: false }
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
        let cr = !self.broken && swing >= self.wants_swing && pattern != 0;
        let nibble = if cr {
            if pattern == 2 {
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
        let adjust = self.wants_swing.min(2);
        match address {
            0x202 => two(0),
            0x203 => two(2),
            0x204 => u8::from(cr && pattern == 2),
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
}

const FRAME_US: u64 = 16_000;

impl Sim {
    fn new() -> Sim {
        let mut sim = Sim { regs: BTreeMap::new(), writes: vec![], now: 0, next_vblank: FRAME_US, ddc: BTreeMap::new(), gmbus: vec![], gmbus_nak: false, gmbus_active: false, sinks: BTreeMap::new(), pcode_busy: 0 };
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
        let powered = port != 0 || self.panel_vdd();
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
                return stored & !regs::buf::IDLE | if stored & regs::buf::ENABLE == 0 { regs::buf::IDLE } else { 0 };
            }
            if offset == regs::dp_tp_status(port) {
                let idle = self.get(regs::dp_tp_ctl(port)) & regs::tp::PATTERN_MASK == regs::tp::IDLE;
                return if idle { regs::TP_STATUS_IDLE_DONE } else { 0 };
            }
        }
        // Tiger Lake's transcoders' DP_TP_STATUS: idle done once asked.
        for t in 0..3 {
            if offset == regs::combo::tgl_dp_tp_status(t) {
                let idle = self.get(regs::combo::tgl_dp_tp_ctl(t)) & regs::tp::PATTERN_MASK == regs::tp::IDLE;
                return if idle { regs::TP_STATUS_IDLE_DONE } else { 0 };
            }
        }
        match offset {
            regs::DPLL_STATUS => (0..4).filter(|&id| self.pll_enabled(id)).fold(0, |bits, id| bits | regs::dpll::locked(id)),
            regs::PWR_WELL_CTL2 | regs::combo::PWR_WELL_CTL_DDI2 | regs::combo::PWR_WELL_CTL_AUX2 => {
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
            regs::FUSE_STATUS => {
                let pg1 = self.get(regs::PWR_WELL_CTL2) & regs::well_request(regs::WELL_1) != 0;
                regs::FUSE_DOWNLOAD_DONE | if pg1 { regs::fuse_pg_done(1) } else { 0 }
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
    let expect = |port, dp, hdmi, internal, ddc_pin, hdmi_level| vbt::Output { port, dp, hdmi, internal, ddc_pin, hdmi_level };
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
    assert_eq!(aux::sink(&mut sim, 2), Some(aux::Sink { revision: 0x12, max_bw_code: 0x14, max_lanes: 4, enhanced_framing: true }));
    let (bytes, n) = aux::edid(&mut sim, 2).unwrap();
    assert_eq!(&bytes[..n], &edid[..]);
    // A request's bytes as the data registers hold them: a native read of
    // three bytes at 0 is 90 00 00 02, the first byte in the first
    // register's top byte; the control register says 4 bytes.
    let first = sim.writes.iter().position(|&(o, _)| o == regs::aux_data(2, 0)).unwrap();
    assert_eq!(sim.writes[first], (regs::aux_data(2, 0), 0x9000_0002));
    let send = sim.writes.iter().find(|&&(o, v)| o == regs::aux_ctl(2) && v & regs::aux::SEND_BUSY != 0).unwrap().1;
    assert_eq!(regs::aux::size_of(send), 4);
    // Writes go where asked.
    aux::write(&mut sim, 2, 0x100, &[0x0A, 0x84]).unwrap();
    assert_eq!((sim.sinks[&2].get(0x100), sim.sinks[&2].get(0x101)), (0x0A, 0x84));
    // No sink on DDI B: nothing.
    assert_eq!(aux::sink(&mut sim, 1), None);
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
    sim.set(regs::trans_clk_sel(t), regs::clk_sel_port(1));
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
    let found = probe(&mut sim, generation, Some(&outputs));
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
    assert_eq!(fw.framebuffer, Some(Framebuffer { address: 32 << 20, width: 1920, height: 1080, pitch: 7680, format: Format::Xrgb8888 }));
    assert!(!display.shown().crtcs[1].active() && !display.shown().crtcs[2].active());
    // Without a VBT: the ports tried - eDP on A, HDMI on B where the
    // straps say it is wired (C and D are not).
    let (mut sim, _) = laptop();
    sim.set(regs::SFUSE_STRAP, regs::strap_present(1));
    let found = probe(&mut sim, Generation::Nine, None);
    assert_eq!(found.iter().map(|o| (o.port, o.kind)).collect::<Vec<_>>(), [(0, ConnectorKind::Edp), (1, ConnectorKind::Hdmi)]);
    // A firmware timing no EDID has is added to the connector's modes.
    let (mut sim, outputs) = laptop();
    sim.sinks.get_mut(&0).unwrap().edid = edid_with(&[DTD_720P], false);
    let found = probe(&mut sim, Generation::Nine, Some(&outputs));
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
        (regs::trans_clk_sel(t), 0),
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
        (regs::trans_clk_sel(t), 2 << 29),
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
        (regs::trans_clk_sel(t), 3 << 29),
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
    let narrow = aux::Sink { revision: 0x12, max_bw_code: 0x06, max_lanes: 1, enhanced_framing: false };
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
        (regs::trans_clk_sel(t), 0),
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
        (regs::trans_clk_sel(t), 2 << 28),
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
        (regs::trans_clk_sel(t), 3 << 28),
        // Tiger Lake's DP_TP_CTL is the transcoder's.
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
    // The port's own DP_TP_CTL (generation 9's place) never written.
    assert!(kms.backend().registers.writes_to(regs::dp_tp_ctl(2)).is_empty());
    // The sink told level 0 with both maximums reached.
    let sink = &kms.backend().registers.sinks[&2];
    assert_eq!((sink.get(0x103), sink.get(0x102)), (regs_lane_max(), 0));
    assert_eq!(kms.current(), &state);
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
    // K 2, the clock itself made - or, where no divider of the PRM's list
    // puts the DCO in range (250.25 MHz: 6 is too few, 8 too many; 340 MHz
    // likewise), none:
    // `check` refuses that mode. The common clocks are all made.
    for clock in [25_175, 74_250, 108_000, 148_500, 162_000, 241_500, 297_000] {
        assert!(pll::Combo::for_hdmi(clock, 24_000).is_some(), "{clock}");
    }
    assert_eq!(pll::Combo::for_hdmi(250_250, 24_000), None);
    let mut made = 0;
    for clock in (25_000..=340_000).step_by(250) {
        let fits = [2u64, 4, 6, 8, 10, 12, 14, 16, 18, 20, 24, 28, 30, 32, 36, 40, 42, 44, 48, 50, 52, 54, 56, 60, 64, 66, 68, 70, 72, 76, 78, 80, 84, 88, 90, 92, 96, 98]
            .iter()
            .any(|d| (7_998_000..=10_000_000).contains(&(u64::from(clock) * 5 * d)));
        let Some(c) = pll::Combo::for_hdmi(clock, 24_000) else {
            assert!(!fits, "{clock} kHz");
            continue;
        };
        made += 1;
        assert!((7_998_000..=10_000_000).contains(&c.dco_khz), "{clock}: {c:?}");
        assert!([2, 3, 5, 7].contains(&c.p) && [1, 2, 3].contains(&c.k) && (c.q == 1 || c.k == 2), "{clock}: {c:?}");
        assert_eq!(c.afe_khz(), u64::from(clock) * 5, "{clock}");
    }
    // 1168 of the 1261 (the gaps are above 200 MHz, between 6 and 8).
    assert_eq!(made, 1168);
}

// --- After a sleep (k217-kms-2) ----------------------------------------------

/// A driver started again after an S3 sleep: the core started, the panel's
/// VDD on for its AUX, the outputs found, the display read (nothing
/// running). As `igfx`'s start does it.
fn woken(mut sim: Sim, outputs: &[vbt::Output], generation: Generation) -> Kms<IntelDisplay<Sim>> {
    assert!(!bringup::core_up(&mut sim, generation));
    bringup::start_core(&mut sim, generation).unwrap();
    let vdd = panel::vdd_on(&mut sim);
    let found = probe(&mut sim, generation, Some(outputs));
    if vdd && !found.iter().any(|o| o.kind == ConnectorKind::Edp) {
        panel::vdd_off(&mut sim);
    }
    let display = IntelDisplay::new(sim, generation, found, MEMORY);
    let now = display.shown().clone();
    Kms::new(display, now)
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
        (regs::trans_clk_sel(t), 2 << 29),
        (regs::trans_ddi_func_ctl(t), regs::ddi_func::ENABLE | 1 << 28 | regs::ddi_func::MODE_HDMI | 3 << 16),
        (regs::plane_surf(0), 0),
        (regs::trans_conf(t), regs::TRANS_CONF_ENABLE),
        (regs::ddi_buf_ctl(1), regs::buf::ENABLE | regs::buf::translation(9)),
    ];
    assert_eq!(in_order(&sim.register_writes(), &enable), Ok(()));
    assert!(sim.writes_to(regs::ps_ctrl(0, 0)).is_empty(), "nothing disabled: nothing ran");
    // The GTT written again: the sleep lost it.
    assert_eq!(sim.get(regs::GTT_OFFSET), 0x7C00_0000 | 1);
    assert_eq!(kms.current(), &state);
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
    assert!(probe(&mut dark, Generation::Nine, Some(&outputs)).iter().all(|o| o.kind != ConnectorKind::Edp));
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
    assert_eq!(kms.current(), &state);
    // Lit, the panel keeps that mode (as the firmware's).
    let other = kms_screen(&kms, 0, 0, &DTD_720P);
    assert_eq!(refused(&mut kms, other), "the laptop's panel keeps the firmware's mode: its power and link are not driven in this step");
    // The backlight's own period, when it survived, is kept.
    let (mut sim, outputs) = laptop();
    sim.sleep();
    sim.set(regs::BLC_PWM_PCH_CTL2, 1000 << 16 | 400);
    let mut kms = woken(sim, &outputs, Generation::Nine);
    assert_eq!(kms.apply(kms_screen(&kms, 0, 0, &DTD_1080P)), Ok(()));
    assert!(kms.backend().registers.writes_to(regs::BLC_PWM_PCH_CTL2).is_empty());
}

fn sim_clone(sim: &Sim) -> Sim {
    Sim { regs: sim.regs.clone(), writes: vec![], now: sim.now, next_vblank: sim.next_vblank, ddc: sim.ddc.clone(), gmbus: vec![], gmbus_nak: false, gmbus_active: false, sinks: sim.sinks.clone(), pcode_busy: 0 }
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
