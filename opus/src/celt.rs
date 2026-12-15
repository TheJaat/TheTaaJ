//! The CELT decoder (RFC 6716 section 4.3): a frame's energy per band
//! (coarse, fine and final, 4.3.2), the time-frequency resolution flags
//! (4.3.4.5), the bit allocation (4.3.3), the band shapes (`bands`), the
//! anti-collapse noise (4.3.5), the inverse MDCT (`mdct`), the pitch
//! post-filter (4.3.7.1) and the de-emphasis (4.3.7.2).
//!
//! Translated from libopus 1.5.2's celt/celt_decoder.c, celt/celt.c,
//! celt/quant_bands.c, celt/rate.c and the float parts of celt/bands.c,
//! with RFC 8251's changes (they are in that version). Only the standard
//! mode is here: 48 kHz, 2.5 to 20 ms frames, 21 bands; no Opus Custom.
//!
//! Packet loss concealment is not: a lost frame is silence (and the
//! decoder's memory is moved on by the frame, as silence), which is
//! what this crate promises instead of libopus's extrapolation.

use crate::bands::{self, lcg_rand, renormalise_vector};
use crate::celt_tables::*;
use crate::maths;
use crate::mdct;
use crate::range::{RangeDecoder, BITRES};
use crate::Error;

pub const NB_BANDS: usize = 21;
pub const OVERLAP: usize = 120;
const DECODE_BUFFER_SIZE: usize = 2048;
const COMBFILTER_MINPERIOD: i32 = 15;
const MAX_FINE_BITS: i32 = 8;
const FINE_OFFSET: i32 = 21;
const PREEMPH: f32 = 0.85000610;

/// The mean energy of each band, in base-2 log units (4.3.2.1).
const E_MEANS: [f32; 25] = [
    6.437500, 6.250000, 5.750000, 5.312500, 5.062500, 4.812500, 4.500000, 4.375000, 4.875000, 4.687500, 4.562500, 4.437500,
    4.875000, 4.625000, 4.312500, 4.500000, 4.375000, 4.625000, 4.750000, 4.437500, 3.750000, 3.750000, 3.750000, 3.750000,
    3.750000,
];
const PRED_COEF: [f32; 4] = [29440.0 / 32768.0, 26112.0 / 32768.0, 21248.0 / 32768.0, 16384.0 / 32768.0];
const BETA_COEF: [f32; 4] = [30147.0 / 32768.0, 22282.0 / 32768.0, 12124.0 / 32768.0, 6554.0 / 32768.0];
const BETA_INTRA: f32 = 4915.0 / 32768.0;

/// The Laplace parameters of the coarse energy (4.3.2.1): per frame size,
/// inter/intra, band, the probability of 0 and the decay, in Q8.
#[rustfmt::skip]
const E_PROB_MODEL: [[[u8; 42]; 2]; 4] = [
    [
        [72, 127, 65, 129, 66, 128, 65, 128, 64, 128, 62, 128, 64, 128, 64, 128, 92, 78, 92, 79, 92, 78, 90, 79, 116, 41, 115, 40, 114, 40, 132, 26, 132, 26, 145, 17, 161, 12, 176, 10, 177, 11],
        [24, 179, 48, 138, 54, 135, 54, 132, 53, 134, 56, 133, 55, 132, 55, 132, 61, 114, 70, 96, 74, 88, 75, 88, 87, 74, 89, 66, 91, 67, 100, 59, 108, 50, 120, 40, 122, 37, 97, 43, 78, 50],
    ],
    [
        [83, 78, 84, 81, 88, 75, 86, 74, 87, 71, 90, 73, 93, 74, 93, 74, 109, 40, 114, 36, 117, 34, 117, 34, 143, 17, 145, 18, 146, 19, 162, 12, 165, 10, 178, 7, 189, 6, 190, 8, 177, 9],
        [23, 178, 54, 115, 63, 102, 66, 98, 69, 99, 74, 89, 71, 91, 73, 91, 78, 89, 86, 80, 92, 66, 93, 64, 102, 59, 103, 60, 104, 60, 117, 52, 123, 44, 138, 35, 133, 31, 97, 38, 77, 45],
    ],
    [
        [61, 90, 93, 60, 105, 42, 107, 41, 110, 45, 116, 38, 113, 38, 112, 38, 124, 26, 132, 27, 136, 19, 140, 20, 155, 14, 159, 16, 158, 18, 170, 13, 177, 10, 187, 8, 192, 6, 175, 9, 159, 10],
        [21, 178, 59, 110, 71, 86, 75, 85, 84, 83, 91, 66, 88, 73, 87, 72, 92, 75, 98, 72, 105, 58, 107, 54, 115, 52, 114, 55, 112, 56, 129, 51, 132, 40, 150, 33, 140, 29, 98, 35, 77, 42],
    ],
    [
        [42, 121, 96, 66, 108, 43, 111, 40, 117, 44, 123, 32, 120, 36, 119, 33, 127, 33, 134, 34, 139, 21, 147, 23, 152, 20, 158, 25, 154, 26, 166, 21, 173, 16, 184, 13, 184, 10, 150, 13, 139, 15],
        [22, 178, 63, 114, 74, 82, 84, 83, 92, 82, 103, 62, 96, 72, 96, 67, 101, 73, 107, 72, 113, 55, 118, 52, 125, 52, 118, 52, 117, 55, 135, 49, 137, 39, 157, 32, 145, 29, 97, 33, 77, 40],
    ],
];

const SMALL_ENERGY_ICDF: [u8; 3] = [2, 1, 0];
const TRIM_ICDF: [u8; 11] = [126, 124, 119, 109, 87, 41, 19, 9, 4, 2, 0];
const SPREAD_ICDF: [u8; 4] = [25, 23, 2, 0];
const TAPSET_ICDF: [u8; 3] = [2, 1, 0];
const LOG2_FRAC_TABLE: [u8; 24] = [0, 8, 13, 16, 19, 21, 23, 24, 26, 27, 28, 29, 30, 31, 32, 32, 33, 34, 34, 35, 36, 36, 37, 37];

/// The resolution changes per band: [LM][4*transient + 2*tf_select + flag].
const TF_SELECT_TABLE: [[i8; 8]; 4] =
    [[0, -1, 0, -1, 0, -1, 0, -1], [0, -1, 0, -2, 1, 0, 1, -1], [0, -2, 0, -3, 2, 0, 1, -1], [0, -2, 0, -3, 3, 0, 1, -1]];

fn band_width(i: usize) -> usize {
    (EBANDS[i + 1] - EBANDS[i]) as usize
}

pub struct CeltDecoder {
    /// Output channels (1 or 2).
    channels: usize,
    /// First and last-plus-one band to decode: hybrid frames start at 17,
    /// narrower bandwidths end early.
    pub start: usize,
    pub end: usize,
    disable_inv: bool,
    rng: u32,
    postfilter_period: i32,
    postfilter_period_old: i32,
    postfilter_gain: f32,
    postfilter_gain_old: f32,
    postfilter_tapset: usize,
    postfilter_tapset_old: usize,
    preemph_mem: [f32; 2],
    /// Per channel DECODE_BUFFER_SIZE + OVERLAP samples of history.
    decode_mem: alloc::vec::Vec<f32>,
    old_band_e: [f32; 2 * NB_BANDS],
    old_log_e: [f32; 2 * NB_BANDS],
    old_log_e2: [f32; 2 * NB_BANDS],
    background_log_e: [f32; 2 * NB_BANDS],
    /// Frames since the last good one, in 2.5 ms units (only counted:
    /// the energy prediction after a loss is made safe with it).
    loss_duration: i32,
}

impl CeltDecoder {
    pub fn new(channels: usize) -> CeltDecoder {
        let mut d = CeltDecoder {
            channels,
            start: 0,
            end: NB_BANDS,
            disable_inv: channels == 1,
            rng: 0,
            postfilter_period: 0,
            postfilter_period_old: 0,
            postfilter_gain: 0.0,
            postfilter_gain_old: 0.0,
            postfilter_tapset: 0,
            postfilter_tapset_old: 0,
            preemph_mem: [0.0; 2],
            decode_mem: alloc::vec![0.0; channels * (DECODE_BUFFER_SIZE + OVERLAP)],
            old_band_e: [0.0; 2 * NB_BANDS],
            old_log_e: [0.0; 2 * NB_BANDS],
            old_log_e2: [0.0; 2 * NB_BANDS],
            background_log_e: [0.0; 2 * NB_BANDS],
            loss_duration: 0,
        };
        d.reset();
        d
    }

    /// Forgets everything decoded (OPUS_RESET_STATE).
    pub fn reset(&mut self) {
        self.rng = 0;
        self.postfilter_period = 0;
        self.postfilter_period_old = 0;
        self.postfilter_gain = 0.0;
        self.postfilter_gain_old = 0.0;
        self.postfilter_tapset = 0;
        self.postfilter_tapset_old = 0;
        self.preemph_mem = [0.0; 2];
        self.decode_mem.fill(0.0);
        self.old_band_e = [0.0; 2 * NB_BANDS];
        self.old_log_e = [-28.0; 2 * NB_BANDS];
        self.old_log_e2 = [-28.0; 2 * NB_BANDS];
        self.background_log_e = [0.0; 2 * NB_BANDS];
        self.loss_duration = 0;
    }

    /// The range coder's state after the last frame (the "final range").
    pub fn final_range(&self) -> u32 {
        self.rng
    }

    /// A lost frame of `n` samples a channel: silence, into `pcm`
    /// (interleaved), with the history moved on by `n`.
    pub fn decode_lost(&mut self, n: usize, pcm: &mut [f32]) {
        let stride = DECODE_BUFFER_SIZE + OVERLAP;
        for c in 0..self.channels {
            let mem = &mut self.decode_mem[c * stride..(c + 1) * stride];
            mem.copy_within(n.., 0);
            let len = mem.len();
            mem[len - n..].fill(0.0);
        }
        self.postfilter_gain = 0.0;
        self.postfilter_gain_old = 0.0;
        self.preemph_mem = [0.0; 2];
        pcm.iter_mut().take(n * self.channels).for_each(|v| *v = 0.0);
        self.loss_duration = (self.loss_duration + (n / 120) as i32).min(10000);
    }

    /// Decodes a frame of `frame_size` samples a channel (120, 240, 480 or
    /// 960) whose `len` bytes `ec` reads (shared with SILK in hybrid
    /// frames), of `stream_channels` coded channels, into `pcm`.
    pub fn decode(&mut self, ec: &mut RangeDecoder, len: usize, frame_size: usize, stream_channels: usize, pcm: &mut [f32]) -> Result<(), Error> {
        let cc = self.channels;
        let c_count = stream_channels;
        let lm = match frame_size {
            120 => 0,
            240 => 1,
            480 => 2,
            960 => 3,
            _ => return Err(Error::Corrupt("a CELT frame of an impossible size")),
        };
        if len > 1275 {
            return Err(Error::Corrupt("a frame of more than 1275 bytes"));
        }
        let m = 1usize << lm;
        let n = m * 120;
        let start = self.start;
        let end = self.end;
        let eff_end = end.min(NB_BANDS);
        if len <= 1 {
            self.decode_lost(n, pcm);
            return Ok(());
        }
        if c_count == 1 {
            for i in 0..NB_BANDS {
                self.old_band_e[i] = self.old_band_e[i].max(self.old_band_e[NB_BANDS + i]);
            }
        }
        let mut total_bits = (len * 8) as i32;
        let mut tell = ec.tell();
        let silence = if tell >= total_bits {
            true
        } else if tell == 1 {
            ec.bit_logp(15)
        } else {
            false
        };
        if silence {
            // Pretend all the bits were read.
            tell = (len * 8) as i32;
            ec.skip_to(tell);
        }
        let mut postfilter_gain = 0.0f32;
        let mut postfilter_pitch = 0i32;
        let mut postfilter_tapset = 0usize;
        if start == 0 && tell + 16 <= total_bits {
            if ec.bit_logp(1) {
                let octave = ec.uint(6);
                postfilter_pitch = (16 << octave) + ec.bits(4 + octave) as i32 - 1;
                let qg = ec.bits(3);
                if ec.tell() + 2 <= total_bits {
                    postfilter_tapset = ec.icdf(&TAPSET_ICDF, 2);
                }
                postfilter_gain = 0.09375 * (qg + 1) as f32;
            }
            tell = ec.tell();
        }
        let is_transient = if lm > 0 && tell + 3 <= total_bits {
            let t = ec.bit_logp(3);
            tell = ec.tell();
            t
        } else {
            false
        };
        let short_blocks = is_transient;
        let intra = if tell + 3 <= total_bits { ec.bit_logp(3) } else { false };
        if !intra && self.loss_duration != 0 {
            // After a loss, keep the energy prediction from jumping up.
            let missing = 10.min(self.loss_duration >> lm);
            let safety = match lm {
                0 => 1.5,
                1 => 0.5,
                _ => 0.0,
            };
            for c in 0..2 {
                for i in start..end {
                    let k = c * NB_BANDS + i;
                    if self.old_band_e[k] < self.old_log_e[k].max(self.old_log_e2[k]) {
                        let e0 = self.old_band_e[k];
                        let e1 = self.old_log_e[k];
                        let e2 = self.old_log_e2[k];
                        let slope = (e1 - e0).max(0.5 * (e2 - e0));
                        let e0 = e0 - (0.0f32).max((1 + missing) as f32 * slope);
                        self.old_band_e[k] = (-20.0f32).max(e0);
                    } else {
                        self.old_band_e[k] = self.old_band_e[k].min(self.old_log_e[k]).min(self.old_log_e2[k]);
                    }
                    self.old_band_e[k] -= safety;
                }
            }
        }
        self.unquant_coarse_energy(ec, start, end, intra, c_count, lm);
        let mut tf_res = [0i32; NB_BANDS];
        tf_decode(ec, start, end, is_transient, &mut tf_res, lm);
        tell = ec.tell();
        let mut spread = 2; // SPREAD_NORMAL
        if tell + 4 <= total_bits {
            spread = ec.icdf(&SPREAD_ICDF, 5) as i32;
        }
        let mut cap = [0i32; NB_BANDS];
        for (i, cp) in cap.iter_mut().enumerate() {
            let w = (band_width(i) << lm) as i32;
            *cp = (i32::from(CACHE_CAPS[NB_BANDS * (2 * lm + c_count - 1) + i]) + 64) * c_count as i32 * w >> 2;
        }
        let mut offsets = [0i32; NB_BANDS];
        let mut dynalloc_logp = 6;
        total_bits <<= BITRES;
        let mut tell_frac = ec.tell_frac();
        for i in start..end {
            let width = (c_count * band_width(i) << lm) as i32;
            let quanta = (width << BITRES).min((6 << BITRES).max(width));
            let mut loop_logp = dynalloc_logp;
            let mut boost = 0;
            while tell_frac + (loop_logp << BITRES) < total_bits && boost < cap[i] {
                let flag = ec.bit_logp(loop_logp as u32);
                tell_frac = ec.tell_frac();
                if !flag {
                    break;
                }
                boost += quanta;
                total_bits -= quanta;
                loop_logp = 1;
            }
            offsets[i] = boost;
            if boost > 0 {
                dynalloc_logp = 2.max(dynalloc_logp - 1);
            }
        }
        let alloc_trim = if tell_frac + (6 << BITRES) <= total_bits { ec.icdf(&TRIM_ICDF, 7) as i32 } else { 5 };
        let mut bits = (((len * 8) as i32) << BITRES) - ec.tell_frac() - 1;
        let anti_collapse_rsv = if is_transient && lm >= 2 && bits >= ((lm as i32 + 2) << BITRES) { 1 << BITRES } else { 0 };
        bits -= anti_collapse_rsv;
        let mut pulses = [0i32; NB_BANDS];
        let mut fine_quant = [0i32; NB_BANDS];
        let mut fine_priority = [0i32; NB_BANDS];
        let mut intensity = 0usize;
        let mut dual_stereo = false;
        let mut balance = 0i32;
        let coded_bands = compute_allocation(
            start,
            end,
            &offsets,
            &cap,
            alloc_trim,
            &mut intensity,
            &mut dual_stereo,
            bits,
            &mut balance,
            &mut pulses,
            &mut fine_quant,
            &mut fine_priority,
            c_count,
            lm,
            ec,
        );
        self.unquant_fine_energy(ec, start, end, &fine_quant, c_count);
        let stride = DECODE_BUFFER_SIZE + OVERLAP;
        for c in 0..cc {
            let mem = &mut self.decode_mem[c * stride..(c + 1) * stride];
            mem.copy_within(n.., 0);
        }
        let mut collapse_masks = [0u8; 2 * NB_BANDS];
        let mut x = [0f32; 2 * 960];
        {
            let (xs, ys) = x.split_at_mut(n);
            let ys = if c_count == 2 { Some(&mut ys[..n]) } else { None };
            bands::quant_all_bands(
                start,
                end,
                xs,
                ys,
                &mut collapse_masks,
                &pulses,
                short_blocks,
                spread,
                dual_stereo,
                intensity,
                &tf_res,
                ((len * 8) << BITRES) as i32 - anti_collapse_rsv,
                balance,
                ec,
                lm as i32,
                coded_bands,
                &mut self.rng,
                self.disable_inv,
            );
        }
        let anti_collapse_on = anti_collapse_rsv > 0 && ec.bits(1) != 0;
        let bits_left = (len * 8) as i32 - ec.tell();
        self.unquant_energy_finalise(ec, start, end, &fine_quant, &fine_priority, bits_left, c_count);
        if anti_collapse_on {
            anti_collapse(&mut x, &collapse_masks, lm, c_count, n, start, end, &self.old_band_e, &self.old_log_e, &self.old_log_e2, &pulses, self.rng);
        }
        if silence {
            for v in self.old_band_e.iter_mut().take(c_count * NB_BANDS) {
                *v = -28.0;
            }
        }
        self.synthesis(&x, start, eff_end, c_count, is_transient, lm, silence, n);
        for c in 0..cc {
            self.postfilter_period = self.postfilter_period.max(COMBFILTER_MINPERIOD);
            self.postfilter_period_old = self.postfilter_period_old.max(COMBFILTER_MINPERIOD);
            let mem = &mut self.decode_mem[c * stride..(c + 1) * stride];
            let at = DECODE_BUFFER_SIZE - n;
            comb_filter(
                mem,
                at,
                self.postfilter_period_old,
                self.postfilter_period,
                120,
                self.postfilter_gain_old,
                self.postfilter_gain,
                self.postfilter_tapset_old,
                self.postfilter_tapset,
                OVERLAP,
            );
            if lm != 0 {
                comb_filter(
                    mem,
                    at + 120,
                    self.postfilter_period,
                    postfilter_pitch,
                    n - 120,
                    self.postfilter_gain,
                    postfilter_gain,
                    self.postfilter_tapset,
                    postfilter_tapset,
                    OVERLAP,
                );
            }
        }
        self.postfilter_period_old = self.postfilter_period;
        self.postfilter_gain_old = self.postfilter_gain;
        self.postfilter_tapset_old = self.postfilter_tapset;
        self.postfilter_period = postfilter_pitch;
        self.postfilter_gain = postfilter_gain;
        self.postfilter_tapset = postfilter_tapset;
        if lm != 0 {
            self.postfilter_period_old = self.postfilter_period;
            self.postfilter_gain_old = self.postfilter_gain;
            self.postfilter_tapset_old = self.postfilter_tapset;
        }
        if c_count == 1 {
            let (a, b) = self.old_band_e.split_at_mut(NB_BANDS);
            b.copy_from_slice(a);
        }
        if !is_transient {
            self.old_log_e2 = self.old_log_e;
            self.old_log_e = self.old_band_e;
        } else {
            for i in 0..2 * NB_BANDS {
                self.old_log_e[i] = self.old_log_e[i].min(self.old_band_e[i]);
            }
        }
        let max_background_increase = 160.min(self.loss_duration + m as i32) as f32 * 0.001;
        for i in 0..2 * NB_BANDS {
            self.background_log_e[i] = (self.background_log_e[i] + max_background_increase).min(self.old_band_e[i]);
        }
        for c in 0..2 {
            for i in (0..start).chain(end..NB_BANDS) {
                self.old_band_e[c * NB_BANDS + i] = 0.0;
                self.old_log_e[c * NB_BANDS + i] = -28.0;
                self.old_log_e2[c * NB_BANDS + i] = -28.0;
            }
        }
        self.rng = ec.rng;
        self.deemphasis(pcm, n);
        self.loss_duration = 0;
        if ec.tell() > 8 * len as i32 {
            return Err(Error::Corrupt("a CELT frame that reads past its end"));
        }
        Ok(())
    }

    fn unquant_coarse_energy(&mut self, ec: &mut RangeDecoder, start: usize, end: usize, intra: bool, c_count: usize, lm: usize) {
        let prob = &E_PROB_MODEL[lm][usize::from(intra)];
        let mut prev = [0f32; 2];
        let (coef, beta) = if intra { (0.0, BETA_INTRA) } else { (PRED_COEF[lm], BETA_COEF[lm]) };
        let budget = (ec.storage * 8) as i32;
        for i in start..end {
            for c in 0..c_count {
                let tell = ec.tell();
                let qi: i32 = if budget - tell >= 15 {
                    let pi = 2 * i.min(20);
                    ec.laplace(u32::from(prob[pi]) << 7, u32::from(prob[pi + 1]) << 6)
                } else if budget - tell >= 2 {
                    let qi = ec.icdf(&SMALL_ENERGY_ICDF, 2) as i32;
                    (qi >> 1) ^ -(qi & 1)
                } else if budget - tell >= 1 {
                    -i32::from(ec.bit_logp(1))
                } else {
                    -1
                };
                let q = qi as f32;
                let k = i + c * NB_BANDS;
                self.old_band_e[k] = (-9.0f32).max(self.old_band_e[k]);
                let tmp = coef * self.old_band_e[k] + prev[c] + q;
                self.old_band_e[k] = tmp;
                prev[c] = prev[c] + q - beta * q;
            }
        }
    }

    fn unquant_fine_energy(&mut self, ec: &mut RangeDecoder, start: usize, end: usize, fine_quant: &[i32], c_count: usize) {
        for i in start..end {
            let fq = fine_quant[i];
            if fq <= 0 {
                continue;
            }
            for c in 0..c_count {
                let q2 = ec.bits(fq as u32);
                let offset = (q2 as f32 + 0.5) * (1i32 << (14 - fq)) as f32 * (1.0 / 16384.0) - 0.5;
                self.old_band_e[i + c * NB_BANDS] += offset;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn unquant_energy_finalise(&mut self, ec: &mut RangeDecoder, start: usize, end: usize, fine_quant: &[i32], fine_priority: &[i32], mut bits_left: i32, c_count: usize) {
        for prio in 0..2 {
            let mut i = start;
            while i < end && bits_left >= c_count as i32 {
                if fine_quant[i] >= MAX_FINE_BITS || fine_priority[i] != prio {
                    i += 1;
                    continue;
                }
                for c in 0..c_count {
                    let q2 = ec.bits(1);
                    let offset = (q2 as f32 - 0.5) * (1i32 << (14 - fine_quant[i] - 1)) as f32 * (1.0 / 16384.0);
                    self.old_band_e[i + c * NB_BANDS] += offset;
                    bits_left -= 1;
                }
                i += 1;
            }
        }
    }

    /// The bands' energies applied to their shapes, and the inverse MDCT
    /// into the history buffer.
    #[allow(clippy::too_many_arguments)]
    fn synthesis(&mut self, x: &[f32], start: usize, eff_end: usize, c_count: usize, is_transient: bool, lm: usize, silence: bool, n: usize) {
        let cc = self.channels;
        let m = 1usize << lm;
        let (bb, nb, shift) = if is_transient { (m, 120usize, 3usize) } else { (1, 120 << lm, 3 - lm) };
        let mut freq = [0f32; 960];
        let stride = DECODE_BUFFER_SIZE + OVERLAP;
        let at = DECODE_BUFFER_SIZE - n;
        let imdct = |mem: &mut [f32], freq: &[f32]| {
            for b in 0..bb {
                mdct::backward(&freq[b..], &mut mem[at + nb * b..at + nb * b + nb + OVERLAP], OVERLAP, shift, bb);
            }
        };
        if cc == 2 && c_count == 1 {
            denormalise_bands(&x[..n], &mut freq[..n], &self.old_band_e[..NB_BANDS], start, eff_end, m, silence);
            for c in 0..2 {
                imdct(&mut self.decode_mem[c * stride..(c + 1) * stride], &freq);
            }
        } else if cc == 1 && c_count == 2 {
            let mut freq2 = [0f32; 960];
            denormalise_bands(&x[..n], &mut freq[..n], &self.old_band_e[..NB_BANDS], start, eff_end, m, silence);
            denormalise_bands(&x[n..2 * n], &mut freq2[..n], &self.old_band_e[NB_BANDS..], start, eff_end, m, silence);
            for i in 0..n {
                freq[i] = 0.5 * freq[i] + 0.5 * freq2[i];
            }
            imdct(&mut self.decode_mem[..stride], &freq);
        } else {
            for c in 0..cc {
                denormalise_bands(&x[c * n..(c + 1) * n], &mut freq[..n], &self.old_band_e[c * NB_BANDS..], start, eff_end, m, silence);
                imdct(&mut self.decode_mem[c * stride..(c + 1) * stride], &freq);
            }
        }
    }

    fn deemphasis(&mut self, pcm: &mut [f32], n: usize) {
        let cc = self.channels;
        let stride = DECODE_BUFFER_SIZE + OVERLAP;
        let at = DECODE_BUFFER_SIZE - n;
        for c in 0..cc {
            let mut m = self.preemph_mem[c];
            let x = &self.decode_mem[c * stride + at..c * stride + at + n];
            for (j, &v) in x.iter().enumerate() {
                let tmp = v + 1e-30 + m;
                m = PREEMPH * tmp;
                pcm[j * cc + c] = tmp * (1.0 / 32768.0);
            }
            self.preemph_mem[c] = m;
        }
    }
}

/// Bands' gains from their log energies applied to their unit-norm shapes.
fn denormalise_bands(x: &[f32], freq: &mut [f32], band_log_e: &[f32], start: usize, end: usize, m: usize, silence: bool) {
    let n = freq.len();
    let (mut start, mut end, mut bound) = (start, end, m * EBANDS[end] as usize);
    if silence {
        bound = 0;
        start = 0;
        end = 0;
    }
    let first = m * EBANDS[start] as usize;
    freq[..first.min(n)].fill(0.0);
    for i in start..end {
        let lg = band_log_e[i] + E_MEANS[i];
        let g = maths::exp2(lg.min(32.0));
        for j in m * EBANDS[i] as usize..m * EBANDS[i + 1] as usize {
            freq[j] = x[j] * g;
        }
    }
    if bound < n {
        freq[bound..].fill(0.0);
    }
}

/// Noise for the short blocks that got no pulses in a transient frame
/// (4.3.5), so their energy does not collapse.
#[allow(clippy::too_many_arguments)]
fn anti_collapse(x: &mut [f32], masks: &[u8], lm: usize, c_count: usize, size: usize, start: usize, end: usize, log_e: &[f32], prev1: &[f32], prev2: &[f32], pulses: &[i32], mut seed: u32) {
    for i in start..end {
        let n0 = band_width(i);
        let depth = ((1 + pulses[i].max(0)) as u32 / n0 as u32) >> lm;
        let thresh = 0.5 * maths::exp2(-0.125 * depth as f32);
        let sqrt_1 = 1.0 / maths::sqrt((n0 << lm) as f32);
        for c in 0..c_count {
            let mut p1 = prev1[c * NB_BANDS + i];
            let mut p2 = prev2[c * NB_BANDS + i];
            if c_count == 1 {
                p1 = p1.max(prev1[NB_BANDS + i]);
                p2 = p2.max(prev2[NB_BANDS + i]);
            }
            let ediff = (log_e[c * NB_BANDS + i] - p1.min(p2)).max(0.0);
            let mut r = 2.0 * maths::exp2(-ediff);
            if lm == 3 {
                r *= 1.41421356;
            }
            r = thresh.min(r) * sqrt_1;
            let base = c * size + ((EBANDS[i] as usize) << lm);
            let band = &mut x[base..base + (n0 << lm)];
            let mut renormalize = false;
            for k in 0..1usize << lm {
                if masks[i * c_count + c] & (1 << k) == 0 {
                    for j in 0..n0 {
                        seed = lcg_rand(seed);
                        band[(j << lm) + k] = if seed & 0x8000 != 0 { r } else { -r };
                    }
                    renormalize = true;
                }
            }
            if renormalize {
                renormalise_vector(band, 1.0);
            }
        }
    }
}

/// The pitch post-filter (4.3.7.1), in place on `buf[at..at + n]`, an IIR
/// comb filter crossfading from (t0, g0, tapset0) to (t1, g1, tapset1)
/// over the window's `overlap` samples.
#[allow(clippy::too_many_arguments)]
fn comb_filter(buf: &mut [f32], at: usize, t0: i32, t1: i32, n: usize, g0: f32, g1: f32, tapset0: usize, tapset1: usize, overlap: usize) {
    const GAINS: [[f32; 3]; 3] = [[0.3066406250, 0.2170410156, 0.1296386719], [0.4638671875, 0.2680664062, 0.0], [0.7998046875, 0.1000976562, 0.0]];
    if g0 == 0.0 && g1 == 0.0 {
        return;
    }
    let t0 = t0.max(COMBFILTER_MINPERIOD) as usize;
    let t1 = t1.max(COMBFILTER_MINPERIOD) as usize;
    // Periods past the history would read before the buffer: never for a
    // valid frame (at most 1023 + 2), refused quietly otherwise.
    if t0 + 2 > at || t1 + 2 > at {
        return;
    }
    let (tapset0, tapset1) = (tapset0.min(2), tapset1.min(2));
    let g00 = g0 * GAINS[tapset0][0];
    let g01 = g0 * GAINS[tapset0][1];
    let g02 = g0 * GAINS[tapset0][2];
    let g10 = g1 * GAINS[tapset1][0];
    let g11 = g1 * GAINS[tapset1][1];
    let g12 = g1 * GAINS[tapset1][2];
    let overlap = if g0 == g1 && t0 == t1 && tapset0 == tapset1 { 0 } else { overlap.min(n) };
    for i in 0..overlap {
        let p = at + i;
        let f = WINDOW[i] * WINDOW[i];
        buf[p] = buf[p]
            + ((1.0 - f) * g00) * buf[p - t0]
            + ((1.0 - f) * g01) * (buf[p - t0 + 1] + buf[p - t0 - 1])
            + ((1.0 - f) * g02) * (buf[p - t0 + 2] + buf[p - t0 - 2])
            + (f * g10) * buf[p - t1]
            + (f * g11) * (buf[p - t1 + 1] + buf[p - t1 - 1])
            + (f * g12) * (buf[p - t1 + 2] + buf[p - t1 - 2]);
    }
    if g1 == 0.0 {
        return;
    }
    for i in overlap..n {
        let p = at + i;
        buf[p] = buf[p] + g10 * buf[p - t1] + g11 * (buf[p - t1 + 1] + buf[p - t1 - 1]) + g12 * (buf[p - t1 + 2] + buf[p - t1 - 2]);
    }
}

/// The time-frequency resolution flags (4.3.4.5).
fn tf_decode(ec: &mut RangeDecoder, start: usize, end: usize, is_transient: bool, tf_res: &mut [i32], lm: usize) {
    let mut budget = (ec.storage * 8) as i32;
    let mut tell = ec.tell();
    let mut logp = if is_transient { 2 } else { 4 };
    let tf_select_rsv = lm > 0 && tell + logp + 1 <= budget;
    budget -= i32::from(tf_select_rsv);
    let mut tf_changed = 0;
    let mut curr = 0;
    for r in tf_res.iter_mut().take(end).skip(start) {
        if tell + logp <= budget {
            curr ^= i32::from(ec.bit_logp(logp as u32));
            tell = ec.tell();
            tf_changed |= curr;
        }
        *r = curr;
        logp = if is_transient { 4 } else { 5 };
    }
    let t = 4 * usize::from(is_transient);
    let mut tf_select = 0;
    if tf_select_rsv && TF_SELECT_TABLE[lm][t + tf_changed as usize] != TF_SELECT_TABLE[lm][t + 2 + tf_changed as usize] {
        tf_select = usize::from(ec.bit_logp(1));
    }
    for r in tf_res.iter_mut().take(end).skip(start) {
        *r = i32::from(TF_SELECT_TABLE[lm][t + 2 * tf_select + *r as usize]);
    }
}

/// The bit allocation (4.3.3, celt/rate.c): from the allocation vectors,
/// the trim and the boosts to the bits for each band's shape (`pulses`)
/// and its fine energy (`ebits`); reads the skipped bands, intensity and
/// dual stereo. Returns the number of coded bands.
#[allow(clippy::too_many_arguments)]
fn compute_allocation(
    start: usize,
    end: usize,
    offsets: &[i32],
    cap: &[i32],
    alloc_trim: i32,
    intensity: &mut usize,
    dual_stereo: &mut bool,
    total: i32,
    balance: &mut i32,
    pulses: &mut [i32],
    ebits: &mut [i32],
    fine_priority: &mut [i32],
    c_count: usize,
    lm: usize,
    ec: &mut RangeDecoder,
) -> usize {
    let c = c_count as i32;
    let mut total = total.max(0);
    let len = NB_BANDS;
    let mut skip_start = start;
    let skip_rsv = if total >= 1 << BITRES { 1 << BITRES } else { 0 };
    total -= skip_rsv;
    let mut intensity_rsv = 0;
    let mut dual_stereo_rsv = 0;
    if c_count == 2 {
        intensity_rsv = i32::from(LOG2_FRAC_TABLE[end - start]);
        if intensity_rsv > total {
            intensity_rsv = 0;
        } else {
            total -= intensity_rsv;
            dual_stereo_rsv = if total >= 1 << BITRES { 1 << BITRES } else { 0 };
            total -= dual_stereo_rsv;
        }
    }
    let mut bits1 = [0i32; NB_BANDS];
    let mut bits2 = [0i32; NB_BANDS];
    let mut thresh = [0i32; NB_BANDS];
    let mut trim_offset = [0i32; NB_BANDS];
    for j in start..end {
        let w = band_width(j) as i32;
        thresh[j] = (c << BITRES).max((3 * w << lm << BITRES) >> 4);
        trim_offset[j] = c * w * (alloc_trim - 5 - lm as i32) * (end as i32 - j as i32 - 1) * (1 << (lm + BITRES as usize)) >> 6;
        if w << lm == 1 {
            trim_offset[j] -= c << BITRES;
        }
    }
    let nb_alloc_vectors = 11usize;
    let alloc = |row: usize, j: usize| -> i32 { c * band_width(j) as i32 * i32::from(BAND_ALLOCATION[row * len + j]) << lm >> 2 };
    let mut lo = 1i32;
    let mut hi = nb_alloc_vectors as i32 - 1;
    while lo <= hi {
        let mut done = false;
        let mut psum = 0;
        let mid = (lo + hi) >> 1;
        for j in (start..end).rev() {
            let mut bitsj = alloc(mid as usize, j);
            if bitsj > 0 {
                bitsj = 0.max(bitsj + trim_offset[j]);
            }
            bitsj += offsets[j];
            if bitsj >= thresh[j] || done {
                done = true;
                psum += bitsj.min(cap[j]);
            } else if bitsj >= c << BITRES {
                psum += c << BITRES;
            }
        }
        if psum > total {
            hi = mid - 1;
        } else {
            lo = mid + 1;
        }
    }
    hi = lo;
    lo -= 1;
    for j in start..end {
        let mut bits1j = alloc(lo as usize, j);
        let mut bits2j = if hi as usize >= nb_alloc_vectors { cap[j] } else { alloc(hi as usize, j) };
        if bits1j > 0 {
            bits1j = 0.max(bits1j + trim_offset[j]);
        }
        if bits2j > 0 {
            bits2j = 0.max(bits2j + trim_offset[j]);
        }
        if lo > 0 {
            bits1j += offsets[j];
        }
        bits2j += offsets[j];
        if offsets[j] > 0 {
            skip_start = j;
        }
        bits2j = 0.max(bits2j - bits1j);
        bits1[j] = bits1j;
        bits2[j] = bits2j;
    }
    interp_bits2pulses(
        start,
        end,
        skip_start,
        &bits1,
        &bits2,
        &thresh,
        cap,
        total,
        balance,
        skip_rsv,
        intensity,
        intensity_rsv,
        dual_stereo,
        dual_stereo_rsv,
        pulses,
        ebits,
        fine_priority,
        c_count,
        lm,
        ec,
    )
}

#[allow(clippy::too_many_arguments)]
fn interp_bits2pulses(
    start: usize,
    end: usize,
    skip_start: usize,
    bits1: &[i32],
    bits2: &[i32],
    thresh: &[i32],
    cap: &[i32],
    mut total: i32,
    out_balance: &mut i32,
    skip_rsv: i32,
    intensity: &mut usize,
    mut intensity_rsv: i32,
    dual_stereo: &mut bool,
    mut dual_stereo_rsv: i32,
    bits: &mut [i32],
    ebits: &mut [i32],
    fine_priority: &mut [i32],
    c_count: usize,
    lm: usize,
    ec: &mut RangeDecoder,
) -> usize {
    const ALLOC_STEPS: i32 = 6;
    let c = c_count as i32;
    let alloc_floor = c << BITRES;
    let stereo = i32::from(c_count > 1);
    let log_m = (lm as i32) << BITRES;
    let mut lo = 0;
    let mut hi = 1 << ALLOC_STEPS;
    for _ in 0..ALLOC_STEPS {
        let mid = (lo + hi) >> 1;
        let mut psum = 0;
        let mut done = false;
        for j in (start..end).rev() {
            let tmp = bits1[j] + (mid * bits2[j] >> ALLOC_STEPS);
            if tmp >= thresh[j] || done {
                done = true;
                psum += tmp.min(cap[j]);
            } else if tmp >= alloc_floor {
                psum += alloc_floor;
            }
        }
        if psum > total {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let mut psum = 0;
    let mut done = false;
    for j in (start..end).rev() {
        let mut tmp = bits1[j] + (lo * bits2[j] >> ALLOC_STEPS);
        if tmp < thresh[j] && !done {
            tmp = if tmp >= alloc_floor { alloc_floor } else { 0 };
        } else {
            done = true;
        }
        tmp = tmp.min(cap[j]);
        bits[j] = tmp;
        psum += tmp;
    }
    // Skip bands from the top down while the bits would be wasted.
    let e = &EBANDS;
    let mut coded_bands = end;
    loop {
        let j = coded_bands - 1;
        if j <= skip_start {
            total += skip_rsv;
            break;
        }
        let mut left = total - psum;
        let span = (e[coded_bands] - e[start]) as i32;
        let percoeff = if span > 0 { left / span } else { 0 };
        left -= span * percoeff;
        let rem = (left - (e[j] - e[start]) as i32).max(0);
        let band_w = (e[coded_bands] - e[j]) as i32;
        let mut band_bits = bits[j] + percoeff * band_w + rem;
        if band_bits >= thresh[j].max(alloc_floor + (1 << BITRES)) {
            if ec.bit_logp(1) {
                break;
            }
            psum += 1 << BITRES;
            band_bits -= 1 << BITRES;
        }
        psum -= bits[j] + intensity_rsv;
        if intensity_rsv > 0 {
            intensity_rsv = i32::from(LOG2_FRAC_TABLE[j - start]);
        }
        psum += intensity_rsv;
        if band_bits >= alloc_floor {
            psum += alloc_floor;
            bits[j] = alloc_floor;
        } else {
            bits[j] = 0;
        }
        coded_bands -= 1;
    }
    if intensity_rsv > 0 {
        *intensity = start + ec.uint((coded_bands + 1 - start) as u32) as usize;
    } else {
        *intensity = 0;
    }
    if *intensity <= start {
        total += dual_stereo_rsv;
        dual_stereo_rsv = 0;
    }
    *dual_stereo = if dual_stereo_rsv > 0 { ec.bit_logp(1) } else { false };
    // The bits left go to the coded bands, evenly per coefficient.
    let mut left = total - psum;
    let span = (e[coded_bands] - e[start]) as i32;
    let percoeff = if span > 0 { left / span } else { 0 };
    left -= span * percoeff;
    for j in start..coded_bands {
        bits[j] += percoeff * band_width(j) as i32;
    }
    for j in start..coded_bands {
        let tmp = left.min(band_width(j) as i32);
        bits[j] += tmp;
        left -= tmp;
    }
    let mut balance = 0;
    let mut j = start;
    while j < coded_bands {
        let n0 = band_width(j) as i32;
        let n = n0 << lm;
        let bit = bits[j] + balance;
        let mut excess;
        if n > 1 {
            excess = (bit - cap[j]).max(0);
            bits[j] = bit - excess;
            let den = c * n + i32::from(c_count == 2 && n > 2 && !*dual_stereo && j < *intensity);
            let nclogn = den * (i32::from(LOG_N[j]) + log_m);
            let mut offset = (nclogn >> 1) - den * FINE_OFFSET;
            if n == 2 {
                offset += den << BITRES >> 2;
            }
            if bits[j] + offset < den * 2 << BITRES {
                offset += nclogn >> 2;
            } else if bits[j] + offset < den * 3 << BITRES {
                offset += nclogn >> 3;
            }
            ebits[j] = 0.max(bits[j] + offset + (den << (BITRES - 1)));
            ebits[j] = (ebits[j] / den) >> BITRES;
            if c * ebits[j] > (bits[j] >> BITRES) {
                ebits[j] = bits[j] >> stereo >> BITRES;
            }
            ebits[j] = ebits[j].min(MAX_FINE_BITS);
            fine_priority[j] = i32::from(ebits[j] * (den << BITRES) >= bits[j] + offset);
            bits[j] -= c * ebits[j] << BITRES;
        } else {
            excess = 0.max(bit - (c << BITRES));
            bits[j] = bit - excess;
            ebits[j] = 0;
            fine_priority[j] = 1;
        }
        if excess > 0 {
            let extra_fine = (excess >> (stereo + BITRES as i32)).min(MAX_FINE_BITS - ebits[j]);
            ebits[j] += extra_fine;
            let extra_bits = extra_fine * c << BITRES;
            fine_priority[j] = i32::from(extra_bits >= excess - balance);
            excess -= extra_bits;
        }
        balance = excess;
        j += 1;
    }
    *out_balance = balance;
    while j < end {
        ebits[j] = bits[j] >> stereo >> BITRES;
        bits[j] = 0;
        fine_priority[j] = i32::from(ebits[j] < 1);
        j += 1;
    }
    coded_bands
}
