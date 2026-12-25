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
//! offsets (their Vol 2c); their clocks and ports differ and are not
//! written here (`Generation::modeset`).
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
/// - 31:29, the DDI's number plus one; 0 none. (The eDP transcoder always
/// runs from DDI A's.)
pub const fn trans_clk_sel(t: Transcoder) -> u32 {
    0x4_6140 + 4 * (t as u32)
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
