//! The SILK decoder (RFC 6716 section 4.2): a frame's side information -
//! signal type, gains, line spectral frequencies, pitch lags and LTP
//! filters (4.2.7) - and its excitation of shell-coded pulses (4.2.7.8),
//! then the long- and short-term prediction filters that make speech of
//! them (4.2.7.9), mid/side to left/right (4.2.8), and the resampler to
//! 48 kHz (4.2.9 says any good one will do; this is libopus's own, so
//! the output is the reference's).
//!
//! Translated from libopus 1.5.2's silk/ (dec_API.c, decode_frame.c,
//! decode_indices.c, decode_pulses.c, shell_coder.c, code_signs.c,
//! decode_parameters.c, gain_quant.c, NLSF_decode.c, NLSF2A.c,
//! NLSF_stabilize.c, LPC_inv_pred_gain.c, LPC_fit.c, bwexpander*.c,
//! decode_pitch.c, decode_core.c, LPC_analysis_filter.c,
//! stereo_decode_pred.c, stereo_MS_to_LR.c, decoder_set_fs.c,
//! resampler*.c), all fixed point as there. The C code's arithmetic that
//! may wrap on a bad stream wraps here too (the `wrapping_` operations),
//! so no input can make it overflow.
//!
//! Not here: packet loss concealment and comfort noise (a lost frame is
//! silence), and output rates other than 48 kHz.

use crate::range::RangeDecoder;
use crate::silk_tables::*;

const MAX_LPC_ORDER: usize = 16;
const MAX_FRAME_LENGTH: usize = 320;
const MAX_SUB_FRAME_LENGTH: usize = 80;
const LTP_ORDER: usize = 5;
const MAX_NB_SUBFR: usize = 4;
const TYPE_NO_VOICE_ACTIVITY: i32 = 0;
const TYPE_VOICED: i32 = 2;
const CODE_INDEPENDENTLY: i32 = 0;
const CODE_INDEPENDENTLY_NO_LTP_SCALING: i32 = 1;
const CODE_CONDITIONALLY: i32 = 2;

// ---- The fixed-point operations of silk/macros.h and SigProc_FIX.h ----

#[inline]
fn smulwb(a: i32, b: i32) -> i32 {
    ((i64::from(a) * i64::from(b as i16)) >> 16) as i32
}
#[inline]
fn smlawb(a: i32, b: i32, c: i32) -> i32 {
    (i64::from(a) + ((i64::from(b) * i64::from(c as i16)) >> 16)) as i32
}
#[inline]
fn smulww(a: i32, b: i32) -> i32 {
    ((i64::from(a) * i64::from(b)) >> 16) as i32
}
#[inline]
fn smlaww(a: i32, b: i32, c: i32) -> i32 {
    (i64::from(a) + ((i64::from(b) * i64::from(c)) >> 16)) as i32
}
#[inline]
fn smulbb(a: i32, b: i32) -> i32 {
    i32::from(a as i16) * i32::from(b as i16)
}
#[inline]
fn smlabb(a: i32, b: i32, c: i32) -> i32 {
    a.wrapping_add(smulbb(b, c))
}
#[inline]
fn smmul(a: i32, b: i32) -> i32 {
    ((i64::from(a) * i64::from(b)) >> 32) as i32
}
#[inline]
fn rshift_round(a: i32, shift: u32) -> i32 {
    if shift == 1 {
        (a >> 1) + (a & 1)
    } else {
        ((a >> (shift - 1)) + 1) >> 1
    }
}
#[inline]
fn rshift_round64(a: i64, shift: u32) -> i64 {
    if shift == 1 {
        (a >> 1) + (a & 1)
    } else {
        ((a >> (shift - 1)) + 1) >> 1
    }
}
#[inline]
fn sat16(a: i32) -> i32 {
    a.clamp(i32::from(i16::MIN), i32::from(i16::MAX))
}
#[inline]
fn lshift_sat32(a: i32, shift: u32) -> i32 {
    a.clamp(i32::MIN >> shift, i32::MAX >> shift) << shift
}
#[inline]
fn clz32(x: i32) -> i32 {
    (x as u32).leading_zeros() as i32
}

/// (a << qres) / b, approximately (silk/Inlines.h).
fn div32_varq(a32: i32, b32: i32, qres: i32) -> i32 {
    if b32 == 0 {
        return 0;
    }
    let a_headrm = (clz32(a32.wrapping_abs()) - 1).max(0);
    let a32_nrm = a32.wrapping_shl(a_headrm as u32);
    let b_headrm = (clz32(b32.wrapping_abs()) - 1).max(0);
    let b32_nrm = b32.wrapping_shl(b_headrm as u32);
    let d = b32_nrm >> 16;
    if d == 0 {
        return 0;
    }
    let b32_inv = (i32::MAX >> 2) / d;
    let mut result = smulwb(a32_nrm, b32_inv);
    let a32_nrm = a32_nrm.wrapping_sub(smmul(b32_nrm, result).wrapping_shl(3));
    result = smlawb(result, a32_nrm, b32_inv);
    let lshift = 29 + a_headrm - b_headrm - qres;
    if lshift < 0 {
        lshift_sat32(result, (-lshift).min(31) as u32)
    } else if lshift < 32 {
        result >> lshift
    } else {
        0
    }
}

/// (1 << qres) / b, approximately.
fn inverse32_varq(b32: i32, qres: i32) -> i32 {
    if b32 == 0 {
        return 0;
    }
    let b_headrm = (clz32(b32.wrapping_abs()) - 1).max(0);
    let b32_nrm = b32.wrapping_shl(b_headrm as u32);
    let d = b32_nrm >> 16;
    if d == 0 {
        return 0;
    }
    let b32_inv = (i32::MAX >> 2) / d;
    let mut result = b32_inv.wrapping_shl(16);
    let err_q32 = ((1i32 << 29).wrapping_sub(smulwb(b32_nrm, b32_inv))).wrapping_shl(3);
    result = smlaww(result, err_q32, b32_inv);
    let lshift = 61 - b_headrm - qres;
    if lshift <= 0 {
        lshift_sat32(result, (-lshift).min(31) as u32)
    } else if lshift < 32 {
        result >> lshift
    } else {
        0
    }
}

fn log2lin(in_log_q7: i32) -> i32 {
    if in_log_q7 < 0 {
        return 0;
    } else if in_log_q7 >= 3967 {
        return i32::MAX;
    }
    let out = 1i32 << (in_log_q7 >> 7);
    let frac_q7 = in_log_q7 & 0x7f;
    let poly = smlawb(frac_q7, smulbb(frac_q7, 128 - frac_q7), -174);
    if in_log_q7 < 2048 {
        out + ((out * poly) >> 7)
    } else {
        out + (out >> 7) * poly
    }
}

// ---- The resampler to 48 kHz (silk/resampler.c, IIR/FIR upsampling) ----

#[derive(Clone)]
struct Resampler {
    s_iir: [i32; 6],
    s_fir: [i16; 8],
    delay_buf: [i16; 48],
    batch_size: usize,
    inv_ratio_q16: i32,
    fs_in_khz: usize,
    fs_out_khz: usize,
    input_delay: usize,
}

const UP2_HQ_0: [i32; 3] = [1746, 14986, 39083 - 65536];
const UP2_HQ_1: [i32; 3] = [6854, 25769, 55542 - 65536];

impl Resampler {
    fn new(fs_in: i32) -> Resampler {
        let fs_out = 48000;
        let input_delay = match fs_in {
            8000 => 0,
            12000 => 4,
            _ => 7,
        };
        let fs_in_khz = (fs_in / 1000) as usize;
        let mut inv = ((fs_in << 15) / fs_out) << 2;
        while smulww(inv, fs_out) < fs_in << 1 {
            inv += 1;
        }
        Resampler {
            s_iir: [0; 6],
            s_fir: [0; 8],
            delay_buf: [0; 48],
            batch_size: fs_in_khz * 10,
            inv_ratio_q16: inv,
            fs_in_khz,
            fs_out_khz: 48,
            input_delay,
        }
    }

    /// 2x upsampling by two allpass chains.
    fn up2_hq(s: &mut [i32; 6], out: &mut [i16], input: &[i16]) {
        for (k, &x) in input.iter().enumerate() {
            let in32 = i32::from(x) << 10;
            let y = in32.wrapping_sub(s[0]);
            let xx = smulwb(y, UP2_HQ_0[0]);
            let out32_1 = s[0].wrapping_add(xx);
            s[0] = in32.wrapping_add(xx);
            let y = out32_1.wrapping_sub(s[1]);
            let xx = smulwb(y, UP2_HQ_0[1]);
            let out32_2 = s[1].wrapping_add(xx);
            s[1] = out32_1.wrapping_add(xx);
            let y = out32_2.wrapping_sub(s[2]);
            let xx = smlawb(y, y, UP2_HQ_0[2]);
            let out32_1 = s[2].wrapping_add(xx);
            s[2] = out32_2.wrapping_add(xx);
            out[2 * k] = sat16(rshift_round(out32_1, 10)) as i16;
            let y = in32.wrapping_sub(s[3]);
            let xx = smulwb(y, UP2_HQ_1[0]);
            let out32_1 = s[3].wrapping_add(xx);
            s[3] = in32.wrapping_add(xx);
            let y = out32_1.wrapping_sub(s[4]);
            let xx = smulwb(y, UP2_HQ_1[1]);
            let out32_2 = s[4].wrapping_add(xx);
            s[4] = out32_1.wrapping_add(xx);
            let y = out32_2.wrapping_sub(s[5]);
            let xx = smlawb(y, y, UP2_HQ_1[2]);
            let out32_1 = s[5].wrapping_add(xx);
            s[5] = out32_2.wrapping_add(xx);
            out[2 * k + 1] = sat16(rshift_round(out32_1, 10)) as i16;
        }
    }

    /// Upsampling by 2, then the fractional FIR interpolation. Returns the
    /// samples written.
    fn iir_fir(&mut self, out: &mut [i16], mut input: &[i16]) -> usize {
        let mut buf = [0i16; 2 * 160 + 8];
        buf[..8].copy_from_slice(&self.s_fir);
        let incr = self.inv_ratio_q16;
        let mut written = 0usize;
        let mut n_in;
        loop {
            n_in = input.len().min(self.batch_size);
            Self::up2_hq(&mut self.s_iir, &mut buf[8..8 + 2 * n_in], &input[..n_in]);
            let max_index_q16 = (n_in as i32) << 17;
            let mut index_q16 = 0i32;
            while index_q16 < max_index_q16 {
                let table_index = smulwb(index_q16 & 0xffff, 12) as usize;
                let b = &buf[(index_q16 >> 16) as usize..];
                let f0 = &RESAMPLER_FRAC_FIR_12[table_index * 4..table_index * 4 + 4];
                let f1 = &RESAMPLER_FRAC_FIR_12[(11 - table_index) * 4..(11 - table_index) * 4 + 4];
                let mut res = smulbb(i32::from(b[0]), i32::from(f0[0]));
                res = smlabb(res, i32::from(b[1]), i32::from(f0[1]));
                res = smlabb(res, i32::from(b[2]), i32::from(f0[2]));
                res = smlabb(res, i32::from(b[3]), i32::from(f0[3]));
                res = smlabb(res, i32::from(b[4]), i32::from(f1[3]));
                res = smlabb(res, i32::from(b[5]), i32::from(f1[2]));
                res = smlabb(res, i32::from(b[6]), i32::from(f1[1]));
                res = smlabb(res, i32::from(b[7]), i32::from(f1[0]));
                if let Some(o) = out.get_mut(written) {
                    *o = sat16(rshift_round(res, 15)) as i16;
                }
                written += 1;
                index_q16 += incr;
            }
            input = &input[n_in..];
            if !input.is_empty() {
                buf.copy_within(2 * n_in..2 * n_in + 8, 0);
            } else {
                break;
            }
        }
        self.s_fir.copy_from_slice(&buf[2 * n_in..2 * n_in + 8]);
        written
    }

    /// Resamples `input` (at least a millisecond) into `out`.
    fn process(&mut self, out: &mut [i16], input: &[i16]) {
        if input.len() < self.fs_in_khz || out.len() < self.fs_out_khz {
            return;
        }
        let n_samples = self.fs_in_khz - self.input_delay;
        let d = self.input_delay;
        self.delay_buf[d..d + n_samples].copy_from_slice(&input[..n_samples]);
        let delay = self.delay_buf;
        let fs_in = self.fs_in_khz;
        self.iir_fir(out, &delay[..fs_in]);
        let out_khz = self.fs_out_khz;
        let len = input.len();
        self.iir_fir(&mut out[out_khz..], &input[n_samples..len - d]);
        self.delay_buf[..d].copy_from_slice(&input[len - d..]);
    }
}

// ---- Codebooks of line spectral frequencies ----

struct NlsfCb {
    n_vectors: usize,
    order: usize,
    quant_step_size_q16: i32,
    cb1_nlsf_q8: &'static [u8],
    cb1_wght_q9: &'static [i16],
    cb1_icdf: &'static [u8],
    pred_q8: &'static [u8],
    ec_sel: &'static [u8],
    ec_icdf: &'static [u8],
    delta_min_q15: &'static [i16],
}

static NLSF_CB_NB_MB: NlsfCb = NlsfCb {
    n_vectors: 32,
    order: 10,
    quant_step_size_q16: 11796, // 0.18 in Q16
    cb1_nlsf_q8: &NLSF_CB1_NB_MB_Q8,
    cb1_wght_q9: &NLSF_CB1_WGHT_NB_MB_Q9,
    cb1_icdf: &NLSF_CB1_ICDF_NB_MB,
    pred_q8: &NLSF_PRED_NB_MB_Q8,
    ec_sel: &NLSF_CB2_SELECT_NB_MB,
    ec_icdf: &NLSF_CB2_ICDF_NB_MB,
    delta_min_q15: &NLSF_DELTA_MIN_NB_MB_Q15,
};

static NLSF_CB_WB: NlsfCb = NlsfCb {
    n_vectors: 32,
    order: 16,
    quant_step_size_q16: 9830, // 0.15 in Q16
    cb1_nlsf_q8: &NLSF_CB1_WB_Q8,
    cb1_wght_q9: &NLSF_CB1_WGHT_WB_Q9,
    cb1_icdf: &NLSF_CB1_ICDF_WB,
    pred_q8: &NLSF_PRED_WB_Q8,
    ec_sel: &NLSF_CB2_SELECT_WB,
    ec_icdf: &NLSF_CB2_ICDF_WB,
    delta_min_q15: &NLSF_DELTA_MIN_WB_Q15,
};

/// The entropy-table indices and predictor of each coefficient for a
/// first-stage vector (silk/NLSF_unpack.c).
fn nlsf_unpack(ec_ix: &mut [i16], pred_q8: &mut [u8], cb: &NlsfCb, cb1_index: usize) {
    let sel = &cb.ec_sel[cb1_index * cb.order / 2..];
    for i in (0..cb.order).step_by(2) {
        let entry = sel[i / 2];
        ec_ix[i] = smulbb(i32::from((entry >> 1) & 7), 9) as i16;
        pred_q8[i] = cb.pred_q8[i + usize::from(entry & 1) * (cb.order - 1)];
        ec_ix[i + 1] = smulbb(i32::from((entry >> 5) & 7), 9) as i16;
        pred_q8[i + 1] = cb.pred_q8[i + usize::from((entry >> 4) & 1) * (cb.order - 1) + 1];
    }
}

/// Keeps the frequencies ordered and apart (silk/NLSF_stabilize.c).
fn nlsf_stabilize(nlsf: &mut [i16], delta_min: &[i16], l: usize) {
    for _ in 0..20 {
        let mut min_diff = i32::from(nlsf[0]) - i32::from(delta_min[0]);
        let mut im = 0usize;
        for i in 1..l {
            let diff = i32::from(nlsf[i]) - (i32::from(nlsf[i - 1]) + i32::from(delta_min[i]));
            if diff < min_diff {
                min_diff = diff;
                im = i;
            }
        }
        let diff = (1 << 15) - (i32::from(nlsf[l - 1]) + i32::from(delta_min[l]));
        if diff < min_diff {
            min_diff = diff;
            im = l;
        }
        if min_diff >= 0 {
            return;
        }
        if im == 0 {
            nlsf[0] = delta_min[0];
        } else if im == l {
            nlsf[l - 1] = ((1 << 15) - i32::from(delta_min[l])) as i16;
        } else {
            let mut min_center = 0i32;
            for &d in &delta_min[..im] {
                min_center += i32::from(d);
            }
            min_center += i32::from(delta_min[im]) >> 1;
            let mut max_center = 1i32 << 15;
            for k in (im + 1..=l).rev() {
                max_center -= i32::from(delta_min[k]);
            }
            max_center -= i32::from(delta_min[im]) >> 1;
            let sum = i32::from(nlsf[im - 1]) + i32::from(nlsf[im]);
            let center = limit(rshift_round(sum, 1), min_center, max_center);
            nlsf[im - 1] = (center - (i32::from(delta_min[im]) >> 1)) as i16;
            nlsf[im] = (i32::from(nlsf[im - 1]) + i32::from(delta_min[im])) as i16;
        }
    }
    // Still not stable: sort and push apart by force.
    nlsf[..l].sort_unstable();
    nlsf[0] = nlsf[0].max(delta_min[0]);
    for i in 1..l {
        let floor = sat16(i32::from(nlsf[i - 1]) + i32::from(delta_min[i]));
        nlsf[i] = (i32::from(nlsf[i]).max(floor)) as i16;
    }
    nlsf[l - 1] = (i32::from(nlsf[l - 1]).min((1 << 15) - i32::from(delta_min[l]))) as i16;
    for i in (0..l - 1).rev() {
        nlsf[i] = (i32::from(nlsf[i]).min(i32::from(nlsf[i + 1]) - i32::from(delta_min[i + 1]))) as i16;
    }
}

/// silk_LIMIT: `a` within the two limits, whichever order they are in.
fn limit(a: i32, l1: i32, l2: i32) -> i32 {
    if l1 > l2 {
        a.clamp(l2, l1)
    } else {
        a.clamp(l1, l2)
    }
}

/// The quantised frequencies from their indices (silk/NLSF_decode.c).
fn nlsf_decode(nlsf_q15: &mut [i16], indices: &[i8], cb: &NlsfCb) {
    let mut pred_q8 = [0u8; MAX_LPC_ORDER];
    let mut ec_ix = [0i16; MAX_LPC_ORDER];
    let mut res_q10 = [0i16; MAX_LPC_ORDER];
    let cb1 = (indices[0].max(0) as usize).min(cb.n_vectors - 1);
    nlsf_unpack(&mut ec_ix, &mut pred_q8, cb, cb1);
    // Residual dequantisation, backwards with prediction.
    let mut out_q10 = 0i32;
    for i in (0..cb.order).rev() {
        let pred = smulbb(out_q10, i32::from(pred_q8[i])) >> 8;
        out_q10 = i32::from(indices[i + 1]) << 10;
        if out_q10 > 0 {
            out_q10 -= 102; // NLSF_QUANT_LEVEL_ADJ in Q10
        } else if out_q10 < 0 {
            out_q10 += 102;
        }
        out_q10 = smlawb(pred, out_q10, cb.quant_step_size_q16);
        res_q10[i] = out_q10 as i16;
    }
    let base = &cb.cb1_nlsf_q8[cb1 * cb.order..];
    let wght = &cb.cb1_wght_q9[cb1 * cb.order..];
    for i in 0..cb.order {
        let w = i32::from(wght[i]);
        let r = if w != 0 { (i32::from(res_q10[i]) << 14) / w } else { 0 };
        let v = r.wrapping_add(i32::from(base[i]) << 7);
        nlsf_q15[i] = v.clamp(0, 32767) as i16;
    }
    nlsf_stabilize(nlsf_q15, cb.delta_min_q15, cb.order);
}

fn bwexpander_32(ar: &mut [i32], mut chirp_q16: i32) {
    let d = ar.len();
    let chirp_minus_one_q16 = chirp_q16 - 65536;
    for v in ar.iter_mut().take(d - 1) {
        *v = smulww(chirp_q16, *v);
        chirp_q16 += rshift_round(chirp_q16.wrapping_mul(chirp_minus_one_q16), 16);
    }
    ar[d - 1] = smulww(chirp_q16, ar[d - 1]);
}

/// 32-bit coefficients to 16-bit ones without wrapping (silk/LPC_fit.c).
fn lpc_fit(a_qout: &mut [i16], a_qin: &mut [i32], qout: u32, qin: u32) {
    let d = a_qin.len();
    let mut i = 0;
    let mut idx = 0usize;
    while i < 10 {
        let mut maxabs = 0i32;
        for (k, &v) in a_qin.iter().enumerate() {
            let absval = v.wrapping_abs();
            if absval > maxabs {
                maxabs = absval;
                idx = k;
            }
        }
        maxabs = rshift_round(maxabs, qin - qout);
        if maxabs > i32::from(i16::MAX) {
            maxabs = maxabs.min(163838);
            let chirp_q16 = 65470 - ((maxabs - i32::from(i16::MAX)) << 14) / ((maxabs * (idx as i32 + 1)) >> 2); // 0.999 in Q16
            bwexpander_32(a_qin, chirp_q16);
        } else {
            break;
        }
        i += 1;
    }
    if i == 10 {
        for k in 0..d {
            a_qout[k] = sat16(rshift_round(a_qin[k], qin - qout)) as i16;
            a_qin[k] = i32::from(a_qout[k]) << (qin - qout);
        }
    } else {
        for k in 0..d {
            a_qout[k] = rshift_round(a_qin[k], qin - qout) as i16;
        }
    }
}

/// The inverse of the prediction gain, 0 if the filter is unstable
/// (silk/LPC_inv_pred_gain.c).
fn lpc_inverse_pred_gain(a_q12: &[i16]) -> i32 {
    const QA: u32 = 24;
    const A_LIMIT: i32 = 16773022; // 0.99975 in Q24
    let order = a_q12.len();
    let mut a_qa = [0i32; MAX_LPC_ORDER];
    let mut dc_resp = 0i32;
    for k in 0..order {
        dc_resp += i32::from(a_q12[k]);
        a_qa[k] = i32::from(a_q12[k]) << (QA - 12);
    }
    if dc_resp >= 4096 {
        return 0;
    }
    let min_inv_gain_q30 = 107374; // 1/1e4 in Q30
    let mut inv_gain_q30 = 1i32 << 30;
    let mut k = order - 1;
    while k > 0 {
        if a_qa[k] > A_LIMIT || a_qa[k] < -A_LIMIT {
            return 0;
        }
        let rc_q31 = -(a_qa[k] << (31 - QA));
        let rc_mult1_q30 = (1i32 << 30) - smmul(rc_q31, rc_q31);
        inv_gain_q30 = smmul(inv_gain_q30, rc_mult1_q30) << 2;
        if inv_gain_q30 < min_inv_gain_q30 {
            return 0;
        }
        let mult2q = 32 - clz32(rc_mult1_q30.wrapping_abs());
        let rc_mult2 = inverse32_varq(rc_mult1_q30, mult2q + 30);
        for n in 0..(k + 1) >> 1 {
            let tmp1 = a_qa[n];
            let tmp2 = a_qa[k - n - 1];
            let frac = |a: i32| (rshift_round64(i64::from(a) * i64::from(rc_q31), 31)) as i32;
            let t = rshift_round64(i64::from(tmp1.saturating_sub(frac(tmp2))) * i64::from(rc_mult2), mult2q as u32);
            if t > i64::from(i32::MAX) || t < i64::from(i32::MIN) {
                return 0;
            }
            a_qa[n] = t as i32;
            let t = rshift_round64(i64::from(tmp2.saturating_sub(frac(tmp1))) * i64::from(rc_mult2), mult2q as u32);
            if t > i64::from(i32::MAX) || t < i64::from(i32::MIN) {
                return 0;
            }
            a_qa[k - n - 1] = t as i32;
        }
        k -= 1;
    }
    if a_qa[0] > A_LIMIT || a_qa[0] < -A_LIMIT {
        return 0;
    }
    let rc_q31 = -(a_qa[0] << (31 - QA));
    let rc_mult1_q30 = (1i32 << 30) - smmul(rc_q31, rc_q31);
    inv_gain_q30 = smmul(inv_gain_q30, rc_mult1_q30) << 2;
    if inv_gain_q30 < min_inv_gain_q30 {
        return 0;
    }
    inv_gain_q30
}

/// Prediction coefficients from line spectral frequencies
/// (silk/NLSF2A.c), made stable.
fn nlsf2a(a_q12: &mut [i16], nlsf: &[i16], d: usize) {
    const ORDERING16: [usize; 16] = [0, 15, 8, 7, 4, 11, 12, 3, 2, 13, 10, 5, 6, 9, 14, 1];
    const ORDERING10: [usize; 10] = [0, 9, 6, 3, 4, 5, 8, 1, 2, 7];
    const QA: u32 = 16;
    let ordering: &[usize] = if d == 16 { &ORDERING16 } else { &ORDERING10 };
    let mut cos_lsf_qa = [0i32; MAX_LPC_ORDER];
    for k in 0..d {
        let f = i32::from(nlsf[k]).max(0);
        let f_int = ((f >> 8) as usize).min(127);
        let f_frac = f - ((f_int as i32) << 8);
        let cos_val = i32::from(LSF_COS_TAB_Q12[f_int]);
        let delta = i32::from(LSF_COS_TAB_Q12[f_int + 1]) - cos_val;
        cos_lsf_qa[ordering[k]] = rshift_round((cos_val << 8) + delta * f_frac, 20 - QA);
    }
    let dd = d >> 1;
    let find_poly = |out: &mut [i32; 9], c: &[i32]| {
        out[0] = 1 << QA;
        out[1] = -c[0];
        for k in 1..dd {
            let ftmp = c[2 * k];
            out[k + 1] = (out[k - 1] << 1).wrapping_sub(rshift_round64(i64::from(ftmp) * i64::from(out[k]), QA) as i32);
            for n in (2..=k).rev() {
                out[n] = out[n].wrapping_add(out[n - 2].wrapping_sub(rshift_round64(i64::from(ftmp) * i64::from(out[n - 1]), QA) as i32));
            }
            out[1] = out[1].wrapping_sub(ftmp);
        }
    };
    let mut p = [0i32; 9];
    let mut q = [0i32; 9];
    let mut even = [0i32; 8];
    let mut odd = [0i32; 8];
    for k in 0..dd {
        even[k] = cos_lsf_qa[2 * k];
        odd[k] = cos_lsf_qa[2 * k + 1];
    }
    // find_poly reads c[0], c[2], ... of the interleaved array: pass it so.
    let mut ce = [0i32; 16];
    let mut co = [0i32; 16];
    for k in 0..dd {
        ce[2 * k] = even[k];
        co[2 * k] = odd[k];
    }
    find_poly(&mut p, &ce);
    find_poly(&mut q, &co);
    let mut a32_qa1 = [0i32; MAX_LPC_ORDER];
    for k in 0..dd {
        let ptmp = p[k + 1].wrapping_add(p[k]);
        let qtmp = q[k + 1].wrapping_sub(q[k]);
        a32_qa1[k] = qtmp.wrapping_neg().wrapping_sub(ptmp);
        a32_qa1[d - k - 1] = qtmp.wrapping_sub(ptmp);
    }
    lpc_fit(&mut a_q12[..d], &mut a32_qa1[..d], 12, QA + 1);
    let mut i = 0;
    while lpc_inverse_pred_gain(&a_q12[..d]) == 0 && i < 16 {
        bwexpander_32(&mut a32_qa1[..d], 65536 - (2 << i));
        for k in 0..d {
            a_q12[k] = rshift_round(a32_qa1[k], QA + 1 - 12) as i16;
        }
        i += 1;
    }
}

/// Removes the short-term prediction (silk/LPC_analysis_filter.c).
fn lpc_analysis_filter(out: &mut [i16], input: &[i16], b: &[i16], len: usize, d: usize) {
    for ix in d..len {
        let at = ix - 1;
        let mut acc = smulbb(i32::from(input[at]), i32::from(b[0]));
        for j in 1..d {
            acc = acc.wrapping_add(smulbb(i32::from(input[at - j]), i32::from(b[j])));
        }
        let acc = (i32::from(input[at + 1]) << 12).wrapping_sub(acc);
        out[ix] = sat16(rshift_round(acc, 12)) as i16;
    }
    out[..d].fill(0);
}

// ---- The decoder of one channel ----

#[derive(Clone, Copy, Default)]
struct Indices {
    gains_indices: [i8; MAX_NB_SUBFR],
    ltp_index: [i8; MAX_NB_SUBFR],
    nlsf_indices: [i8; MAX_LPC_ORDER + 1],
    lag_index: i16,
    contour_index: i8,
    signal_type: i8,
    quant_offset_type: i8,
    nlsf_interp_coef_q2: i8,
    per_index: i8,
    ltp_scale_index: i8,
    seed: i8,
}

#[derive(Clone)]
struct Channel {
    prev_gain_q16: i32,
    exc_q14: [i32; MAX_FRAME_LENGTH],
    slpc_q14_buf: [i32; MAX_LPC_ORDER],
    out_buf: [i16; MAX_FRAME_LENGTH + 2 * MAX_SUB_FRAME_LENGTH],
    lag_prev: i32,
    last_gain_index: i8,
    fs_khz: usize,
    nb_subfr: usize,
    frame_length: usize,
    subfr_length: usize,
    ltp_mem_length: usize,
    lpc_order: usize,
    prev_nlsf_q15: [i16; MAX_LPC_ORDER],
    first_frame_after_reset: bool,
    pitch_lag_low_bits_icdf: &'static [u8],
    pitch_contour_icdf: &'static [u8],
    n_frames_decoded: usize,
    n_frames_per_packet: usize,
    ec_prev_signal_type: i32,
    ec_prev_lag_index: i16,
    vad_flags: [bool; 3],
    lbrr_flag: bool,
    lbrr_flags: [bool; 3],
    resampler: Resampler,
    nlsf_cb: &'static NlsfCb,
    indices: Indices,
    prev_signal_type: i32,
}

struct Control {
    pitch_l: [i32; MAX_NB_SUBFR],
    gains_q16: [i32; MAX_NB_SUBFR],
    pred_coef_q12: [[i16; MAX_LPC_ORDER]; 2],
    ltp_coef_q14: [i16; LTP_ORDER * MAX_NB_SUBFR],
    ltp_scale_q14: i32,
}

impl Channel {
    fn new() -> Channel {
        Channel {
            prev_gain_q16: 65536,
            exc_q14: [0; MAX_FRAME_LENGTH],
            slpc_q14_buf: [0; MAX_LPC_ORDER],
            out_buf: [0; MAX_FRAME_LENGTH + 2 * MAX_SUB_FRAME_LENGTH],
            lag_prev: 0,
            last_gain_index: 0,
            fs_khz: 0,
            nb_subfr: 0,
            frame_length: 0,
            subfr_length: 0,
            ltp_mem_length: 0,
            lpc_order: 0,
            prev_nlsf_q15: [0; MAX_LPC_ORDER],
            first_frame_after_reset: true,
            pitch_lag_low_bits_icdf: &UNIFORM4_ICDF,
            pitch_contour_icdf: &PITCH_CONTOUR_NB_ICDF,
            n_frames_decoded: 0,
            n_frames_per_packet: 0,
            ec_prev_signal_type: 0,
            ec_prev_lag_index: 0,
            vad_flags: [false; 3],
            lbrr_flag: false,
            lbrr_flags: [false; 3],
            resampler: Resampler::new(8000),
            nlsf_cb: &NLSF_CB_NB_MB,
            indices: Indices::default(),
            prev_signal_type: 0,
        }
    }

    fn set_fs(&mut self, fs_khz: usize) {
        self.subfr_length = 5 * fs_khz;
        let frame_length = self.nb_subfr * self.subfr_length;
        if self.fs_khz != fs_khz {
            self.resampler = Resampler::new(fs_khz as i32 * 1000);
        }
        if self.fs_khz != fs_khz || frame_length != self.frame_length {
            self.pitch_contour_icdf = match (fs_khz == 8, self.nb_subfr == MAX_NB_SUBFR) {
                (true, true) => &PITCH_CONTOUR_NB_ICDF,
                (true, false) => &PITCH_CONTOUR_10_MS_NB_ICDF,
                (false, true) => &PITCH_CONTOUR_ICDF,
                (false, false) => &PITCH_CONTOUR_10_MS_ICDF,
            };
            if self.fs_khz != fs_khz {
                self.ltp_mem_length = 20 * fs_khz;
                if fs_khz == 8 || fs_khz == 12 {
                    self.lpc_order = 10;
                    self.nlsf_cb = &NLSF_CB_NB_MB;
                } else {
                    self.lpc_order = 16;
                    self.nlsf_cb = &NLSF_CB_WB;
                }
                self.pitch_lag_low_bits_icdf = match fs_khz {
                    16 => &UNIFORM8_ICDF,
                    12 => &UNIFORM6_ICDF,
                    _ => &UNIFORM4_ICDF,
                };
                self.first_frame_after_reset = true;
                self.lag_prev = 100;
                self.last_gain_index = 10;
                self.prev_signal_type = TYPE_NO_VOICE_ACTIVITY;
                self.out_buf.fill(0);
                self.slpc_q14_buf.fill(0);
            }
            self.fs_khz = fs_khz;
            self.frame_length = frame_length;
        }
    }

    /// The side information of a frame (silk/decode_indices.c).
    fn decode_indices(&mut self, ec: &mut RangeDecoder, frame_index: usize, decode_lbrr: bool, cond_coding: i32) {
        let ix = if decode_lbrr || self.vad_flags[frame_index] {
            ec.icdf(&TYPE_OFFSET_VAD_ICDF, 8) + 2
        } else {
            ec.icdf(&TYPE_OFFSET_NO_VAD_ICDF, 8)
        };
        let ind = &mut self.indices;
        ind.signal_type = (ix >> 1) as i8;
        ind.quant_offset_type = (ix & 1) as i8;
        if cond_coding == CODE_CONDITIONALLY {
            ind.gains_indices[0] = ec.icdf(&DELTA_GAIN_ICDF, 8) as i8;
        } else {
            let st = ind.signal_type as usize;
            ind.gains_indices[0] = (ec.icdf(&GAIN_ICDF[st * 8..st * 8 + 8], 8) << 3) as i8;
            ind.gains_indices[0] += ec.icdf(&UNIFORM8_ICDF, 8) as i8;
        }
        for i in 1..self.nb_subfr {
            ind.gains_indices[i] = ec.icdf(&DELTA_GAIN_ICDF, 8) as i8;
        }
        let cb = self.nlsf_cb;
        let st = (ind.signal_type >> 1) as usize;
        ind.nlsf_indices[0] = ec.icdf(&cb.cb1_icdf[st * cb.n_vectors..], 8) as i8;
        let mut ec_ix = [0i16; MAX_LPC_ORDER];
        let mut pred_q8 = [0u8; MAX_LPC_ORDER];
        nlsf_unpack(&mut ec_ix, &mut pred_q8, cb, (ind.nlsf_indices[0] as usize).min(cb.n_vectors - 1));
        for i in 0..cb.order {
            let mut ix = ec.icdf(&cb.ec_icdf[ec_ix[i] as usize..], 8) as i32;
            if ix == 0 {
                ix -= ec.icdf(&NLSF_EXT_ICDF, 8) as i32;
            } else if ix == 8 {
                ix += ec.icdf(&NLSF_EXT_ICDF, 8) as i32;
            }
            ind.nlsf_indices[i + 1] = (ix - 4) as i8;
        }
        ind.nlsf_interp_coef_q2 = if self.nb_subfr == MAX_NB_SUBFR { ec.icdf(&NLSF_INTERPOLATION_FACTOR_ICDF, 8) as i8 } else { 4 };
        if i32::from(ind.signal_type) == TYPE_VOICED {
            let mut absolute = true;
            if cond_coding == CODE_CONDITIONALLY && self.ec_prev_signal_type == TYPE_VOICED {
                let delta = ec.icdf(&PITCH_DELTA_ICDF, 8) as i16;
                if delta > 0 {
                    ind.lag_index = self.ec_prev_lag_index.wrapping_add(delta - 9);
                    absolute = false;
                }
            }
            if absolute {
                ind.lag_index = (ec.icdf(&PITCH_LAG_ICDF, 8) * (self.fs_khz >> 1)) as i16;
                ind.lag_index += ec.icdf(self.pitch_lag_low_bits_icdf, 8) as i16;
            }
            self.ec_prev_lag_index = ind.lag_index;
            ind.contour_index = ec.icdf(self.pitch_contour_icdf, 8) as i8;
            ind.per_index = ec.icdf(&LTP_PER_INDEX_ICDF, 8) as i8;
            let gain_icdf: &[u8] = match ind.per_index {
                0 => &LTP_GAIN_ICDF_0,
                1 => &LTP_GAIN_ICDF_1,
                _ => &LTP_GAIN_ICDF_2,
            };
            for k in 0..self.nb_subfr {
                ind.ltp_index[k] = ec.icdf(gain_icdf, 8) as i8;
            }
            ind.ltp_scale_index = if cond_coding == CODE_INDEPENDENTLY { ec.icdf(&LTP_SCALE_ICDF, 8) as i8 } else { 0 };
        }
        self.ec_prev_signal_type = i32::from(ind.signal_type);
        ind.seed = ec.icdf(&UNIFORM4_ICDF, 8) as i8;
    }

    /// Dequantised gains, filters and pitch (silk/decode_parameters.c).
    fn decode_parameters(&mut self, ctrl: &mut Control, cond_coding: i32) {
        // Gains (silk/gain_quant.c).
        let conditional = cond_coding == CODE_CONDITIONALLY;
        let mut prev_ind = i32::from(self.last_gain_index);
        for k in 0..self.nb_subfr {
            let ind = i32::from(self.indices.gains_indices[k]);
            if k == 0 && !conditional {
                prev_ind = ind.max(prev_ind - 16);
            } else {
                let ind_tmp = ind - 4;
                let double_step_size_threshold = 2 * 36 - 64 + prev_ind;
                if ind_tmp > double_step_size_threshold {
                    prev_ind += (ind_tmp << 1) - double_step_size_threshold;
                } else {
                    prev_ind += ind_tmp;
                }
            }
            prev_ind = prev_ind.clamp(0, 63);
            // INV_SCALE_Q16 = 65536 * (86 * 128 / 6) / 63, OFFSET = 2090.
            ctrl.gains_q16[k] = log2lin((smulwb(1907825, prev_ind) + 2090).min(3967));
        }
        self.last_gain_index = prev_ind as i8;
        let mut nlsf_q15 = [0i16; MAX_LPC_ORDER];
        let order = self.lpc_order;
        nlsf_decode(&mut nlsf_q15, &self.indices.nlsf_indices, self.nlsf_cb);
        nlsf2a(&mut ctrl.pred_coef_q12[1], &nlsf_q15, order);
        if self.first_frame_after_reset {
            self.indices.nlsf_interp_coef_q2 = 4;
        }
        if self.indices.nlsf_interp_coef_q2 < 4 {
            let mut nlsf0 = [0i16; MAX_LPC_ORDER];
            let coef = i32::from(self.indices.nlsf_interp_coef_q2);
            for i in 0..order {
                let prev = i32::from(self.prev_nlsf_q15[i]);
                nlsf0[i] = (prev + ((coef * (i32::from(nlsf_q15[i]) - prev)) >> 2)) as i16;
            }
            nlsf2a(&mut ctrl.pred_coef_q12[0], &nlsf0, order);
        } else {
            ctrl.pred_coef_q12[0] = ctrl.pred_coef_q12[1];
        }
        self.prev_nlsf_q15[..order].copy_from_slice(&nlsf_q15[..order]);
        if i32::from(self.indices.signal_type) == TYPE_VOICED {
            decode_pitch(self.indices.lag_index, self.indices.contour_index, &mut ctrl.pitch_l, self.fs_khz, self.nb_subfr);
            let cbk: &[i8] = match self.indices.per_index {
                0 => &LTP_GAIN_VQ_0,
                1 => &LTP_GAIN_VQ_1,
                _ => &LTP_GAIN_VQ_2,
            };
            for k in 0..self.nb_subfr {
                let ix = self.indices.ltp_index[k].max(0) as usize;
                for i in 0..LTP_ORDER {
                    ctrl.ltp_coef_q14[k * LTP_ORDER + i] = i16::from(cbk[ix * LTP_ORDER + i]) << 7;
                }
            }
            ctrl.ltp_scale_q14 = i32::from(LTP_SCALES_TABLE_Q14[(self.indices.ltp_scale_index as usize).min(2)]);
        } else {
            ctrl.pitch_l = [0; MAX_NB_SUBFR];
            ctrl.ltp_coef_q14 = [0; LTP_ORDER * MAX_NB_SUBFR];
            self.indices.per_index = 0;
            ctrl.ltp_scale_q14 = 0;
        }
    }

    /// The excitation through the long-term (pitch) and short-term (LPC)
    /// synthesis filters (silk/decode_core.c).
    fn decode_core(&mut self, ctrl: &Control, xq: &mut [i16], pulses: &[i16]) {
        const QUANT_OFFSETS_Q10: [[i32; 2]; 2] = [[100, 240], [32, 100]];
        let ltp_mem = self.ltp_mem_length;
        let frame_length = self.frame_length;
        let subfr_length = self.subfr_length;
        let order = self.lpc_order;
        let mut s_ltp = [0i16; 320];
        let mut s_ltp_q15 = [0i32; 320 + MAX_FRAME_LENGTH];
        let mut res_q14 = [0i32; MAX_SUB_FRAME_LENGTH];
        let mut s_lpc_q14 = [0i32; MAX_SUB_FRAME_LENGTH + MAX_LPC_ORDER];
        let offset_q10 = QUANT_OFFSETS_Q10[(self.indices.signal_type >> 1) as usize & 1][self.indices.quant_offset_type as usize & 1];
        let nlsf_interpolation = self.indices.nlsf_interp_coef_q2 < 4;
        let mut rand_seed = i32::from(self.indices.seed);
        for i in 0..frame_length {
            rand_seed = rand_seed.wrapping_mul(196314165).wrapping_add(907633515);
            let mut e = i32::from(pulses[i]) << 14;
            if e > 0 {
                e -= 80 << 4;
            } else if e < 0 {
                e += 80 << 4;
            }
            e += offset_q10 << 4;
            if rand_seed < 0 {
                e = -e;
            }
            self.exc_q14[i] = e;
            rand_seed = rand_seed.wrapping_add(i32::from(pulses[i]));
        }
        s_lpc_q14[..MAX_LPC_ORDER].copy_from_slice(&self.slpc_q14_buf);
        let mut s_ltp_buf_idx = ltp_mem;
        let signal_type = i32::from(self.indices.signal_type);
        let mut lag = 0usize;
        for k in 0..self.nb_subfr {
            let a_q12 = ctrl.pred_coef_q12[k >> 1];
            let b_q14 = &ctrl.ltp_coef_q14[k * LTP_ORDER..k * LTP_ORDER + LTP_ORDER];
            let gain_q10 = ctrl.gains_q16[k] >> 6;
            let mut inv_gain_q31 = inverse32_varq(ctrl.gains_q16[k], 47);
            let gain_adj_q16;
            if ctrl.gains_q16[k] != self.prev_gain_q16 {
                gain_adj_q16 = div32_varq(self.prev_gain_q16, ctrl.gains_q16[k], 16);
                for v in s_lpc_q14.iter_mut().take(MAX_LPC_ORDER) {
                    *v = smulww(gain_adj_q16, *v);
                }
            } else {
                gain_adj_q16 = 1 << 16;
            }
            self.prev_gain_q16 = ctrl.gains_q16[k];
            let exc = &self.exc_q14[k * subfr_length..(k + 1) * subfr_length];
            if signal_type == TYPE_VOICED {
                lag = ctrl.pitch_l[k].max(0) as usize;
                if k == 0 || (k == 2 && nlsf_interpolation) {
                    // Re-whiten the history with this subframe's filter.
                    let start_idx = ltp_mem.saturating_sub(lag + order + LTP_ORDER / 2);
                    if k == 2 {
                        self.out_buf[ltp_mem..ltp_mem + 2 * subfr_length].copy_from_slice(&xq[..2 * subfr_length]);
                    }
                    let input = &self.out_buf[start_idx + k * subfr_length..];
                    lpc_analysis_filter(&mut s_ltp[start_idx..], input, &a_q12, ltp_mem - start_idx, order);
                    if k == 0 {
                        inv_gain_q31 = smulwb(inv_gain_q31, ctrl.ltp_scale_q14) << 2;
                    }
                    for i in 0..(lag + LTP_ORDER / 2).min(s_ltp_buf_idx) {
                        s_ltp_q15[s_ltp_buf_idx - i - 1] = smulwb(inv_gain_q31, i32::from(s_ltp[ltp_mem - i - 1]));
                    }
                } else if gain_adj_q16 != 1 << 16 {
                    for i in 0..(lag + LTP_ORDER / 2).min(s_ltp_buf_idx) {
                        let v = &mut s_ltp_q15[s_ltp_buf_idx - i - 1];
                        *v = smulww(gain_adj_q16, *v);
                    }
                }
            }
            let res: &[i32] = if signal_type == TYPE_VOICED {
                for i in 0..subfr_length {
                    let p = (s_ltp_buf_idx + i + LTP_ORDER / 2).saturating_sub(lag);
                    let mut pred = 2i32;
                    for (t, &b) in b_q14.iter().enumerate() {
                        pred = smlawb(pred, s_ltp_q15[p.saturating_sub(t)], i32::from(b));
                    }
                    res_q14[i] = exc[i].wrapping_add(pred.wrapping_shl(1));
                    s_ltp_q15[s_ltp_buf_idx + i] = res_q14[i].wrapping_shl(1);
                }
                s_ltp_buf_idx += subfr_length;
                &res_q14[..subfr_length]
            } else {
                exc
            };
            for i in 0..subfr_length {
                let mut pred = (order >> 1) as i32;
                for (j, &a) in a_q12.iter().take(order).enumerate() {
                    pred = smlawb(pred, s_lpc_q14[MAX_LPC_ORDER + i - 1 - j], i32::from(a));
                }
                s_lpc_q14[MAX_LPC_ORDER + i] = res[i].saturating_add(lshift_sat32(pred, 4));
                xq[k * subfr_length + i] = sat16(rshift_round(smulww(s_lpc_q14[MAX_LPC_ORDER + i], gain_q10), 8)) as i16;
            }
            s_lpc_q14.copy_within(subfr_length..subfr_length + MAX_LPC_ORDER, 0);
        }
        self.slpc_q14_buf.copy_from_slice(&s_lpc_q14[..MAX_LPC_ORDER]);
    }

    /// One frame (silk/decode_frame.c), into `out`.
    fn decode_frame(&mut self, ec: &mut RangeDecoder, out: &mut [i16], lost: bool, cond_coding: i32) {
        let l = self.frame_length;
        if !lost {
            let mut pulses = [0i16; MAX_FRAME_LENGTH];
            let mut ctrl = Control {
                pitch_l: [0; MAX_NB_SUBFR],
                gains_q16: [0; MAX_NB_SUBFR],
                pred_coef_q12: [[0; MAX_LPC_ORDER]; 2],
                ltp_coef_q14: [0; LTP_ORDER * MAX_NB_SUBFR],
                ltp_scale_q14: 0,
            };
            let index = self.n_frames_decoded.min(2);
            self.decode_indices(ec, index, false, cond_coding);
            decode_pulses(ec, &mut pulses, i32::from(self.indices.signal_type), i32::from(self.indices.quant_offset_type), l);
            self.decode_parameters(&mut ctrl, cond_coding);
            self.decode_core(&ctrl, &mut out[..l], &pulses);
            let mv = self.ltp_mem_length - l;
            self.out_buf.copy_within(l..l + mv, 0);
            self.out_buf[mv..mv + l].copy_from_slice(&out[..l]);
            self.prev_signal_type = i32::from(self.indices.signal_type);
            self.first_frame_after_reset = false;
            self.lag_prev = ctrl.pitch_l[self.nb_subfr - 1];
        } else {
            // No concealment: silence, and the history moves on as silence.
            out[..l].fill(0);
            let mv = self.ltp_mem_length - l;
            self.out_buf.copy_within(l..l + mv, 0);
            self.out_buf[mv..mv + l].fill(0);
        }
    }
}

/// The pitch lag of each subframe from the lag and its contour
/// (silk/decode_pitch.c).
fn decode_pitch(lag_index: i16, contour_index: i8, pitch_lags: &mut [i32; MAX_NB_SUBFR], fs_khz: usize, nb_subfr: usize) {
    let (cb, cbk_size): (&[i8], usize) = match (fs_khz == 8, nb_subfr == MAX_NB_SUBFR) {
        (true, true) => (&CB_LAGS_STAGE2, 11),
        (true, false) => (&CB_LAGS_STAGE2_10_MS, 3),
        (false, true) => (&CB_LAGS_STAGE3, 34),
        (false, false) => (&CB_LAGS_STAGE3_10_MS, 12),
    };
    let min_lag = 2 * fs_khz as i32;
    let max_lag = 18 * fs_khz as i32;
    let lag = min_lag + i32::from(lag_index);
    let contour = (contour_index.max(0) as usize).min(cbk_size - 1);
    for k in 0..nb_subfr {
        pitch_lags[k] = (lag + i32::from(cb[k * cbk_size + contour])).clamp(min_lag, max_lag);
    }
}

/// The excitation's pulses (silk/decode_pulses.c, shell_coder.c,
/// code_signs.c).
fn decode_pulses(ec: &mut RangeDecoder, pulses: &mut [i16], signal_type: i32, quant_offset_type: i32, frame_length: usize) {
    let rate_level = ec.icdf(&RATE_LEVELS_ICDF[(signal_type >> 1) as usize * 9..], 8);
    let mut iter = frame_length >> 4;
    if iter * 16 < frame_length {
        iter += 1; // 10 ms at 12 kHz
    }
    let mut sum_pulses = [0i32; 20];
    let mut n_lshifts = [0i32; 20];
    for i in 0..iter {
        let row = rate_level.min(9);
        sum_pulses[i] = ec.icdf(&PULSES_PER_BLOCK_ICDF[row * 18..row * 18 + 18], 8) as i32;
        while sum_pulses[i] == 17 {
            n_lshifts[i] += 1;
            // RFC 8251: past 10 shifts the table without its escape symbol.
            let skip = usize::from(n_lshifts[i] == 10);
            sum_pulses[i] = ec.icdf(&PULSES_PER_BLOCK_ICDF[9 * 18 + skip..9 * 18 + 18], 8) as i32;
        }
    }
    let mut padded = [0i16; 336];
    for i in 0..iter {
        let block = &mut padded[i * 16..i * 16 + 16];
        if sum_pulses[i] > 0 {
            shell_decoder(block, ec, sum_pulses[i]);
        } else {
            block.fill(0);
        }
    }
    for i in 0..iter {
        if n_lshifts[i] > 0 {
            let nls = n_lshifts[i];
            for v in padded[i * 16..i * 16 + 16].iter_mut() {
                let mut abs_q = i32::from(*v);
                for _ in 0..nls {
                    abs_q = (abs_q << 1) + ec.icdf(&LSB_ICDF, 8) as i32;
                }
                *v = abs_q as i16;
            }
            sum_pulses[i] |= nls << 5;
        }
    }
    // Signs.
    let icdf_base = 7 * (quant_offset_type + (signal_type << 1)) as usize;
    let length = (frame_length + 8) >> 4;
    for i in 0..length {
        let p = sum_pulses[i];
        if p > 0 {
            let icdf = [SIGN_ICDF[(icdf_base + (p & 0x1f).min(6) as usize).min(41)], 0];
            for v in padded[i * 16..i * 16 + 16].iter_mut() {
                if *v > 0 {
                    let s = ec.icdf(&icdf, 8) as i16;
                    *v *= 2 * s - 1;
                }
            }
        }
    }
    let n = pulses.len().min(padded.len());
    pulses[..n].copy_from_slice(&padded[..n]);
}

fn shell_decoder(out: &mut [i16], ec: &mut RangeDecoder, pulses4: i32) {
    let mut split = |p: i32, table: &[u8]| -> (i16, i16) {
        if p > 0 {
            let off = usize::from(SHELL_CODE_TABLE_OFFSETS[(p as usize).min(16)]);
            let c1 = ec.icdf(&table[off..], 8) as i32;
            (c1 as i16, (p - c1) as i16)
        } else {
            (0, 0)
        }
    };
    let mut p3 = [0i16; 2];
    let mut p2 = [0i16; 4];
    let mut p1 = [0i16; 8];
    (p3[0], p3[1]) = split(pulses4, &SHELL_CODE_TABLE3);
    (p2[0], p2[1]) = split(i32::from(p3[0]), &SHELL_CODE_TABLE2);
    (p1[0], p1[1]) = split(i32::from(p2[0]), &SHELL_CODE_TABLE1);
    (out[0], out[1]) = split(i32::from(p1[0]), &SHELL_CODE_TABLE0);
    (out[2], out[3]) = split(i32::from(p1[1]), &SHELL_CODE_TABLE0);
    (p1[2], p1[3]) = split(i32::from(p2[1]), &SHELL_CODE_TABLE1);
    (out[4], out[5]) = split(i32::from(p1[2]), &SHELL_CODE_TABLE0);
    (out[6], out[7]) = split(i32::from(p1[3]), &SHELL_CODE_TABLE0);
    (p2[2], p2[3]) = split(i32::from(p3[1]), &SHELL_CODE_TABLE2);
    (p1[4], p1[5]) = split(i32::from(p2[2]), &SHELL_CODE_TABLE1);
    (out[8], out[9]) = split(i32::from(p1[4]), &SHELL_CODE_TABLE0);
    (out[10], out[11]) = split(i32::from(p1[5]), &SHELL_CODE_TABLE0);
    (p1[6], p1[7]) = split(i32::from(p2[3]), &SHELL_CODE_TABLE1);
    (out[12], out[13]) = split(i32::from(p1[6]), &SHELL_CODE_TABLE0);
    (out[14], out[15]) = split(i32::from(p1[7]), &SHELL_CODE_TABLE0);
}

// ---- Stereo (silk/stereo_decode_pred.c, stereo_MS_to_LR.c) ----

#[derive(Clone, Copy, Default)]
struct Stereo {
    pred_prev_q13: [i32; 2],
    s_mid: [i16; 2],
    s_side: [i16; 2],
}

fn stereo_decode_pred(ec: &mut RangeDecoder) -> [i32; 2] {
    let n = ec.icdf(&STEREO_PRED_JOINT_ICDF, 8);
    let mut ix = [[0usize; 3]; 2];
    ix[0][2] = n / 5;
    ix[1][2] = n - 5 * ix[0][2];
    for row in ix.iter_mut() {
        row[0] = ec.icdf(&UNIFORM3_ICDF, 8);
        row[1] = ec.icdf(&UNIFORM5_ICDF, 8);
    }
    let mut pred = [0i32; 2];
    for (p, row) in pred.iter_mut().zip(ix.iter_mut()) {
        row[0] += 3 * row[2];
        let i0 = row[0].min(14);
        let low = i32::from(STEREO_PRED_QUANT_Q13[i0]);
        let step = smulwb(i32::from(STEREO_PRED_QUANT_Q13[i0 + 1]) - low, 6554); // 0.5/5 in Q16
        *p = smlabb(low, step, 2 * row[1] as i32 + 1);
    }
    pred[0] -= pred[1];
    pred
}

fn stereo_ms_to_lr(state: &mut Stereo, x1: &mut [i16], x2: &mut [i16], pred_q13: [i32; 2], fs_khz: usize, frame_length: usize) {
    x1[..2].copy_from_slice(&state.s_mid);
    x2[..2].copy_from_slice(&state.s_side);
    state.s_mid.copy_from_slice(&x1[frame_length..frame_length + 2]);
    state.s_side.copy_from_slice(&x2[frame_length..frame_length + 2]);
    let mut pred0 = state.pred_prev_q13[0];
    let mut pred1 = state.pred_prev_q13[1];
    let interp = 8 * fs_khz;
    let denom_q16 = (1i32 << 16) / interp as i32;
    let delta0 = rshift_round(smulbb(pred_q13[0] - state.pred_prev_q13[0], denom_q16), 16);
    let delta1 = rshift_round(smulbb(pred_q13[1] - state.pred_prev_q13[1], denom_q16), 16);
    let mut mix = |n: usize, p0: i32, p1: i32| {
        let sum = (i32::from(x1[n]) + i32::from(x1[n + 2]) + (i32::from(x1[n + 1]) << 1)) << 9;
        let sum = smlawb(i32::from(x2[n + 1]) << 8, sum, p0);
        let sum = smlawb(sum, i32::from(x1[n + 1]) << 11, p1);
        x2[n + 1] = sat16(rshift_round(sum, 8)) as i16;
    };
    for n in 0..interp.min(frame_length) {
        pred0 += delta0;
        pred1 += delta1;
        mix(n, pred0, pred1);
    }
    for n in interp.min(frame_length)..frame_length {
        mix(n, pred_q13[0], pred_q13[1]);
    }
    state.pred_prev_q13 = pred_q13;
    for n in 0..frame_length {
        let sum = i32::from(x1[n + 1]) + i32::from(x2[n + 1]);
        let diff = i32::from(x1[n + 1]) - i32::from(x2[n + 1]);
        x1[n + 1] = sat16(sum) as i16;
        x2[n + 1] = sat16(diff) as i16;
    }
}

// ---- The decoder of a packet's SILK frames (silk/dec_API.c) ----

pub struct SilkDecoder {
    channels: [Channel; 2],
    stereo: Stereo,
    n_channels_api: usize,
    n_channels_internal: usize,
    prev_decode_only_middle: bool,
}

/// What the Opus layer tells SILK about a packet.
pub struct Control2 {
    /// 1 or 2: the output's channels.
    pub channels_api: usize,
    /// 1 or 2: the packet's.
    pub channels_internal: usize,
    /// 8000, 12000 or 16000.
    pub internal_rate: i32,
    /// 10, 20, 40 or 60.
    pub payload_ms: usize,
}

impl SilkDecoder {
    pub fn new() -> SilkDecoder {
        SilkDecoder { channels: [Channel::new(), Channel::new()], stereo: Stereo::default(), n_channels_api: 0, n_channels_internal: 0, prev_decode_only_middle: false }
    }

    /// Forgets everything (silk_ResetDecoder): the sample rate stays to be
    /// set again by the next frame.
    pub fn reset(&mut self) {
        for ch in self.channels.iter_mut() {
            let resampler = ch.resampler.clone();
            *ch = Channel::new();
            // silk_reset_decoder clears the rate, so the next frame makes
            // a new resampler anyway; keep its state meanwhile.
            ch.resampler = resampler;
        }
        self.stereo = Stereo::default();
        self.prev_decode_only_middle = false;
    }

    /// Decodes one SILK frame (10 or 20 ms) of the packet `ec` reads, into
    /// `out` at 48 kHz (interleaved when `channels_api` is 2); returns the
    /// samples a channel. `first` says it is the packet's first; `lost`
    /// gives silence.
    pub fn decode(&mut self, ctl: &Control2, lost: bool, first: bool, ec: &mut RangeDecoder, out: &mut [i16]) -> usize {
        let nci = ctl.channels_internal.clamp(1, 2);
        let nca = ctl.channels_api.clamp(1, 2);
        if first {
            for ch in self.channels.iter_mut().take(nci) {
                ch.n_frames_decoded = 0;
            }
        }
        if nci > self.n_channels_internal {
            self.channels[1] = Channel::new();
        }
        let stereo_to_mono = nci == 1 && self.n_channels_internal == 2 && ctl.internal_rate == 1000 * self.channels[0].fs_khz as i32;
        if self.channels[0].n_frames_decoded == 0 {
            for ch in self.channels.iter_mut().take(nci) {
                let (frames, subfr) = match ctl.payload_ms {
                    40 => (2, 4),
                    60 => (3, 4),
                    20 => (1, 4),
                    _ => (1, 2),
                };
                ch.n_frames_per_packet = frames;
                ch.nb_subfr = subfr;
                let fs_khz = ((ctl.internal_rate >> 10) + 1) as usize;
                ch.set_fs(if fs_khz == 8 || fs_khz == 12 { fs_khz } else { 16 });
            }
        }
        if nca == 2 && nci == 2 && (self.n_channels_api == 1 || self.n_channels_internal == 1) {
            self.stereo.pred_prev_q13 = [0; 2];
            self.stereo.s_side = [0; 2];
            self.channels[1].resampler = self.channels[0].resampler.clone();
        }
        self.n_channels_api = nca;
        self.n_channels_internal = nci;
        let mut ms_pred_q13 = [0i32; 2];
        let mut decode_only_middle = false;
        if !lost && self.channels[0].n_frames_decoded == 0 {
            // The packet's VAD and LBRR flags.
            for ch in self.channels.iter_mut().take(nci) {
                for i in 0..ch.n_frames_per_packet {
                    ch.vad_flags[i] = ec.bit_logp(1);
                }
                ch.lbrr_flag = ec.bit_logp(1);
            }
            for ch in self.channels.iter_mut().take(nci) {
                ch.lbrr_flags = [false; 3];
                if ch.lbrr_flag {
                    if ch.n_frames_per_packet == 1 {
                        ch.lbrr_flags[0] = true;
                    } else {
                        let icdf: &[u8] = if ch.n_frames_per_packet == 2 { &LBRR_FLAGS_2_ICDF } else { &LBRR_FLAGS_3_ICDF };
                        let symbol = ec.icdf(icdf, 8) + 1;
                        for i in 0..ch.n_frames_per_packet {
                            ch.lbrr_flags[i] = (symbol >> i) & 1 != 0;
                        }
                    }
                }
            }
            // Skip the redundant (LBRR) frames: decoded and dropped.
            for i in 0..self.channels[0].n_frames_per_packet {
                for n in 0..nci {
                    if self.channels[n].lbrr_flags[i] {
                        if nci == 2 && n == 0 {
                            stereo_decode_pred(ec);
                            if !self.channels[1].lbrr_flags[i] {
                                ec.icdf(&STEREO_ONLY_CODE_MID_ICDF, 8);
                            }
                        }
                        let cond = if i > 0 && self.channels[n].lbrr_flags[i - 1] { CODE_CONDITIONALLY } else { CODE_INDEPENDENTLY };
                        let ch = &mut self.channels[n];
                        ch.decode_indices(ec, i, true, cond);
                        let mut pulses = [0i16; MAX_FRAME_LENGTH];
                        decode_pulses(ec, &mut pulses, i32::from(ch.indices.signal_type), i32::from(ch.indices.quant_offset_type), ch.frame_length);
                    }
                }
            }
        }
        let frame_no = self.channels[0].n_frames_decoded.min(2);
        if nci == 2 {
            if !lost {
                ms_pred_q13 = stereo_decode_pred(ec);
                decode_only_middle = !self.channels[1].vad_flags[frame_no] && ec.icdf(&STEREO_ONLY_CODE_MID_ICDF, 8) != 0;
            } else {
                ms_pred_q13 = self.stereo.pred_prev_q13;
            }
        }
        if nci == 2 && !decode_only_middle && self.prev_decode_only_middle {
            let ch = &mut self.channels[1];
            ch.out_buf.fill(0);
            ch.slpc_q14_buf.fill(0);
            ch.lag_prev = 100;
            ch.last_gain_index = 10;
            ch.prev_signal_type = TYPE_NO_VOICE_ACTIVITY;
            ch.first_frame_after_reset = true;
        }
        let frame_length = self.channels[0].frame_length;
        let mut tmp = [[0i16; MAX_FRAME_LENGTH + 2]; 2];
        let has_side = if !lost { !decode_only_middle } else { !self.prev_decode_only_middle };
        let mut n_out = frame_length;
        for n in 0..nci {
            if n == 0 || has_side {
                let frame_index = self.channels[0].n_frames_decoded as isize - n as isize;
                let cond = if frame_index <= 0 {
                    CODE_INDEPENDENTLY
                } else if n > 0 && self.prev_decode_only_middle {
                    CODE_INDEPENDENTLY_NO_LTP_SCALING
                } else {
                    CODE_CONDITIONALLY
                };
                let ch = &mut self.channels[n];
                ch.decode_frame(ec, &mut tmp[n][2..], lost, cond);
                n_out = ch.frame_length;
            } else {
                tmp[n][2..2 + n_out].fill(0);
            }
            self.channels[n].n_frames_decoded += 1;
        }
        let n_out = n_out.min(frame_length);
        if nca == 2 && nci == 2 {
            let (a, b) = tmp.split_at_mut(1);
            stereo_ms_to_lr(&mut self.stereo, &mut a[0], &mut b[0], ms_pred_q13, self.channels[0].fs_khz, n_out);
        } else {
            tmp[0][..2].copy_from_slice(&self.stereo.s_mid);
            self.stereo.s_mid.copy_from_slice(&tmp[0][n_out..n_out + 2]);
        }
        let fs_khz = self.channels[0].fs_khz.max(1);
        let n_samples_out = n_out * 48 / fs_khz;
        let mut resampled = [0i16; 960];
        for n in 0..nca.min(nci) {
            self.channels[n].resampler.process(&mut resampled[..n_samples_out], &tmp[n][1..1 + n_out]);
            for (i, &v) in resampled[..n_samples_out].iter().enumerate() {
                if let Some(o) = out.get_mut(n + nca * i) {
                    *o = v;
                }
            }
        }
        if nca == 2 && nci == 1 {
            if stereo_to_mono {
                self.channels[1].resampler.process(&mut resampled[..n_samples_out], &tmp[0][1..1 + n_out]);
                for (i, &v) in resampled[..n_samples_out].iter().enumerate() {
                    if let Some(o) = out.get_mut(1 + 2 * i) {
                        *o = v;
                    }
                }
            } else {
                for i in 0..n_samples_out.min(out.len() / 2) {
                    out[1 + 2 * i] = out[2 * i];
                }
            }
        }
        if lost {
            for ch in self.channels.iter_mut().take(self.n_channels_internal) {
                ch.last_gain_index = 10;
            }
        } else {
            self.prev_decode_only_middle = decode_only_middle;
        }
        n_samples_out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_point_helpers() {
        assert_eq!(rshift_round(5, 1), 3);
        assert_eq!(rshift_round(-5, 1), -2);
        assert_eq!(rshift_round(1000, 4), 63);
        assert_eq!(log2lin(0), 1);
        assert_eq!(log2lin(7 << 7), 128);
        assert_eq!(log2lin(3967), i32::MAX);
        // (1 << 16) / 3 in Q16, approximately.
        let q = div32_varq(1, 3, 16);
        assert!((q - 21845).abs() <= 1, "{q}");
        // (1 << 40) / (1 << 20) and (1 << 30) / 3, approximately.
        let q = inverse32_varq(1 << 20, 40);
        assert!((q - (1 << 20)).abs() <= 1, "{q}");
        let q = inverse32_varq(3, 30);
        assert!((q - 357913941).abs() <= 1 << 8, "{q}");
    }

    #[test]
    fn stable_filters_from_any_frequencies() {
        // Equally spaced frequencies make a valid filter; bunched ones are
        // pushed apart first, so the filter is still stable.
        let mut nlsf = [0i16; 16];
        for (i, v) in nlsf.iter_mut().enumerate() {
            *v = ((i as i32 + 1) * 32768 / 17) as i16;
        }
        let mut a = [0i16; 16];
        nlsf2a(&mut a, &nlsf, 16);
        assert!(lpc_inverse_pred_gain(&a) > 0);
        let mut bunched = [16000i16; 16];
        nlsf_stabilize(&mut bunched, &NLSF_DELTA_MIN_WB_Q15, 16);
        for w in bunched.windows(2) {
            assert!(w[0] < w[1]);
        }
        nlsf2a(&mut a, &bunched, 16);
    }
}
