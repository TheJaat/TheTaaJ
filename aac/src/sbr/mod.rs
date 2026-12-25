//! Spectral band replication (K238's HE-AAC, m8-small-1; ISO/IEC
//! 14496-3, 4.6.18): the core codes the lower half of the band at half
//! the rate, and SBR's few bits a frame say how to rebuild the upper
//! half from it - which part of the low band to copy up (patches), its
//! spectral envelope (energies by time and frequency), how much noise
//! and which added sines, and how much of the copy's tonality to
//! filter away. The core's samples go through a 32-band QMF analysis,
//! the high band is made and shaped in the QMF domain, and a 64-band
//! synthesis gives twice the core's rate.
//!
//! - `Sbr::read`: an SBR extension payload (from a fill element after
//!   its channel element): the header when there is one, then the
//!   frame's data - the time/frequency grid, the delta-coded envelope
//!   and noise floor values (the standard's ten Huffman books,
//!   `tables`), inverse filtering levels, added sines, and an extension
//!   that may carry parametric stereo (`ps`).
//! - The frequency tables made from a header (4.6.18.3): the master
//!   table, the high- and low-resolution tables, the noise floor and
//!   limiter bands, and the patches.
//! - `Sbr::apply`: one element's 1024 core samples a channel to 2048
//!   (4.6.18.5-4.6.18.7): QMF analysis, the low band's inverse-filter
//!   coefficients (covariance method) and chirp factors, high-band
//!   generation by patching, then the envelope adjustment - the
//!   envelope estimated, gains limited and compensated, smoothed, noise
//!   and sines added - and QMF synthesis.
//!
//! # Where it comes from
//!
//! The decoding process is the standard's, as FFmpeg's and fdk-aac's
//! decoders also carry it out (their sources were read to settle what
//! the standard's text left to the reader; no code was copied). The
//! tables are the standard's, written by `tools/sbr-tables.py` from
//! faad2's copy. The host tests decode HE-AAC files made by fdk-aac's
//! encoder and hold the samples to fdk-aac's own decoder's.
//!
//! # Untrusted input
//!
//! Every value read is checked against the standard's bounds before it
//! indexes anything (time borders monotone and inside the frame, band
//! counts inside the tables, patches inside the low band); a payload
//! that breaks one turns SBR off for the element until the next header
//! (the low band is then only upsampled), never a panic.

// The steps index several tables by one band counter, as the
// standard writes them.
#![allow(clippy::needless_range_loop)]

pub mod ps;
pub mod qmf;
pub mod tables;

use crate::bits::Bits;
use crate::huffman::Book;
use crate::maths;
use alloc::boxed::Box;

/// A complex QMF sample: real, imaginary.
/// The smoothing window over the last five slots' gains (4.6.18.7.6's
/// h_smooth), the newest first.
const SMOOTH: [f32; 5] = [0.333_333_33, 0.301_502_83, 0.218_169_5, 0.115_163_83, 0.031_830_5];

pub type Cx = [f32; 2];

/// A fill element's extension types that carry SBR (4.5.2.8.2.2).
pub const EXT_SBR_DATA: u8 = 13;
pub const EXT_SBR_DATA_CRC: u8 = 14;

/// What is made once for every SBR element of a stream: the Huffman
/// books (SBR's and PS's) and the QMF banks' tables.
pub struct Shared {
    t_env_1_5: Book,
    f_env_1_5: Book,
    t_env_bal_1_5: Book,
    f_env_bal_1_5: Book,
    t_env_3_0: Book,
    f_env_3_0: Book,
    t_env_bal_3_0: Book,
    f_env_bal_3_0: Book,
    t_noise_3_0: Book,
    t_noise_bal_3_0: Book,
    pub ps: ps::Books,
    kernels: qmf::Kernels,
}

impl Shared {
    pub fn new() -> Shared {
        use tables::*;
        let book = |t: &[(u32, u8)]| Book::new(t).expect("the standard's SBR books are complete prefix codes");
        Shared {
            t_env_1_5: book(&T_ENV_1_5),
            f_env_1_5: book(&F_ENV_1_5),
            t_env_bal_1_5: book(&T_ENV_BAL_1_5),
            f_env_bal_1_5: book(&F_ENV_BAL_1_5),
            t_env_3_0: book(&T_ENV_3_0),
            f_env_3_0: book(&F_ENV_3_0),
            t_env_bal_3_0: book(&T_ENV_BAL_3_0),
            f_env_bal_3_0: book(&F_ENV_BAL_3_0),
            t_noise_3_0: book(&T_NOISE_3_0),
            t_noise_bal_3_0: book(&T_NOISE_BAL_3_0),
            ps: ps::Books::new(),
            kernels: qmf::Kernels::new(),
        }
    }
}

impl Default for Shared {
    fn default() -> Shared {
        Shared::new()
    }
}

/// A book and its values' offset.
fn value(book: &Book, offset: i32, b: &mut Bits) -> i32 {
    book.decode(b) as i32 - offset
}

/// What a header says about the frequency tables: a change makes them
/// again (`reset`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Spectrum {
    start_freq: u8,
    stop_freq: u8,
    xover_band: u8,
    freq_scale: u8,
    alter_scale: u8,
    noise_bands: u8,
}

/// The frequency tables (4.6.18.3), made from a header's `Spectrum` at
/// the output rate.
#[derive(Clone, Debug, PartialEq)]
pub struct Bands {
    k0: usize,
    k2: usize,
    /// The first QMF band SBR makes, and how many it makes.
    pub kx: usize,
    pub m: usize,
    n_master: usize,
    f_master: [u16; 49],
    /// The low- and high-resolution tables' band counts.
    pub n: [usize; 2],
    f_low: [u16; 25],
    f_high: [u16; 49],
    pub n_q: usize,
    f_noise: [u16; 6],
    pub n_lim: usize,
    f_lim: [u16; 30],
    pub patches: usize,
    patch_count: [u8; 6],
    patch_start: [u8; 6],
}

/// The bands of a geometric spacing (the standard's
/// round(start (stop/start)^(k/num)) differences), as `num` widths.
fn make_bands(start: usize, stop: usize, num: usize, out: &mut [i32]) {
    let ratio = maths::log2(stop as f64 / start as f64);
    let mut previous = start as i32;
    for (k, o) in out.iter_mut().enumerate().take(num) {
        let present = if k + 1 == num { stop as i32 } else { maths::round_even(start as f64 * maths::exp2(ratio * (k + 1) as f64 / num as f64)) as i32 };
        *o = present - previous;
        previous = present;
    }
}

impl Bands {
    /// The tables for `spectrum` at the output rate `rate`, or None
    /// where the standard's requirements (4.6.18.3.6) are not met.
    fn new(rate: u32, sp: &Spectrum, limiter_bands: u8) -> Option<Bands> {
        let offset: &[i8; 16] = match rate {
            16000 => &[-8, -7, -6, -5, -4, -3, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7],
            22050 => &[-5, -4, -3, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13],
            24000 => &[-5, -3, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13, 16],
            32000 => &[-6, -4, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13, 16],
            44100 | 48000 | 64000 => &[-4, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13, 16, 20],
            88200 | 96000 => &[-2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13, 16, 20, 24],
            _ => return None,
        };
        let temp: u32 = if rate < 32000 {
            3000
        } else if rate < 64000 {
            4000
        } else {
            5000
        };
        let start_min = ((temp << 7) + rate / 2) / rate;
        let stop_min = ((temp << 8) + rate / 2) / rate;
        let k0 = start_min as i32 + i32::from(offset[usize::from(sp.start_freq & 15)]);
        let mut k2 = match sp.stop_freq {
            0..=13 => {
                let mut dk = [0i32; 13];
                make_bands(stop_min as usize, 64, 13, &mut dk);
                dk.sort_unstable();
                stop_min as i32 + dk.iter().take(usize::from(sp.stop_freq)).sum::<i32>()
            }
            14 => 2 * k0,
            15 => 3 * k0,
            _ => return None,
        };
        k2 = k2.min(64);
        let max_subbands = if rate <= 32000 {
            48
        } else if rate == 44100 {
            35
        } else {
            32
        };
        if k0 <= 0 || k2 <= k0 || k2 - k0 > max_subbands {
            return None;
        }
        let (k0, k2) = (k0 as usize, k2 as usize);
        let mut f_master = [0u16; 49];
        let n_master;
        if sp.freq_scale == 0 {
            let dk = usize::from(sp.alter_scale) + 1;
            n_master = ((k2 - k0 + (dk & 2)) >> dk) << 1;
            if n_master == 0 || n_master > 48 {
                return None;
            }
            let mut widths = [dk as i32; 49];
            let diff = k2 as i32 - k0 as i32 - (n_master * dk) as i32;
            if diff < 0 {
                widths[1] -= 1;
                if diff < -1 {
                    widths[2] -= 1;
                }
            } else if diff > 0 {
                widths[n_master] += 1;
            }
            let mut at = k0 as i32;
            f_master[0] = k0 as u16;
            for k in 1..=n_master {
                at += widths[k];
                if widths[k] <= 0 || at > 64 {
                    return None;
                }
                f_master[k] = at as u16;
            }
        } else {
            let half_bands = 7.0 - f64::from(sp.freq_scale);
            let two_regions = 49 * k2 > 110 * k0;
            let k1 = if two_regions { 2 * k0 } else { k2 };
            let bands0 = 2 * maths::round_even(half_bands * maths::log2(k1 as f64 / k0 as f64));
            if bands0 <= 0 || bands0 > 48 {
                return None;
            }
            let bands0 = bands0 as usize;
            let mut vk0 = [0i32; 49];
            make_bands(k0, k1, bands0, &mut vk0[1..]);
            vk0[1..=bands0].sort_unstable();
            let vdk0_max = vk0[bands0];
            vk0[0] = k0 as i32;
            for k in 1..=bands0 {
                if vk0[k] <= 0 {
                    return None;
                }
                vk0[k] += vk0[k - 1];
            }
            if two_regions {
                let warp = if sp.alter_scale != 0 { 0.769_230_769_230_769_2 } else { 1.0 };
                let bands1 = 2 * maths::round_even(half_bands * warp * maths::log2(k2 as f64 / k1 as f64));
                if bands1 <= 0 || bands0 as i64 + bands1 > 48 {
                    return None;
                }
                let bands1 = bands1 as usize;
                let mut vk1 = [0i32; 49];
                make_bands(k1, k2, bands1, &mut vk1[1..]);
                let vdk1_min = *vk1[1..=bands1].iter().min()?;
                if vdk1_min < vdk0_max {
                    vk1[1..=bands1].sort_unstable();
                    let change = (vdk0_max - vk1[1]).min((vk1[bands1] - vk1[1]) >> 1);
                    vk1[1] += change;
                    vk1[bands1] -= change;
                }
                vk1[1..=bands1].sort_unstable();
                vk1[0] = k1 as i32;
                for k in 1..=bands1 {
                    if vk1[k] <= 0 {
                        return None;
                    }
                    vk1[k] += vk1[k - 1];
                }
                n_master = bands0 + bands1;
                for k in 0..=bands0 {
                    f_master[k] = vk0[k] as u16;
                }
                for k in 1..=bands1 {
                    f_master[bands0 + k] = vk1[k] as u16;
                }
            } else {
                n_master = bands0;
                for k in 0..=bands0 {
                    f_master[k] = vk0[k] as u16;
                }
            }
            if f_master[..=n_master].iter().any(|&f| f > 64) {
                return None;
            }
        }
        let xover = usize::from(sp.xover_band);
        if xover >= n_master {
            return None;
        }
        // The derived tables (4.6.18.3.2).
        let n_high = n_master - xover;
        let n_low = (n_high + 1) >> 1;
        let mut f_high = [0u16; 49];
        f_high[..=n_high].copy_from_slice(&f_master[xover..=n_master]);
        let kx = usize::from(f_high[0]);
        let m = usize::from(f_high[n_high]) - kx;
        if kx + m > 64 || kx > 32 || m == 0 {
            return None;
        }
        let mut f_low = [0u16; 25];
        f_low[0] = f_high[0];
        let odd = n_high & 1;
        for k in 1..=n_low {
            f_low[k] = f_high[2 * k - odd];
        }
        let n_q = maths::round_even(f64::from(sp.noise_bands) * maths::log2(k2 as f64 / kx as f64)).max(1);
        if n_q > 5 {
            return None;
        }
        let n_q = n_q as usize;
        let mut f_noise = [0u16; 6];
        f_noise[0] = f_low[0];
        let mut at = 0;
        for k in 1..=n_q {
            at += (n_low - at) / (n_q + 1 - k);
            f_noise[k] = f_low[at];
        }
        let mut bands = Bands {
            k0,
            k2,
            kx,
            m,
            n_master,
            f_master,
            n: [n_low, n_high],
            f_low,
            f_high,
            n_q,
            f_noise,
            n_lim: 0,
            f_lim: [0; 30],
            patches: 0,
            patch_count: [0; 6],
            patch_start: [0; 6],
        };
        bands.make_patches(rate)?;
        bands.make_limiter(limiter_bands);
        Some(bands)
    }

    /// The patches (4.6.18.6.3, figure 4.46): which low bands are copied
    /// to each run of high bands.
    fn make_patches(&mut self, rate: u32) -> Option<()> {
        let (k0, kx, m) = (self.k0 as i32, self.kx as i32, self.m as i32);
        let f = |i: usize| i32::from(self.f_master[i]);
        let goal = ((1000u32 << 11) + rate / 2) / rate;
        let mut k = if (goal as i32) < kx + m { (0..=self.n_master).find(|&i| f(i) >= goal as i32).unwrap_or(self.n_master) } else { self.n_master };
        let (mut msb, mut usb) = (k0, kx);
        let (mut last_k, mut last_msb) = (usize::MAX, -1);
        let mut sb;
        self.patches = 0;
        for _ in 0..64 {
            if k == last_k && msb == last_msb {
                return None;
            }
            last_k = k;
            last_msb = msb;
            let mut i = k;
            let mut odd;
            loop {
                sb = f(i);
                odd = (sb + k0) & 1;
                if i == 0 || sb <= k0 - 1 + msb - odd {
                    break;
                }
                i -= 1;
            }
            if self.patches > 5 {
                return None;
            }
            let count = (sb - usb).max(0);
            let start = k0 - odd - count;
            if count > 0 {
                if start < 0 {
                    return None;
                }
                self.patch_count[self.patches] = count as u8;
                self.patch_start[self.patches] = start as u8;
                usb = sb;
                msb = sb;
                self.patches += 1;
            } else {
                msb = kx;
            }
            if f(k) - sb < 3 {
                k = self.n_master;
            }
            if sb == kx + m {
                if self.patches > 1 && self.patch_count[self.patches - 1] < 3 {
                    self.patches -= 1;
                }
                return if self.patches == 0 { None } else { Some(()) };
            }
        }
        None
    }

    /// The limiter bands (4.6.18.3.5): the low table and the patches'
    /// borders, merged where bands would be narrower than the setting's
    /// bands an octave (none: one band over the whole high band).
    fn make_limiter(&mut self, limiter_bands: u8) {
        let n_low = self.n[0];
        if limiter_bands == 0 {
            self.f_lim[0] = self.f_low[0];
            self.f_lim[1] = self.f_low[n_low];
            self.n_lim = 1;
            return;
        }
        // 2^(0.49 / bands an octave): 1.2, 2 or 3 of them.
        let warped = [1.327_151_742_338_568, 1.185_092_770_941_582_1, 1.119_871_604_046_759_1][usize::from(limiter_bands - 1).min(2)];
        let mut borders = [0u16; 7];
        borders[0] = self.kx as u16;
        for k in 1..=self.patches {
            borders[k] = borders[k - 1] + u16::from(self.patch_count[k - 1]);
        }
        let borders = &borders[..=self.patches];
        let total = n_low + self.patches;
        let mut lim = [0u16; 30];
        lim[..=n_low].copy_from_slice(&self.f_low[..=n_low]);
        lim[n_low + 1..total].copy_from_slice(&borders[1..self.patches]);
        lim[..total].sort_unstable();
        let mut n_lim = total - 1;
        let (mut inp, mut out) = (1usize, 0usize);
        while out < n_lim && inp < total {
            if f64::from(lim[inp]) >= f64::from(lim[out]) * warped {
                out += 1;
                lim[out] = lim[inp];
                inp += 1;
            } else if lim[inp] == lim[out] || !borders.contains(&lim[inp]) {
                inp += 1;
                n_lim -= 1;
            } else if !borders.contains(&lim[out]) {
                lim[out] = lim[inp];
                inp += 1;
                n_lim -= 1;
            } else {
                out += 1;
                lim[out] = lim[inp];
                inp += 1;
            }
        }
        self.f_lim = lim;
        self.n_lim = n_lim.max(1);
    }
}

/// The frame classes of the time grid (4.6.18.3.3).
const FIXFIX: u8 = 0;
const FIXVAR: u8 = 1;
const VARFIX: u8 = 2;
// VARVAR (3) is the match's last arm.

/// The time slots of a frame (numTimeSlots, of two QMF slots each) and
/// the HF adjustment's offset into the high band's slots (t_HFAdj).
const SLOTS: i32 = 16;
const ADJ: usize = 2;

/// One channel's SBR data and memories.
struct Channel {
    frame_class: u8,
    num_env: usize,
    /// [0]: the previous frame's last envelope's.
    freq_res: [u8; 9],
    num_noise: usize,
    df_env: [bool; 8],
    df_noise: [bool; 2],
    /// [0] this frame's, [1] the last.
    invf_mode: [[u8; 5]; 2],
    add_harmonic_flag: bool,
    add_harmonic: [bool; 48],
    amp_res: bool,
    t_env: [i32; 9],
    t_env_num_env_old: i32,
    t_q: [i32; 3],
    /// The transient's envelope: [0] the last frame's (-1 none, 0 its
    /// last), [1] this frame's.
    e_a: [i32; 2],
    env_facs_q: [[i32; 48]; 9],
    env_facs: [[f32; 48]; 9],
    noise_facs_q: [[i32; 5]; 3],
    noise_facs: [[f32; 5]; 3],
    bw: [f32; 5],
    s_indexmapped: [[bool; 48]; 9],
    g_temp: [[f32; 48]; 42],
    q_temp: [[f32; 48]; 42],
    index_noise: usize,
    index_sine: usize,
    analysis: qmf::Analysis,
    synthesis: qmf::Synthesis,
    /// The QMF analysis of this frame and the last ([ypos] this one's).
    w: [[[Cx; 32]; 32]; 2],
    ypos: usize,
    /// The adjusted high band, this frame's and the last's.
    y: [[[Cx; 64]; 38]; 2],
}

impl Channel {
    fn new() -> Box<Channel> {
        Box::new(Channel {
            frame_class: 0,
            num_env: 0,
            freq_res: [0; 9],
            num_noise: 0,
            df_env: [false; 8],
            df_noise: [false; 2],
            invf_mode: [[0; 5]; 2],
            add_harmonic_flag: false,
            add_harmonic: [false; 48],
            amp_res: false,
            t_env: [0; 9],
            t_env_num_env_old: 0,
            t_q: [0; 3],
            e_a: [-1, -1],
            env_facs_q: [[0; 48]; 9],
            env_facs: [[0.0; 48]; 9],
            noise_facs_q: [[0; 5]; 3],
            noise_facs: [[0.0; 5]; 3],
            bw: [0.0; 5],
            s_indexmapped: [[false; 48]; 9],
            g_temp: [[0.0; 48]; 42],
            q_temp: [[0.0; 48]; 42],
            index_noise: 0,
            index_sine: 0,
            analysis: qmf::Analysis::new(),
            synthesis: qmf::Synthesis::new(),
            w: [[[[0.0; 2]; 32]; 32]; 2],
            ypos: 0,
            y: [[[[0.0; 2]; 64]; 38]; 2],
        })
    }

    /// The time/frequency grid (4.5.2.8.2.3, sbr_grid).
    fn read_grid(&mut self, b: &mut Bits, amp_res_header: bool) -> Option<()> {
        let old_num_env = self.num_env;
        self.freq_res[0] = self.freq_res[self.num_env];
        self.amp_res = amp_res_header;
        self.t_env_num_env_old = self.t_env[self.num_env];
        let mut trail = SLOTS;
        let mut pointer = 0usize;
        let class = b.read(2) as u8;
        let num_env;
        match class {
            FIXFIX => {
                num_env = 1usize << b.read(2);
                if num_env > 5 {
                    return None;
                }
                if num_env == 1 {
                    self.amp_res = false;
                }
                self.t_env[0] = 0;
                self.t_env[num_env] = trail;
                let step = (trail + (num_env as i32 >> 1)) / num_env as i32;
                for i in 0..num_env - 1 {
                    self.t_env[i + 1] = self.t_env[i] + step;
                }
                let res = b.read(1) as u8;
                for i in 1..=num_env {
                    self.freq_res[i] = res;
                }
            }
            FIXVAR => {
                trail += b.read(2) as i32;
                let rel = b.read(2) as usize;
                num_env = rel + 1;
                self.t_env[0] = 0;
                self.t_env[num_env] = trail;
                for i in 0..rel {
                    self.t_env[num_env - 1 - i] = self.t_env[num_env - i] - 2 * b.read(2) as i32 - 2;
                }
                pointer = b.read(ceil_log2(num_env)) as usize;
                for i in 0..num_env {
                    self.freq_res[num_env - i] = b.read(1) as u8;
                }
            }
            VARFIX => {
                self.t_env[0] = b.read(2) as i32;
                let rel = b.read(2) as usize;
                num_env = rel + 1;
                self.t_env[num_env] = trail;
                for i in 0..rel {
                    self.t_env[i + 1] = self.t_env[i] + 2 * b.read(2) as i32 + 2;
                }
                pointer = b.read(ceil_log2(num_env)) as usize;
                for i in 1..=num_env {
                    self.freq_res[i] = b.read(1) as u8;
                }
            }
            _ => {
                // VARVAR
                self.t_env[0] = b.read(2) as i32;
                trail += b.read(2) as i32;
                let lead = b.read(2) as usize;
                let rel_trail = b.read(2) as usize;
                num_env = lead + rel_trail + 1;
                if num_env > 5 {
                    return None;
                }
                self.t_env[num_env] = trail;
                for i in 0..lead {
                    self.t_env[i + 1] = self.t_env[i] + 2 * b.read(2) as i32 + 2;
                }
                for i in 0..rel_trail {
                    self.t_env[num_env - 1 - i] = self.t_env[num_env - i] - 2 * b.read(2) as i32 - 2;
                }
                pointer = b.read(ceil_log2(num_env)) as usize;
                for i in 1..=num_env {
                    self.freq_res[i] = b.read(1) as u8;
                }
            }
        }
        self.num_env = num_env;
        self.frame_class = class;
        if pointer > num_env + 1 || self.t_env[0] < 0 {
            return None;
        }
        for i in 1..=num_env {
            if self.t_env[i - 1] >= self.t_env[i] {
                return None;
            }
        }
        self.num_noise = if num_env > 1 { 2 } else { 1 };
        self.t_q[0] = self.t_env[0];
        self.t_q[self.num_noise] = self.t_env[num_env];
        if self.num_noise > 1 {
            let idx = if class == FIXFIX {
                num_env >> 1
            } else if class & 1 == 1 {
                num_env - (pointer.saturating_sub(1)).max(1)
            } else if pointer == 0 {
                1
            } else if pointer == 1 {
                num_env - 1
            } else {
                pointer - 1
            };
            self.t_q[1] = self.t_env[idx.min(num_env)];
        }
        self.e_a[0] = if self.e_a[1] == old_num_env as i32 { 0 } else { -1 };
        self.e_a[1] = -1;
        if class & 1 == 1 && pointer != 0 {
            self.e_a[1] = (num_env + 1 - pointer) as i32;
        } else if class == VARFIX && pointer > 1 {
            self.e_a[1] = pointer as i32 - 1;
        }
        Some(())
    }

    /// A coupled pair's second channel takes the first's grid; what it
    /// keeps from its own last frame is kept.
    fn copy_grid(&mut self, from: &Channel) {
        self.freq_res[0] = self.freq_res[self.num_env];
        self.t_env_num_env_old = self.t_env[self.num_env];
        self.e_a[0] = if self.e_a[1] == self.num_env as i32 { 0 } else { -1 };
        self.freq_res[1..].copy_from_slice(&from.freq_res[1..]);
        self.t_env = from.t_env;
        self.t_q = from.t_q;
        self.num_env = from.num_env;
        self.amp_res = from.amp_res;
        self.num_noise = from.num_noise;
        self.frame_class = from.frame_class;
        self.e_a[1] = from.e_a[1];
    }

    fn read_dtdf(&mut self, b: &mut Bits) {
        for i in 0..self.num_env {
            self.df_env[i] = b.flag();
        }
        for i in 0..self.num_noise {
            self.df_noise[i] = b.flag();
        }
    }

    fn read_invf(&mut self, b: &mut Bits, n_q: usize) {
        self.invf_mode[1] = self.invf_mode[0];
        for i in 0..n_q {
            self.invf_mode[0][i] = b.read(2) as u8;
        }
    }

    /// The envelope's scalefactors (sbr_envelope), delta-coded in time or
    /// frequency; a coupled pair's second channel codes the balance.
    fn read_envelope(&mut self, b: &mut Bits, sh: &Shared, bands: &Bands, balance: bool) -> Option<()> {
        use tables::*;
        let delta = if balance { 2 } else { 1 };
        let odd = bands.n[1] & 1;
        let (bits, t, f, t_off, f_off) = match (balance, self.amp_res) {
            (true, true) => (5, &sh.t_env_bal_3_0, &sh.f_env_bal_3_0, T_ENV_BAL_3_0_OFFSET, F_ENV_BAL_3_0_OFFSET),
            (true, false) => (6, &sh.t_env_bal_1_5, &sh.f_env_bal_1_5, T_ENV_BAL_1_5_OFFSET, F_ENV_BAL_1_5_OFFSET),
            (false, true) => (6, &sh.t_env_3_0, &sh.f_env_3_0, T_ENV_3_0_OFFSET, F_ENV_3_0_OFFSET),
            (false, false) => (7, &sh.t_env_1_5, &sh.f_env_1_5, T_ENV_1_5_OFFSET, F_ENV_1_5_OFFSET),
        };
        for i in 0..self.num_env {
            let res = usize::from(self.freq_res[i + 1]);
            let count = bands.n[res];
            if self.df_env[i] {
                let previous_res = self.freq_res[i];
                for j in 0..count {
                    let k = if usize::from(previous_res) == res {
                        j
                    } else if res == 1 {
                        (j + odd) >> 1
                    } else if j == 0 {
                        0
                    } else {
                        2 * j - odd
                    };
                    self.env_facs_q[i + 1][j] = self.env_facs_q[i][k] + delta * value(t, t_off, b);
                    if !(0..=127).contains(&self.env_facs_q[i + 1][j]) {
                        return None;
                    }
                }
            } else {
                self.env_facs_q[i + 1][0] = delta * b.read(bits) as i32;
                for j in 1..count {
                    self.env_facs_q[i + 1][j] = self.env_facs_q[i + 1][j - 1] + delta * value(f, f_off, b);
                    if !(0..=127).contains(&self.env_facs_q[i + 1][j]) {
                        return None;
                    }
                }
            }
        }
        self.env_facs_q[0] = self.env_facs_q[self.num_env];
        Some(())
    }

    /// The noise floor's scalefactors (sbr_noise).
    fn read_noise(&mut self, b: &mut Bits, sh: &Shared, bands: &Bands, balance: bool) -> Option<()> {
        use tables::*;
        let delta = if balance { 2 } else { 1 };
        let (t, f, t_off, f_off) = if balance {
            (&sh.t_noise_bal_3_0, &sh.f_env_bal_3_0, T_NOISE_BAL_3_0_OFFSET, F_ENV_BAL_3_0_OFFSET)
        } else {
            (&sh.t_noise_3_0, &sh.f_env_3_0, T_NOISE_3_0_OFFSET, F_ENV_3_0_OFFSET)
        };
        for i in 0..self.num_noise {
            if self.df_noise[i] {
                for j in 0..bands.n_q {
                    self.noise_facs_q[i + 1][j] = self.noise_facs_q[i][j] + delta * value(t, t_off, b);
                    if !(0..=30).contains(&self.noise_facs_q[i + 1][j]) {
                        return None;
                    }
                }
            } else {
                self.noise_facs_q[i + 1][0] = delta * b.read(5) as i32;
                for j in 1..bands.n_q {
                    self.noise_facs_q[i + 1][j] = self.noise_facs_q[i + 1][j - 1] + delta * value(f, f_off, b);
                    if !(0..=30).contains(&self.noise_facs_q[i + 1][j]) {
                        return None;
                    }
                }
            }
        }
        self.noise_facs_q[0] = self.noise_facs_q[self.num_noise];
        Some(())
    }

    fn read_harmonics(&mut self, b: &mut Bits, bands: &Bands) {
        self.add_harmonic_flag = b.flag();
        if self.add_harmonic_flag {
            for i in 0..bands.n[1] {
                self.add_harmonic[i] = b.flag();
            }
        }
    }
}

fn ceil_log2(n: usize) -> u32 {
    [0, 1, 2, 2, 3, 3][n.min(5)]
}

/// A channel element's SBR: the header's settings, the frequency
/// tables, each channel's data and memories, and parametric stereo
/// (a single channel element only).
pub struct Sbr {
    /// The output rate (twice the core's).
    rate: u32,
    /// A header has been read (and the tables made from it).
    start: bool,
    /// This frame's header changed the tables.
    reset: bool,
    /// Data was read for this frame and not yet used.
    ready: bool,
    pair: bool,
    spectrum: Option<Spectrum>,
    amp_res: bool,
    limiter_bands: u8,
    limiter_gains: u8,
    interpol_freq: bool,
    smoothing_mode: bool,
    coupling: bool,
    bands: Option<Bands>,
    /// kx and M: [0] the last frame's, [1] this one's.
    kx: [usize; 2],
    m: [usize; 2],
    pushed: bool,
    channels: [Box<Channel>; 2],
    pub ps: Box<ps::Ps>,
    /// Whether the stream's parametric stereo may be used (a mono
    /// element whose output is two channels).
    ps_allowed: bool,
    // Scratch, kept to spare the allocations.
    x_low: Box<[[Cx; 40]; 32]>,
    x_high: Box<[[Cx; 40]; 64]>,
    x: Box<[[[Cx; 64]; 38]; 2]>,
    alpha0: [Cx; 64],
    alpha1: [Cx; 64],
    adj: Box<Adjust>,
}

/// The envelope adjuster's per-frame values, by envelope and band.
struct Adjust {
    e_origmapped: [[f32; 48]; 8],
    q_mapped: [[f32; 48]; 8],
    s_mapped: [[bool; 48]; 8],
    e_curr: [[f32; 48]; 8],
    q_m: [[f32; 48]; 8],
    s_m: [[f32; 48]; 8],
    gain: [[f32; 48]; 8],
}

impl Sbr {
    /// An element's SBR at output rate `rate`; `pair` for a channel
    /// pair element.
    pub fn new(rate: u32, pair: bool, ps_allowed: bool) -> Sbr {
        let mut sbr = Sbr {
            rate,
            start: false,
            reset: false,
            ready: false,
            pair,
            spectrum: None,
            amp_res: false,
            limiter_bands: 2,
            limiter_gains: 2,
            interpol_freq: true,
            smoothing_mode: true,
            coupling: false,
            bands: None,
            kx: [32, 32],
            m: [0, 0],
            pushed: false,
            channels: [Channel::new(), Channel::new()],
            ps: Box::new(ps::Ps::new()),
            ps_allowed,
            x_low: Box::new([[[0.0; 2]; 40]; 32]),
            x_high: Box::new([[[0.0; 2]; 40]; 64]),
            x: Box::new([[[[0.0; 2]; 64]; 38]; 2]),
            alpha0: [[0.0; 2]; 64],
            alpha1: [[0.0; 2]; 64],
            adj: Box::new(Adjust {
                e_origmapped: [[0.0; 48]; 8],
                q_mapped: [[0.0; 48]; 8],
                s_mapped: [[false; 48]; 8],
                e_curr: [[0.0; 48]; 8],
                q_m: [[0.0; 48]; 8],
                s_m: [[0.0; 48]; 8],
                gain: [[0.0; 48]; 8],
            }),
        };
        sbr.turn_off();
        sbr
    }

    /// Whether this is a channel pair element's.
    pub fn pair(&self) -> bool {
        self.pair
    }

    /// Whether SBR data has made a high band (false: only upsampling).
    pub fn active(&self) -> bool {
        self.start
    }

    pub fn bands(&self) -> Option<&Bands> {
        self.bands.as_ref()
    }

    /// Back to upsampling only, until the next header.
    fn turn_off(&mut self) {
        self.start = false;
        self.ready = false;
        self.kx[1] = 32;
        self.m[1] = 0;
        self.channels[0].e_a[1] = -1;
        self.channels[1].e_a[1] = -1;
        self.spectrum = None;
        self.bands = None;
    }

    /// One SBR extension payload: `data` holds its bits (after the fill
    /// element's 4-bit type), `crc` for EXT_SBR_DATA_CRC. A payload that
    /// breaks the standard turns SBR off.
    pub fn read(&mut self, sh: &Shared, data: &[u8], crc: bool) {
        let mut b = Bits::new(data);
        self.reset = false;
        if crc {
            b.skip(10); // bs_sbr_crc_bits (not checked)
        }
        self.kx[0] = self.kx[1];
        self.m[0] = self.m[1];
        self.pushed = true;
        if b.flag() {
            self.read_header(&mut b);
        }
        if self.reset {
            let spectrum = self.spectrum.expect("a header was read");
            match Bands::new(self.rate, &spectrum, self.limiter_bands) {
                Some(bands) => {
                    self.kx[1] = bands.kx;
                    self.m[1] = bands.m;
                    self.channels[0].index_noise = 0;
                    self.channels[1].index_noise = 0;
                    self.bands = Some(bands);
                }
                None => {
                    self.turn_off();
                    return;
                }
            }
        }
        if self.start && self.read_data(&mut b, sh).is_none() {
            self.turn_off();
        }
        if b.over {
            self.turn_off();
        }
    }

    fn read_header(&mut self, b: &mut Bits) {
        self.start = true;
        self.ready = false;
        self.amp_res = b.flag();
        let start_freq = b.read(4) as u8;
        let stop_freq = b.read(4) as u8;
        let xover_band = b.read(3) as u8;
        b.skip(2);
        let extra_1 = b.flag();
        let extra_2 = b.flag();
        let (freq_scale, alter_scale, noise_bands) = if extra_1 { (b.read(2) as u8, b.read(1) as u8, b.read(2) as u8) } else { (2, 1, 2) };
        let spectrum = Spectrum { start_freq, stop_freq, xover_band, freq_scale, alter_scale, noise_bands };
        if self.spectrum != Some(spectrum) {
            self.reset = true;
        }
        self.spectrum = Some(spectrum);
        let old_limiter = self.limiter_bands;
        if extra_2 {
            self.limiter_bands = b.read(2) as u8;
            self.limiter_gains = b.read(2) as u8;
            self.interpol_freq = b.flag();
            self.smoothing_mode = b.flag();
        } else {
            self.limiter_bands = 2;
            self.limiter_gains = 2;
            self.interpol_freq = true;
            self.smoothing_mode = true;
        }
        if self.limiter_bands != old_limiter && !self.reset {
            if let Some(bands) = self.bands.as_mut() {
                bands.make_limiter(self.limiter_bands);
            }
        }
    }

    fn read_data(&mut self, b: &mut Bits, sh: &Shared) -> Option<()> {
        let bands = self.bands.clone()?;
        self.ready = true;
        let [c0, c1] = &mut self.channels;
        if !self.pair {
            if b.flag() {
                b.skip(4);
            }
            c0.read_grid(b, self.amp_res)?;
            c0.read_dtdf(b);
            c0.read_invf(b, bands.n_q);
            c0.read_envelope(b, sh, &bands, false)?;
            c0.read_noise(b, sh, &bands, false)?;
            c0.read_harmonics(b, &bands);
        } else {
            if b.flag() {
                b.skip(8);
            }
            self.coupling = b.flag();
            if self.coupling {
                c0.read_grid(b, self.amp_res)?;
                c1.copy_grid(c0);
                c0.read_dtdf(b);
                c1.read_dtdf(b);
                c0.read_invf(b, bands.n_q);
                c1.invf_mode[1] = c1.invf_mode[0];
                c1.invf_mode[0] = c0.invf_mode[0];
                c0.read_envelope(b, sh, &bands, false)?;
                c0.read_noise(b, sh, &bands, false)?;
                c1.read_envelope(b, sh, &bands, true)?;
                c1.read_noise(b, sh, &bands, true)?;
            } else {
                c0.read_grid(b, self.amp_res)?;
                c1.read_grid(b, self.amp_res)?;
                c0.read_dtdf(b);
                c1.read_dtdf(b);
                c0.read_invf(b, bands.n_q);
                c1.read_invf(b, bands.n_q);
                c0.read_envelope(b, sh, &bands, false)?;
                c1.read_envelope(b, sh, &bands, false)?;
                c0.read_noise(b, sh, &bands, false)?;
                c1.read_noise(b, sh, &bands, false)?;
            }
            c0.read_harmonics(b, &bands);
            c1.read_harmonics(b, &bands);
        }
        if b.flag() {
            // bs_extended_data: extensions, PS among them.
            let mut left = b.read(4) as i32;
            if left == 15 {
                left += b.read(8) as i32;
            }
            left *= 8;
            while left > 7 && !b.over {
                let id = b.read(2);
                left -= 2;
                if id == 2 && !self.pair && self.ps_allowed {
                    left -= self.ps.read(b, &sh.ps, left.max(0) as usize) as i32;
                } else {
                    b.skip(left.max(0) as usize);
                    left = 0;
                }
            }
            if left > 0 {
                b.skip(left as usize);
            }
        }
        if b.over {
            return None;
        }
        Some(())
    }

    /// The envelope and noise floor scalefactors to energies (4.6.18.3.5,
    /// a coupled pair's balance undone).
    fn dequantize(&mut self, bands: &Bands) {
        // 2^(x/2) for whole x: the 1.5 dB steps.
        let half = |x: i32| maths::pow2_quarter(2 * x);
        let [c0, c1] = &mut self.channels;
        if self.pair && self.coupling {
            let pan = if c0.amp_res { 12 } else { 24 };
            for e in 1..=c0.num_env {
                for k in 0..bands.n[usize::from(c0.freq_res[e])] {
                    let (q0, q1) = (c0.env_facs_q[e][k], c1.env_facs_q[e][k]);
                    let (mut t1, t2) = if c0.amp_res { (half(2 * (q0 + 7)), half(2 * (pan - q1))) } else { (half(q0 + 14), half(pan - q1)) };
                    if t1 > 1e20 {
                        t1 = 1.0;
                    }
                    let fac = t1 / (1.0 + t2);
                    c0.env_facs[e][k] = fac;
                    c1.env_facs[e][k] = fac * t2;
                }
            }
            for e in 1..=c0.num_noise {
                for k in 0..bands.n_q {
                    let t1 = half(2 * (6 - c0.noise_facs_q[e][k] + 1));
                    let t2 = half(2 * (12 - c1.noise_facs_q[e][k]));
                    let fac = t1 / (1.0 + t2);
                    c0.noise_facs[e][k] = fac;
                    c1.noise_facs[e][k] = fac * t2;
                }
            }
        } else {
            let count = if self.pair { 2 } else { 1 };
            for c in self.channels.iter_mut().take(count) {
                for e in 1..=c.num_env {
                    for k in 0..bands.n[usize::from(c.freq_res[e])] {
                        let q = c.env_facs_q[e][k];
                        let mut v = if c.amp_res { half(2 * (q + 6)) } else { half(q + 12) };
                        if v > 1e20 {
                            v = 1.0;
                        }
                        c.env_facs[e][k] = v;
                    }
                }
                for e in 1..=c.num_noise {
                    for k in 0..bands.n_q {
                        c.noise_facs[e][k] = half(2 * (6 - c.noise_facs_q[e][k]));
                    }
                }
            }
        }
    }

    /// One element's frame: `input` the core's 1024 samples a channel
    /// (one or two), `out` 2048 a channel. A mono element gives two
    /// output channels when `out` has two (parametric stereo, or the
    /// one channel twice).
    pub fn apply(&mut self, sh: &Shared, input: [&[f32]; 2], out: [&mut [f32]; 2], stereo_out: bool) {
        if self.start && !self.ready {
            self.turn_off();
        }
        if !self.pushed {
            self.kx[0] = self.kx[1];
            self.m[0] = self.m[1];
        } else {
            self.pushed = false;
        }
        let bands = if self.start { self.bands.clone() } else { None };
        if let Some(b) = &bands {
            self.dequantize(b);
            self.ready = false;
        }
        let count = if self.pair { 2 } else { 1 };
        for ch in 0..count {
            let c = &mut self.channels[ch];
            let ypos = c.ypos;
            c.analysis.run(&sh.kernels, input[ch], &mut c.w[ypos]);
            self.low_band(ch);
            self.channels[ch].ypos ^= 1;
            if let Some(b) = &bands {
                self.high_band(ch, b);
            }
            self.assemble_x(ch);
        }
        let [o0, o1] = out;
        if !self.pair && stereo_out {
            if self.ps.started() {
                let top = self.kx[1] + self.m[1];
                let (left, right) = self.x.split_at_mut(1);
                self.ps.apply(&sh.ps, &mut left[0], &mut right[0], top);
            } else {
                self.x[1] = self.x[0];
            }
            let [c0, c1] = &mut self.channels;
            c0.synthesis.run(&sh.kernels, &self.x[0][..], o0);
            c1.synthesis.run(&sh.kernels, &self.x[1][..], o1);
        } else {
            let [c0, c1] = &mut self.channels;
            c0.synthesis.run(&sh.kernels, &self.x[0][..], o0);
            if self.pair {
                c1.synthesis.run(&sh.kernels, &self.x[1][..], o1);
            }
        }
    }

    /// The low band for the HF generator (X_low): 8 slots of the last
    /// frame's analysis, then this frame's 32.
    fn low_band(&mut self, ch: usize) {
        let c = &self.channels[ch];
        let now = c.ypos;
        for row in self.x_low.iter_mut() {
            *row = [[0.0; 2]; 40];
        }
        for k in 0..self.kx[1].min(32) {
            for i in 8..40 {
                self.x_low[k][i] = c.w[now][i - 8][k];
            }
        }
        for k in 0..self.kx[0].min(32) {
            for i in 0..8 {
                self.x_low[k][i] = c.w[now ^ 1][i + 24][k];
            }
        }
    }

    /// Inverse filtering, HF generation, and the envelope adjustment
    /// into this frame's Y.
    fn high_band(&mut self, ch: usize, bands: &Bands) {
        self.inverse_filter(bands.k0);
        self.chirp(ch, bands.n_q);
        if self.generate(ch, bands).is_none() {
            return;
        }
        self.map(ch, bands);
        self.estimate(ch, bands);
        self.gains(ch, bands);
        self.assemble(ch, bands);
    }

    /// The low band's prediction coefficients (4.6.18.6.2): the
    /// covariance method's alpha0 and alpha1 for each band below k0.
    fn inverse_filter(&mut self, k0: usize) {
        for k in 0..k0.min(32) {
            let x = &self.x_low[k];
            let mut phi = [[[0.0f32; 2]; 2]; 3];
            let mut r2 = x[0][0] * x[2][0] + x[0][1] * x[2][1];
            let mut i2 = x[0][0] * x[2][1] - x[0][1] * x[2][0];
            let (mut r1, mut i1, mut r0) = (0.0f32, 0.0f32, 0.0f32);
            for i in 1..38 {
                r0 += x[i][0] * x[i][0] + x[i][1] * x[i][1];
                r1 += x[i][0] * x[i + 1][0] + x[i][1] * x[i + 1][1];
                i1 += x[i][0] * x[i + 1][1] - x[i][1] * x[i + 1][0];
                r2 += x[i][0] * x[i + 2][0] + x[i][1] * x[i + 2][1];
                i2 += x[i][0] * x[i + 2][1] - x[i][1] * x[i + 2][0];
            }
            phi[0][1] = [r2, i2];
            phi[2][1][0] = r0 + x[0][0] * x[0][0] + x[0][1] * x[0][1];
            phi[1][0][0] = r0 + x[38][0] * x[38][0] + x[38][1] * x[38][1];
            phi[1][1] = [r1 + x[0][0] * x[1][0] + x[0][1] * x[1][1], i1 + x[0][0] * x[1][1] - x[0][1] * x[1][0]];
            phi[0][0] = [r1 + x[38][0] * x[39][0] + x[38][1] * x[39][1], i1 + x[38][0] * x[39][1] - x[38][1] * x[39][0]];
            let dk = phi[2][1][0] * phi[1][0][0] - (phi[1][1][0] * phi[1][1][0] + phi[1][1][1] * phi[1][1][1]) / 1.000_001;
            let mut a1 = [0.0f32; 2];
            if dk != 0.0 {
                let re = phi[0][0][0] * phi[1][1][0] - phi[0][0][1] * phi[1][1][1] - phi[0][1][0] * phi[1][0][0];
                let im = phi[0][0][0] * phi[1][1][1] + phi[0][0][1] * phi[1][1][0] - phi[0][1][1] * phi[1][0][0];
                a1 = [re / dk, im / dk];
            }
            let mut a0 = [0.0f32; 2];
            if phi[1][0][0] != 0.0 {
                let re = phi[0][0][0] + a1[0] * phi[1][1][0] + a1[1] * phi[1][1][1];
                let im = phi[0][0][1] + a1[1] * phi[1][1][0] - a1[0] * phi[1][1][1];
                a0 = [-re / phi[1][0][0], -im / phi[1][0][0]];
            }
            // A ratio of tiny or broken numbers: no filtering (NaN fails
            // the comparison too, so is caught by the negation).
            let ok = |a: Cx| a[0] * a[0] + a[1] * a[1] < 16.0;
            if !(ok(a1) && ok(a0)) {
                a1 = [0.0; 2];
                a0 = [0.0; 2];
            }
            self.alpha0[k] = a0;
            self.alpha1[k] = a1;
        }
    }

    /// The chirp factors (4.6.18.6.2): how much of the inverse filter
    /// each noise band gets, from its inverse filtering level, smoothed.
    fn chirp(&mut self, ch: usize, n_q: usize) {
        let c = &mut self.channels[ch];
        for i in 0..n_q {
            let new = if c.invf_mode[0][i] + c.invf_mode[1][i] == 1 { 0.6 } else { [0.0, 0.75, 0.9, 0.98][usize::from(c.invf_mode[0][i] & 3)] };
            let bw = if new < c.bw[i] { 0.75 * new + 0.25 * c.bw[i] } else { 0.906_25 * new + 0.093_75 * c.bw[i] };
            c.bw[i] = if bw < 0.015_625 { 0.0 } else { bw };
        }
    }

    /// The high band by patching (4.6.18.6.3): each patch's low bands
    /// copied up, filtered by alpha0 and alpha1 at the noise band's
    /// chirp factor.
    fn generate(&mut self, ch: usize, bands: &Bands) -> Option<()> {
        let c = &self.channels[ch];
        let (start, end) = (2 * c.t_env[0] as usize + ADJ, 2 * c.t_env[c.num_env] as usize + ADJ);
        let mut k = bands.kx;
        let mut g = 0usize;
        for j in 0..bands.patches {
            for x in 0..usize::from(bands.patch_count[j]) {
                let p = usize::from(bands.patch_start[j]) + x;
                while g <= bands.n_q && k >= usize::from(bands.f_noise[g]) {
                    g += 1;
                }
                g = g.checked_sub(1)?;
                if k >= 64 || p >= 32 {
                    return None;
                }
                let bw = c.bw[g.min(4)];
                let (a0, a1) = (self.alpha0[p], self.alpha1[p]);
                let a = [a1[0] * bw * bw, a1[1] * bw * bw, a0[0] * bw, a0[1] * bw];
                let low = &self.x_low[p];
                let high = &mut self.x_high[k];
                for i in start.max(2)..end.min(40) {
                    high[i] = [
                        low[i - 2][0] * a[0] - low[i - 2][1] * a[1] + low[i - 1][0] * a[2] - low[i - 1][1] * a[3] + low[i][0],
                        low[i - 2][1] * a[0] + low[i - 2][0] * a[1] + low[i - 1][1] * a[2] + low[i - 1][0] * a[3] + low[i][1],
                    ];
                }
                k += 1;
            }
        }
        for row in self.x_high[k.min(64)..(bands.kx + bands.m).min(64)].iter_mut() {
            *row = [[0.0; 2]; 40];
        }
        Some(())
    }

    /// The envelope, noise floor and sines mapped onto QMF bands
    /// (4.6.18.7.2).
    fn map(&mut self, ch: usize, bands: &Bands) {
        let kx = bands.kx;
        let a = &mut self.adj;
        let c = &mut self.channels[ch];
        c.s_indexmapped[1..].iter_mut().for_each(|s| *s = [false; 48]);
        for e in 0..c.num_env {
            let res = usize::from(c.freq_res[e + 1]);
            let table: &[u16] = if res == 1 { &bands.f_high } else { &bands.f_low };
            for i in 0..bands.n[res] {
                for m in usize::from(table[i])..usize::from(table[i + 1]) {
                    a.e_origmapped[e][m - kx] = c.env_facs[e + 1][i];
                }
            }
            let k = usize::from(c.num_noise > 1 && c.t_env[e] >= c.t_q[1]);
            for i in 0..bands.n_q {
                for m in usize::from(bands.f_noise[i])..usize::from(bands.f_noise[i + 1]) {
                    a.q_mapped[e][m - kx] = c.noise_facs[k + 1][i];
                }
            }
            if c.add_harmonic_flag {
                for i in 0..bands.n[1] {
                    let mid = ((usize::from(bands.f_high[i]) + usize::from(bands.f_high[i + 1])) >> 1) - kx;
                    c.s_indexmapped[e + 1][mid] = c.add_harmonic[i] && (e as i32 >= c.e_a[1] || c.s_indexmapped[0][mid]);
                }
            }
            for i in 0..bands.n[res] {
                let (lo, hi) = (usize::from(table[i]) - kx, usize::from(table[i + 1]) - kx);
                let present = c.s_indexmapped[e + 1][lo..hi].iter().any(|&s| s);
                a.s_mapped[e][lo..hi].iter_mut().for_each(|s| *s = present);
            }
        }
        c.s_indexmapped[0] = c.s_indexmapped[c.num_env];
    }

    /// The high band's present energy (4.6.18.7.3), per QMF band or per
    /// scalefactor band (bs_interpol_freq).
    fn estimate(&mut self, ch: usize, bands: &Bands) {
        let c = &self.channels[ch];
        let kx = bands.kx;
        for e in 0..c.num_env {
            let (lb, ub) = (2 * c.t_env[e] as usize + ADJ, 2 * c.t_env[e + 1] as usize + ADJ);
            let sum = |k: usize| self.x_high[k][lb..ub].iter().map(|v| v[0] * v[0] + v[1] * v[1]).sum::<f32>();
            if self.interpol_freq {
                let recip = 0.5 / (c.t_env[e + 1] - c.t_env[e]) as f32;
                for m in 0..bands.m {
                    self.adj.e_curr[e][m] = sum(m + kx) * recip;
                }
            } else {
                let res = usize::from(c.freq_res[e + 1]);
                let table: &[u16] = if res == 1 { &bands.f_high } else { &bands.f_low };
                let size = 2 * (c.t_env[e + 1] - c.t_env[e]);
                for p in 0..bands.n[res] {
                    let (lo, hi) = (usize::from(table[p]), usize::from(table[p + 1]));
                    let total: f32 = (lo..hi).map(sum).sum::<f32>() / (size * (hi - lo) as i32) as f32;
                    for k in lo..hi {
                        self.adj.e_curr[e][k - kx] = total;
                    }
                }
            }
        }
    }

    /// The gains, noise and sine levels (4.6.18.7.4-5), limited per
    /// limiter band and compensated.
    fn gains(&mut self, ch: usize, bands: &Bands) {
        const LIMIT: [f32; 4] = [0.707_95, 1.0, 1.412_54, 1e10];
        let sqrt = |x: f32| maths::sqrt(f64::from(x)) as f32;
        let c = &self.channels[ch];
        let a = &mut self.adj;
        let kx = bands.kx;
        for e in 0..c.num_env {
            let delta = !(e as i32 == c.e_a[1] || e as i32 == c.e_a[0]);
            for k in 0..bands.n_lim {
                let (lo, hi) = (usize::from(bands.f_lim[k]).saturating_sub(kx), (usize::from(bands.f_lim[k + 1]).saturating_sub(kx)).min(48));
                let (mut sum0, mut sum1) = (0.0f32, 0.0f32);
                for m in lo..hi {
                    let orig = a.e_origmapped[e][m];
                    let q = a.q_mapped[e][m];
                    let curr = a.e_curr[e][m];
                    let temp = orig / (1.0 + q);
                    a.q_m[e][m] = sqrt(temp * q);
                    a.s_m[e][m] = if c.s_indexmapped[e + 1][m] { sqrt(temp) } else { 0.0 };
                    a.gain[e][m] = if !a.s_mapped[e][m] {
                        sqrt(orig / ((1.0 + curr) * (1.0 + if delta { q } else { 0.0 })))
                    } else {
                        sqrt(orig * q / ((1.0 + curr) * (1.0 + q)))
                    } + f32::MIN_POSITIVE;
                    sum0 += orig;
                    sum1 += curr;
                }
                let max = (LIMIT[usize::from(self.limiter_gains & 3)] * sqrt((f32::EPSILON + sum0) / (f32::EPSILON + sum1))).min(100_000.0);
                for m in lo..hi {
                    let q_max = a.q_m[e][m] * max / a.gain[e][m];
                    a.q_m[e][m] = a.q_m[e][m].min(q_max);
                    a.gain[e][m] = a.gain[e][m].min(max);
                }
                let (mut sum0, mut sum1) = (0.0f32, 0.0f32);
                for m in lo..hi {
                    sum0 += a.e_origmapped[e][m];
                    let noise = if delta && a.s_m[e][m] == 0.0 { a.q_m[e][m] * a.q_m[e][m] } else { 0.0 };
                    sum1 += a.e_curr[e][m] * a.gain[e][m] * a.gain[e][m] + a.s_m[e][m] * a.s_m[e][m] + noise;
                }
                let boost = sqrt((f32::EPSILON + sum0) / (f32::EPSILON + sum1)).min(1.584_893_2);
                for m in lo..hi {
                    a.gain[e][m] *= boost;
                    a.q_m[e][m] *= boost;
                    a.s_m[e][m] *= boost;
                }
            }
        }
    }

    /// The adjusted high band (4.6.18.7.6): gains and noise smoothed over
    /// time (unless smoothing is off or the envelope is a transient's),
    /// the noise floor or a sine added to each band.
    fn assemble(&mut self, ch: usize, bands: &Bands) {
        let h_sl = if self.smoothing_mode { 0 } else { 4 };
        let (kx, m_max) = (bands.kx, bands.m);
        let a = &self.adj;
        let c = &mut self.channels[ch];
        let ypos = c.ypos;
        let t0 = 2 * c.t_env[0] as usize;
        if self.reset {
            for i in 0..h_sl {
                c.g_temp[i + t0][..m_max].copy_from_slice(&a.gain[0][..m_max]);
                c.q_temp[i + t0][..m_max].copy_from_slice(&a.q_m[0][..m_max]);
            }
        } else if h_sl > 0 {
            let old = 2 * c.t_env_num_env_old as usize;
            for i in 0..4 {
                c.g_temp[i + t0] = c.g_temp[(i + old).min(41)];
                c.q_temp[i + t0] = c.q_temp[(i + old).min(41)];
            }
        }
        for e in 0..c.num_env {
            for i in 2 * c.t_env[e] as usize..2 * c.t_env[e + 1] as usize {
                c.g_temp[h_sl + i][..m_max].copy_from_slice(&a.gain[e][..m_max]);
                c.q_temp[h_sl + i][..m_max].copy_from_slice(&a.q_m[e][..m_max]);
            }
        }
        let (mut index_noise, mut sine) = (c.index_noise, c.index_sine);
        for e in 0..c.num_env {
            let transient = e as i32 == c.e_a[0] || e as i32 == c.e_a[1];
            for i in 2 * c.t_env[e] as usize..2 * c.t_env[e + 1] as usize {
                let mut g_filt = [0.0f32; 48];
                let mut q_filt = [0.0f32; 48];
                if h_sl > 0 && !transient {
                    for m in 0..m_max {
                        for j in 0..=h_sl {
                            g_filt[m] += c.g_temp[i + h_sl - j][m] * SMOOTH[j];
                            q_filt[m] += c.q_temp[i + h_sl - j][m] * SMOOTH[j];
                        }
                    }
                } else {
                    g_filt = c.g_temp[i + h_sl];
                    q_filt = c.q_temp[i + h_sl];
                }
                let y = &mut c.y[ypos][i];
                for m in 0..m_max {
                    let xh = self.x_high[m + kx][i + ADJ];
                    y[m + kx] = [xh[0] * g_filt[m], xh[1] * g_filt[m]];
                }
                // The sine's phase in quarter turns: 1, i, -1, -i (the
                // imaginary part's sign alternating with the band).
                let (re_sign, im_sign) = [(1.0f32, 0.0f32), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][sine];
                let mut im_sign = if (kx & 1) == 1 { -im_sign } else { im_sign };
                let mut noise = index_noise;
                for m in 0..m_max {
                    noise = (noise + 1) & 0x1FF;
                    let s = a.s_m[e][m];
                    let v = &mut y[m + kx];
                    if s != 0.0 {
                        v[0] += s * re_sign;
                        v[1] += s * im_sign;
                    } else if !transient {
                        let (nr, ni) = tables::NOISE[noise];
                        v[0] += q_filt[m] * nr;
                        v[1] += q_filt[m] * ni;
                    }
                    im_sign = -im_sign;
                }
                index_noise = (index_noise + m_max) & 0x1FF;
                sine = (sine + 1) & 3;
            }
        }
        c.index_noise = index_noise;
        c.index_sine = sine;
    }

    /// The QMF matrix for synthesis (X): the low band from X_low, the
    /// high band from Y - the last frame's for the slots its envelopes
    /// reached past its end, this frame's from there.
    fn assemble_x(&mut self, ch: usize) {
        let c = &self.channels[ch];
        let x = &mut self.x[ch];
        let i_temp = (2 * c.t_env_num_env_old - 32).max(0) as usize;
        let i_temp = i_temp.min(38);
        let (now, last) = (c.ypos, c.ypos ^ 1);
        for slot in x.iter_mut() {
            *slot = [[0.0; 2]; 64];
        }
        let (kx0, m0, kx1, m1) = (self.kx[0].min(64), self.m[0], self.kx[1].min(64), self.m[1]);
        for i in 0..i_temp {
            for k in 0..kx0.min(32) {
                x[i][k] = self.x_low[k][i + ADJ];
            }
            for k in kx0..(kx0 + m0).min(64) {
                x[i][k] = c.y[last][(i + 32).min(37)][k];
            }
        }
        for i in i_temp..38 {
            for k in 0..kx1.min(32) {
                x[i][k] = self.x_low[k][i + ADJ];
            }
        }
        for i in i_temp..32 {
            for k in kx1..(kx1 + m1).min(64) {
                x[i][k] = c.y[now][i][k];
            }
        }
    }
}

#[cfg(test)]
mod tests;
