//! Generation 9's display clocks (Vol 12, "Display PLLs"; Vol 2c
//! DPLL_CTRL1, DPLLn_CFGCR1, DPLLn_CFGCR2).
//!
//! A DisplayPort link runs at one of a few fixed rates, chosen by a code
//! in DPLL_CTRL1. HDMI needs the pixel clock itself (TMDS: the bit clock
//! is ten times it, the PLL's "AFE clock" five times it), made by a
//! WRPLL: a DCO near one of three central frequencies (8400, 9000 or
//! 9600 MHz, within +1% / -6%) divided by P = P0 * P1 * P2, the DCO's
//! frequency given to the PLL in units of its 24 MHz reference - an
//! integer part and a 15-bit fraction. The PRM's procedure: try every
//! divider the PLL can make, keep the one whose DCO is nearest a central
//! frequency (in hundredths of a percent), even dividers before odd ones.

/// A DisplayPort link rate: the per-lane symbol clock in kHz (a lane
/// carries one byte per symbol clock after 8b/10b), and its DPLL_CTRL1 code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkRate {
    pub symbol_khz: u32,
    pub code: u32,
    /// DPCD's LINK_BW_SET value: the rate in 0.27 Gbps units.
    pub bw_code: u8,
}

/// RBR, HBR and HBR2 (1.62, 2.7, 5.4 Gbps): DPLL_CTRL1's codes 2, 1 and
/// 0 (the PLL's VCO 810, 1350, 2700 MHz).
pub const RBR: LinkRate = LinkRate { symbol_khz: 162_000, code: 2, bw_code: 0x06 };
pub const HBR: LinkRate = LinkRate { symbol_khz: 270_000, code: 1, bw_code: 0x0A };
pub const HBR2: LinkRate = LinkRate { symbol_khz: 540_000, code: 0, bw_code: 0x14 };
/// From slowest: the first that carries a mode is used.
pub const RATES: [LinkRate; 3] = [RBR, HBR, HBR2];

/// The rate DPCD's MAX_LINK_RATE names, if one of these.
pub fn rate_for_bw_code(code: u8) -> Option<LinkRate> {
    RATES.iter().copied().find(|rate| rate.bw_code == code)
}

/// An HDMI clock's WRPLL settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wrpll {
    /// The DCO's frequency in Hz.
    pub dco_hz: u64,
    /// Its central frequency, MHz: 8400, 9000 or 9600.
    pub central_mhz: u32,
    pub p0: u32,
    pub p1: u32,
    pub p2: u32,
    /// DPLLn_CFGCR2's codes for P0 (PDIV), P2 (KDIV) and the central
    /// frequency, from the tables below.
    pdiv: u32,
    kdiv: u32,
    central_code: u32,
}

/// The reference clock: 24 MHz.
const REFERENCE_HZ: u64 = 24_000_000;
/// The central frequencies (MHz) and their DPLLn_CFGCR2 codes (1:0).
const CENTRALS: [(u32, u32); 3] = [(8400, 3), (9000, 1), (9600, 0)];

/// P0 for a PDIV code (DPLLn_CFGCR2 4:2): 1, 2, 3 or 7 - there is no 5.
/// 0 for a code the hardware does not have.
pub const fn p0_of(pdiv: u32) -> u32 {
    match pdiv {
        0 => 1,
        1 => 2,
        2 => 3,
        4 => 7,
        _ => 0,
    }
}

/// P2 for a KDIV code (DPLLn_CFGCR2 6:5): 5, 2, 3 or 1.
pub const fn p2_of(kdiv: u32) -> u32 {
    match kdiv {
        0 => 5,
        1 => 2,
        2 => 3,
        3 => 1,
        _ => 0,
    }
}

/// The dividers a WRPLL makes (Vol 12), even then odd, each as (P, PDIV
/// code, P1, KDIV code) with P = P0 * P1 * P2 - the factoring the PRM
/// (and Linux's skl_wrpll_get_multipliers) gives. Divider 5 is not here:
/// the factoring gives it P0 5, which PDIV cannot say (written as PDIV 7
/// it divided by 7: 340 MHz came out as 243), and no other factoring of
/// 5 is one the PRM or Linux uses - so the clocks only it makes, about
/// 323-395 MHz, are refused.
pub const DIVIDERS: [(u32, u32, u32, u32); 42] = [
    (4, 1, 1, 1), (6, 1, 1, 2), (8, 1, 2, 1), (10, 1, 1, 0), (12, 1, 3, 1), (14, 4, 1, 1), (16, 1, 4, 1), (18, 2, 3, 1),
    (20, 1, 5, 1), (24, 1, 6, 1), (28, 1, 7, 1), (30, 2, 5, 1), (32, 1, 8, 1), (36, 1, 9, 1), (40, 1, 10, 1), (42, 2, 7, 1),
    (44, 1, 11, 1), (48, 1, 12, 1), (52, 1, 13, 1), (54, 2, 9, 1), (56, 1, 14, 1), (60, 1, 15, 1), (64, 1, 16, 1), (66, 2, 11, 1),
    (68, 1, 17, 1), (70, 4, 5, 1), (72, 1, 18, 1), (76, 1, 19, 1), (78, 2, 13, 1), (80, 1, 20, 1), (84, 1, 21, 1), (88, 1, 22, 1),
    (90, 2, 15, 1), (92, 1, 23, 1), (96, 1, 24, 1), (98, 4, 7, 1),
    (3, 2, 1, 3), (7, 4, 1, 3), (9, 2, 1, 2), (15, 2, 1, 0), (21, 4, 1, 2), (35, 4, 1, 0),
];

// Every row's codes are ones the hardware has, its P1 fits QDIV's 8 bits,
// its factors make its P, and the even dividers come first.
const _: () = {
    let mut i = 0;
    while i < DIVIDERS.len() {
        let (p, pdiv, p1, kdiv) = DIVIDERS[i];
        assert!(p0_of(pdiv) != 0 && p2_of(kdiv) != 0 && p1 >= 1 && p1 <= 0xFF);
        assert!(p0_of(pdiv) * p1 * p2_of(kdiv) == p);
        assert!(i == 0 || DIVIDERS[i - 1].0 % 2 == 0 || p % 2 == 1);
        i += 1;
    }
};

/// How far the DCO may be from its central frequency, in 0.01%: less
/// than these (+1% / -6%, strictly, as Linux's skl_wrpll_try_divider).
const ABOVE_MAX: u64 = 100;
const BELOW_MAX: u64 = 600;

impl Wrpll {
    /// The settings for an HDMI pixel clock of `clock_khz`; None if no
    /// divider puts the DCO in range.
    pub fn for_hdmi(clock_khz: u32) -> Option<Wrpll> {
        let afe_hz = u64::from(clock_khz) * 1000 * 5;
        // (deviation, divider row, central row): the best so far.
        let mut best: Option<(u64, usize, usize)> = None;
        // Odd dividers only when no even one fits.
        for odd in [0, 1] {
            for (row, &(p, ..)) in DIVIDERS.iter().enumerate().filter(|(_, d)| d.0 % 2 == odd) {
                for (c, &(central, _)) in CENTRALS.iter().enumerate() {
                    let dco = afe_hz * u64::from(p);
                    let central_hz = u64::from(central) * 1_000_000;
                    let (deviation, allowed) = if dco >= central_hz {
                        (10_000 * (dco - central_hz) / central_hz, ABOVE_MAX)
                    } else {
                        (10_000 * (central_hz - dco) / central_hz, BELOW_MAX)
                    };
                    if deviation < allowed && best.is_none_or(|(d, _, _)| deviation < d) {
                        best = Some((deviation, row, c));
                    }
                }
            }
            if best.is_some() {
                break;
            }
        }
        let (_, row, c) = best?;
        let (p, pdiv, p1, kdiv) = DIVIDERS[row];
        let (central_mhz, central_code) = CENTRALS[c];
        Some(Wrpll { dco_hz: afe_hz * u64::from(p), central_mhz, p0: p0_of(pdiv), p1, p2: p2_of(kdiv), pdiv, kdiv, central_code })
    }

    /// DPLLn_CFGCR1: enabled (31), the DCO's fraction (23:9, 1/0x8000s
    /// of the reference) and integer (8:0, in reference clocks).
    pub fn cfgcr1(&self) -> u32 {
        let integer = self.dco_hz / REFERENCE_HZ;
        let fraction = (self.dco_hz % REFERENCE_HZ) * 0x8000 / REFERENCE_HZ;
        1 << 31 | (fraction as u32 & 0x7FFF) << 9 | (integer as u32 & 0x1FF)
    }

    /// DPLLn_CFGCR2: QDIV ratio (15:8, P1) and mode (7, P1 not 1), KDIV
    /// (6:5, P2), PDIV (4:2, P0), the central frequency (1:0).
    pub fn cfgcr2(&self) -> u32 {
        (self.p1 & 0xFF) << 8 | u32::from(self.p1 != 1) << 7 | self.kdiv << 5 | self.pdiv << 2 | self.central_code
    }

    /// The pixel clock these settings make, in kHz (for checking).
    pub fn clock_khz(&self) -> u32 {
        (self.dco_hz / u64::from(self.p0 * self.p1 * self.p2) / 5 / 1000) as u32
    }
}

/// DisplayPort's M/N values for a stream (DP 1.2, "Main Stream
/// Attributes"; Vol 2c TRANS_DATAM1): data M/N is the stream's bytes over
/// the link's (pixel clock x bytes per pixel / symbol clock x lanes),
/// link M/N the pixel clock over the symbol clock. N is fixed at 0x8000,
/// as the DisplayPort specification suggests for sinks that regenerate
/// the clock from it; M rounded down, as both fit in 24 bits.
pub fn m_n(clock_khz: u32, bytes_per_pixel: u32, rate: LinkRate, lanes: u8) -> ((u32, u32), (u32, u32)) {
    const N: u64 = 0x8000;
    let data_m = u64::from(clock_khz) * u64::from(bytes_per_pixel) * N / (u64::from(rate.symbol_khz) * u64::from(lanes));
    let link_m = u64::from(clock_khz) * N / u64::from(rate.symbol_khz);
    ((data_m as u32, N as u32), (link_m as u32, N as u32))
}

/// Whether `lanes` at `rate` carry a stream of `clock_khz` pixels of
/// `bytes_per_pixel`: each lane a byte per symbol clock.
pub fn link_carries(clock_khz: u32, bytes_per_pixel: u32, rate: LinkRate, lanes: u8) -> bool {
    u64::from(clock_khz) * u64::from(bytes_per_pixel) <= u64::from(rate.symbol_khz) * u64::from(lanes)
}

/// A combo PHY PLL's settings, generations 11 and 12 (k217-kms-2; Ice
/// Lake's and Tiger Lake's Vol 12, "Combo PHY DPLL programming"; Vol 2c
/// DPLL_CFGCR0, DPLL_CFGCR1): a DCO between 7998 and 10000 MHz, given in
/// units of the reference clock (an integer, 9:0, and a 15-bit fraction,
/// 24:10), divided by P (PDIV: 2, 3, 5 or 7), Q (QDIV: 1-255, only with
/// K = 2) and K (KDIV: 1, 2 or 3) into the "AFE clock" - five times
/// HDMI's pixel clock, five times DisplayPort's symbol clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Combo {
    pub dco_khz: u64,
    pub reference_khz: u32,
    pub p: u32,
    pub q: u32,
    pub k: u32,
}

/// The DCO's range and middle, kHz.
const COMBO_DCO_MIN: u64 = 7_998_000;
const COMBO_DCO_MAX: u64 = 10_000_000;
const COMBO_DCO_MID: u64 = 8_999_000;
/// DisplayPort's DCO: 8100 MHz, every standard rate a whole divider of it.
const COMBO_DCO_DP: u64 = 8_100_000;
/// The dividers HDMI's DCO is searched over (Vol 12's list, as Linux's
/// i915 has it: P * Q * K the PLL can make) - the even ones first, then
/// the odd 3, 5, 7 (P alone) and 9, 15, 21 (P with K = 3), so an even one
/// wins a tie. Without the odd ones (k217-kms-2's review) every clock
/// between dividers 6 and 8 above 200 MHz had no setting.
pub const COMBO_DIVIDERS: [u32; 46] = [2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 24, 28, 30, 32, 36, 40, 42, 44, 48, 50, 52, 54, 56, 60, 64, 66, 68, 70, 72, 76, 78, 80, 84, 88, 90, 92, 96, 98, 100, 102, 3, 5, 7, 9, 15, 21];

impl Combo {
    /// HDMI's settings for a pixel clock of `clock_khz`: the divider whose
    /// DCO is in range and nearest the middle. None if none is.
    pub fn for_hdmi(clock_khz: u32, reference_khz: u32) -> Option<Combo> {
        let afe = u64::from(clock_khz) * 5;
        let divider = COMBO_DIVIDERS
            .iter()
            .copied()
            .filter(|&d| (COMBO_DCO_MIN..=COMBO_DCO_MAX).contains(&(afe * u64::from(d))))
            .min_by_key(|&d| (afe * u64::from(d)).abs_diff(COMBO_DCO_MID))?;
        Combo::with(afe * u64::from(divider), divider, reference_khz)
    }

    /// DisplayPort's settings for a link `rate`: the DCO at 8100 MHz.
    pub fn for_dp(rate: LinkRate, reference_khz: u32) -> Option<Combo> {
        let afe = u64::from(rate.symbol_khz) * 5;
        if afe == 0 || COMBO_DCO_DP % afe != 0 {
            return None;
        }
        Combo::with(COMBO_DCO_DP, (COMBO_DCO_DP / afe) as u32, reference_khz)
    }

    fn with(dco_khz: u64, divider: u32, reference_khz: u32) -> Option<Combo> {
        let (p, q, k) = combo_split(divider)?;
        (reference_khz != 0).then_some(Combo { dco_khz, reference_khz, p, q, k })
    }

    /// DPLL_CFGCR0: the DCO's fraction (24:10) and integer (9:0).
    pub fn cfgcr0(&self) -> u32 {
        let reference = u64::from(self.reference_khz);
        let integer = self.dco_khz / reference;
        let fraction = (self.dco_khz % reference) * 0x8000 / reference;
        (fraction as u32 & 0x7FFF) << 10 | (integer as u32 & 0x3FF)
    }

    /// DPLL_CFGCR1: QDIV's ratio (17:10) and mode (9, Q not 1), KDIV
    /// (8:6: 1, 2, 4 for K 1, 2, 3), PDIV (5:2: 1, 2, 4, 8 for P 2, 3, 5,
    /// 7), and the central frequency (1:0, 3: 8400 MHz).
    pub fn cfgcr1(&self) -> u32 {
        let kdiv = match self.k {
            1 => 1,
            2 => 2,
            _ => 4,
        };
        let pdiv = match self.p {
            2 => 1,
            3 => 2,
            5 => 4,
            _ => 8,
        };
        (self.q & 0xFF) << 10 | u32::from(self.q != 1) << 9 | kdiv << 6 | pdiv << 2 | 3
    }

    /// The AFE clock, kHz (for checking).
    pub fn afe_khz(&self) -> u64 {
        self.dco_khz / u64::from(self.p * self.q * self.k)
    }
}

/// A divider as (P, Q, K): P alone with K = 1 if it is one of P's values,
/// else K = 2 and Q the rest (Q only with K = 2), else K = 3.
fn combo_split(divider: u32) -> Option<(u32, u32, u32)> {
    const PS: [u32; 4] = [2, 3, 5, 7];
    if PS.contains(&divider) {
        return Some((divider, 1, 1));
    }
    for p in PS {
        if divider % (2 * p) == 0 && divider / (2 * p) <= 255 {
            return Some((p, divider / (2 * p), 2));
        }
    }
    PS.iter().find(|&&p| divider == 3 * p).map(|&p| (p, 1, 3))
}
