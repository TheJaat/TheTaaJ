//! Intel's display engine, generation 9 and on (k217-kms-1, K217): mode
//! setting only - no 3D, no video, no power saving - as a `kms` backend.
//! `igfx` (user/src/bin/igfx.rs) is its driver program.
//!
//! What it does, by generation:
//! - **all (9, 11, 12):** finds the outputs (from the firmware's VBT, or
//!   by trying each port), reads each monitor's EDID (GMBUS for HDMI,
//!   AUX for DisplayPort), reads what the firmware set (`read_state`:
//!   which pipe, transcoder and port, its timing, its plane), and can
//!   **keep the firmware's mode and put its own framebuffer on the primary
//!   plane** - the GTT's first pages mapped onto stolen memory, the plane
//!   pointed at them (`plane_update`) - plus page flips at vertical blank;
//! - **generation 9 (Skylake, Kaby Lake, Coffee Lake, Comet Lake):** a
//!   **whole mode set** on an HDMI or DisplayPort output - the PLL, the
//!   port's clock, the power wells, the transcoder's timing, the port (and
//!   DisplayPort's link training), the data buffer and watermarks, the
//!   plane and the pipe, in the order of Vol 12's enable sequences
//!   (`enable`), after the old output's disable sequence (`disable`);
//!   and (k217-kms-2) **after an S3 sleep**, the display core started
//!   again (`bringup`) and a laptop's dark panel lit at its own mode -
//!   its power and backlight (`panel`), its link on the eDP transcoder;
//! - **generations 11 and 12 (Ice Lake, Tiger Lake), k217-kms-2:** the
//!   whole mode set on their **combo PHY ports** (`combo`: combo PLLs,
//!   DPCLKA, the ports' power wells and lanes).
//!
//! Kept as the firmware left them (each refused by `check` with its
//! reason, nothing written): a **lit** laptop panel's mode (its pipe is
//! only ever given a new framebuffer); **more than one screen**; the
//! Type-C ports of generations 11-12 and their panels; 11-12's core start
//! after a sleep; the core clock (CDCLK: a mode above it is refused);
//! 11-12's combo PHY swing registers (the firmware's values are used).
//! Generation 9's drive level tables (DDI_BUF_TRANS) are written on every
//! enable, from the part's tables (`buf_trans`) and the VBT's choices.
//!
//! Nothing here has run on a real display engine: QEMU has none. The
//! tests (`tests.rs`) run every sequence against a simulated register
//! file that answers as the PRM says the hardware does (a PLL locks once
//! enabled, a pipe's state follows its enable, a DisplayPort sink trains,
//! a monitor answers on GMBUS and AUX), and check the writes against the
//! PRM's sequences. What is still unverified is listed in the journal
//! (docs/journal/1393-k217-kms-1.md) and in docs/milestones/real-pc-list.md.

use alloc::vec::Vec;

use crate::kms::{self, Backend, ConnectorKind, CrtcState, Failed, Format, Framebuffer, Mode, Refused, Resources, State};

pub mod aux;
pub mod bringup;
pub mod buf_trans;
mod combo;
pub mod gmbus;
pub mod panel;
pub mod pll;
pub mod regs;
pub mod vbt;

#[cfg(test)]
mod tests;

use regs::Transcoder;

pub const VENDOR: u16 = 0x8086;

/// The display engine's registers (BAR 0), as the driver reaches them.
pub trait Registers {
    fn read(&mut self, offset: u32) -> u32;
    fn write(&mut self, offset: u32, value: u32);
    /// A 64-bit write (a GTT entry): two 32-bit ones unless the driver
    /// can do better.
    fn write64(&mut self, offset: u32, value: u64) {
        self.write(offset, value as u32);
        self.write(offset + 4, (value >> 32) as u32);
    }
    /// Waits about `us` microseconds.
    fn delay_us(&mut self, us: u32);
    /// A clock in microseconds, for timeouts.
    fn now_us(&mut self) -> u64;
}

/// Polls `offset` until `value & mask == want`, or `timeout_us` passes.
pub fn wait_for<R: Registers>(r: &mut R, offset: u32, mask: u32, want: u32, timeout_us: u64) -> bool {
    let start = r.now_us();
    loop {
        if r.read(offset) & mask == want {
            return true;
        }
        if r.now_us().saturating_sub(start) > timeout_us {
            return false;
        }
        r.delay_us(10);
    }
}

/// Which generation: what decides the registers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Generation {
    /// Skylake, Kaby Lake, Coffee Lake, Comet Lake (and Amber Lake).
    Nine,
    /// Ice Lake.
    Eleven,
    /// Tiger Lake.
    Twelve,
}

impl Generation {
    /// Whether whole modes are set on it (else it only keeps the
    /// firmware's and changes the plane's buffer): every generation since
    /// k217-kms-2 - 11 and 12 on their combo PHY ports (`combo_port`).
    pub const fn modeset(self) -> bool {
        true
    }

    /// Whether DDI `port` is one whose whole mode set is written: every
    /// DDI on generation 9; the combo PHY ports on 11 (A-B) and 12 (A-C),
    /// not the Type-C ones (`combo.rs`).
    pub const fn combo_port(self, port: u8) -> bool {
        match self {
            Generation::Nine => true,
            Generation::Eleven => port < 2,
            Generation::Twelve => port < 3,
        }
    }

    /// TRANS_CLK_SEL's value for DDI `port`: the port plus one, in 31:29
    /// (generations 9-11) or 31:28 (12).
    pub const fn clk_sel_port(self, port: u8) -> u32 {
        match self {
            Generation::Twelve => (port as u32 + 1) << 28,
            _ => regs::clk_sel_port(port),
        }
    }

    /// TRANS_DDI_FUNC_CTL's port field for DDI `port` (`func_port`'s
    /// inverse).
    pub const fn func_port_bits(self, port: u8) -> u32 {
        match self {
            Generation::Twelve => (port as u32 + 1) << 27,
            _ => regs::ddi_func::port(port),
        }
    }

    pub const fn number(self) -> u8 {
        match self {
            Generation::Nine => 9,
            Generation::Eleven => 11,
            Generation::Twelve => 12,
        }
    }

    /// The DDIs it has: A-E (9), A-F (11), A-I (12).
    pub const fn ports(self) -> u8 {
        match self {
            Generation::Nine => 5,
            Generation::Eleven => 6,
            Generation::Twelve => 9,
        }
    }

    /// The transcoders whose timing a pipe may be running from.
    pub fn transcoders(self) -> &'static [Transcoder] {
        match self {
            // Tiger Lake has no eDP transcoder: eDP is on transcoder A.
            Generation::Twelve => &Transcoder::ALL[..3],
            _ => &Transcoder::ALL,
        }
    }

    /// The GMBUS pin pair of a port's DDC when the VBT does not say: on
    /// Sunrise Point, DDI B on pins 5, C on 4, D on 6 (Vol 2c GMBUS0); on
    /// Cannon Point B on 1, C on 2, D on 4 (k217-kms-2's second review:
    /// it numbers them anew - i915's gmbus_pins_cnp); on Ice Point and
    /// Tiger Point, the combo ports' 1-3 and the Type-C ports' from 9.
    pub const fn ddc_pin(self, pch: panel::Pch, port: u8) -> u8 {
        match (self, pch, port) {
            (Generation::Nine, panel::Pch::Spt, 1) => 5,
            (Generation::Nine, panel::Pch::Spt, 2) => 4,
            (Generation::Nine, panel::Pch::Spt, 3) => 6,
            (Generation::Nine, panel::Pch::Cnp, 1) => 1,
            (Generation::Nine, panel::Pch::Cnp, 2) => 2,
            (Generation::Nine, panel::Pch::Cnp, 3) => 4,
            (Generation::Nine, _, _) => 0,
            (Generation::Eleven, _, 0..=1) | (Generation::Twelve, _, 0..=2) => port + 1,
            (Generation::Eleven, _, p) => 9 + p - 2,
            (Generation::Twelve, _, p) => 9 + p - 3,
        }
    }

    /// The GMBUS pin pair a VBT's DDC pin number means: the same number,
    /// but on generation 9 with Cannon Point its 3 is pin 4 and its 4 pin
    /// 3 (i915's cnp_ddc_pin_map, "sic" in both), and a number it does not
    /// list is none (0: the port's own then).
    pub const fn vbt_ddc_pin(self, pch: panel::Pch, vbt_pin: u8) -> u8 {
        match (self, pch, vbt_pin) {
            (Generation::Nine, panel::Pch::Cnp, 3) => 4,
            (Generation::Nine, panel::Pch::Cnp, 4) => 3,
            (Generation::Nine, panel::Pch::Cnp, 1..=2) => vbt_pin,
            (Generation::Nine, panel::Pch::Cnp, _) => 0,
            _ => vbt_pin,
        }
    }

    /// TRANS_DDI_FUNC_CTL's port: 30:28 before 12; 30:27, the port plus
    /// one, on 12 (Tiger Lake's Vol 2c).
    pub const fn func_port(self, func: u32) -> Option<u8> {
        match self {
            Generation::Twelve => match (func >> 27 & 0xF) as u8 {
                0 => None,
                n => Some(n - 1),
            },
            _ => Some((func >> 28 & 7) as u8),
        }
    }
}

/// The PCI device ids of the built-in graphics this driver takes, by
/// generation (Intel's own lists of its parts; the same numbers as
/// Linux's i915_pciids.h). Only these: another Intel display (an older
/// generation, an Arc card) is left to the firmware's framebuffer.
pub const IDS: &[(Generation, &[u16])] = &[
    (
        Generation::Nine,
        &[
            // Skylake.
            0x1902, 0x1906, 0x190A, 0x190B, 0x190E, 0x1912, 0x1913, 0x1915, 0x1916, 0x1917, 0x191A, 0x191B, 0x191D, 0x191E, 0x1921, 0x1923, 0x1926, 0x1927,
            0x192A, 0x192B, 0x192D, 0x1932, 0x193A, 0x193B, 0x193D,
            // Kaby Lake, Amber Lake.
            0x5902, 0x5906, 0x5908, 0x590A, 0x590B, 0x590E, 0x5912, 0x5913, 0x5915, 0x5916, 0x5917, 0x591A, 0x591B, 0x591C, 0x591D, 0x591E, 0x5921, 0x5923,
            0x5926, 0x5927, 0x593B, 0x87C0, 0x87CA,
            // Coffee Lake.
            0x3E90, 0x3E91, 0x3E92, 0x3E93, 0x3E94, 0x3E96, 0x3E98, 0x3E99, 0x3E9A, 0x3E9B, 0x3E9C, 0x3EA0, 0x3EA1, 0x3EA2, 0x3EA3, 0x3EA4, 0x3EA5, 0x3EA6,
            0x3EA7, 0x3EA8, 0x3EA9,
            // Comet Lake.
            0x9B21, 0x9B41, 0x9BA2, 0x9BA4, 0x9BA5, 0x9BA8, 0x9BAA, 0x9BAC, 0x9BC2, 0x9BC4, 0x9BC5, 0x9BC6, 0x9BC8, 0x9BCA, 0x9BCC, 0x9BE6, 0x9BF6,
        ],
    ),
    // Ice Lake.
    (Generation::Eleven, &[0x8A50, 0x8A51, 0x8A52, 0x8A53, 0x8A54, 0x8A56, 0x8A57, 0x8A58, 0x8A59, 0x8A5A, 0x8A5B, 0x8A5C, 0x8A5D, 0x8A71]),
    // Tiger Lake.
    (Generation::Twelve, &[0x9A40, 0x9A49, 0x9A59, 0x9A60, 0x9A68, 0x9A70, 0x9A78, 0x9AC0, 0x9AC9, 0x9AD9, 0x9AF8]),
];

/// Generation 9's transcoder for DDI `port` fed by `pipe`: DDI A only
/// ever from the eDP transcoder (a panel's or a DisplayPort socket's, as
/// Linux's i915 has it), the others from the pipe's own.
const fn transcoder_for(port: u8, pipe: usize) -> Transcoder {
    if port == 0 {
        Transcoder::Edp
    } else {
        Transcoder::for_pipe(pipe)
    }
}

/// TRANS_DDI_FUNC_CTL's eDP input for transcoder `t` fed by `pipe`: on
/// the eDP transcoder pipe A always on (0, i915's EDP_INPUT_A_ON without
/// a forced panel fitter), B 5, C 6; nothing on another transcoder.
pub(crate) const fn edp_input(t: Transcoder, pipe: usize) -> u32 {
    match (t, pipe) {
        (Transcoder::Edp, 1) => 5 << 12,
        (Transcoder::Edp, 2) => 6 << 12,
        _ => 0,
    }
}

/// The PLL DPLL_CTRL2 chooses for `port`'s clock (its select field).
const fn selected_pll(ctrl2: u32, port: u8) -> u8 {
    ((ctrl2 & regs::dpll::select_mask(port)) >> (3 * port as u32 + 1)) as u8
}

/// Whether a port of `ports` other than `port` runs its clock from PLL
/// `id` now: its clock on, chosen by software (DPLL_CTRL2).
fn pll_used_by_others(ctrl2: u32, ports: u8, port: u8, id: u8) -> bool {
    (0..ports).any(|other| {
        other != port && ctrl2 & regs::dpll::clock_off(other) == 0 && ctrl2 & regs::dpll::select_override(other) != 0 && selected_pll(ctrl2, other) == id
    })
}

/// The first of PLLs 1-3 no other port uses (PLL 0 is the core clock's);
/// None if all three are (Vol 12; Linux's skl_ddi_pll_get likewise).
fn free_pll(ctrl2: u32, ports: u8, port: u8) -> Option<u8> {
    (1..=3).find(|&id| !pll_used_by_others(ctrl2, ports, port, id))
}

/// The generation of Intel display device `device`, if this driver takes it.
pub fn generation(vendor: u16, device: u16) -> Option<Generation> {
    if vendor != VENDOR {
        return None;
    }
    IDS.iter().find(|(_, ids)| ids.contains(&device)).map(|(generation, _)| *generation)
}

/// Every id, for the device table's row.
pub fn all_ids() -> impl Iterator<Item = u16> {
    IDS.iter().flat_map(|(_, ids)| ids.iter().copied())
}

/// One output found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    /// The DDI: 0 for A.
    pub port: u8,
    pub kind: ConnectorKind,
    /// HDMI's DDC pins.
    pub ddc_pin: u8,
    /// A DisplayPort sink's capabilities.
    pub sink: Option<aux::Sink>,
    /// The monitor, if its EDID was read.
    pub monitor: Option<edid::Monitor>,
    /// What the VBT says of the port (k217-kms-2's review): its HDMI drive
    /// level, its lanes reversed, a panel's low-voltage-swing tables.
    pub board: Board,
}

/// What the VBT says of a port's wiring; nothing without a VBT.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Board {
    pub hdmi_level: Option<u8>,
    pub lane_reversal: bool,
    pub low_vswing: bool,
}

impl Output {
    /// "HDMI-B", "eDP-A".
    pub fn name(&self) -> [u8; 8] {
        let mut name = [b' '; 8];
        let kind = self.kind.name().as_bytes();
        name[..kind.len()].copy_from_slice(kind);
        name[kind.len()] = b'-';
        name[kind.len() + 1] = b'A' + self.port;
        name
    }
}

/// What the driver program knows of the machine besides the registers:
/// the stolen memory (the firmware's graphics memory, where framebuffers
/// are) and the aperture (BAR 2, the CPU's view through the GTT).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Memory {
    /// Stolen memory's physical address (BDSM) and size (GMCH control).
    pub stolen_base: u64,
    pub stolen_size: u64,
    /// BAR 2's size.
    pub aperture: u64,
}

/// Stolen memory's size from the GMCH graphics control register
/// (configuration 0x50) of generations 9-12: GMS, bits 15:8, in 32 MiB
/// units, but 4 MiB ones from 0xF0 (Vol 2c "GGC_0_0_0_PCI"; the kernel's
/// `display::intel_memory` reads it the same way for its boot line).
pub const fn stolen_size(gmch: u16) -> u64 {
    let gms = (gmch >> 8) as u64;
    if gms >= 0xF0 {
        (gms - 0xF0 + 1) * (4 << 20)
    } else {
        gms * (32 << 20)
    }
}

/// Where stolen memory starts (BDSM): 32 bits at configuration 0x5C before
/// generation 11, 64 at 0xC0 from it; the low 20 bits are flags.
pub const fn bdsm_offset(generation: Generation) -> (u64, bool) {
    match generation {
        Generation::Nine => (0x5C, false),
        _ => (0xC0, true),
    }
}

/// What stolen memory's top keeps for the firmware and the GPU (the
/// "reserved" part, up to 8 MiB on generation 9 - GEN6_STOLEN_RESERVED's
/// largest size): never used for a framebuffer here.
pub const STOLEN_KEPT: u64 = 8 << 20;

/// Finds the outputs: the VBT's (if the firmware gave one), else every
/// port tried - DisplayPort by asking its AUX channel for a sink, HDMI by
/// asking GMBUS for an EDID on the port's default pins (DDI B-D, where
/// SFUSE_STRAP says one is wired, on generation 9). Each monitor's EDID
/// read. `pch` numbers the GMBUS pins (generation 9).
pub fn probe<R: Registers>(r: &mut R, generation: Generation, pch: panel::Pch, from_vbt: Option<&[vbt::Output]>) -> Vec<Output> {
    let mut found = Vec::new();
    let mut try_port = |r: &mut R, port: u8, dp: bool, hdmi: bool, internal: bool, pin: u8, mut board: Board| {
        // The lane reversal the firmware left set counts as the VBT's
        // (i915's saved_port_bits): a board without a VBT, or with one
        // older than version 184, keeps it (k217-kms-2's second review).
        // Only at a boot: a sleep clears it, and then the VBT alone says.
        // An all-ones read is a port whose power well is off (a Type-C
        // port of generations 11-12 before its well): no word at all.
        let ctl = r.read(regs::ddi_buf_ctl(port));
        board.lane_reversal |= ctl != u32::MAX && ctl & regs::buf::PORT_REVERSAL != 0;
        // Generations 11-12: a combo port's AUX channel has its own power
        // well (k217-kms-2), requested before it is asked - a request
        // only, nothing the screen depends on.
        if dp && generation != Generation::Nine && generation.combo_port(port) {
            let ctl = r.read(regs::combo::PWR_WELL_CTL_AUX2);
            if ctl & regs::well_request(u32::from(port)) == 0 {
                r.write(regs::combo::PWR_WELL_CTL_AUX2, (ctl & 0xAAAA_AAAA) | regs::well_request(u32::from(port)));
                let _ = wait_for(r, regs::combo::PWR_WELL_CTL_AUX2, regs::well_state(u32::from(port)), regs::well_state(u32::from(port)), WELL_WAIT_US);
            }
        }
        if dp {
            if let Some(sink) = aux::sink(r, port) {
                let monitor = aux::edid(r, port).and_then(|(bytes, n)| edid::Monitor::parse(&bytes[..n]).ok());
                // A panel where the VBT says so (or, with no VBT, on DDI A):
                // a VBT's DP_A that is not internal is a desktop's socket.
                let kind = if internal { ConnectorKind::Edp } else { ConnectorKind::DisplayPort };
                found.push(Output { port, kind, ddc_pin: pin, sink: Some(sink), monitor, board });
                return;
            }
        }
        if hdmi && pin != 0 {
            if let Some((bytes, n)) = gmbus::edid(r, pin) {
                let monitor = edid::Monitor::parse(&bytes[..n]).ok();
                // A monitor with HDMI's vendor block is HDMI; else DVI.
                let kind = if monitor.as_ref().is_some_and(|m| m.cta.as_ref().is_some_and(|c| c.hdmi().is_some())) { ConnectorKind::Hdmi } else { ConnectorKind::Dvi };
                found.push(Output { port, kind, ddc_pin: pin, sink: None, monitor, board });
            }
        }
    };
    match from_vbt {
        Some(outputs) => {
            for o in outputs {
                let pin = match generation.vbt_ddc_pin(pch, o.ddc_pin) {
                    0 => generation.ddc_pin(pch, o.port),
                    pin => pin,
                };
                let board = Board { hdmi_level: o.hdmi_level, lane_reversal: o.lane_reversal, low_vswing: o.low_vswing };
                try_port(r, o.port, o.dp, o.hdmi, o.internal, pin, board);
            }
        }
        None => {
            let straps = r.read(regs::SFUSE_STRAP);
            for port in 0..generation.ports() {
                let wired = generation != Generation::Nine || port == 0 || straps & regs::strap_present(port) != 0;
                if wired {
                    try_port(r, port, true, port != 0, port == 0, generation.ddc_pin(pch, port), Board::default());
                }
            }
        }
    }
    found
}

/// The display engine as a `kms` device.
pub struct IntelDisplay<R: Registers> {
    pub registers: R,
    pub generation: Generation,
    pub outputs: Vec<Output>,
    pub memory: Memory,
    /// The core clock: no pipe's pixel clock above it.
    pub cdclk_khz: u32,
    /// Whether the display core runs (`bringup::core_up`): at boot the
    /// firmware's; after a sleep only once `igfx` started it.
    pub core_up: bool,
    /// Generation 9's drive tables: whose part (`buf_trans::Part::of` its
    /// PCI id; `igfx` sets it).
    pub part: buf_trans::Part,
    /// The PCH a laptop's panel sequencer and PWM are in (`panel::Pch::of`
    /// its PCI id; `igfx` sets it).
    pub pch: panel::Pch,
    /// When `igfx` forced a dark panel's VDD on for its AUX (k217-kms-2's
    /// review): let go after `VDD_IDLE_US` if no mode lights the panel.
    vdd_forced_at: Option<u64>,
    resources: Resources,
    /// What the hardware shows: read at start, then what was committed.
    shown: State,
}

/// PWR_WELL_CTL2's request bits (the odd ones): the even ones are the
/// wells' states, read only.
const REQUEST_BITS: u32 = 0xAAAA_AAAA;

/// How long a panel's VDD stays forced on with no mode asked: the panel's
/// logic is not left powered for nothing (Linux's i915 lets it go a few
/// power cycle delays after its last use; this driver waits for init's
/// request after a wake, which comes at once).
pub const VDD_IDLE_US: u64 = 10_000_000;

/// The CRTCs used: pipes A-C (Tiger Lake's D is not).
pub const PIPES: usize = 3;
/// HDMI 1.4's TMDS clock limit, generation 9's own (no HDMI 2.0 without
/// an LSPCON).
pub const HDMI_MAX_KHZ: u32 = 300_000;
/// How long a pipe or transcoder may take to start or stop: a few frames.
pub(crate) const PIPE_WAIT_US: u64 = 100_000;
/// A PLL's lock (Vol 12: "within 5 us"; given far longer).
pub(crate) const LOCK_WAIT_US: u64 = 5_000;
/// A power well's acknowledgement (Vol 12: "20 us"; given longer).
pub(crate) const WELL_WAIT_US: u64 = 20_000;
/// A DDI buffer's start (Vol 12: "wait 518 us"), and its idle.
pub(crate) const BUFFER_US: u32 = 600;
/// The memory latency the level 0 watermark is worked out for: well above
/// what generation 9's parts report (a few microseconds), so the plane
/// fetches early rather than run dry.
const WM_LATENCY_US: u64 = 20;

impl<R: Registers> IntelDisplay<R> {
    /// The device, its outputs found by `probe`. Reads the core clock and
    /// what the firmware set.
    pub fn new(mut registers: R, generation: Generation, outputs: Vec<Output>, memory: Memory) -> IntelDisplay<R> {
        let cdclk_khz = regs::cdclk_khz(registers.read(regs::CDCLK_CTL));
        let core_up = bringup::core_up(&mut registers, generation);
        let all_pipes = (1u32 << PIPES) - 1;
        let resources = Resources {
            connectors: outputs
                .iter()
                .enumerate()
                .map(|(n, o)| kms::Connector {
                    kind: o.kind,
                    port: b'A' + o.port,
                    connected: true,
                    modes: o.monitor.as_ref().map(kms::modes_of).unwrap_or_default(),
                    any_size: false,
                    encoders: 1 << n,
                })
                .collect(),
            encoders: outputs.iter().map(|_| kms::Encoder { crtcs: all_pipes }).collect(),
            crtcs: ["pipe A", "pipe B", "pipe C"].iter().map(|&name| kms::Crtc { name }).collect(),
            planes: (0..PIPES)
                .map(|pipe| kms::Plane {
                    crtcs: 1 << pipe,
                    primary: true,
                    max_width: regs::plane::MAX_WIDTH,
                    max_height: regs::plane::MAX_HEIGHT,
                    pitch_align: regs::plane::STRIDE_UNIT,
                    address_align: regs::plane::LINEAR_ALIGN,
                })
                .collect(),
        };
        let mut display = IntelDisplay { registers, generation, outputs, memory, cdclk_khz, core_up, part: buf_trans::Part::SkylakeHs, pch: panel::Pch::Spt, vdd_forced_at: None, resources, shown: State::off(PIPES) };
        display.shown = display.read_state();
        // A transcoder the firmware left running is a core that runs,
        // whatever the core's own bits say (a generation 11-12 part whose
        // core reads as off kept its firmware's screen before this step,
        // and keeps it: k217-kms-2's review).
        display.core_up |= display.shown.active().next().is_some();
        display
    }

    /// What the firmware (or anyone) set: each running transcoder's pipe,
    /// port, timing and plane. A mode read from the registers has no
    /// clock; where the connector's monitor offers the same timing, its
    /// mode (with the clock) stands for it, else the read one is added to
    /// the connector's modes, first - so asking for the firmware's mode is
    /// always possible.
    pub fn read_state(&mut self) -> State {
        let mut state = State::off(PIPES);
        for &t in self.generation.transcoders() {
            let r = &mut self.registers;
            let func = r.read(regs::trans_ddi_func_ctl(t));
            if r.read(regs::trans_conf(t)) & regs::TRANS_CONF_ENABLE == 0 || func & regs::ddi_func::ENABLE == 0 {
                continue;
            }
            let Some(port) = self.generation.func_port(func) else { continue };
            let pipe = match t.pipe() {
                Some(pipe) => pipe,
                None => match func & regs::ddi_func::EDP_INPUT_MASK {
                    m if m == 5 << 12 => 1,
                    m if m == 6 << 12 => 2,
                    _ => 0,
                },
            };
            let (width, h_total) = regs::unpair(r.read(regs::trans_htotal(t)));
            let (h_sync_start, h_sync_end) = regs::unpair(r.read(regs::trans_hsync(t)));
            let (height, v_total) = regs::unpair(r.read(regs::trans_vtotal(t)));
            let (v_sync_start, v_sync_end) = regs::unpair(r.read(regs::trans_vsync(t)));
            let read = Mode {
                clock_khz: 0,
                width,
                h_sync_start,
                h_sync_end,
                h_total,
                height,
                v_sync_start,
                v_sync_end,
                v_total,
                h_sync_positive: func & regs::ddi_func::HSYNC_HIGH != 0,
                v_sync_positive: func & regs::ddi_func::VSYNC_HIGH != 0,
            };
            let ctl = r.read(regs::plane_ctl(pipe));
            let linear_xrgb = ctl & regs::plane::ENABLE != 0
                && ctl & (regs::plane::FORMAT_MASK | regs::plane::ORDER_RGBX | regs::plane::TILING_MASK) == regs::plane::FORMAT_XRGB8888;
            let framebuffer = linear_xrgb.then(|| {
                let (w, h) = regs::unpair(r.read(regs::plane_size(pipe)));
                let pitch = (r.read(regs::plane_stride(pipe)) & 0x3FF) * regs::plane::STRIDE_UNIT;
                Framebuffer { memory: 0, address: u64::from(r.read(regs::plane_surf(pipe)) & !0xFFF), width: w, height: h, pitch, format: Format::Xrgb8888 }
            });
            let Some(connector) = self.outputs.iter().position(|o| o.port == port) else { continue };
            let modes = &mut self.resources.connectors[connector].modes;
            let mode = match modes.iter().find(|m| m.same_timing(&read)) {
                Some(known) => *known,
                None => {
                    modes.insert(0, read);
                    read
                }
            };
            if let Some(slot) = state.crtcs.get_mut(pipe) { *slot = CrtcState { mode: Some(mode), connector: Some(connector), encoder: Some(connector), plane: Some(pipe), framebuffer } }
        }
        state
    }

    /// The framebuffer a mode is shown from here: at the GTT's start (the
    /// aperture's, BAR 2's, to the CPU), rows a whole number of 64 bytes.
    pub fn framebuffer_for(mode: &Mode) -> Framebuffer {
        let pitch = (mode.width * 4).next_multiple_of(regs::plane::STRIDE_UNIT);
        Framebuffer { memory: 0, address: 0, width: mode.width, height: mode.height, pitch, format: Format::Xrgb8888 }
    }

    /// The configuration showing `mode` from connector `connector` on
    /// `pipe`, from `framebuffer_for`.
    pub fn screen(&self, pipe: usize, connector: usize, mode: Mode) -> State {
        let on = CrtcState { mode: Some(mode), connector: Some(connector), encoder: Some(connector), plane: Some(pipe), framebuffer: Some(IntelDisplay::<R>::framebuffer_for(&mode)) };
        State::one(PIPES, pipe, on)
    }

    /// The pipe a new screen goes on: the one running now (its output is
    /// replaced), else A.
    pub fn pipe_for_new_screen(&self) -> usize {
        self.shown.active().next().map_or(0, |(pipe, _)| pipe)
    }

    /// What the hardware shows now.
    pub fn shown(&self) -> &State {
        &self.shown
    }

    /// The panel's VDD was forced on (`panel::vdd_on`) before this device
    /// was made: from now, it is let go after `VDD_IDLE_US` unless a mode
    /// lights the panel.
    pub fn vdd_forced(&mut self) {
        self.vdd_forced_at = Some(self.registers.now_us());
    }

    /// When the forced VDD is to be let go (`release_idle_vdd`), in
    /// `Registers::now_us`'s microseconds; None if it is not forced.
    pub fn vdd_deadline(&self) -> Option<u64> {
        self.vdd_forced_at.map(|at| at.saturating_add(VDD_IDLE_US))
    }

    /// The forced VDD let go if its time is up and the panel is not lit
    /// (a lit panel's power target holds VDD, and its force was let go
    /// when it was lit). Whether it was let go now.
    pub fn release_idle_vdd(&mut self) -> bool {
        let Some(deadline) = self.vdd_deadline() else { return false };
        if self.registers.now_us() < deadline {
            return false;
        }
        self.vdd_forced_at = None;
        if self.registers.read(regs::PP_CONTROL) & regs::pp::FORCE_VDD == 0 {
            return false;
        }
        panel::vdd_off(&mut self.registers);
        true
    }

    /// The bytes of stolen memory a framebuffer may use.
    fn usable(&self) -> u64 {
        self.memory.stolen_size.saturating_sub(STOLEN_KEPT).min(self.memory.aperture)
    }

    /// Whether CRTC `pipe` going from `old` to `new` needs only its plane
    /// changed: the same output and timing.
    fn plane_only(old: &CrtcState, new: &CrtcState) -> bool {
        old.active() && new.active() && old.connector == new.connector && old.encoder == new.encoder && matches!((old.mode, new.mode), (Some(a), Some(b)) if a.same_timing(&b))
    }

    /// The link a DisplayPort output would use for `mode`: the slowest
    /// rate its sink takes at its most lanes that carries it.
    fn link_for(&self, output: &Output, mode: &Mode) -> Option<(pll::LinkRate, u8)> {
        let sink = output.sink?;
        // The rates the sink takes (`Sink::takes`: up to its code - HBR3's
        // above HBR2 is every rate here - or its eDP 1.4 table's).
        pll::RATES.iter().copied().filter(|rate| sink.takes(rate.bw_code)).find(|&rate| pll::link_carries(mode.clock_khz, 4, rate, sink.max_lanes)).map(|rate| (rate, sink.max_lanes))
    }

    /// One CRTC's own rules, for a whole mode set.
    fn check_modeset(&self, new: &CrtcState) -> Result<(), Refused> {
        let (Some(mode), Some(connector)) = (new.mode, new.connector) else { return Ok(()) };
        let output = &self.outputs[connector];
        let nine = self.generation == Generation::Nine;
        if !self.generation.combo_port(output.port) {
            return Err(Refused::Hardware("a Type-C port's PHY is not driven in this step"));
        }
        if output.kind == ConnectorKind::Edp {
            // A panel that is dark (after a sleep) is lit at its own mode,
            // on generation 9 (k217-kms-2). A lit one keeps the firmware's
            // mode: `check` refuses taking it off its pipe, and the same
            // timing on the same pipe is only a plane change.
            if !nine {
                return Err(Refused::Hardware("the laptop's panel keeps the firmware's mode: its power and link are not driven in this step"));
            }
            if self.resources.connectors[connector].modes.first() != Some(&mode) {
                return Err(Refused::Hardware("the laptop's panel is lit only at its own mode"));
            }
        }
        if !mode.timed() {
            return Err(Refused::Hardware("no pixel clock is known for this mode"));
        }
        if mode.clock_khz > self.cdclk_khz {
            return Err(Refused::Hardware("its pixel clock is over the display's core clock"));
        }
        // The combo PLLs' reference: 24 MHz (the PLLs' own; DSSM is read
        // when setting) - whether a clock can be made does not depend on it.
        match output.kind {
            ConnectorKind::Hdmi | ConnectorKind::Dvi if nine => {
                if mode.clock_khz > HDMI_MAX_KHZ {
                    return Err(Refused::Hardware("its pixel clock is over HDMI's 300 MHz on this generation"));
                }
                if pll::Wrpll::for_hdmi(mode.clock_khz).is_none() {
                    return Err(Refused::Hardware("no clock the PLL can make"));
                }
            }
            ConnectorKind::Hdmi | ConnectorKind::Dvi => {
                if mode.clock_khz > regs::combo::HDMI_MAX_KHZ {
                    return Err(Refused::Hardware("its pixel clock is over HDMI's 340 MHz without scrambling"));
                }
                if pll::Combo::for_hdmi(mode.clock_khz, 24_000).is_none() {
                    return Err(Refused::Hardware("no clock the PLL can make"));
                }
            }
            _ => {
                if self.link_for(output, &mode).is_none() {
                    return Err(Refused::Hardware("more than the DisplayPort link carries"));
                }
            }
        }
        Ok(())
    }

    // --- Writing -------------------------------------------------------

    /// GTT entries for `bytes` from graphics address `address`, onto
    /// stolen memory at the same offset (the GTT's first pages are stolen
    /// memory's first, as the firmware's GOP maps its own framebuffer),
    /// then the GTT's caches flushed (Vol 2c GFX_FLSH_CNTL).
    fn map(&mut self, address: u64, bytes: u64) {
        let first = address / 4096;
        let pages = bytes.div_ceil(4096);
        for page in first..first + pages {
            let entry = (self.memory.stolen_base + page * 4096) | regs::GTT_PRESENT;
            self.registers.write64(regs::GTT_OFFSET + 8 * page as u32, entry);
        }
        // A read after the writes: they have reached the GTT.
        let _ = self.registers.read(regs::GTT_OFFSET + 8 * (first + pages).saturating_sub(1) as u32);
        self.registers.write(regs::GFX_FLSH_CNTL, 1);
    }

    /// The primary plane of `pipe` showing `fb` over `mode` (Vol 12,
    /// "Plane programming"): its control, stride, position, size and
    /// offset, then its surface - which arms them all for the next
    /// vertical blank.
    fn plane_update(&mut self, pipe: usize, mode: &Mode, fb: &Framebuffer) {
        self.map(fb.address, fb.bytes());
        let r = &mut self.registers;
        r.write(regs::plane_ctl(pipe), regs::plane::ENABLE | regs::plane::FORMAT_XRGB8888);
        r.write(regs::plane_stride(pipe), fb.pitch / regs::plane::STRIDE_UNIT);
        r.write(regs::plane_pos(pipe), 0);
        r.write(regs::plane_size(pipe), regs::pair(mode.width, mode.height));
        r.write(regs::plane_offset(pipe), 0);
        r.write(regs::plane_surf(pipe), fb.address as u32);
    }

    /// Waits for `pipe`'s next vertical blank (its frame counter moving).
    fn wait_vblank(&mut self, pipe: usize) -> bool {
        let before = self.registers.read(regs::pipe_frmcnt(pipe));
        let start = self.registers.now_us();
        loop {
            if self.registers.read(regs::pipe_frmcnt(pipe)) != before {
                return true;
            }
            if self.registers.now_us().saturating_sub(start) > PIPE_WAIT_US {
                return false;
            }
            self.registers.delay_us(100);
        }
    }

    /// The transcoder feeding `pipe` now: the eDP one if it is running
    /// from this pipe, else the pipe's own.
    fn transcoder_of(&mut self, pipe: usize) -> Transcoder {
        if self.generation != Generation::Twelve {
            let func = self.registers.read(regs::trans_ddi_func_ctl(Transcoder::Edp));
            let input = match func & regs::ddi_func::EDP_INPUT_MASK {
                m if m == 5 << 12 => 1,
                m if m == 6 << 12 => 2,
                _ => 0,
            };
            if func & regs::ddi_func::ENABLE != 0 && input == pipe {
                return Transcoder::Edp;
            }
        }
        Transcoder::for_pipe(pipe)
    }

    /// Vol 12's disable sequence for a DDI output, generation 9: the
    /// plane off (at a vertical blank) and its data buffer given back,
    /// the transcoder off, the pipe's scalers off, the transcoder's port
    /// and clock let go, the DDI buffer and DisplayPort's training off,
    /// the port's clock gated, and its PLL off if no other port uses it.
    /// What to undo is read from the registers, so it works whoever set
    /// them (the firmware, or a commit that stopped half-way).
    fn disable(&mut self, pipe: usize) -> Result<(), Failed> {
        if self.generation != Generation::Nine {
            return self.combo_disable(pipe);
        }
        let t = self.transcoder_of(pipe);
        let r = &mut self.registers;
        r.write(regs::plane_ctl(pipe), 0);
        r.write(regs::plane_buf_cfg(pipe), 0);
        r.write(regs::cur_buf_cfg(pipe), 0);
        let surf = r.read(regs::plane_surf(pipe));
        r.write(regs::plane_surf(pipe), surf);
        self.wait_vblank(pipe);
        let r = &mut self.registers;
        // The state bit is read only: not written back.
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
        // A transcoder sending to no port (its function off) leaves no
        // port to let go: its field's 0 would be DDI A, the panel's.
        if func & regs::ddi_func::ENABLE == 0 {
            return Ok(());
        }
        let Some(port) = self.generation.func_port(func) else { return Ok(()) };
        let dp = matches!(func & regs::ddi_func::MODE_MASK, regs::ddi_func::MODE_DP_SST | regs::ddi_func::MODE_DP_MST);
        let buf = r.read(regs::ddi_buf_ctl(port));
        r.write(regs::ddi_buf_ctl(port), buf & !(regs::buf::ENABLE | regs::buf::IDLE));
        if dp {
            r.write(regs::dp_tp_ctl(port), 0);
        }
        if !wait_for(r, regs::ddi_buf_ctl(port), regs::buf::IDLE, regs::buf::IDLE, u64::from(BUFFER_US) * 4) {
            return Err(Failed("the port's buffer did not go idle"));
        }
        let ctrl2 = r.read(regs::DPLL_CTRL2);
        r.write(regs::DPLL_CTRL2, ctrl2 | regs::dpll::clock_off(port));
        // Its PLL, if software chose one and it is not the core clock's.
        if ctrl2 & regs::dpll::select_override(port) != 0 {
            let id = selected_pll(ctrl2, port);
            if id != 0 && !pll_used_by_others(ctrl2, self.generation.ports(), port, id) {
                // Its lock bit is read only: not written back.
                let enable = r.read(regs::dpll::enable(id));
                r.write(regs::dpll::enable(id), enable & !(regs::dpll::ENABLE | regs::PLL_LOCK));
            }
        }
        Ok(())
    }

    /// Vol 12's enable sequence for an HDMI or DisplayPort output on a DDI,
    /// generation 9 (see the module's comment for what is left as the
    /// firmware set it). If a step fails, what it had turned on is turned
    /// off again (`release`), so that the old configuration can be set.
    fn enable(&mut self, pipe: usize, crtc: &CrtcState) -> Result<(), Failed> {
        let Some(connector) = crtc.connector else { return Ok(()) };
        let port = self.outputs[connector].port;
        let edp = self.outputs[connector].kind == ConnectorKind::Edp;
        // The PLL the enable chose, once it has chosen one.
        let mut chosen = None;
        let result = if self.generation == Generation::Nine { self.enable_steps(pipe, crtc, &mut chosen) } else { self.combo_enable_steps(pipe, crtc, &mut chosen) };
        if result.is_err() {
            if self.generation == Generation::Nine {
                self.release(pipe, port, edp, chosen);
            } else {
                self.combo_release(pipe, port, chosen);
            }
        }
        // A panel lit (its power target now holds VDD) or switched off
        // again: either way VDD's force is gone, nothing left to let go.
        if edp && self.registers.read(regs::PP_CONTROL) & regs::pp::FORCE_VDD == 0 {
            self.vdd_forced_at = None;
        }
        result
    }

    /// Everything `enable` may have turned on for `pipe` and DDI `port`,
    /// off: the plane, the transcoder, its function and clock, the port's
    /// buffer and training, its clock, and the PLL it chose if no other
    /// port uses it (`chosen`: None if it failed before choosing one) - and
    /// a laptop's panel (`edp`: its backlight and power).
    fn release(&mut self, pipe: usize, port: u8, edp: bool, chosen: Option<u8>) {
        let t = transcoder_for(port, pipe);
        // A panel: its backlight first; its power only once the transcoder
        // and the port have stopped (below).
        if edp {
            panel::backlight_off(&mut self.registers);
        }
        let r = &mut self.registers;
        r.write(regs::plane_ctl(pipe), 0);
        let surf = r.read(regs::plane_surf(pipe));
        r.write(regs::plane_surf(pipe), surf);
        r.write(regs::trans_conf(t), 0);
        let _ = wait_for(r, regs::trans_conf(t), regs::TRANS_CONF_STATE, 0, PIPE_WAIT_US);
        r.write(regs::trans_ddi_func_ctl(t), 0);
        if let Some(select) = regs::trans_clk_sel(t) { r.write(select, 0) }
        let buf = r.read(regs::ddi_buf_ctl(port));
        r.write(regs::ddi_buf_ctl(port), buf & !(regs::buf::ENABLE | regs::buf::IDLE));
        r.write(regs::dp_tp_ctl(port), 0);
        let _ = wait_for(r, regs::ddi_buf_ctl(port), regs::buf::IDLE, regs::buf::IDLE, u64::from(BUFFER_US) * 4);
        let ctrl2 = r.read(regs::DPLL_CTRL2);
        r.write(regs::DPLL_CTRL2, ctrl2 | regs::dpll::clock_off(port));
        // The PLL the enable chose, whether or not the port's clock got as
        // far as using it - not one the port's clock was on before
        // (intel-followup-1: that one was left on, the chosen one off).
        let ports = self.generation.ports();
        if let Some(id) = chosen.filter(|&id| !pll_used_by_others(ctrl2, ports, port, id)) {
            let enable = r.read(regs::dpll::enable(id));
            r.write(regs::dpll::enable(id), enable & !(regs::dpll::ENABLE | regs::PLL_LOCK));
        }
        if edp {
            panel::power_off(r);
        }
    }

    /// `chosen` is set to the PLL it takes as soon as it takes one, for
    /// `release` if a later step fails.
    fn enable_steps(&mut self, pipe: usize, crtc: &CrtcState, chosen: &mut Option<u8>) -> Result<(), Failed> {
        let (Some(mode), Some(connector), Some(fb)) = (crtc.mode, crtc.connector, crtc.framebuffer) else { return Ok(()) };
        let output = self.outputs[connector].clone();
        let port = output.port;
        // A laptop's panel (k217-kms-2): its power and backlight. DDI A,
        // a panel's or a DisplayPort socket's, runs from the eDP
        // transcoder, fed by `pipe` (Linux's i915 likewise).
        let edp = output.kind == ConnectorKind::Edp;
        let t = transcoder_for(port, pipe);
        // A PLL among 1-3 no other port uses (PLL 0 is the core clock's).
        let id = free_pll(self.registers.read(regs::DPLL_CTRL2), self.generation.ports(), port).ok_or(Failed("all three display PLLs are in use by other ports"))?;
        *chosen = Some(id);
        let hdmi = matches!(output.kind, ConnectorKind::Hdmi | ConnectorKind::Dvi);
        let link = if hdmi { None } else { Some(self.link_for(&output, &mode).ok_or(Failed("more than the DisplayPort link carries"))?) };
        // The panel powered before its link is trained (Vol 12, "eDP
        // enable sequence": panel power first).
        if edp {
            panel::power_on(&mut self.registers, self.pch)?;
        }
        let r = &mut self.registers;

        // 1. Power: well 2 (transcoders A-C, pipes B and C, DDI B-D) and
        // the port's I/O.
        let wells = [regs::WELL_2, regs::well_ddi_io(port)];
        let request = wells.iter().fold(0, |bits, &w| bits | regs::well_request(w));
        // The requests kept, the read-only state bits not written back.
        let ctl = r.read(regs::PWR_WELL_CTL2) & REQUEST_BITS;
        r.write(regs::PWR_WELL_CTL2, ctl | request);
        for &well in &wells {
            if !wait_for(r, regs::PWR_WELL_CTL2, regs::well_state(well), regs::well_state(well), WELL_WAIT_US) {
                return Err(Failed("a display power well did not come on"));
            }
        }
        // Well 2 is power gate 2: its fuses distributed before it is used
        // (Vol 12's power well enable; i915's has_fuses).
        if !wait_for(r, regs::FUSE_STATUS, regs::fuse_pg_done(2), regs::fuse_pg_done(2), WELL_WAIT_US) {
            return Err(Failed("power gate 2's fuses were not distributed"));
        }

        // 2. The PLL: its rate (DisplayPort) or its DCO and dividers (HDMI),
        // then on, then locked.
        let ctrl1 = r.read(regs::DPLL_CTRL1) & !regs::dpll::mask(id);
        match link {
            Some((rate, _)) => r.write(regs::DPLL_CTRL1, ctrl1 | regs::dpll::ctrl1(id, rate.code, false)),
            None => {
                let wrpll = pll::Wrpll::for_hdmi(mode.clock_khz).ok_or(Failed("no clock the PLL can make"))?;
                r.write(regs::DPLL_CTRL1, ctrl1 | regs::dpll::ctrl1(id, 0, true));
                r.write(regs::dpll::cfgcr1(id), wrpll.cfgcr1());
                r.write(regs::dpll::cfgcr2(id), wrpll.cfgcr2());
            }
        }
        let enable = r.read(regs::dpll::enable(id)) & !regs::PLL_LOCK;
        r.write(regs::dpll::enable(id), enable | regs::dpll::ENABLE);
        if !wait_for(r, regs::DPLL_STATUS, regs::dpll::locked(id), regs::dpll::locked(id), LOCK_WAIT_US) {
            return Err(Failed("the display PLL did not lock"));
        }

        // 3. The port's clock from it, and the transcoder's from the port.
        let ctrl2 = r.read(regs::DPLL_CTRL2) & !(regs::dpll::clock_off(port) | regs::dpll::select_mask(port));
        r.write(regs::DPLL_CTRL2, ctrl2 | regs::dpll::select(port, id) | regs::dpll::select_override(port));
        if let Some(select) = regs::trans_clk_sel(t) { r.write(select, regs::clk_sel_port(port)) }
        // DDI A's four lanes (DDI E then has none): what a panel of four
        // lanes needs; the firmware's strap is gone after a sleep.
        let a_lanes = if port == 0 && link.is_some_and(|(_, lanes)| lanes == 4) { regs::buf::A_4_LANES } else { 0 };
        // The port's lanes reversed, as the VBT says the board has them.
        let reversal = if output.board.lane_reversal { regs::buf::PORT_REVERSAL } else { 0 };
        let edp_input = edp_input(t, pipe);

        let syncs = if mode.h_sync_positive { regs::ddi_func::HSYNC_HIGH } else { 0 } | if mode.v_sync_positive { regs::ddi_func::VSYNC_HIGH } else { 0 };
        let func;
        if let Some((rate, lanes)) = link {
            let sink = output.sink.ok_or(Failed("no DisplayPort sink"))?;
            let enhanced = sink.enhanced_framing;
            let framing = if enhanced { regs::tp::ENHANCED_FRAMING } else { 0 };
            // 4. The drive levels' entries (lost in a sleep), training
            // pattern 1 ready, then the port's buffer on.
            let table = if edp && output.board.low_vswing { self.part.edp_low_vswing() } else { self.part.dp() };
            for (entry, &(lo, hi)) in table.iter().enumerate().take(buf_trans::dp_entries(port, table)) {
                r.write(buf_trans::trans_lo(port, entry as u8), lo);
                r.write(buf_trans::trans_hi(port, entry as u8), hi);
            }
            let extra = a_lanes | reversal;
            r.write(regs::dp_tp_ctl(port), regs::tp::ENABLE | regs::tp::PATTERN_1 | framing);
            r.write(regs::ddi_buf_ctl(port), regs::buf::ENABLE | extra | regs::buf::width(lanes) | regs::buf::translation(0));
            r.delay_us(BUFFER_US);
            // 5. The link trained.
            aux::train(r, &mut PortSource { port, lanes, framing, extra }, port, &sink, rate.bw_code, lanes).map_err(|_| Failed("the DisplayPort link did not train"))?;
            // 6. Idle patterns until the pipe sends pixels.
            r.write(regs::dp_tp_ctl(port), regs::tp::ENABLE | regs::tp::IDLE | framing);
            if port != 0 && !wait_for(r, regs::dp_tp_status(port), regs::TP_STATUS_IDLE_DONE, regs::TP_STATUS_IDLE_DONE, 2_000) {
                return Err(Failed("the DisplayPort idle patterns were not sent"));
            }
            let ((data_m, data_n), (link_m, link_n)) = pll::m_n(mode.clock_khz, 4, rate, lanes);
            r.write(regs::trans_data_m1(t), regs::DATA_M_TU_64 | data_m);
            r.write(regs::trans_data_n1(t), data_n);
            r.write(regs::trans_link_m1(t), link_m);
            r.write(regs::trans_link_n1(t), link_n);
            r.write(regs::trans_msa_misc(t), regs::MSA_MISC_8BPC_RGB);
            func = regs::ddi_func::MODE_DP_SST | regs::ddi_func::lanes(lanes);
        } else {
            func = if output.kind == ConnectorKind::Hdmi { regs::ddi_func::MODE_HDMI } else { regs::ddi_func::MODE_DVI };
        }

        // 7. The transcoder's timing, the pipe's size and depth, and the
        // transcoder's port function.
        r.write(regs::trans_htotal(t), regs::pair(mode.width, mode.h_total));
        r.write(regs::trans_hblank(t), regs::pair(mode.width, mode.h_total));
        r.write(regs::trans_hsync(t), regs::pair(mode.h_sync_start, mode.h_sync_end));
        r.write(regs::trans_vtotal(t), regs::pair(mode.height, mode.v_total));
        r.write(regs::trans_vblank(t), regs::pair(mode.height, mode.v_total));
        r.write(regs::trans_vsync(t), regs::pair(mode.v_sync_start, mode.v_sync_end));
        r.write(regs::pipe_srcsz(pipe), regs::pair(mode.height, mode.width));
        r.write(regs::pipe_misc(pipe), regs::PIPE_MISC_8BPC);
        r.write(regs::trans_ddi_func_ctl(t), regs::ddi_func::ENABLE | regs::ddi_func::port(port) | func | regs::ddi_func::BPC_8 | syncs | edp_input);

        // 8. The plane's data buffer (all of it but the cursor's: one
        // screen) and watermarks, then the plane.
        let end = regs::DDB_BLOCKS - regs::CURSOR_BLOCKS;
        r.write(regs::plane_buf_cfg(pipe), (end - 1) << 16);
        r.write(regs::cur_buf_cfg(pipe), (regs::DDB_BLOCKS - 1) << 16 | end);
        r.write(regs::plane_wm(pipe, 0), regs::plane::WM_ENABLE | watermark(&mode, end));
        for level in 1..8 {
            r.write(regs::plane_wm(pipe, level), 0);
        }
        r.write(regs::plane_wm_trans(pipe), 0);
        self.plane_update(pipe, &mode, &fb);

        // 9. The transcoder on, and running.
        let r = &mut self.registers;
        r.write(regs::trans_conf(t), regs::TRANS_CONF_ENABLE);
        if !wait_for(r, regs::trans_conf(t), regs::TRANS_CONF_STATE, regs::TRANS_CONF_STATE, PIPE_WAIT_US) {
            return Err(Failed("the pipe did not start"));
        }

        // 10. Pixels on the link: DisplayPort's normal pattern, training
        // over at the sink; HDMI's buffer on.
        if link.is_some() {
            let framing = if output.sink.is_some_and(|s| s.enhanced_framing) { regs::tp::ENHANCED_FRAMING } else { 0 };
            r.write(regs::dp_tp_ctl(port), regs::tp::ENABLE | regs::tp::NORMAL | framing);
            aux::finish(r, port).map_err(|_| Failed("the DisplayPort sink did not take the end of training"))?;
        } else {
            // HDMI's level (the VBT's, else the default) into entry 9.
            let table = self.part.hdmi();
            let level = output.board.hdmi_level.filter(|&l| usize::from(l) < table.len()).unwrap_or(buf_trans::HDMI_DEFAULT);
            let (lo, hi) = table[usize::from(level)];
            r.write(buf_trans::trans_lo(port, regs::buf::HDMI_ENTRY), lo);
            r.write(buf_trans::trans_hi(port, regs::buf::HDMI_ENTRY), hi);
            r.write(regs::ddi_buf_ctl(port), regs::buf::ENABLE | reversal | regs::buf::translation(regs::buf::HDMI_ENTRY));
        }
        // 11. A panel's backlight, once it shows pixels.
        if edp {
            panel::backlight_on(r, self.pch);
        }
        Ok(())
    }
}

/// The source side of link training on a port: DP_TP_CTL's pattern, and
/// DDI_BUF_CTL's translation entry.
struct PortSource {
    port: u8,
    lanes: u8,
    framing: u32,
    /// DDI_BUF_CTL's other bits kept with each level (DDI A's four lanes,
    /// the lane reversal).
    extra: u32,
}

impl<R: Registers> aux::Source<R> for PortSource {
    fn pattern(&mut self, r: &mut R, pattern: u32) {
        r.write(regs::dp_tp_ctl(self.port), regs::tp::ENABLE | pattern | self.framing);
    }
    fn level(&mut self, r: &mut R, entry: u8) {
        r.write(regs::ddi_buf_ctl(self.port), regs::buf::ENABLE | self.extra | regs::buf::width(self.lanes) | regs::buf::translation(entry));
    }
}

/// The level 0 watermark, in 512-byte blocks: what the plane reads in
/// `WM_LATENCY_US` at the mode's rate, plus one (Vol 12's "method 1"),
/// at least 8, at most its buffer less one.
pub(crate) fn watermark(mode: &Mode, blocks: u32) -> u32 {
    let bytes = u64::from(mode.clock_khz) * 4 * WM_LATENCY_US / 1000;
    let wm = bytes.div_ceil(512) + 1;
    (wm.max(8) as u32).min(blocks - 1)
}

impl<R: Registers> Backend for IntelDisplay<R> {
    fn resources(&self) -> &Resources {
        &self.resources
    }

    fn check(&self, state: &State) -> Result<(), Refused> {
        if state.active().count() > 1 {
            return Err(Refused::Hardware("one screen at a time in this step"));
        }
        if !self.core_up && state.active().next().is_some() {
            return Err(Refused::Hardware("the display core is off (a sleep left it so, and it was not started again)"));
        }
        for (pipe, new) in state.crtcs.iter().enumerate() {
            let old = &self.shown.crtcs[pipe];
            // A pipe the laptop's panel is on stays as it is but for its
            // framebuffer.
            if old.active() && *old != *new && !IntelDisplay::<R>::plane_only(old, new) {
                if old.connector.is_some_and(|c| self.outputs[c].kind == ConnectorKind::Edp) {
                    return Err(Refused::Hardware("the laptop's panel keeps the firmware's mode: its power and link are not driven in this step"));
                }
            }
            let Some(fb) = new.framebuffer.filter(|_| new.active()) else { continue };
            if self.memory.stolen_base == 0 || fb.address + fb.bytes() > self.usable() {
                return Err(Refused::Hardware("more than the graphics memory the firmware set aside"));
            }
            if !IntelDisplay::<R>::plane_only(old, new) {
                self.check_modeset(new)?;
            }
        }
        Ok(())
    }

    fn commit(&mut self, _old: &State, new: &State) -> Result<(), Failed> {
        let old = self.shown.clone();
        // What goes off or changes output first; then what comes on.
        for pipe in 0..PIPES {
            let (o, n) = (&old.crtcs[pipe], &new.crtcs[pipe]);
            if o.active() && o != n && !IntelDisplay::<R>::plane_only(o, n) {
                // Off from here on, whatever happens next.
                self.shown.crtcs[pipe] = CrtcState::default();
                self.disable(pipe)?;
            }
        }
        for pipe in 0..PIPES {
            let (o, n) = (&old.crtcs[pipe], &new.crtcs[pipe]);
            if o == n || !n.active() {
                continue;
            }
            if IntelDisplay::<R>::plane_only(o, n) {
                let (Some(mode), Some(fb)) = (n.mode, n.framebuffer) else { continue };
                self.plane_update(pipe, &mode, &fb);
                self.wait_vblank(pipe);
            } else {
                // Undone as far as it went if it fails (`enable`), for
                // `Kms::apply`'s restore.
                self.enable(pipe, n)?;
            }
            self.shown.crtcs[pipe] = *n;
        }
        self.shown = new.clone();
        Ok(())
    }

    fn can_flip(&self) -> bool {
        true
    }

    fn flip(&mut self, crtc: usize, framebuffer: &Framebuffer) -> Result<(), Failed> {
        if framebuffer.address + framebuffer.bytes() > self.usable() {
            return Err(Failed("more than the graphics memory the firmware set aside"));
        }
        self.map(framebuffer.address, framebuffer.bytes());
        // PLANE_SURF alone: latched at the next vertical blank.
        self.registers.write(regs::plane_surf(crtc), framebuffer.address as u32);
        Ok(())
    }

    fn flip_done(&mut self, crtc: usize) -> bool {
        let r = &mut self.registers;
        r.read(regs::plane_surflive(crtc)) & !0xFFF == r.read(regs::plane_surf(crtc)) & !0xFFF
    }
}
