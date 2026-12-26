//! The display engine's registers, as offsets in BAR 0 (GTTMMADR) and
//! their fields - generation 9 (Skylake, Kaby Lake, Coffee Lake, Comet
//! Lake) unless a comment says otherwise.
//!
//! The source is Intel's public Programmer's Reference Manuals (no NDA,
//! 01.org / Intel's site): "Intel Open Source HD Graphics and Intel Iris
//! Plus Graphics Programmer's Reference Manual for the 2015-2016 Intel
//! Core Processors ... (Skylake)", **Volume 2c: Command Reference:
//! Registers** (each register below by the PRM's name, in capitals, so it
//! can be looked up there) and **Volume 12: Display** (the sequences in
//! `modeset.rs`). The Kaby Lake and Coffee Lake volumes repeat these
//! registers unchanged. Generation 11 (Ice Lake) and 12 (Tiger Lake) keep
//! the pipe, transcoder timing, plane and GMBUS registers at the same
//! offsets (their Vol 2c); their clocks and combo PHY ports differ, and
//! are in `combo` below (k217-kms-2), from those generations' volumes.
//!
//! Every number here is unverified on real hardware until a PC runs it
//! (docs/milestones/real-pc-list.md): QEMU has no Intel display engine.

/// A transcoder: makes the timing, and sends it to a port (DDI).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transcoder {
    A,
    B,
    C,
    /// The eDP transcoder (generations 9-11): fed by any pipe, drives DDI A.
    Edp,
}

impl Transcoder {
    pub const ALL: [Transcoder; 4] = [Transcoder::A, Transcoder::B, Transcoder::C, Transcoder::Edp];

    /// The base of its timing registers: TRANS_HTOTAL_A is 0x60000, B
    /// 0x61000, C 0x62000, EDP 0x6F000 (Vol 2c).
    pub const fn base(self) -> u32 {
        match self {
            Transcoder::A => 0x6_0000,
            Transcoder::B => 0x6_1000,
            Transcoder::C => 0x6_2000,
            Transcoder::Edp => 0x6_F000,
        }
    }

    /// The pipe of the same letter; the eDP transcoder has none of its own.
    pub const fn pipe(self) -> Option<usize> {
        match self {
            Transcoder::A => Some(0),
            Transcoder::B => Some(1),
            Transcoder::C => Some(2),
            Transcoder::Edp => None,
        }
    }

    pub const fn for_pipe(pipe: usize) -> Transcoder {
        match pipe {
            0 => Transcoder::A,
            1 => Transcoder::B,
            _ => Transcoder::C,
        }
    }
}

// --- Transcoder timing (Vol 2c TRANS_HTOTAL ... TRANS_VSYNC) -----------
// Each holds two 13-bit numbers, one less than the count: the end in
// 28:16, the start (or the active size) in 12:0.
pub const fn trans_htotal(t: Transcoder) -> u32 {
    t.base()
}
pub const fn trans_hblank(t: Transcoder) -> u32 {
    t.base() + 0x04
}
pub const fn trans_hsync(t: Transcoder) -> u32 {
    t.base() + 0x08
}
pub const fn trans_vtotal(t: Transcoder) -> u32 {
    t.base() + 0x0C
}
pub const fn trans_vblank(t: Transcoder) -> u32 {
    t.base() + 0x10
}
pub const fn trans_vsync(t: Transcoder) -> u32 {
    t.base() + 0x14
}
/// Two numbers, each less one: `high` in 28:16, `low` in 12:0.
pub const fn pair(low: u32, high: u32) -> u32 {
    ((high - 1) & 0x1FFF) << 16 | ((low - 1) & 0x1FFF)
}
/// `pair` read back: (low, high).
pub const fn unpair(value: u32) -> (u32, u32) {
    ((value & 0x1FFF) + 1, (value >> 16 & 0x1FFF) + 1)
}

// --- DisplayPort M/N values (Vol 2c TRANS_DATAM1, TRANS_DATAN1,
// TRANS_LINKM1, TRANS_LINKN1) ------------------------------------------
pub const fn trans_data_m1(t: Transcoder) -> u32 {
    t.base() + 0x30
}
pub const fn trans_data_n1(t: Transcoder) -> u32 {
    t.base() + 0x34
}
pub const fn trans_link_m1(t: Transcoder) -> u32 {
    t.base() + 0x40
}
pub const fn trans_link_n1(t: Transcoder) -> u32 {
    t.base() + 0x44
}
/// TRANS_DATAM1's transfer unit size, less one, in 30:25: 64 bytes.
pub const DATA_M_TU_64: u32 = 63 << 25;

/// TRANS_DDI_FUNC_CTL (Vol 2c): what the transcoder sends, and where.
pub const fn trans_ddi_func_ctl(t: Transcoder) -> u32 {
    t.base() + 0x400
}
pub mod ddi_func {
    pub const ENABLE: u32 = 1 << 31;
    /// The DDI, 30:28 (0 = A ... 4 = E) on generations 9-11.
    pub const fn port(port: u8) -> u32 {
        (port as u32 & 7) << 28
    }
    pub const PORT_MASK: u32 = 7 << 28;
    /// What is sent, 26:24.
    pub const MODE_HDMI: u32 = 0 << 24;
    pub const MODE_DVI: u32 = 1 << 24;
    pub const MODE_DP_SST: u32 = 2 << 24;
    pub const MODE_DP_MST: u32 = 3 << 24;
    pub const MODE_MASK: u32 = 7 << 24;
    /// Bits per colour, 22:20: 0 is 8.
    pub const BPC_8: u32 = 0 << 20;
    /// The syncs' polarity: set, active high.
    pub const VSYNC_HIGH: u32 = 1 << 17;
    pub const HSYNC_HIGH: u32 = 1 << 16;
    /// The eDP transcoder's input, 14:12: 0 pipe A (always on), 4 pipe
    /// A, 5 pipe B, 6 pipe C.
    pub const EDP_INPUT_MASK: u32 = 7 << 12;
    /// DisplayPort's lanes, less one, 3:1.
    pub const fn lanes(lanes: u8) -> u32 {
        ((lanes as u32 - 1) & 7) << 1
    }
    pub const LANES_MASK: u32 = 7 << 1;
}

/// TRANS_MSA_MISC (Vol 2c): the DisplayPort main stream attributes' MISC
/// byte - sync clock (bit 0) and 8 bits per colour, RGB (1 in 7:5).
pub const fn trans_msa_misc(t: Transcoder) -> u32 {
    t.base() + 0x410
}
pub const MSA_MISC_8BPC_RGB: u32 = 1 << 5 | 1;

/// TRANS_CONF (Vol 2c; PIPECONF of older parts): 0x70008 for A, B 0x71008,
/// C 0x72008, EDP 0x7F008.
pub const fn trans_conf(t: Transcoder) -> u32 {
    t.base() + 0x1_0008
}
pub const TRANS_CONF_ENABLE: u32 = 1 << 31;
/// Read only: the transcoder is running.
pub const TRANS_CONF_STATE: u32 = 1 << 30;

/// TRANS_CLK_SEL (Vol 2c): which DDI's clock a transcoder A-C runs from
/// - 31:29, the DDI's number plus one; 0 none. None for the eDP
/// transcoder: it has no such register, and always runs from DDI A's.
pub const fn trans_clk_sel(t: Transcoder) -> Option<u32> {
    match t {
        Transcoder::Edp => None,
        _ => Some(0x4_6140 + 4 * (t as u32)),
    }
}
pub const fn clk_sel_port(port: u8) -> u32 {
    (port as u32 + 1) << 29
}

// --- Pipes (Vol 2c) -----------------------------------------------------
const fn pipe_offset(pipe: usize) -> u32 {
    0x1000 * pipe as u32
}
/// PIPE_SRCSZ: the picture's size before any scaler, (width-1) in 28:16,
/// (height-1) in 11:0.
pub const fn pipe_srcsz(pipe: usize) -> u32 {
    0x6_001C + pipe_offset(pipe)
}
/// PIPE_MISC: dithering and the pipe's bits per colour (7:5, 0 = 8).
pub const fn pipe_misc(pipe: usize) -> u32 {
    0x7_0030 + pipe_offset(pipe)
}
pub const PIPE_MISC_8BPC: u32 = 0;
/// PIPE_FRMCNT: the frame counter, one more at every vertical blank.
pub const fn pipe_frmcnt(pipe: usize) -> u32 {
    0x7_0040 + pipe_offset(pipe)
}
/// PS_CTRL: a pipe's two scalers (0x68180 and 0x68280 for pipe A; 0x800
/// further on per pipe). The firmware may leave one on to show its mode
/// on a panel of another size.
pub const fn ps_ctrl(pipe: usize, scaler: usize) -> u32 {
    0x6_8180 + 0x800 * pipe as u32 + 0x100 * scaler as u32
}
pub const PS_ENABLE: u32 = 1 << 31;
/// PS_WIN_SZ: the scaler's output window.
pub const fn ps_win_sz(pipe: usize, scaler: usize) -> u32 {
    ps_ctrl(pipe, scaler) + 0x70
}

// --- The primary plane: plane 1 of each pipe (Vol 2c PLANE_*_1_A ...) ---
const fn plane1(pipe: usize, offset: u32) -> u32 {
    0x7_0180 + pipe_offset(pipe) + offset
}
pub const fn plane_ctl(pipe: usize) -> u32 {
    plane1(pipe, 0x00)
}
pub const fn plane_stride(pipe: usize) -> u32 {
    plane1(pipe, 0x08)
}
pub const fn plane_pos(pipe: usize) -> u32 {
    plane1(pipe, 0x0C)
}
pub const fn plane_size(pipe: usize) -> u32 {
    plane1(pipe, 0x10)
}
/// PLANE_SURF: the surface's graphics address. Writing it arms the
/// plane's double-buffered registers: all take effect at the next
/// vertical blank (Vol 12, "Plane ... double buffered").
pub const fn plane_surf(pipe: usize) -> u32 {
    plane1(pipe, 0x1C)
}
pub const fn plane_offset(pipe: usize) -> u32 {
    plane1(pipe, 0x24)
}
/// PLANE_SURFLIVE: the address being scanned out now - equal to
/// PLANE_SURF once a flip has happened.
pub const fn plane_surflive(pipe: usize) -> u32 {
    plane1(pipe, 0x2C)
}
/// PLANE_WM: watermark level `level` (0-7).
pub const fn plane_wm(pipe: usize, level: usize) -> u32 {
    plane1(pipe, 0xC0 + 4 * level as u32)
}
/// PLANE_WM_TRANS: the transition watermark.
pub const fn plane_wm_trans(pipe: usize) -> u32 {
    plane1(pipe, 0xE8)
}
/// PLANE_BUF_CFG: the plane's share of the data buffer (DDB) - its end
/// block in 25:16, its start in 9:0.
pub const fn plane_buf_cfg(pipe: usize) -> u32 {
    plane1(pipe, 0xFC)
}
/// CUR_BUF_CFG: the cursor's share.
pub const fn cur_buf_cfg(pipe: usize) -> u32 {
    0x7_017C + pipe_offset(pipe)
}
pub mod plane {
    pub const ENABLE: u32 = 1 << 31;
    /// Source pixel format, 27:24: 4 is RGB 8:8:8:8 - with the RGB order
    /// bit (20) clear, blue in the lowest byte: TheTaaJ's xRGB.
    pub const FORMAT_XRGB8888: u32 = 4 << 24;
    pub const FORMAT_MASK: u32 = 0xF << 24;
    pub const ORDER_RGBX: u32 = 1 << 20;
    /// Tiling, 12:10: 0 linear.
    pub const TILING_MASK: u32 = 7 << 10;
    /// PLANE_STRIDE counts 64-byte units for a linear surface.
    pub const STRIDE_UNIT: u32 = 64;
    /// A linear surface's address alignment (Vol 2c PLANE_SURF: 256 KiB
    /// for linear memory on generation 9).
    pub const LINEAR_ALIGN: u64 = 256 * 1024;
    /// PLANE_WM: enabled, and the blocks in 9:0.
    pub const WM_ENABLE: u32 = 1 << 31;
    /// The largest surface: 8192 wide, 4096 high (Vol 12, "Plane
    /// capability": linear 8K wide).
    pub const MAX_WIDTH: u32 = 8192;
    pub const MAX_HEIGHT: u32 = 4096;
}

/// The data buffer (DDB) all planes share: 896 blocks of 512 bytes on
/// generation 9's desktop and laptop parts (Vol 12, "Display Buffer").
pub const DDB_BLOCKS: u32 = 896;
/// The blocks the cursor keeps at the top of a pipe's share.
pub const CURSOR_BLOCKS: u32 = 8;

// --- Ports: DDI A-E (Vol 2c DDI_BUF_CTL, DP_TP_CTL, DDI_AUX_CTL) -------
const fn port_offset(port: u8) -> u32 {
    0x100 * port as u32
}
pub const fn ddi_buf_ctl(port: u8) -> u32 {
    0x6_4000 + port_offset(port)
}
pub mod buf {
    pub const ENABLE: u32 = 1 << 31;
    /// Which DDI_BUF_TRANS entry (the voltage swing and pre-emphasis),
    /// 27:24.
    pub const fn translation(entry: u8) -> u32 {
        (entry as u32 & 0xF) << 24
    }
    /// Read only: the buffer is idle.
    pub const IDLE: u32 = 1 << 7;
    /// The port's lanes in reverse order (the board wires them so; the
    /// VBT says it): set by the firmware at boot, lost in a sleep.
    pub const PORT_REVERSAL: u32 = 1 << 16;
    /// DDI A drives four lanes (DDI E then none): set by the firmware.
    pub const A_4_LANES: u32 = 1 << 4;
    /// DisplayPort's lanes, less one, 3:1.
    pub const fn width(lanes: u8) -> u32 {
        ((lanes as u32 - 1) & 7) << 1
    }
    /// The translation entry HDMI uses on generation 9 (Vol 12, "DDI
    /// Buffer": entries 0-8 are DisplayPort's levels, 9 HDMI's).
    pub const HDMI_ENTRY: u8 = 9;
}
pub const fn dp_tp_ctl(port: u8) -> u32 {
    0x6_4040 + port_offset(port)
}
pub mod tp {
    pub const ENABLE: u32 = 1 << 31;
    pub const ENHANCED_FRAMING: u32 = 1 << 18;
    /// The pattern sent, 10:8.
    pub const PATTERN_1: u32 = 0 << 8;
    pub const PATTERN_2: u32 = 1 << 8;
    pub const IDLE: u32 = 2 << 8;
    pub const NORMAL: u32 = 3 << 8;
    /// Training pattern 3, for equalization where the sink can take it
    /// (DP 1.2's TPS3; i915's DP_TP_CTL_LINK_TRAIN_PAT3).
    pub const PATTERN_3: u32 = 4 << 8;
    pub const PATTERN_MASK: u32 = 7 << 8;
}
pub const fn dp_tp_status(port: u8) -> u32 {
    0x6_4044 + port_offset(port)
}
/// DP_TP_STATUS: the idle patterns have been sent (not on DDI A).
pub const TP_STATUS_IDLE_DONE: u32 = 1 << 25;

/// DDI_AUX_CTL: a DisplayPort AUX transaction's control; its 20 bytes of
/// data are the five DDI_AUX_DATA registers after it, the first byte in
/// each register's top byte.
pub const fn aux_ctl(port: u8) -> u32 {
    0x6_4010 + port_offset(port)
}
pub const fn aux_data(port: u8, word: usize) -> u32 {
    aux_ctl(port) + 4 + 4 * word as u32
}
pub mod aux {
    pub const SEND_BUSY: u32 = 1 << 31;
    pub const DONE: u32 = 1 << 30;
    pub const INTERRUPT: u32 = 1 << 29;
    pub const TIMEOUT: u32 = 1 << 28;
    /// The timeout, 27:26: 3 is 1600 us, the longest.
    pub const TIMEOUT_1600US: u32 = 3 << 26;
    pub const RECEIVE_ERROR: u32 = 1 << 25;
    /// The message's size in bytes, 24:20.
    pub const fn size(bytes: usize) -> u32 {
        (bytes as u32 & 0x1F) << 20
    }
    pub const fn size_of(value: u32) -> usize {
        (value >> 20 & 0x1F) as usize
    }
    /// The fast wake and precharge sync pulses, 9:5 and 4:0: 32 each,
    /// less one (Vol 2c DDI_AUX_CTL, generation 9).
    pub const SYNC_PULSES_32: u32 = 31 << 5 | 31;
    /// The status bits a new transaction clears by writing them.
    pub const CLEAR: u32 = DONE | TIMEOUT | RECEIVE_ERROR;
}

/// SFUSE_STRAP (Vol 2c): which of DDI B-D the board has connected.
pub const SFUSE_STRAP: u32 = 0xC_2014;
pub const fn strap_present(port: u8) -> u32 {
    match port {
        1 => 1 << 2,
        2 => 1 << 1,
        3 => 1 << 0,
        _ => 0,
    }
}

// --- Power wells (Vol 2c PWR_WELL_CTL2, the driver's request) -----------
pub const PWR_WELL_CTL2: u32 = 0x4_5404;
/// Well `index`'s request bit (its state is the bit below it). Power
/// well 2 is 15 (pipes B and C, transcoders A-C, DDI B-D's logic); the
/// DDIs' I/O: 1 for A and E, 2-4 for B-D.
pub const fn well_request(index: u32) -> u32 {
    2 << (2 * index)
}
pub const fn well_state(index: u32) -> u32 {
    1 << (2 * index)
}
pub const WELL_2: u32 = 15;
pub const fn well_ddi_io(port: u8) -> u32 {
    match port {
        0 | 4 => 1,
        p => 1 + p as u32,
    }
}

/// CDCLK_CTL (Vol 2c): the display's core clock - 10:0 is (MHz * 2) - 2.
/// No pipe's pixel clock may be above it.
pub const CDCLK_CTL: u32 = 0x4_6000;
pub const fn cdclk_khz(value: u32) -> u32 {
    ((value & 0x7FF) + 2) * 500
}

// --- Display PLLs (Vol 2c DPLL_CTRL1, DPLL_CTRL2, DPLL_STATUS,
// DPLL1_CFGCR1/2 ..., LCPLL2_CTL, WRPLL_CTL1/2) ---------------------------
pub const DPLL_CTRL1: u32 = 0x6_C058;
pub const DPLL_CTRL2: u32 = 0x6_C05C;
pub const DPLL_STATUS: u32 = 0x6_C060;
pub mod dpll {
    /// DPLL_CTRL1's six bits for PLL `id`: override (0), link rate (3:1),
    /// SSC (4), HDMI mode (5).
    pub const fn shift(id: u8) -> u32 {
        6 * id as u32
    }
    pub const fn mask(id: u8) -> u32 {
        0x3F << shift(id)
    }
    pub const fn ctrl1(id: u8, link_rate: u32, hdmi: bool) -> u32 {
        (1 | (link_rate & 7) << 1 | (hdmi as u32) << 5) << shift(id)
    }
    /// DPLL_STATUS: PLL `id` locked.
    pub const fn locked(id: u8) -> u32 {
        1 << (8 * id as u32)
    }
    /// DPLL_CTRL2, for DDI `port`: its clock off (15 + port), which PLL
    /// (2 bits at 3*port + 1) and that choice made by software (3*port).
    pub const fn clock_off(port: u8) -> u32 {
        1 << (15 + port as u32)
    }
    pub const fn select(port: u8, id: u8) -> u32 {
        (id as u32) << (3 * port as u32 + 1)
    }
    pub const fn select_mask(port: u8) -> u32 {
        3 << (3 * port as u32 + 1)
    }
    pub const fn select_override(port: u8) -> u32 {
        1 << (3 * port as u32)
    }
    /// The enable register of PLL `id` 1-3: LCPLL2_CTL, WRPLL_CTL1,
    /// WRPLL_CTL2 (bit 31). PLL 0 is the core clock's - never turned
    /// off here.
    pub const fn enable(id: u8) -> u32 {
        match id {
            1 => 0x4_6014,
            2 => 0x4_6040,
            _ => 0x4_6060,
        }
    }
    pub const ENABLE: u32 = 1 << 31;
    /// DPLLn_CFGCR1 and _CFGCR2 of PLL `id` 1-3: an HDMI clock's DCO
    /// frequency and its dividers.
    pub const fn cfgcr1(id: u8) -> u32 {
        0x6_C040 + 8 * (id as u32 - 1)
    }
    pub const fn cfgcr2(id: u8) -> u32 {
        0x6_C044 + 8 * (id as u32 - 1)
    }
}

// --- GMBUS: the display's I2C controller, for a monitor's EDID over DDC
// (Vol 2c GMBUS0-GMBUS5) ----------------------------------------------------
pub const GMBUS0: u32 = 0xC_5100;
pub const GMBUS1: u32 = 0xC_5104;
pub const GMBUS2: u32 = 0xC_5108;
pub const GMBUS3: u32 = 0xC_510C;
pub const GMBUS4: u32 = 0xC_5110;
pub mod gmbus {
    /// GMBUS0: the pin pair, 2:0; the rate, 10:8 (0 = 100 kHz).
    pub const RATE_100K: u32 = 0 << 8;
    /// GMBUS1.
    pub const SW_CLR_INT: u32 = 1 << 31;
    pub const SW_RDY: u32 = 1 << 30;
    pub const ENABLE_TIMEOUT: u32 = 1 << 29;
    /// The bus cycle, 27:25: a STOP at the end, after an index (the
    /// register byte, 15:8) written first.
    pub const CYCLE_STOP: u32 = 4 << 25;
    pub const CYCLE_INDEX: u32 = 1 << 26;
    pub const CYCLE_WAIT: u32 = 1 << 25;
    pub const fn count(bytes: u32) -> u32 {
        (bytes & 0x1FF) << 16
    }
    pub const fn index(byte: u8) -> u32 {
        (byte as u32) << 8
    }
    pub const fn address(seven_bit: u8, read: bool) -> u32 {
        (seven_bit as u32) << 1 | read as u32
    }
    /// GMBUS2.
    pub const IN_USE: u32 = 1 << 15;
    pub const HW_WAIT_PHASE: u32 = 1 << 14;
    pub const STALL_TIMEOUT: u32 = 1 << 13;
    pub const HW_RDY: u32 = 1 << 11;
    pub const NAK: u32 = 1 << 10;
    pub const ACTIVE: u32 = 1 << 9;
}

/// GFX_FLSH_CNTL (Vol 2c): written 1, the GTT's TLBs are flushed - after
/// the GTT's entries change.
pub const GFX_FLSH_CNTL: u32 = 0x10_1008;
/// The GTT's place in BAR 0 on generation 8 and later: its upper half,
/// from 8 MiB (Vol 2c, "GTTMMADR").
pub const GTT_OFFSET: u32 = 8 << 20;
/// A GTT entry: 64 bits, the page's address with bit 0 (present).
pub const GTT_PRESENT: u64 = 1;

// --- The display core's start (k217-kms-2): what must be on before any
// pipe - Vol 12 (generation 9), "Sequences to Initialize Display":
// the PCH reset handshake, power well 1 and the misc I/O, the core
// clock's PLL (DPLL0) and the core clock, and the data buffer. After an
// S3 sleep all of it is off; the firmware does not start it again. ------

/// NDE_RSTWRN_OPT: the north display's reset warning to the PCH - on, so
/// a display reset is handshaken (step 1).
pub const NDE_RSTWRN_OPT: u32 = 0x4_6408;
pub const RST_PCH_HANDSHAKE_ENABLE: u32 = 1 << 4;
/// PWR_WELL_CTL2's power well 1 (request bit 29) and misc I/O (bit 1),
/// generation 9: `well_request`'s indices.
pub const WELL_1: u32 = 14;
pub const WELL_MISC_IO: u32 = 0;
/// FUSE_STATUS: the fuses downloaded (31), and power gate `pg`'s
/// distribution done (27 - pg) - waited for after its well comes on.
pub const FUSE_STATUS: u32 = 0x4_2000;
pub const FUSE_DOWNLOAD_DONE: u32 = 1 << 31;
pub const fn fuse_pg_done(pg: u32) -> u32 {
    1 << (27 - pg)
}
/// LCPLL1_CTL: DPLL0, the core clock's PLL, generation 9 - on (31),
/// locked (30, read only). On generations 11-12 the same offset is
/// DPLL0_ENABLE, a port PLL (`combo`).
pub const LCPLL1_CTL: u32 = 0x4_6010;
pub const PLL_ENABLE: u32 = 1 << 31;
pub const PLL_LOCK: u32 = 1 << 30;
/// DPLL0's link rate in DPLL_CTRL1 when the core clock's VCO is 8100 MHz:
/// 810 MHz (code 2) - Vol 12, "CDCLK PLL enable sequence".
pub const DPLL0_LINK_810: u32 = 2;
/// CDCLK_CTL's frequency select, 27:26 (generation 9, VCO 8100 MHz):
/// 0 450 MHz, 1 540, 2 337.5, 3 675.
pub const fn cdclk_select(khz: u32) -> u32 {
    let code = match khz {
        450_000 => 0,
        540_000 => 1,
        337_500 => 2,
        _ => 3,
    };
    code << 26
}
/// CDCLK_CTL's decimal field for `khz`: (MHz * 2) - 2 (`cdclk_khz`'s
/// inverse).
pub const fn cdclk_decimal(khz: u32) -> u32 {
    (khz / 500 - 2) & 0x7FF
}
/// SKL_DFSM (Vol 2c "DFSM"): the fuses - the highest core clock this part
/// may run, 24:23: 0 675 MHz, 1 540, 2 450, 3 337.5.
pub const DFSM: u32 = 0x5_1000;
pub const fn dfsm_cdclk_max(value: u32) -> u32 {
    match value >> 23 & 3 {
        0 => 675_000,
        1 => 540_000,
        2 => 450_000,
        _ => 337_500,
    }
}
/// The voltage the power controller is asked for with a core clock
/// (Vol 12, "CDCLK change sequence": 0 for 337.5 MHz, 1 for 450, 2 for
/// 540, 3 for 675).
pub const fn cdclk_voltage(khz: u32) -> u32 {
    match khz {
        675_000 => 3,
        540_000 => 2,
        450_000 => 1,
        _ => 0,
    }
}
/// DBUF_CTL (DBUF_CTL_S1 from generation 11): the data buffer's power -
/// request (31), state (30, read only).
pub const DBUF_CTL: u32 = 0x4_5008;
pub const DBUF_POWER_REQUEST: u32 = 1 << 31;
pub const DBUF_POWER_STATE: u32 = 1 << 30;
/// The power controller's mailbox (Vol 2c GEN6_PCODE_MAILBOX, _DATA,
/// _DATA1): a command with READY (31) set, answered when the controller
/// clears it.
pub const PCODE_MAILBOX: u32 = 0x13_8124;
pub const PCODE_DATA: u32 = 0x13_8128;
pub const PCODE_DATA1: u32 = 0x13_812C;
pub const PCODE_READY: u32 = 1 << 31;
/// The core clock's command (Vol 12 "CDCLK change sequence"): data 3 asks
/// to prepare for a change, answered with bit 0 set when ready; then the
/// new voltage level.
pub const PCODE_CDCLK_CONTROL: u32 = 0x7;
pub const PCODE_CDCLK_PREPARE: u32 = 0x3;
pub const PCODE_CDCLK_READY: u32 = 0x1;
/// CDCLK_PLL_ENABLE (generations 11-12): the core clock's own PLL - on
/// (31), locked (30). Read here only, to know whether the core is up.
pub const CDCLK_PLL_ENABLE: u32 = 0x4_6070;
/// Power wells 1-4's indices on generations 11-12 (PWR_WELL_CTL2's
/// request bits 1, 3, 5, 7). Well n is power gate n: its fuses'
/// distribution is `fuse_pg_done(n)`. Which pipes need which:
/// `IntelDisplay::pipe_wells_on`.
pub const WELL_1_ICL: u32 = 0;
pub const WELL_2_ICL: u32 = 1;
pub const WELL_3_ICL: u32 = 2;
pub const WELL_4_ICL: u32 = 3;

// --- A laptop's panel (k217-kms-2): the PCH's panel power sequencer and
// backlight PWM (Vol 2c PP_STATUS, PP_CONTROL, PP_ON_DELAYS,
// PP_OFF_DELAYS, PP_DIVISOR, BLC_PWM_PCH_CTL1/2 - Sunrise Point, the PCH
// of generation 9) ----------------------------------------------------------
pub const PP_STATUS: u32 = 0xC_7200;
pub mod pp {
    /// PP_STATUS: the panel is powered (31); the sequence in progress
    /// (29:28, 0 none); the power cycle delay running (27).
    pub const ON: u32 = 1 << 31;
    pub const SEQUENCE_MASK: u32 = 3 << 28;
    pub const CYCLE_DELAY_ACTIVE: u32 = 1 << 27;
    /// PP_CONTROL: the write-protect key that unlocks the sequencer's
    /// registers (31:16), the power target on (0), power down on reset
    /// (1), the backlight on (2), VDD forced on (3).
    pub const UNLOCK: u32 = 0xABCD << 16;
    pub const KEY_MASK: u32 = 0xFFFF << 16;
    pub const TARGET_ON: u32 = 1 << 0;
    pub const RESET: u32 = 1 << 1;
    pub const BACKLIGHT: u32 = 1 << 2;
    pub const FORCE_VDD: u32 = 1 << 3;
    /// The eDP specification's longest delays, used when the sequencer's
    /// have been lost (an S3 sleep resets them): PP_ON_DELAYS' power up
    /// (T1+T3, 28:16) and power on to backlight (T8, 12:0), PP_OFF_DELAYS'
    /// power down (T10) and backlight off (T9), in 100 us units; the power
    /// cycle (T12) in 100 ms units plus one (i915 writes "delay + 1") -
    /// PP_DIVISOR's 4:0 on Sunrise Point, PP_CONTROL's 8:4 on Cannon Point.
    pub const ON_DELAYS: u32 = 2100 << 16 | 500;
    pub const OFF_DELAYS: u32 = 5000 << 16 | 2000;
    pub const CYCLE_500MS: u32 = 6;
    pub const CNP_CYCLE_SHIFT: u32 = 4;
    pub const CNP_CYCLE_MASK: u32 = 0x1F << CNP_CYCLE_SHIFT;
    /// PP_DIVISOR's reference divider, 31:8 (Sunrise Point): the 24 MHz
    /// raw clock's MHz x 100 / 2, less one.
    pub const REFERENCE_24MHZ: u32 = (100 * 24 / 2 - 1) << 8;
    /// How long the panel may take to power up or down (T1+T3, T10, with
    /// the power cycle before): well over the spec's 210 + 500 ms.
    pub const WAIT_US: u64 = 1_500_000;
    /// How long a panel's AUX may take to answer after VDD (T3).
    pub const VDD_US: u32 = 200_000;
}
pub const PP_CONTROL: u32 = 0xC_7204;
pub const PP_ON_DELAYS: u32 = 0xC_7208;
pub const PP_OFF_DELAYS: u32 = 0xC_720C;
/// Sunrise Point only: Cannon Point has no PP_DIVISOR.
pub const PP_DIVISOR: u32 = 0xC_7210;
/// BLC_PWM_PCH_CTL1: the backlight PWM on (31). BLC_PWM_PCH_CTL2: its
/// period (31:16) and duty cycle (15:0), in PWM clocks (the 24 MHz raw
/// clock / 16 on Sunrise Point).
pub const BLC_PWM_PCH_CTL1: u32 = 0xC_8250;
pub const BLC_PWM_PCH_CTL2: u32 = 0xC_8254;
pub const BLC_PWM_ENABLE: u32 = 1 << 31;
/// A 200 Hz PWM (24 MHz / 16 / 200) at full duty: what the backlight is
/// given when its period was lost (Sunrise Point).
pub const BLC_PERIOD_200HZ: u32 = 7500;
/// Cannon Point's PWM: its period and its duty, whole raw clocks, 32 bits
/// each (CTL1, at BLC_PWM_PCH_CTL1's place, keeps its enable in 31).
pub const CNP_BLC_PWM_FREQ: u32 = 0xC_8254;
pub const CNP_BLC_PWM_DUTY: u32 = 0xC_8258;
/// Cannon Point's raw clock from SFUSE_STRAP: 24 MHz with bit 8 set,
/// else 19.2 MHz.
pub const SFUSE_STRAP_RAW_24MHZ: u32 = 1 << 8;
pub const fn cnp_rawclk_khz(strap: u32) -> u32 {
    if strap & SFUSE_STRAP_RAW_24MHZ != 0 {
        24_000
    } else {
        19_200
    }
}

// --- Generations 11 and 12's combo PHY ports (k217-kms-2): Ice Lake's and
// Tiger Lake's Vol 2c ("DPLL_ENABLE", "DPLL_CFGCR0", "DPLL_CFGCR1",
// "DPCLKA_CFGCR0", "PWR_WELL_CTL_DDI", "PWR_WELL_CTL_AUX",
// "PORT_CL_DW10", "DP_TP_CTL", "TRANS_CLK_SEL", "DSSM") and Vol 12
// ("Combo PHY DPLL programming", "DisplayPort/HDMI enable sequence") ------
pub mod combo {
    /// DPLL0_ENABLE / DPLL1_ENABLE: on (31), locked (30), the PLL's power
    /// requested (27) and on (26).
    pub const fn dpll_enable(pll: u8) -> u32 {
        0x4_6010 + 4 * pll as u32
    }
    pub const POWER_ENABLE: u32 = 1 << 27;
    pub const POWER_STATE: u32 = 1 << 26;
    /// The two combo PLLs.
    pub const PLLS: u8 = 2;
    /// DPLLn_CFGCR0 and _CFGCR1: Ice Lake's at 0x164000, Tiger Lake's at
    /// 0x164284, 8 bytes apart.
    pub const fn cfgcr0(tiger_lake: bool, pll: u8) -> u32 {
        (if tiger_lake { 0x16_4284 } else { 0x16_4000 }) + 8 * pll as u32
    }
    pub const fn cfgcr1(tiger_lake: bool, pll: u8) -> u32 {
        cfgcr0(tiger_lake, pll) + 4
    }
    /// DPCLKA_CFGCR0: which combo PLL clocks DDI `port` (2 bits at 2 *
    /// port), and that port's clock off (A 10, B 11, C 24).
    pub const DPCLKA_CFGCR0: u32 = 0x16_4280;
    pub const fn clock_select(port: u8, pll: u8) -> u32 {
        (pll as u32 & 3) << (2 * port as u32)
    }
    pub const fn clock_select_mask(port: u8) -> u32 {
        3 << (2 * port as u32)
    }
    pub const fn clock_off(port: u8) -> u32 {
        match port {
            0 => 1 << 10,
            1 => 1 << 11,
            _ => 1 << 24,
        }
    }
    /// DSSM: the display's reference clock, 31:29 - 0 24 MHz, 1 19.2, 2
    /// 38.4 (which the PLLs take halved).
    pub const DSSM: u32 = 0x5_1004;
    pub const fn reference_khz(dssm: u32) -> u32 {
        match dssm >> 29 & 7 {
            1 | 2 => 19_200,
            _ => 24_000,
        }
    }
    /// PWR_WELL_CTL_DDI2 and PWR_WELL_CTL_AUX2: a port's I/O and AUX power,
    /// request 2n + 1, state 2n (`super::well_request(port)`).
    pub const PWR_WELL_CTL_DDI2: u32 = 0x4_5454;
    pub const PWR_WELL_CTL_AUX2: u32 = 0x4_5444;
    /// PORT_CL_DW10 of the combo PHY of DDI `port`: its lanes' static power
    /// down, 7:4 (a set bit powers lane 0-3 down).
    pub const fn port_cl_dw10(port: u8) -> u32 {
        let base = match port {
            0 => 0x16_2000,
            1 => 0x6_C000,
            _ => 0x16_0000,
        };
        base + 0x28
    }
    pub const LANES_DOWN_MASK: u32 = 0xF << 4;
    /// The lanes powered down for a width: lanes 1-3 for one, 2-3 for
    /// two - or, with the port's lanes reversed (DDI_BUF_CTL's
    /// PORT_REVERSAL), the link's lane 0 is the PHY's lane 3, so 0-2 for
    /// one and 0-1 for two (i915's intel_combo_phy_power_up_lanes:
    /// PWR_DOWN_LN_2_1_0, PWR_DOWN_LN_1_0; k217-kms-2's second review:
    /// a reversed narrow link powered its own lanes down).
    pub const fn lanes_down(lanes: u8, reversed: bool) -> u32 {
        match (lanes, reversed) {
            (1, false) => 0xE << 4,
            (2, false) => 0xC << 4,
            (1, true) => 0x7 << 4,
            (2, true) => 0x3 << 4,
            _ => 0,
        }
    }
    /// Tiger Lake's DP_TP_CTL and DP_TP_STATUS belong to the transcoder:
    /// 0x60540 and 0x60544 for A, 0x1000 apart.
    pub const fn tgl_dp_tp_ctl(transcoder: u32) -> u32 {
        0x6_0540 + 0x1000 * transcoder
    }
    pub const fn tgl_dp_tp_status(transcoder: u32) -> u32 {
        tgl_dp_tp_ctl(transcoder) + 4
    }
    /// The data buffer's first slice, the one on after the core's start:
    /// 1024 blocks (Vol 12, "Display Buffer", generations 11-12).
    pub const DDB_BLOCKS: u32 = 1024;
    /// HDMI without scrambling: a TMDS clock up to 340 MHz.
    pub const HDMI_MAX_KHZ: u32 = 340_000;
}
