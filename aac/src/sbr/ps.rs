//! Parametric stereo (HE-AAC v2, ISO/IEC 14496-3, 8.6.4 and annex 8.A):
//! a mono core and SBR, plus a few parameters a frame that say how the
//! two channels differed - their intensity difference (IID), coherence
//! (ICC), and optionally phase differences (IPD, OPD) - in 10, 20 or 34
//! stereo bands. The decoder splits the low QMF bands finer (the hybrid
//! filterbank: 71 or 91 bands in all), makes a decorrelated copy of the
//! mono signal (all-pass filters and delays, ducked on transients), and
//! mixes the two into left and right by each band's 2x2 matrix,
//! interpolated across each envelope.
//!
//! As FFmpeg's and fdk-aac's decoders do it (read for what the text
//! leaves open; no code copied): the mixing matrices of both of the
//! standard's mixing procedures (A for icc_mode 0-2, B for 3-5) and
//! the filters are made here from their formulas, once.

use super::tables;
use super::Cx;
use crate::bits::Bits;
use crate::huffman::Book;
use crate::maths;
use alloc::boxed::Box;

const MAX_ENV: usize = 5;
const MAX_PAR: usize = 34;
const SLOTS: usize = 32;
const MAX_DELAY: usize = 14;
const AP_LINKS: usize = 3;
const AP_DELAY: usize = 5;

/// [is34]: the stereo bands addressed, the IPD/OPD bands, the hybrid
/// bands, where the all-pass decay starts, the all-pass bands, and the
/// first band of the one-slot delay.
const NR_PAR_BANDS: [usize; 2] = [20, 34];
const NR_IPDOPD_BANDS: [usize; 2] = [11, 17];
const NR_BANDS: [usize; 2] = [71, 91];
const DECAY_CUTOFF: [i32; 2] = [10, 32];
const NR_ALLPASS_BANDS: [usize; 2] = [30, 50];
const SHORT_DELAY_BAND: [usize; 2] = [42, 62];

/// Each hybrid band's stereo band (tables 8.48, 8.49).
const K_TO_I_20: [u8; 71] = [
    1, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 14, 15, 15, 15, 16, 16, 16, 16, 17, 17, 17, 17, 17, 18, 18, 18, 18, 18, 18, 18, 18, 18, 18,
    18, 18, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19, 19,
];
const K_TO_I_34: [u8; 91] = [
    0, 1, 2, 3, 4, 5, 6, 6, 7, 2, 1, 0, 10, 10, 4, 5, 6, 7, 8, 9, 10, 11, 12, 9, 14, 11, 12, 13, 14, 15, 16, 13, 16, 17, 18, 19, 20, 21, 22, 22, 23,
    23, 24, 24, 25, 25, 26, 26, 27, 27, 27, 28, 28, 28, 29, 29, 29, 30, 30, 30, 31, 31, 31, 31, 32, 32, 32, 32, 33, 33, 33, 33, 33, 33, 33, 33, 33,
    33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33, 33,
];

/// The two-band real hybrid filter's prototype.
const G1_Q2: [f32; 7] = [0.0, 0.018_994_875, 0.0, -0.072_931_39, 0.0, 0.305_966_3, 0.5];

/// The Huffman books, and the tables made from formulas.
pub struct Books {
    iid_df: [Book; 2],
    iid_dt: [Book; 2],
    icc_df: Book,
    icc_dt: Book,
    ipd_df: Book,
    ipd_dt: Book,
    opd_df: Book,
    opd_dt: Book,
    ha: Box<[[[f32; 4]; 8]; 46]>,
    hb: Box<[[[f32; 4]; 8]; 46]>,
    pd_re: Box<[f32; 512]>,
    pd_im: Box<[f32; 512]>,
    f20_0_8: [[Cx; 8]; 8],
    f34_0_12: [[Cx; 8]; 12],
    f34_1_8: [[Cx; 8]; 8],
    f34_2_4: [[Cx; 8]; 4],
    q_fract: Box<[[[Cx; 3]; 50]; 2]>,
    phi_fract: Box<[[Cx; 50]; 2]>,
}

fn filters<const N: usize>(proto: &[f64; 7]) -> [[Cx; 8]; N] {
    let mut f = [[[0.0; 2]; 8]; N];
    for (q, row) in f.iter_mut().enumerate() {
        for n in 0..7 {
            let theta = 2.0 * maths::PI * (q as f64 + 0.5) * (n as f64 - 6.0) / N as f64;
            let (s, c) = maths::sincos(theta);
            row[n] = [(proto[n] * c) as f32, (proto[n] * -s) as f32];
        }
    }
    f
}

impl Books {
    pub fn new() -> Books {
        use tables::*;
        let book = |t: &[(u32, u8)]| Book::new(t).expect("the standard's PS books are complete prefix codes");
        let sqrt = maths::sqrt;
        let (sqrt2, sqrt1_2) = (core::f64::consts::SQRT_2, core::f64::consts::FRAC_1_SQRT_2);
        let ipdopd_sin = [0.0, sqrt1_2, 1.0, sqrt1_2, 0.0, -sqrt1_2, -1.0, -sqrt1_2];
        let ipdopd_cos = [1.0, sqrt1_2, 0.0, -sqrt1_2, -1.0, -sqrt1_2, 0.0, sqrt1_2];
        let mut pd_re = Box::new([0.0f32; 512]);
        let mut pd_im = Box::new([0.0f32; 512]);
        for p0 in 0..8 {
            for p1 in 0..8 {
                for p2 in 0..8 {
                    let re = 0.25 * ipdopd_cos[p0] + 0.5 * ipdopd_cos[p1] + ipdopd_cos[p2];
                    let im = 0.25 * ipdopd_sin[p0] + 0.5 * ipdopd_sin[p1] + ipdopd_sin[p2];
                    let mag = 1.0 / sqrt(re * re + im * im);
                    pd_re[p0 * 64 + p1 * 8 + p2] = (re * mag) as f32;
                    pd_im[p0 * 64 + p1 * 8 + p2] = (im * mag) as f32;
                }
            }
        }
        // The IIDs' linear values: 10^(iid dB / 20), the default
        // quantizer's 15 then the fine one's 31 (tables 8.30, 8.31).
        let db: [f64; 46] = [
            -25.0, -18.0, -14.0, -10.0, -7.0, -4.0, -2.0, 0.0, 2.0, 4.0, 7.0, 10.0, 14.0, 18.0, 25.0, -50.0, -45.0, -40.0, -35.0, -30.0, -25.0, -22.0,
            -19.0, -16.0, -13.0, -10.0, -8.0, -6.0, -4.0, -2.0, 0.0, 2.0, 4.0, 6.0, 8.0, 10.0, 13.0, 16.0, 19.0, 22.0, 25.0, 30.0, 35.0, 40.0, 45.0,
            50.0,
        ];
        let icc_invq = [1.0, 0.937, 0.84118, 0.60092, 0.36764, 0.0, -0.589, -1.0];
        let acos_icc_invq = [0.0, 0.356_855_27, 0.571_334_66, 0.926_144_72, 1.194_326_3, maths::PI / 2.0, 2.200_617_1, maths::PI];
        let mut ha = Box::new([[[0.0f32; 4]; 8]; 46]);
        let mut hb = Box::new([[[0.0f32; 4]; 8]; 46]);
        for (iid, &d) in db.iter().enumerate() {
            let c = maths::exp2(d / 20.0 * maths::log2(10.0));
            let c1 = sqrt2 / sqrt(1.0 + c * c);
            let c2 = c * c1;
            for icc in 0..8 {
                let alpha = 0.5 * acos_icc_invq[icc];
                let beta = alpha * (c1 - c2) * sqrt1_2;
                let (s1, c1v) = maths::sincos(beta + alpha);
                let (s2, c2v) = maths::sincos(beta - alpha);
                ha[iid][icc] = [(c2 * c1v) as f32, (c1 * c2v) as f32, (c2 * s1) as f32, (c1 * s2) as f32];
                let rho = if icc_invq[icc] > 0.05 { icc_invq[icc] } else { 0.05 };
                let mut alpha = 0.5 * maths::atan2(2.0 * c * rho, c * c - 1.0);
                let mu = c + 1.0 / c;
                let mu = sqrt(1.0 + (4.0 * rho * rho - 4.0) / (mu * mu));
                let gamma = maths::atan(sqrt((1.0 - mu) / (1.0 + mu)));
                if alpha < 0.0 {
                    alpha += maths::PI / 2.0;
                }
                let (a_s, a_c) = maths::sincos(alpha);
                let (g_s, g_c) = maths::sincos(gamma);
                hb[iid][icc] = [(sqrt2 * a_c * g_c) as f32, (sqrt2 * a_s * g_c) as f32, (-sqrt2 * a_s * g_s) as f32, (sqrt2 * a_c * g_s) as f32];
            }
        }
        let f_center_20: [i8; 10] = [-3, -1, 1, 3, 5, 7, 10, 14, 18, 22];
        let f_center_34: [i8; 32] = [2, 6, 10, 14, 18, 22, 26, 30, 34, -10, -6, -2, 51, 57, 15, 21, 27, 33, 39, 45, 54, 66, 78, 42, 102, 66, 78, 90, 102, 114, 126, 90];
        let links = [0.43, 0.75, 0.347];
        let gain = 0.39;
        let mut q_fract = Box::new([[[[0.0f32; 2]; 3]; 50]; 2]);
        let mut phi_fract = Box::new([[[0.0f32; 2]; 50]; 2]);
        for is34 in 0..2 {
            for k in 0..NR_ALLPASS_BANDS[is34] {
                let center = if is34 == 0 {
                    if k < 10 { f64::from(f_center_20[k]) * 0.125 } else { k as f64 - 6.5 }
                } else if k < 32 {
                    f64::from(f_center_34[k]) / 24.0
                } else {
                    k as f64 - 26.5
                };
                for m in 0..AP_LINKS {
                    let (s, c) = maths::sincos(-maths::PI * links[m] * center);
                    q_fract[is34][k][m] = [c as f32, s as f32];
                }
                let (s, c) = maths::sincos(-maths::PI * gain * center);
                phi_fract[is34][k] = [c as f32, s as f32];
            }
        }
        let g0_q8 = [0.007_460_829_498_12, 0.022_704_209_498_25, 0.045_468_659_304_73, 0.072_661_139_295_91, 0.098_851_085_752_64, 0.117_937_105_672_17, 0.125];
        let g0_q12 = [0.040_811_799_246_92, 0.038_128_109_949_26, 0.051_449_081_356_99, 0.063_998_311_515_92, 0.074_283_138_011_06, 0.081_003_478_929_14, 0.083_333_333_333_33];
        let g1_q8 = [0.015_656_756_001_22, 0.037_527_163_919_91, 0.054_178_913_787_82, 0.084_170_441_167_67, 0.103_073_441_580_36, 0.122_224_522_497_53, 0.125];
        let g2_q4 = [-0.059_082_111_556_39, -0.048_714_983_749_46, 0.0, 0.077_787_239_158_51, 0.164_863_035_674_03, 0.232_798_566_629_96, 0.25];
        Books {
            iid_df: [book(&PS_F_IID_DEF), book(&PS_F_IID_FINE)],
            iid_dt: [book(&PS_T_IID_DEF), book(&PS_T_IID_FINE)],
            icc_df: book(&PS_F_ICC),
            icc_dt: book(&PS_T_ICC),
            ipd_df: book(&PS_F_IPD),
            ipd_dt: book(&PS_T_IPD),
            opd_df: book(&PS_F_OPD),
            opd_dt: book(&PS_T_OPD),
            ha,
            hb,
            pd_re,
            pd_im,
            f20_0_8: filters::<8>(&g0_q8),
            f34_0_12: filters::<12>(&g0_q12),
            f34_1_8: filters::<8>(&g1_q8),
            f34_2_4: filters::<4>(&g2_q4),
            q_fract,
            phi_fract,
        }
    }
}

#[cfg(test)]
impl Books {
    /// A mixing matrix HA's entry (h11, h12, h21, h22's parts as kept).
    pub(crate) fn ha_entry(&self, iid: usize, icc: usize) -> [f32; 4] {
        self.ha[iid][icc]
    }
}

impl Default for Books {
    fn default() -> Books {
        Books::new()
    }
}

/// Which parameter a read is of: its book pair, its offset, and its
/// check.
#[derive(Clone, Copy, PartialEq)]
enum Par {
    Iid,
    Icc,
    Ipd,
    Opd,
}

/// A stream's parametric stereo: the parameters read, and the hybrid
/// filterbank's, decorrelator's and mixer's memories.
pub struct Ps {
    start: bool,
    enable_iid: bool,
    iid_quant: bool,
    nr_iid_par: usize,
    nr_ipdopd_par: usize,
    enable_icc: bool,
    icc_mode: u8,
    nr_icc_par: usize,
    enable_ext: bool,
    num_env_old: usize,
    num_env: usize,
    enable_ipdopd: bool,
    border: [i32; MAX_ENV + 1],
    iid: [[i8; MAX_PAR]; MAX_ENV],
    icc: [[i8; MAX_PAR]; MAX_ENV],
    ipd: [[i8; MAX_PAR]; MAX_ENV],
    opd: [[i8; MAX_PAR]; MAX_ENV],
    is34: bool,
    is34_old: bool,
    in_buf: [[Cx; 44]; 5],
    delay: Box<[[Cx; SLOTS + MAX_DELAY]; 91]>,
    ap_delay: Box<[[[Cx; SLOTS + AP_DELAY]; AP_LINKS]; 50]>,
    peak_decay_nrg: [f32; 34],
    power_smooth: [f32; 34],
    peak_decay_diff_smooth: [f32; 34],
    /// The mixing matrices' four entries, [real, imaginary][envelope +
    /// 1][band] ([0] the last envelope of the frame before).
    h: [[[[f32; MAX_PAR]; MAX_ENV + 1]; 2]; 4],
    lbuf: Box<[[Cx; SLOTS]; 91]>,
    rbuf: Box<[[Cx; SLOTS]; 91]>,
    opd_hist: [i8; 17],
    ipd_hist: [i8; 17],
}

impl Default for Ps {
    fn default() -> Ps {
        Ps::new()
    }
}

impl Ps {
    pub fn new() -> Ps {
        Ps {
            start: false,
            enable_iid: false,
            iid_quant: false,
            nr_iid_par: 0,
            nr_ipdopd_par: 0,
            enable_icc: false,
            icc_mode: 0,
            nr_icc_par: 0,
            enable_ext: false,
            num_env_old: 0,
            num_env: 0,
            enable_ipdopd: false,
            border: [0; MAX_ENV + 1],
            iid: [[0; MAX_PAR]; MAX_ENV],
            icc: [[0; MAX_PAR]; MAX_ENV],
            ipd: [[0; MAX_PAR]; MAX_ENV],
            opd: [[0; MAX_PAR]; MAX_ENV],
            is34: false,
            is34_old: false,
            in_buf: [[[0.0; 2]; 44]; 5],
            delay: Box::new([[[0.0; 2]; SLOTS + MAX_DELAY]; 91]),
            ap_delay: Box::new([[[[0.0; 2]; SLOTS + AP_DELAY]; AP_LINKS]; 50]),
            peak_decay_nrg: [0.0; 34],
            power_smooth: [0.0; 34],
            peak_decay_diff_smooth: [0.0; 34],
            h: [[[[0.0; MAX_PAR]; MAX_ENV + 1]; 2]; 4],
            lbuf: Box::new([[[0.0; 2]; SLOTS]; 91]),
            rbuf: Box::new([[[0.0; 2]; SLOTS]; 91]),
            opd_hist: [0; 17],
            ipd_hist: [0; 17],
        }
    }

    /// A PS header has been read: the parameters can be used.
    pub fn started(&self) -> bool {
        self.start
    }

    /// The PS data at `b` (an SBR extension of id 2), at most `left`
    /// bits; returns the bits it took. Data that breaks the standard,
    /// or runs past `left`, takes `left` and stops PS until the next
    /// header.
    pub fn read(&mut self, b: &mut Bits, books: &Books, left: usize) -> usize {
        let mut g = b.clone();
        let from = g.pos();
        let ok = self.read_data(&mut g, books).is_some() && !g.over;
        let used = g.pos() - from;
        if ok && used <= left {
            b.skip(used);
            used
        } else {
            self.start = false;
            self.iid = [[0; MAX_PAR]; MAX_ENV];
            self.icc = [[0; MAX_PAR]; MAX_ENV];
            self.ipd = [[0; MAX_PAR]; MAX_ENV];
            self.opd = [[0; MAX_PAR]; MAX_ENV];
            b.skip(left);
            left
        }
    }

    fn read_par(&mut self, b: &mut Bits, books: &Books, par: Par, e: usize, dt: bool) -> Option<()> {
        use tables::*;
        let (book, offset, num) = match (par, dt) {
            (Par::Iid, false) => (&books.iid_df[usize::from(self.iid_quant)], if self.iid_quant { PS_F_IID_FINE_OFFSET } else { PS_F_IID_DEF_OFFSET }, self.nr_iid_par),
            (Par::Iid, true) => (&books.iid_dt[usize::from(self.iid_quant)], if self.iid_quant { PS_T_IID_FINE_OFFSET } else { PS_T_IID_DEF_OFFSET }, self.nr_iid_par),
            (Par::Icc, false) => (&books.icc_df, PS_F_ICC_OFFSET, self.nr_icc_par),
            (Par::Icc, true) => (&books.icc_dt, PS_T_ICC_OFFSET, self.nr_icc_par),
            (Par::Ipd, false) => (&books.ipd_df, PS_F_IPD_OFFSET, self.nr_ipdopd_par),
            (Par::Ipd, true) => (&books.ipd_dt, PS_T_IPD_OFFSET, self.nr_ipdopd_par),
            (Par::Opd, false) => (&books.opd_df, PS_F_OPD_OFFSET, self.nr_ipdopd_par),
            (Par::Opd, true) => (&books.opd_dt, PS_T_OPD_OFFSET, self.nr_ipdopd_par),
        };
        let max = 7 + 8 * i32::from(self.iid_quant);
        let quant = self.iid_quant;
        let table = match par {
            Par::Iid => &mut self.iid,
            Par::Icc => &mut self.icc,
            Par::Ipd => &mut self.ipd,
            Par::Opd => &mut self.opd,
        };
        let check = |v: i32| match par {
            Par::Iid => v.abs() <= max,
            Par::Icc => (0..=7).contains(&v),
            _ => true,
        };
        let _ = quant;
        let mask = |v: i32| if matches!(par, Par::Ipd | Par::Opd) { v & 7 } else { v };
        if dt {
            let previous = if e > 0 { e - 1 } else { self.num_env_old.saturating_sub(1) }.min(MAX_ENV - 1);
            for band in 0..num {
                let v = mask(i32::from(table[previous][band]) + book.decode(b) as i32 - offset);
                if !check(v) {
                    return None;
                }
                table[e][band] = v as i8;
            }
        } else {
            let mut v = 0i32;
            for band in 0..num {
                v = mask(v + book.decode(b) as i32 - offset);
                if !check(v) {
                    return None;
                }
                table[e][band] = v as i8;
            }
        }
        Some(())
    }

    fn read_data(&mut self, b: &mut Bits, books: &Books) -> Option<()> {
        const NR_IIDICC: [usize; 6] = [10, 20, 34, 10, 20, 34];
        const NR_IPDOPD: [usize; 6] = [5, 11, 17, 5, 11, 17];
        let header = b.flag();
        if header {
            self.enable_iid = b.flag();
            if self.enable_iid {
                let mode = b.read(3) as usize;
                if mode > 5 {
                    return None;
                }
                self.nr_iid_par = NR_IIDICC[mode];
                self.iid_quant = mode > 2;
                self.nr_ipdopd_par = NR_IPDOPD[mode];
            }
            self.enable_icc = b.flag();
            if self.enable_icc {
                self.icc_mode = b.read(3) as u8;
                if self.icc_mode > 5 {
                    return None;
                }
                self.nr_icc_par = NR_IIDICC[usize::from(self.icc_mode)];
            }
            self.enable_ext = b.flag();
        }
        let frame_class = b.flag();
        self.num_env_old = self.num_env;
        self.num_env = [[0, 1, 2, 4], [1, 2, 3, 4]][usize::from(frame_class)][b.read(2) as usize];
        self.border[0] = -1;
        if frame_class {
            for e in 1..=self.num_env {
                self.border[e] = b.read(5) as i32;
                if self.border[e] < self.border[e - 1] {
                    return None;
                }
            }
        } else {
            let log2 = [0, 0, 1, 2, 2][self.num_env];
            for e in 1..=self.num_env {
                self.border[e] = ((e * SLOTS) >> log2) as i32 - 1;
            }
        }
        if self.enable_iid {
            for e in 0..self.num_env {
                let dt = b.flag();
                self.read_par(b, books, Par::Iid, e, dt)?;
            }
        } else {
            self.iid = [[0; MAX_PAR]; MAX_ENV];
        }
        if self.enable_icc {
            for e in 0..self.num_env {
                let dt = b.flag();
                self.read_par(b, books, Par::Icc, e, dt)?;
            }
        } else {
            self.icc = [[0; MAX_PAR]; MAX_ENV];
        }
        if self.enable_ext {
            let mut cnt = b.read(4) as i32;
            if cnt == 15 {
                cnt += b.read(8) as i32;
            }
            cnt *= 8;
            while cnt > 7 && !b.over {
                let id = b.read(2);
                let from = b.pos();
                if id == 0 {
                    self.enable_ipdopd = b.flag();
                    if self.enable_ipdopd {
                        for e in 0..self.num_env {
                            let dt = b.flag();
                            self.read_par(b, books, Par::Ipd, e, dt)?;
                            let dt = b.flag();
                            self.read_par(b, books, Par::Opd, e, dt)?;
                        }
                    }
                    b.skip(1); // reserved_ps
                }
                cnt -= 2 + (b.pos() - from) as i32;
            }
            if cnt < 0 {
                return None;
            }
            b.skip(cnt as usize);
        }
        // A frame whose last envelope ends before the frame does gets
        // one more, a copy of the last, to the end.
        if self.num_env == 0 || self.border[self.num_env] < SLOTS as i32 - 1 {
            let source = if self.num_env > 0 { self.num_env as i32 - 1 } else { self.num_env_old as i32 - 1 };
            if source >= 0 && source as usize != self.num_env && (source as usize) < MAX_ENV {
                let (s, d) = (source as usize, self.num_env);
                if self.enable_iid {
                    self.iid[d] = self.iid[s];
                }
                if self.enable_icc {
                    self.icc[d] = self.icc[s];
                }
                if self.enable_ipdopd {
                    self.ipd[d] = self.ipd[s];
                    self.opd[d] = self.opd[s];
                }
            }
            let max = 7 + 8 * i8::from(self.iid_quant);
            if self.enable_iid && self.iid[self.num_env][..self.nr_iid_par].iter().any(|v| v.abs() > max) {
                return None;
            }
            if self.enable_icc && self.icc[self.num_env][..self.nr_iid_par.max(self.nr_icc_par).min(MAX_PAR)].iter().any(|&v| !(0..=7).contains(&v)) {
                return None;
            }
            self.num_env += 1;
            self.border[self.num_env] = SLOTS as i32 - 1;
        }
        self.is34_old = self.is34;
        if self.enable_iid || self.enable_icc {
            self.is34 = (self.enable_iid && self.nr_iid_par == 34) || (self.enable_icc && self.nr_icc_par == 34);
        }
        if !self.enable_ipdopd {
            self.ipd = [[0; MAX_PAR]; MAX_ENV];
            self.opd = [[0; MAX_PAR]; MAX_ENV];
        }
        if header {
            self.start = true;
        }
        Some(())
    }

    /// The two channels from the mono QMF matrix `l` (38 slots, the
    /// last 6 a look-ahead), into `l` and `r`; `top` is the first QMF
    /// band above SBR's.
    pub fn apply(&mut self, books: &Books, l: &mut [[Cx; 64]; 38], r: &mut [[Cx; 64]; 38], top: usize) {
        let is34 = usize::from(self.is34);
        let top = (top + NR_BANDS[is34] - 64).min(NR_BANDS[is34]);
        for d in self.delay[top..NR_BANDS[is34]].iter_mut() {
            *d = [[0.0; 2]; SLOTS + MAX_DELAY];
        }
        if top < NR_ALLPASS_BANDS[is34] {
            for d in self.ap_delay[top..NR_ALLPASS_BANDS[is34]].iter_mut() {
                *d = [[[0.0; 2]; SLOTS + AP_DELAY]; AP_LINKS];
            }
        }
        self.hybrid_analysis(books, l);
        self.decorrelate(books);
        self.stereo(books);
        hybrid_synthesis(&self.lbuf, l, self.is34);
        hybrid_synthesis(&self.rbuf, r, self.is34);
    }

    fn hybrid_analysis(&mut self, books: &Books, l: &[[Cx; 64]; 38]) {
        for i in 0..5 {
            for j in 0..38 {
                self.in_buf[i][j + 6] = l[j][i];
            }
        }
        let out = &mut self.lbuf;
        if self.is34 {
            filter_bank(&self.in_buf[0], &books.f34_0_12, &mut out[0..12]);
            filter_bank(&self.in_buf[1], &books.f34_1_8, &mut out[12..20]);
            filter_bank(&self.in_buf[2], &books.f34_2_4, &mut out[20..24]);
            filter_bank(&self.in_buf[3], &books.f34_2_4, &mut out[24..28]);
            filter_bank(&self.in_buf[4], &books.f34_2_4, &mut out[28..32]);
            for i in 5..64 {
                for j in 0..SLOTS {
                    out[27 + i][j] = l[j][i];
                }
            }
        } else {
            let mut six = [[[0.0f32; 2]; SLOTS]; 8];
            filter_bank(&self.in_buf[0], &books.f20_0_8, &mut six[..]);
            for n in 0..SLOTS {
                let t = |q: usize| six[q][n];
                out[0][n] = t(6);
                out[1][n] = t(7);
                out[2][n] = t(0);
                out[3][n] = t(1);
                out[4][n] = [t(2)[0] + t(5)[0], t(2)[1] + t(5)[1]];
                out[5][n] = [t(3)[0] + t(4)[0], t(3)[1] + t(4)[1]];
            }
            hybrid2(&self.in_buf[1], &mut out[6..8], true);
            hybrid2(&self.in_buf[2], &mut out[8..10], false);
            for i in 3..64 {
                for j in 0..SLOTS {
                    out[7 + i][j] = l[j][i];
                }
            }
        }
        for buf in self.in_buf.iter_mut() {
            buf.copy_within(32..38, 0);
        }
    }

    fn decorrelate(&mut self, books: &Books) {
        const A: [f32; 3] = [0.651_439, 0.564_718_1, 0.489_541_7];
        const PEAK_DECAY: f32 = 0.765_928_3;
        let is34 = usize::from(self.is34);
        let k_to_i: &[u8] = if self.is34 { &K_TO_I_34 } else { &K_TO_I_20 };
        if self.is34 != self.is34_old {
            self.peak_decay_nrg = [0.0; 34];
            self.power_smooth = [0.0; 34];
            self.peak_decay_diff_smooth = [0.0; 34];
            for d in self.delay.iter_mut() {
                *d = [[0.0; 2]; SLOTS + MAX_DELAY];
            }
            for d in self.ap_delay.iter_mut() {
                *d = [[[0.0; 2]; SLOTS + AP_DELAY]; AP_LINKS];
            }
        }
        let mut power = [[0.0f32; SLOTS]; 34];
        for k in 0..NR_BANDS[is34] {
            let i = usize::from(k_to_i[k]);
            for n in 0..SLOTS {
                let s = self.lbuf[k][n];
                power[i][n] += s[0] * s[0] + s[1] * s[1];
            }
        }
        let mut gain = [[1.0f32; SLOTS]; 34];
        for i in 0..NR_PAR_BANDS[is34] {
            for n in 0..SLOTS {
                let decayed = PEAK_DECAY * self.peak_decay_nrg[i];
                self.peak_decay_nrg[i] = decayed.max(power[i][n]);
                self.power_smooth[i] += 0.25 * (power[i][n] - self.power_smooth[i]);
                self.peak_decay_diff_smooth[i] += 0.25 * (self.peak_decay_nrg[i] - power[i][n] - self.peak_decay_diff_smooth[i]);
                let denom = 1.5 * self.peak_decay_diff_smooth[i];
                gain[i][n] = if denom > self.power_smooth[i] { self.power_smooth[i] / denom } else { 1.0 };
            }
        }
        for k in 0..NR_BANDS[is34] {
            let b = usize::from(k_to_i[k]);
            let delay = &mut self.delay[k];
            delay.copy_within(SLOTS..SLOTS + MAX_DELAY, 0);
            delay[MAX_DELAY..].copy_from_slice(&self.lbuf[k]);
            let out = &mut self.rbuf[k];
            if k < NR_ALLPASS_BANDS[is34] {
                let slope = (1.0 - 0.05 * (k as i32 - DECAY_CUTOFF[is34]) as f32).clamp(0.0, 1.0);
                let ag = [A[0] * slope, A[1] * slope, A[2] * slope];
                let ap = &mut self.ap_delay[k];
                for link in ap.iter_mut() {
                    link.copy_within(SLOTS..SLOTS + AP_DELAY, 0);
                }
                let phi = books.phi_fract[is34][k];
                let q = &books.q_fract[is34][k];
                for n in 0..SLOTS {
                    let d = delay[MAX_DELAY - 2 + n];
                    let mut re = d[0] * phi[0] - d[1] * phi[1];
                    let mut im = d[0] * phi[1] + d[1] * phi[0];
                    for m in 0..AP_LINKS {
                        let (a_re, a_im) = (ag[m] * re, ag[m] * im);
                        let link = ap[m][n + 2 - m];
                        let (apd_re, apd_im) = (re, im);
                        re = link[0] * q[m][0] - link[1] * q[m][1] - a_re;
                        im = link[0] * q[m][1] + link[1] * q[m][0] - a_im;
                        ap[m][n + 5] = [apd_re + ag[m] * re, apd_im + ag[m] * im];
                    }
                    out[n] = [gain[b][n] * re, gain[b][n] * im];
                }
            } else {
                let lag = if k < SHORT_DELAY_BAND[is34] { 14 } else { 1 };
                for n in 0..SLOTS {
                    let d = delay[MAX_DELAY - lag + n];
                    out[n] = [d[0] * gain[b][n], d[1] * gain[b][n]];
                }
            }
        }
    }

    fn stereo(&mut self, books: &Books) {
        let is34 = usize::from(self.is34);
        let k_to_i: &[u8] = if self.is34 { &K_TO_I_34 } else { &K_TO_I_20 };
        let lut = if self.icc_mode < 3 { &books.ha } else { &books.hb };
        let old = self.num_env_old.min(MAX_ENV);
        if self.num_env_old > 0 {
            for h in self.h.iter_mut() {
                for part in h.iter_mut() {
                    part[0] = part[old];
                }
            }
        }
        let num_env = self.num_env.min(MAX_ENV);
        let mut iid = [[0i8; MAX_PAR]; MAX_ENV];
        let mut icc = [[0i8; MAX_PAR]; MAX_ENV];
        let mut ipd = [[0i8; MAX_PAR]; MAX_ENV];
        let mut opd = [[0i8; MAX_PAR]; MAX_ENV];
        for e in 0..num_env {
            remap(&mut iid[e], &self.iid[e], self.nr_iid_par, self.is34, true);
            remap(&mut icc[e], &self.icc[e], self.nr_icc_par, self.is34, true);
            if self.enable_ipdopd {
                remap(&mut ipd[e], &self.ipd[e], self.nr_ipdopd_par, self.is34, false);
                remap(&mut opd[e], &self.opd[e], self.nr_ipdopd_par, self.is34, false);
            }
        }
        if self.is34 && !self.is34_old {
            for h in self.h.iter_mut() {
                for part in h.iter_mut() {
                    map_val_20_to_34(&mut part[0]);
                }
            }
            self.ipd_hist = [0; 17];
            self.opd_hist = [0; 17];
        } else if !self.is34 && self.is34_old {
            for h in self.h.iter_mut() {
                for part in h.iter_mut() {
                    map_val_34_to_20(&mut part[0]);
                }
            }
            self.ipd_hist = [0; 17];
            self.opd_hist = [0; 17];
        }
        let quant = 23 * usize::from(self.iid_quant);
        for e in 0..num_env {
            for b in 0..NR_PAR_BANDS[is34] {
                let row = (i32::from(iid[e][b]) + 7 + quant as i32).clamp(0, 45) as usize;
                let [mut h11, mut h12, mut h21, mut h22] = lut[row][usize::from(icc[e][b] as u8 & 7)];
                if self.enable_ipdopd && b < NR_IPDOPD_BANDS[is34] {
                    let opd_idx = (self.opd_hist[b] as usize * 8 + (opd[e][b] as usize & 7)) & 511;
                    let ipd_idx = (self.ipd_hist[b] as usize * 8 + (ipd[e][b] as usize & 7)) & 511;
                    let (opd_re, opd_im) = (books.pd_re[opd_idx], books.pd_im[opd_idx]);
                    let (ipd_re, ipd_im) = (books.pd_re[ipd_idx], books.pd_im[ipd_idx]);
                    self.opd_hist[b] = (opd_idx & 0x3F) as i8;
                    self.ipd_hist[b] = (ipd_idx & 0x3F) as i8;
                    let adj_re = opd_re * ipd_re + opd_im * ipd_im;
                    let adj_im = opd_im * ipd_re - opd_re * ipd_im;
                    self.h[0][1][e + 1][b] = h11 * opd_im;
                    self.h[1][1][e + 1][b] = h12 * adj_im;
                    self.h[2][1][e + 1][b] = h21 * opd_im;
                    self.h[3][1][e + 1][b] = h22 * adj_im;
                    h11 *= opd_re;
                    h12 *= adj_re;
                    h21 *= opd_re;
                    h22 *= adj_re;
                }
                self.h[0][0][e + 1][b] = h11;
                self.h[1][0][e + 1][b] = h12;
                self.h[2][0][e + 1][b] = h21;
                self.h[3][0][e + 1][b] = h22;
            }
            let (start, stop) = (self.border[e], self.border[e + 1]);
            let len = (stop - start).max(0) as usize;
            let width = 1.0 / if len > 0 { len as f32 } else { 1.0 };
            for k in 0..NR_BANDS[is34] {
                let b = usize::from(k_to_i[k]);
                let mut h = [[0.0f32; 4]; 2];
                let mut step = [[0.0f32; 4]; 2];
                for j in 0..4 {
                    h[0][j] = self.h[j][0][e][b];
                    step[0][j] = (self.h[j][0][e + 1][b] - h[0][j]) * width;
                }
                let ipdopd = self.enable_ipdopd;
                if ipdopd {
                    let flip = (self.is34 && (9..=13).contains(&k)) || (!self.is34 && k <= 1);
                    for j in 0..4 {
                        h[1][j] = if flip { -self.h[j][1][e][b] } else { self.h[j][1][e][b] };
                        step[1][j] = (self.h[j][1][e + 1][b] - h[1][j]) * width;
                    }
                }
                let first = (start + 1).max(0) as usize;
                for n in first..(first + len).min(SLOTS) {
                    for j in 0..4 {
                        h[0][j] += step[0][j];
                        h[1][j] += step[1][j];
                    }
                    let (l, r) = (self.lbuf[k][n], self.rbuf[k][n]);
                    if ipdopd {
                        self.lbuf[k][n] = [
                            h[0][0] * l[0] + h[0][2] * r[0] - h[1][0] * l[1] - h[1][2] * r[1],
                            h[0][0] * l[1] + h[0][2] * r[1] + h[1][0] * l[0] + h[1][2] * r[0],
                        ];
                        self.rbuf[k][n] = [
                            h[0][1] * l[0] + h[0][3] * r[0] - h[1][1] * l[1] - h[1][3] * r[1],
                            h[0][1] * l[1] + h[0][3] * r[1] + h[1][1] * l[0] + h[1][3] * r[0],
                        ];
                    } else {
                        self.lbuf[k][n] = [h[0][0] * l[0] + h[0][2] * r[0], h[0][0] * l[1] + h[0][2] * r[1]];
                        self.rbuf[k][n] = [h[0][1] * l[0] + h[0][3] * r[0], h[0][1] * l[1] + h[0][3] * r[1]];
                    }
                }
            }
        }
    }
}

/// A complex hybrid filter bank: band q of each slot n from the 13
/// samples of `input` centred on slot n + 6.
fn filter_bank(input: &[Cx; 44], filter: &[[Cx; 8]], out: &mut [[Cx; SLOTS]]) {
    for n in 0..SLOTS {
        let x = &input[n..n + 13];
        let mut re0 = [0.0f32; 6];
        let mut re1 = [0.0f32; 6];
        let mut im0 = [0.0f32; 6];
        let mut im1 = [0.0f32; 6];
        for j in 0..6 {
            re0[j] = x[j][0] + x[12 - j][0];
            re1[j] = x[j][1] - x[12 - j][1];
            im0[j] = x[j][1] + x[12 - j][1];
            im1[j] = x[j][0] - x[12 - j][0];
        }
        for (q, f) in filter.iter().enumerate() {
            let mut re = f[6][0] * x[6][0];
            let mut im = f[6][0] * x[6][1];
            for j in 0..6 {
                re += f[j][0] * re0[j] - f[j][1] * re1[j];
                im += f[j][0] * im0[j] + f[j][1] * im1[j];
            }
            out[q][n] = [re, im];
        }
    }
}

/// The two-band real hybrid filter: the low and high halves of a QMF
/// band (in the order `reverse` says).
fn hybrid2(input: &[Cx; 44], out: &mut [[Cx; SLOTS]], reverse: bool) {
    for n in 0..SLOTS {
        let x = &input[n..n + 13];
        let (re_in, im_in) = (G1_Q2[6] * x[6][0], G1_Q2[6] * x[6][1]);
        let (mut re_op, mut im_op) = (0.0f32, 0.0f32);
        for j in (0..6).step_by(2) {
            re_op += G1_Q2[j + 1] * (x[j + 1][0] + x[12 - j - 1][0]);
            im_op += G1_Q2[j + 1] * (x[j + 1][1] + x[12 - j - 1][1]);
        }
        let (a, b) = if reverse { (1, 0) } else { (0, 1) };
        out[a][n] = [re_in + re_op, im_in + im_op];
        out[b][n] = [re_in - re_op, im_in - im_op];
    }
}

/// The hybrid bands summed back into QMF bands.
fn hybrid_synthesis(input: &[[Cx; SLOTS]; 91], out: &mut [[Cx; 64]; 38], is34: bool) {
    let sum = |from: usize, to: usize, n: usize| -> Cx {
        let mut s = [0.0f32; 2];
        for band in &input[from..to] {
            s[0] += band[n][0];
            s[1] += band[n][1];
        }
        s
    };
    for n in 0..SLOTS {
        if is34 {
            out[n][0] = sum(0, 12, n);
            out[n][1] = sum(12, 20, n);
            out[n][2] = sum(20, 24, n);
            out[n][3] = sum(24, 28, n);
            out[n][4] = sum(28, 32, n);
            for i in 5..64 {
                out[n][i] = input[27 + i][n];
            }
        } else {
            out[n][0] = sum(0, 6, n);
            out[n][1] = sum(6, 8, n);
            out[n][2] = sum(8, 10, n);
            for i in 3..64 {
                out[n][i] = input[7 + i][n];
            }
        }
    }
}

/// A frame's parameters onto the stereo bands in use (tables 8.46,
/// 8.47): 10 or 20 bands to 20 or 34, 34 to 20; `full` maps every band
/// (IID, ICC), else only those IPD/OPD use.
fn remap(out: &mut [i8; MAX_PAR], par: &[i8; MAX_PAR], num: usize, is34: bool, full: bool) {
    let p = |i: usize| i32::from(par[i]);
    let set = |out: &mut [i8; MAX_PAR], i: usize, v: i32| out[i] = v as i8;
    if is34 {
        match num {
            20 | 11 => {
                if full {
                    for (i, j) in [(33, 19), (32, 19), (31, 18), (30, 18), (29, 18), (28, 18), (27, 17), (26, 17), (25, 16), (24, 16), (23, 15), (22, 15), (21, 14), (20, 14), (19, 13), (18, 12), (17, 11)] {
                        set(out, i, p(j));
                    }
                }
                for (i, j) in [(16, 10), (15, 9), (14, 9), (13, 8), (12, 8), (11, 7), (10, 6), (9, 5), (8, 5), (7, 4), (6, 4), (5, 3), (3, 2), (2, 1), (0, 0)] {
                    set(out, i, p(j));
                }
                set(out, 4, (p(2) + p(3)) / 2);
                set(out, 1, (p(0) + p(1)) / 2);
            }
            10 | 5 => {
                if full {
                    for (i, j) in [(33, 9), (32, 9), (31, 9), (30, 9), (29, 9), (28, 9), (27, 8), (26, 8), (25, 8), (24, 8), (23, 7), (22, 7), (21, 7), (20, 7), (19, 6), (18, 6), (17, 5), (16, 5)] {
                        set(out, i, p(j));
                    }
                } else {
                    out[16] = 0;
                }
                for (i, j) in [(15, 4), (14, 4), (13, 4), (12, 4), (11, 3), (10, 3), (9, 2), (8, 2), (7, 2), (6, 2), (5, 1), (4, 1), (3, 1), (2, 0), (1, 0), (0, 0)] {
                    set(out, i, p(j));
                }
            }
            _ => *out = *par,
        }
    } else {
        match num {
            34 | 17 => {
                set(out, 0, (2 * p(0) + p(1)) / 3);
                set(out, 1, (p(1) + 2 * p(2)) / 3);
                set(out, 2, (2 * p(3) + p(4)) / 3);
                set(out, 3, (p(4) + 2 * p(5)) / 3);
                set(out, 4, (p(6) + p(7)) / 2);
                set(out, 5, (p(8) + p(9)) / 2);
                set(out, 6, p(10));
                set(out, 7, p(11));
                set(out, 8, (p(12) + p(13)) / 2);
                set(out, 9, (p(14) + p(15)) / 2);
                set(out, 10, p(16));
                if full {
                    set(out, 11, p(17));
                    set(out, 12, p(18));
                    set(out, 13, p(19));
                    set(out, 14, (p(20) + p(21)) / 2);
                    set(out, 15, (p(22) + p(23)) / 2);
                    set(out, 16, (p(24) + p(25)) / 2);
                    set(out, 17, (p(26) + p(27)) / 2);
                    set(out, 18, (p(28) + p(29) + p(30) + p(31)) / 4);
                    set(out, 19, (p(32) + p(33)) / 2);
                }
            }
            10 | 5 => {
                let top = if full {
                    9
                } else {
                    out[10] = 0;
                    4
                };
                for b in (0..=top).rev() {
                    out[2 * b] = par[b];
                    out[2 * b + 1] = par[b];
                }
            }
            _ => *out = *par,
        }
    }
}

/// The last envelope's matrices, kept from a 20-band frame, onto 34
/// bands (and back below).
fn map_val_20_to_34(par: &mut [f32; MAX_PAR]) {
    let p = *par;
    for (i, j) in [
        (33, 19), (32, 19), (31, 18), (30, 18), (29, 18), (28, 18), (27, 17), (26, 17), (25, 16), (24, 16), (23, 15), (22, 15), (21, 14), (20, 14), (19, 13), (18, 12), (17, 11), (16, 10),
        (15, 9), (14, 9), (13, 8), (12, 8), (11, 7), (10, 6), (9, 5), (8, 5), (7, 4), (6, 4), (5, 3), (3, 2), (2, 1), (0, 0),
    ] {
        par[i] = p[j];
    }
    par[4] = 0.5 * (p[2] + p[3]);
    par[1] = 0.5 * (p[0] + p[1]);
}

fn map_val_34_to_20(par: &mut [f32; MAX_PAR]) {
    let p = *par;
    let third = 0.333_333_33;
    par[0] = (2.0 * p[0] + p[1]) * third;
    par[1] = (p[1] + 2.0 * p[2]) * third;
    par[2] = (2.0 * p[3] + p[4]) * third;
    par[3] = (p[4] + 2.0 * p[5]) * third;
    par[4] = 0.5 * (p[6] + p[7]);
    par[5] = 0.5 * (p[8] + p[9]);
    par[6] = p[10];
    par[7] = p[11];
    par[8] = 0.5 * (p[12] + p[13]);
    par[9] = 0.5 * (p[14] + p[15]);
    par[10] = p[16];
    par[11] = p[17];
    par[12] = p[18];
    par[13] = p[19];
    par[14] = 0.5 * (p[20] + p[21]);
    par[15] = 0.5 * (p[22] + p[23]);
    par[16] = 0.5 * (p[24] + p[25]);
    par[17] = 0.5 * (p[26] + p[27]);
    par[18] = 0.25 * (p[28] + p[29] + p[30] + p[31]);
    par[19] = 0.5 * (p[32] + p[33]);
}
