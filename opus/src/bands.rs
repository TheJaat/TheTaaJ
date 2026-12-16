//! CELT's band shapes (RFC 6716 sections 4.3.4 and 4.3.5): each band's
//! normalised spectrum is a pyramid vector (PVQ) of K pulses in N
//! dimensions, its index decoded with the combinatorial code of 4.3.4.1
//! (cwrs), spread by the rotation of 4.3.4.3, split in halves - by time,
//! frequency or mid/side for stereo - with an angle theta between them
//! when one codeword would be too large (4.3.4.4), and filled from lower
//! bands (folding) or noise when it gets no pulses (4.3.4.5).
//!
//! Translated from libopus 1.5.2's celt/bands.c (quant_all_bands and what
//! it calls, the decoder's side only, RFC 8251's changes included: the
//! "special hybrid folding" and the fold window ending at the current
//! band), celt/vq.c (alg_unquant) and celt/cwrs.c (the small-footprint
//! decode_pulses), float build.

use crate::celt_tables::*;
use crate::maths;
use crate::range::{ilog, RangeDecoder, BITRES};

pub const SPREAD_NONE: i32 = 0;
pub const SPREAD_AGGRESSIVE: i32 = 3;

const NB_BANDS: usize = 21;
const QTHETA_OFFSET: i32 = 4;
const QTHETA_OFFSET_TWOPHASE: i32 = 16;

pub fn lcg_rand(seed: u32) -> u32 {
    seed.wrapping_mul(1664525).wrapping_add(1013904223)
}

/// A Q15 product of two 16-bit numbers, rounded (FRAC_MUL16).
fn frac(a: i32, b: i32) -> i32 {
    (16384 + i32::from(a as i16) * i32::from(b as i16)) >> 15
}

/// A cosine for the bit allocation, the same on every machine (4.3.4.4).
fn bitexact_cos(x: i32) -> i32 {
    let x2 = (4096 + x * x) >> 13;
    let x2 = (32767 - x2) + frac(x2, -7651 + frac(x2, 8277 + frac(-626, x2)));
    1 + x2
}

fn bitexact_log2tan(isin: i32, icos: i32) -> i32 {
    let lc = ilog(icos as u32) as i32;
    let ls = ilog(isin as u32) as i32;
    let icos = icos << (15 - lc);
    let isin = isin << (15 - ls);
    (ls - lc) * (1 << 11) + frac(isin, frac(isin, -2597) + 7932) - frac(icos, frac(icos, -2597) + 7932)
}

fn cache(lm: i32, band: usize) -> &'static [u8] {
    let row = (lm + 1).clamp(0, 4) as usize;
    let index = CACHE_INDEX[row * NB_BANDS + band].max(0) as usize;
    &CACHE_BITS[index..]
}

/// The number of pulses (as a pseudo-pulse index) `bits` (1/8 bits) buys.
pub fn bits2pulses(band: usize, lm: i32, bits: i32) -> i32 {
    let cache = cache(lm, band);
    let mut lo = 0i32;
    let mut hi = i32::from(cache[0]);
    let bits = bits - 1;
    for _ in 0..6 {
        let mid = (lo + hi + 1) >> 1;
        if i32::from(cache[mid as usize]) >= bits {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let lo_bits = if lo == 0 { -1 } else { i32::from(cache[lo as usize]) };
    if bits - lo_bits <= i32::from(cache[hi as usize]) - bits {
        lo
    } else {
        hi
    }
}

pub fn pulses2bits(band: usize, lm: i32, pulses: i32) -> i32 {
    if pulses == 0 {
        0
    } else {
        i32::from(cache(lm, band)[pulses as usize]) + 1
    }
}

fn get_pulses(i: i32) -> i32 {
    if i < 8 {
        i
    } else {
        (8 + (i & 7)) << ((i >> 3) - 1)
    }
}

// ---- The PVQ codeword (4.3.4.1, celt/cwrs.c, small-footprint form) ----

/// u[j] <- u[j] + u[j-1] + u0, a step of U(n, k)'s recurrence.
fn unext(u: &mut [u32], u0: u32) {
    let mut ui0 = u0;
    for j in 1..u.len() {
        let ui1 = u[j].wrapping_add(u[j - 1]).wrapping_add(ui0);
        u[j - 1] = ui0;
        ui0 = ui1;
    }
    if let Some(last) = u.last_mut() {
        *last = ui0;
    }
}

fn uprev(u: &mut [u32], u0: u32) {
    let mut ui0 = u0;
    for j in 1..u.len() {
        let ui1 = u[j].wrapping_sub(u[j - 1]).wrapping_sub(ui0);
        u[j - 1] = ui0;
        ui0 = ui1;
    }
    if let Some(last) = u.last_mut() {
        *last = ui0;
    }
}

/// U(n, 0..k+1) into `u`; returns V(n, k), the number of codewords.
fn ncwrs_urow(n: usize, k: usize, u: &mut [u32]) -> u32 {
    let len = k + 2;
    u[0] = 0;
    u[1] = 1;
    for (kk, v) in u.iter_mut().enumerate().take(len).skip(2) {
        *v = ((kk << 1) - 1) as u32;
    }
    for _ in 2..n {
        unext(&mut u[1..k + 2], 1);
    }
    u[k].wrapping_add(u[k + 1])
}

/// The pulses of codeword `i` of K = `k` pulses in `y.len()` dimensions;
/// returns their energy.
fn cwrsi(mut k: usize, mut i: u32, y: &mut [i32], u: &mut [u32]) -> f32 {
    let mut yy = 0f32;
    for yj in y.iter_mut() {
        let p = u[k + 1];
        let s = if i >= p { -1i32 } else { 0 };
        i = i.wrapping_sub(p & s as u32);
        let k0 = k;
        let mut p = u[k];
        while p > i && k > 0 {
            k -= 1;
            p = u[k];
        }
        i = i.wrapping_sub(p);
        let v = ((k0 - k) as i32 + s) ^ s;
        *yj = v;
        yy += (v * v) as f32;
        uprev(&mut u[..k + 2], 0);
    }
    yy
}

fn decode_pulses(y: &mut [i32], k: usize, ec: &mut RangeDecoder) -> f32 {
    // K is at most 128 here (CELT_MAX_PULSES).
    let mut u = [0u32; 132];
    let u = &mut u[..k + 2];
    let total = ncwrs_urow(y.len(), k, u);
    let index = ec.uint(total);
    cwrsi(k, index, y, u)
}

// ---- The spreading rotation and the vector's gain (celt/vq.c) ----

fn exp_rotation1(x: &mut [f32], len: usize, stride: usize, c: f32, s: f32) {
    let ms = -s;
    if len <= stride {
        return;
    }
    for i in 0..len - stride {
        let x1 = x[i];
        let x2 = x[i + stride];
        x[i + stride] = c * x2 + s * x1;
        x[i] = c * x1 + ms * x2;
    }
    if len < 2 * stride + 1 {
        return;
    }
    for i in (0..=len - 2 * stride - 1).rev() {
        let x1 = x[i];
        let x2 = x[i + stride];
        x[i + stride] = c * x2 + s * x1;
        x[i] = c * x1 + ms * x2;
    }
}

fn exp_rotation(x: &mut [f32], len: usize, dir: i32, stride: usize, k: usize, spread: i32) {
    const SPREAD_FACTOR: [usize; 3] = [15, 10, 5];
    if 2 * k >= len || spread == SPREAD_NONE {
        return;
    }
    let factor = SPREAD_FACTOR[(spread - 1).clamp(0, 2) as usize];
    let gain = len as f32 / (len + factor * k) as f32;
    let theta = 0.5 * (gain * gain);
    let c = maths::cos_norm(theta);
    let s = maths::cos_norm(1.0 - theta);
    let mut stride2 = 0usize;
    if len >= 8 * stride {
        stride2 = 1;
        while (stride2 * stride2 + stride2) * stride + (stride >> 2) < len {
            stride2 += 1;
        }
    }
    let len = len / stride;
    for i in 0..stride {
        let xs = &mut x[i * len..(i + 1) * len];
        if dir < 0 {
            if stride2 != 0 {
                exp_rotation1(xs, len, stride2, s, c);
            }
            exp_rotation1(xs, len, 1, c, s);
        } else {
            exp_rotation1(xs, len, 1, c, -s);
            if stride2 != 0 {
                exp_rotation1(xs, len, stride2, s, -c);
            }
        }
    }
}

fn inner_prod(x: &[f32], y: &[f32]) -> f32 {
    x.iter().zip(y).fold(0.0, |acc, (a, b)| acc + a * b)
}

/// Scales `x` to the norm `gain`.
pub fn renormalise_vector(x: &mut [f32], gain: f32) {
    let e = 1e-15 + inner_prod(x, x);
    let g = gain * (1.0 / maths::sqrt(e));
    for v in x.iter_mut() {
        *v *= g;
    }
}

/// Which of the B short blocks got pulses.
fn extract_collapse_mask(iy: &[i32], b: usize) -> u32 {
    if b <= 1 {
        return 1;
    }
    let n0 = iy.len() / b;
    let mut mask = 0;
    for i in 0..b {
        if iy[i * n0..(i + 1) * n0].iter().any(|&v| v != 0) {
            mask |= 1 << i;
        }
    }
    mask
}

fn alg_unquant(x: &mut [f32], k: usize, spread: i32, b: usize, ec: &mut RangeDecoder, gain: f32) -> u32 {
    let n = x.len();
    let mut iy = [0i32; 176];
    let iy = &mut iy[..n];
    let ryy = decode_pulses(iy, k, ec);
    let g = gain * (1.0 / maths::sqrt(ryy));
    for (xv, &yv) in x.iter_mut().zip(iy.iter()) {
        *xv = g * yv as f32;
    }
    exp_rotation(x, n, -1, b, k, spread);
    extract_collapse_mask(iy, b)
}

// ---- Splitting and recombining (celt/bands.c) ----

const ORDERY_TABLE: [usize; 30] = [
    1, 0, 3, 0, 2, 1, 7, 0, 4, 3, 6, 1, 5, 2, 15, 0, 8, 7, 12, 3, 11, 4, 14, 1, 9, 6, 13, 2, 10, 5,
];

fn deinterleave_hadamard(x: &mut [f32], n0: usize, stride: usize, hadamard: bool) {
    let n = n0 * stride;
    let mut tmp = [0f32; 176];
    if hadamard {
        let ordery = &ORDERY_TABLE[stride - 2..];
        for i in 0..stride {
            for j in 0..n0 {
                tmp[ordery[i] * n0 + j] = x[j * stride + i];
            }
        }
    } else {
        for i in 0..stride {
            for j in 0..n0 {
                tmp[i * n0 + j] = x[j * stride + i];
            }
        }
    }
    x[..n].copy_from_slice(&tmp[..n]);
}

fn interleave_hadamard(x: &mut [f32], n0: usize, stride: usize, hadamard: bool) {
    let n = n0 * stride;
    let mut tmp = [0f32; 176];
    if hadamard {
        let ordery = &ORDERY_TABLE[stride - 2..];
        for i in 0..stride {
            for j in 0..n0 {
                tmp[j * stride + i] = x[ordery[i] * n0 + j];
            }
        }
    } else {
        for i in 0..stride {
            for j in 0..n0 {
                tmp[j * stride + i] = x[i * n0 + j];
            }
        }
    }
    x[..n].copy_from_slice(&tmp[..n]);
}

pub fn haar1(x: &mut [f32], n0: usize, stride: usize) {
    let n0 = n0 >> 1;
    let s = 0.70710678f32;
    for i in 0..stride {
        for j in 0..n0 {
            let tmp1 = s * x[stride * 2 * j + i];
            let tmp2 = s * x[stride * (2 * j + 1) + i];
            x[stride * 2 * j + i] = tmp1 + tmp2;
            x[stride * (2 * j + 1) + i] = tmp1 - tmp2;
        }
    }
}

fn compute_qn(n: i32, b: i32, offset: i32, pulse_cap: i32, stereo: bool) -> i32 {
    const EXP2_TABLE8: [i32; 8] = [16384, 17866, 19483, 21247, 23170, 25267, 27554, 30048];
    let mut n2 = 2 * n - 1;
    if stereo && n == 2 {
        n2 -= 1;
    }
    let mut qb = sudiv(b + n2 * offset, n2);
    qb = qb.min(b - pulse_cap - (4 << BITRES));
    qb = qb.min(8 << BITRES);
    if qb < (1 << BITRES >> 1) {
        1
    } else {
        let qn = EXP2_TABLE8[(qb & 7) as usize] >> (14 - (qb >> BITRES));
        (qn + 1) >> 1 << 1
    }
}

/// Division rounding towards zero, as C's.
fn sudiv(n: i32, d: i32) -> i32 {
    if d == 0 {
        0
    } else {
        n.wrapping_div(d)
    }
}

fn isqrt32(mut val: u32) -> u32 {
    // celt/mathops.c: the integer square root, bit by bit.
    let mut g = 0u32;
    let mut bshift = ((ilog(val) as i32 - 1) >> 1).max(0);
    let mut b = 1u32 << bshift;
    loop {
        let t = ((g << 1) + b) << bshift;
        if t <= val {
            g += b;
            val -= t;
        }
        b >>= 1;
        bshift -= 1;
        if bshift < 0 {
            break;
        }
    }
    g
}

pub struct BandCtx<'r, 'a> {
    pub ec: &'r mut RangeDecoder<'a>,
    pub i: usize,
    pub intensity: usize,
    pub spread: i32,
    pub tf_change: i32,
    pub remaining_bits: i32,
    pub seed: u32,
    pub disable_inv: bool,
    pub avoid_split_noise: bool,
}

struct Split {
    inv: bool,
    imid: i32,
    iside: i32,
    delta: i32,
    itheta: i32,
    qalloc: i32,
}

fn compute_theta(ctx: &mut BandCtx, n: i32, b: &mut i32, bb: i32, b0: i32, lm: i32, stereo: bool, fill: &mut u32) -> Split {
    let i = ctx.i;
    let pulse_cap = i32::from(LOG_N[i]) + lm * (1 << BITRES);
    let offset = (pulse_cap >> 1) - if stereo && n == 2 { QTHETA_OFFSET_TWOPHASE } else { QTHETA_OFFSET };
    let mut qn = compute_qn(n, *b, offset, pulse_cap, stereo);
    if stereo && i >= ctx.intensity {
        qn = 1;
    }
    let tell = ctx.ec.tell_frac();
    let mut itheta = 0i32;
    let mut inv = false;
    let ec = &mut *ctx.ec;
    if qn != 1 {
        if stereo && n > 2 {
            // A step distribution: probability 3 up to the middle, 1 after.
            let p0 = 3;
            let x0 = qn / 2;
            let ft = (p0 * (x0 + 1) + x0) as u32;
            let fs = ec.decode(ft) as i32;
            let x = if fs < (x0 + 1) * p0 { fs / p0 } else { x0 + 1 + (fs - (x0 + 1) * p0) };
            let (fl, fh) = if x <= x0 { (p0 * x, p0 * (x + 1)) } else { ((x - 1 - x0) + (x0 + 1) * p0, (x - x0) + (x0 + 1) * p0) };
            ec.update(fl as u32, fh as u32, ft);
            itheta = x;
        } else if b0 > 1 || stereo {
            itheta = ec.uint(qn as u32 + 1) as i32;
        } else {
            // A triangular distribution.
            let half = qn >> 1;
            let ft = ((half + 1) * (half + 1)) as u32;
            let fm = ec.decode(ft) as i32;
            let (fl, fs);
            if fm < (half * (half + 1) >> 1) {
                itheta = (isqrt32(8 * fm as u32 + 1) as i32 - 1) >> 1;
                fs = itheta + 1;
                fl = itheta * (itheta + 1) >> 1;
            } else {
                itheta = (2 * (qn + 1) - isqrt32(8 * (ft as i32 - fm - 1) as u32 + 1) as i32) >> 1;
                fs = qn + 1 - itheta;
                fl = ft as i32 - ((qn + 1 - itheta) * (qn + 2 - itheta) >> 1);
            }
            ec.update(fl as u32, (fl + fs) as u32, ft);
        }
        itheta = (itheta * 16384) / qn;
    } else if stereo {
        if *b > 2 << BITRES && ctx.remaining_bits > 2 << BITRES {
            inv = ec.bit_logp(2);
        }
        if ctx.disable_inv {
            inv = false;
        }
        itheta = 0;
    }
    let qalloc = ctx.ec.tell_frac() - tell;
    *b -= qalloc;
    let (imid, iside, delta);
    if itheta == 0 {
        imid = 32767;
        iside = 0;
        *fill &= (1u32 << bb) - 1;
        delta = -16384;
    } else if itheta == 16384 {
        imid = 0;
        iside = 32767;
        *fill &= ((1u32 << bb) - 1) << bb;
        delta = 16384;
    } else {
        imid = bitexact_cos(itheta);
        iside = bitexact_cos(16384 - itheta);
        delta = frac((n - 1) << 7, bitexact_log2tan(iside, imid));
    }
    Split { inv, imid, iside, delta, itheta, qalloc }
}

fn quant_band_n1(ctx: &mut BandCtx, x: &mut [f32], y: Option<&mut [f32]>, lowband_out: Option<&mut [f32]>) -> u32 {
    let decode_one = |ctx: &mut BandCtx, v: &mut [f32]| {
        let mut sign = 0;
        if ctx.remaining_bits >= 1 << BITRES {
            sign = ctx.ec.bits(1);
            ctx.remaining_bits -= 1 << BITRES;
        }
        v[0] = if sign != 0 { -1.0 } else { 1.0 };
    };
    decode_one(ctx, x);
    if let Some(y) = y {
        decode_one(ctx, y);
    }
    if let Some(out) = lowband_out {
        out[0] = x[0];
    }
    1
}

/// A mono partition: split in two (recursively) when it would need more
/// than a codeword can hold, else a PVQ vector or folding.
fn quant_partition(ctx: &mut BandCtx, x: &mut [f32], mut n: i32, mut b: i32, mut bb: i32, lowband: Option<&[f32]>, mut lm: i32, gain: f32, mut fill: u32) -> u32 {
    let i = ctx.i;
    let b0 = bb;
    let cache = cache(lm, i);
    if lm != -1 && b > i32::from(cache[usize::from(cache[0])]) + 12 && n > 2 {
        n >>= 1;
        let (xs, ys) = x.split_at_mut(n as usize);
        lm -= 1;
        if bb == 1 {
            fill = (fill & 1) | (fill << 1);
        }
        bb = (bb + 1) >> 1;
        let sp = compute_theta(ctx, n, &mut b, bb, b0, lm, false, &mut fill);
        let mid = (1.0 / 32768.0) * sp.imid as f32;
        let side = (1.0 / 32768.0) * sp.iside as f32;
        let mut delta = sp.delta;
        let itheta = sp.itheta;
        if b0 > 1 && (itheta & 0x3fff) != 0 {
            if itheta > 8192 {
                delta -= delta >> (4 - lm);
            } else {
                delta = (delta + (n << BITRES >> (5 - lm))).min(0);
            }
        }
        let mut mbits = 0.max(b.min((b - delta) / 2));
        let mut sbits = b - mbits;
        ctx.remaining_bits -= sp.qalloc;
        let (low1, low2) = match lowband {
            Some(l) => (Some(&l[..n as usize]), l.get(n as usize..)),
            None => (None, None),
        };
        let mut rebalance = ctx.remaining_bits;
        let cm;
        if mbits >= sbits {
            let c1 = quant_partition(ctx, xs, n, mbits, bb, low1, lm, gain * mid, fill);
            rebalance = mbits - (rebalance - ctx.remaining_bits);
            if rebalance > 3 << BITRES && itheta != 0 {
                sbits += rebalance - (3 << BITRES);
            }
            let c2 = quant_partition(ctx, ys, n, sbits, bb, low2, lm, gain * side, fill >> bb);
            cm = c1 | c2.wrapping_shl((b0 >> 1) as u32);
        } else {
            let c2 = quant_partition(ctx, ys, n, sbits, bb, low2, lm, gain * side, fill >> bb);
            rebalance = sbits - (rebalance - ctx.remaining_bits);
            if rebalance > 3 << BITRES && itheta != 16384 {
                mbits += rebalance - (3 << BITRES);
            }
            let c1 = quant_partition(ctx, xs, n, mbits, bb, low1, lm, gain * mid, fill);
            cm = c1 | c2.wrapping_shl((b0 >> 1) as u32);
        }
        return cm;
    }
    // No split: as many pulses as the bits buy, without busting the budget.
    let mut q = bits2pulses(i, lm, b);
    let mut curr_bits = pulses2bits(i, lm, q);
    ctx.remaining_bits -= curr_bits;
    while ctx.remaining_bits < 0 && q > 0 {
        ctx.remaining_bits += curr_bits;
        q -= 1;
        curr_bits = pulses2bits(i, lm, q);
        ctx.remaining_bits -= curr_bits;
    }
    let x = &mut x[..n as usize];
    if q != 0 {
        let k = get_pulses(q) as usize;
        return alg_unquant(x, k, ctx.spread, bb as usize, ctx.ec, gain);
    }
    // No pulses: fold the lower band in, or noise, or nothing.
    let cm_mask = ((1u64 << bb) - 1) as u32;
    fill &= cm_mask;
    if fill == 0 {
        x.fill(0.0);
        return 0;
    }
    let cm;
    match lowband {
        None => {
            for v in x.iter_mut() {
                ctx.seed = lcg_rand(ctx.seed);
                *v = (ctx.seed as i32 >> 20) as f32;
            }
            cm = cm_mask;
        }
        Some(low) => {
            for (j, v) in x.iter_mut().enumerate() {
                ctx.seed = lcg_rand(ctx.seed);
                let tmp = if ctx.seed & 0x8000 != 0 { 1.0 / 256.0 } else { -1.0 / 256.0 };
                *v = low[j] + tmp;
            }
            cm = fill;
        }
    }
    renormalise_vector(x, gain);
    cm
}

/// A band of one channel (or the mid of a stereo split): the time and
/// frequency resolution changes of the TF analysis (4.3.4.5), then the
/// partition.
pub fn quant_band(ctx: &mut BandCtx, x: &mut [f32], n: usize, b: i32, bb: i32, mut lowband: Option<&mut [f32]>, lm: i32, lowband_out: Option<&mut [f32]>, gain: f32, mut fill: u32) -> u32 {
    let n0 = n;
    let mut n_b = n;
    let mut b_ = bb;
    let long_blocks = bb == 1;
    let mut time_divide = 0;
    let mut recombine = 0;
    let mut tf_change = ctx.tf_change;
    n_b /= b_.max(1) as usize;
    if n == 1 {
        return quant_band_n1(ctx, x, None, lowband_out);
    }
    if tf_change > 0 {
        recombine = tf_change;
    }
    const BIT_INTERLEAVE: [u32; 16] = [0, 1, 1, 1, 2, 3, 3, 3, 2, 3, 3, 3, 2, 3, 3, 3];
    for k in 0..recombine {
        if let Some(l) = lowband.as_deref_mut() {
            haar1(l, n >> k, 1 << k);
        }
        fill = BIT_INTERLEAVE[(fill & 0xf) as usize] | BIT_INTERLEAVE[((fill >> 4) & 0xf) as usize] << 2;
    }
    b_ >>= recombine;
    n_b <<= recombine;
    while n_b > 0 && n_b & 1 == 0 && tf_change < 0 {
        if let Some(l) = lowband.as_deref_mut() {
            haar1(l, n_b, b_ as usize);
        }
        fill |= fill << b_;
        b_ <<= 1;
        n_b >>= 1;
        time_divide += 1;
        tf_change += 1;
    }
    let b0 = b_;
    let n_b0 = n_b;
    if b0 > 1 {
        if let Some(l) = lowband.as_deref_mut() {
            deinterleave_hadamard(l, n_b >> recombine, (b0 << recombine) as usize, long_blocks);
        }
    }
    let mut cm = quant_partition(ctx, x, n as i32, b, b_, lowband.as_deref(), lm, gain, fill);
    if b0 > 1 {
        interleave_hadamard(x, n_b >> recombine, (b0 << recombine) as usize, long_blocks);
    }
    n_b = n_b0;
    b_ = b0;
    for _ in 0..time_divide {
        b_ >>= 1;
        n_b <<= 1;
        cm |= cm >> b_;
        haar1(x, n_b, b_ as usize);
    }
    const BIT_DEINTERLEAVE: [u32; 16] = [0x00, 0x03, 0x0c, 0x0f, 0x30, 0x33, 0x3c, 0x3f, 0xc0, 0xc3, 0xcc, 0xcf, 0xf0, 0xf3, 0xfc, 0xff];
    for k in 0..recombine {
        cm = BIT_DEINTERLEAVE[(cm & 0xf) as usize];
        haar1(x, n0 >> k, 1 << k);
    }
    b_ <<= recombine;
    if let Some(out) = lowband_out {
        let scale = maths::sqrt(n0 as f32);
        for (o, v) in out.iter_mut().zip(x.iter()).take(n0) {
            *o = scale * v;
        }
    }
    cm & ((1u64 << b_) - 1) as u32
}

fn stereo_merge(x: &mut [f32], y: &mut [f32], mid: f32) {
    let xp = mid * inner_prod(y, x);
    let side = inner_prod(y, y);
    let mid2 = mid;
    let el = mid2 * mid2 + side - 2.0 * xp;
    let er = mid2 * mid2 + side + 2.0 * xp;
    if er < 6e-4 || el < 6e-4 {
        y.copy_from_slice(x);
        return;
    }
    let lgain = 1.0 / maths::sqrt(el);
    let rgain = 1.0 / maths::sqrt(er);
    for (xv, yv) in x.iter_mut().zip(y.iter_mut()) {
        let l = mid * *xv;
        let r = *yv;
        *xv = lgain * (l - r);
        *yv = rgain * (l + r);
    }
}

/// A stereo band coded as mid and side with the angle between them.
pub fn quant_band_stereo(ctx: &mut BandCtx, x: &mut [f32], y: &mut [f32], n: usize, mut b: i32, bb: i32, lowband: Option<&mut [f32]>, lm: i32, lowband_out: Option<&mut [f32]>, mut fill: u32) -> u32 {
    if n == 1 {
        return quant_band_n1(ctx, x, Some(y), lowband_out);
    }
    let orig_fill = fill;
    let sp = compute_theta(ctx, n as i32, &mut b, bb, bb, lm, true, &mut fill);
    let mid = (1.0 / 32768.0) * sp.imid as f32;
    let side = (1.0 / 32768.0) * sp.iside as f32;
    let itheta = sp.itheta;
    let cm;
    if n == 2 {
        // The side is orthogonal to the mid: one sign bit codes it.
        let mut mbits = b;
        let mut sbits = 0;
        if itheta != 0 && itheta != 16384 {
            sbits = 1 << BITRES;
        }
        mbits -= sbits;
        let c = itheta > 8192;
        ctx.remaining_bits -= sp.qalloc + sbits;
        let mut sign = 0;
        if sbits != 0 {
            sign = ctx.ec.bits(1) as i32;
        }
        let sign = (1 - 2 * sign) as f32;
        let (x2, y2): (&mut [f32], &mut [f32]) = if c { (&mut *y, &mut *x) } else { (&mut *x, &mut *y) };
        cm = quant_band(ctx, x2, n, mbits, bb, lowband, lm, lowband_out, 1.0, orig_fill);
        y2[0] = -sign * x2[1];
        y2[1] = sign * x2[0];
        x[0] *= mid;
        x[1] *= mid;
        y[0] *= side;
        y[1] *= side;
        let tmp = x[0];
        x[0] = tmp - y[0];
        y[0] = tmp + y[0];
        let tmp = x[1];
        x[1] = tmp - y[1];
        y[1] = tmp + y[1];
    } else {
        let mut mbits = 0.max(b.min((b - sp.delta) / 2));
        let mut sbits = b - mbits;
        ctx.remaining_bits -= sp.qalloc;
        let mut rebalance = ctx.remaining_bits;
        if mbits >= sbits {
            let c1 = quant_band(ctx, x, n, mbits, bb, lowband, lm, lowband_out, 1.0, fill);
            rebalance = mbits - (rebalance - ctx.remaining_bits);
            if rebalance > 3 << BITRES && itheta != 0 {
                sbits += rebalance - (3 << BITRES);
            }
            let c2 = quant_band(ctx, y, n, sbits, bb, None, lm, None, side, fill >> bb);
            cm = c1 | c2;
        } else {
            let c2 = quant_band(ctx, y, n, sbits, bb, None, lm, None, side, fill >> bb);
            rebalance = sbits - (rebalance - ctx.remaining_bits);
            if rebalance > 3 << BITRES && itheta != 16384 {
                mbits += rebalance - (3 << BITRES);
            }
            let c1 = quant_band(ctx, x, n, mbits, bb, lowband, lm, lowband_out, 1.0, fill);
            cm = c1 | c2;
        }
    }
    if n != 2 {
        stereo_merge(x, y, mid);
    }
    if sp.inv {
        for v in y.iter_mut() {
            *v = -*v;
        }
    }
    cm
}

/// All the bands of a frame (4.3.4): `x` holds the first channel's
/// spectrum (N coefficients), `y` the second's when the frame is stereo.
/// Returns the collapse masks, one byte a band and channel, for the
/// anti-collapse step.
#[allow(clippy::too_many_arguments)]
pub fn quant_all_bands(
    start: usize,
    end: usize,
    x: &mut [f32],
    mut y: Option<&mut [f32]>,
    collapse_masks: &mut [u8],
    pulses: &[i32],
    short_blocks: bool,
    spread: i32,
    mut dual_stereo: bool,
    intensity: usize,
    tf_res: &[i32],
    total_bits: i32,
    mut balance: i32,
    ec: &mut RangeDecoder,
    lm: i32,
    coded_bands: usize,
    seed: &mut u32,
    disable_inv: bool,
) {
    let e = &EBANDS;
    let m = 1usize << lm;
    let bb: i32 = if short_blocks { m as i32 } else { 1 };
    let c_count = if y.is_some() { 2 } else { 1 };
    let norm_offset = m * e[start] as usize;
    // Folding memory: the normalised (and scaled) spectrum of the bands
    // decoded so far, one per channel.
    let norm_len = m * e[NB_BANDS - 1] as usize - norm_offset;
    let mut norm_buf = [0f32; 2 * 8 * 100];
    let (norm, norm2) = norm_buf.split_at_mut(norm_len);
    let norm2 = &mut norm2[..norm_len];
    let mut lowband_offset = 0usize;
    let mut update_lowband = true;
    let mut ctx = BandCtx {
        ec,
        i: 0,
        intensity,
        spread,
        tf_change: 0,
        remaining_bits: 0,
        seed: *seed,
        disable_inv,
        avoid_split_noise: bb > 1,
    };
    let mut scratch = [0f32; 176];
    let mut out_buf = [0f32; 176];
    for i in start..end {
        ctx.i = i;
        let last = i == end - 1;
        let band_start = m * e[i] as usize;
        let n = m * e[i + 1] as usize - band_start;
        let tell = ctx.ec.tell_frac();
        if i != start {
            balance -= tell;
        }
        let remaining_bits = total_bits - tell - 1;
        ctx.remaining_bits = remaining_bits;
        let b = if i < coded_bands {
            let curr_balance = sudiv(balance, 3.min(coded_bands as i32 - i as i32));
            0.max(16383.min((remaining_bits + 1).min(pulses[i] + curr_balance)))
        } else {
            0
        };
        if (band_start as i64 - n as i64 >= norm_offset as i64 || i == start + 1) && (update_lowband || lowband_offset == 0) {
            lowband_offset = i;
        }
        if i == start + 1 {
            // RFC 8251: copy enough of the first band to fold the second.
            let n1 = m * (e[start + 1] - e[start]) as usize;
            let n2 = m * (e[start + 2] - e[start + 1]) as usize;
            if n2 > n1 && 2 * n1 >= n2 {
                norm.copy_within(2 * n1 - n2..n1, n1);
                if dual_stereo {
                    norm2.copy_within(2 * n1 - n2..n1, n1);
                }
            }
        }
        ctx.tf_change = tf_res[i];
        let mut effective_lowband: Option<usize> = None;
        let (mut x_cm, mut y_cm): (u32, u32);
        if lowband_offset != 0 && (spread != SPREAD_AGGRESSIVE || bb > 1 || ctx.tf_change < 0) {
            let eff = (m * e[lowband_offset] as usize).saturating_sub(norm_offset + n);
            effective_lowband = Some(eff);
            let mut fold_start = lowband_offset;
            loop {
                fold_start -= 1;
                if m * e[fold_start] as usize <= eff + norm_offset || fold_start == 0 {
                    break;
                }
            }
            let mut fold_end = lowband_offset - 1;
            loop {
                fold_end += 1;
                if !(fold_end < i && (m * e[fold_end] as usize) < eff + norm_offset + n) {
                    break;
                }
            }
            x_cm = 0;
            y_cm = 0;
            let mut fold_i = fold_start;
            loop {
                x_cm |= u32::from(collapse_masks[fold_i * c_count]);
                y_cm |= u32::from(collapse_masks[fold_i * c_count + c_count - 1]);
                fold_i += 1;
                if fold_i >= fold_end {
                    break;
                }
            }
        } else {
            x_cm = ((1u64 << bb) - 1) as u32;
            y_cm = x_cm;
        }
        if dual_stereo && i == intensity {
            dual_stereo = false;
            let upto = band_start - norm_offset;
            for j in 0..upto {
                norm[j] = 0.5 * (norm[j] + norm2[j]);
            }
        }
        let xb = &mut x[band_start..band_start + n];
        let out_at = band_start - norm_offset;
        // The folding source, copied (the band changes it in place).
        let lowband_of = |src: &[f32], scratch: &mut [f32; 176]| -> bool {
            match effective_lowband {
                Some(eff) if eff + n <= src.len() => {
                    scratch[..n].copy_from_slice(&src[eff..eff + n]);
                    true
                }
                Some(_) => {
                    // Cannot happen for CELT's bands; a quiet fallback.
                    scratch[..n].fill(0.0);
                    true
                }
                None => false,
            }
        };
        if dual_stereo {
            let yb = &mut y.as_deref_mut().unwrap()[band_start..band_start + n];
            let has = lowband_of(norm, &mut scratch);
            x_cm = quant_band(&mut ctx, xb, n, b / 2, bb, if has { Some(&mut scratch[..n]) } else { None }, lm, if last { None } else { Some(&mut out_buf[..n]) }, 1.0, x_cm);
            if !last {
                norm[out_at..out_at + n].copy_from_slice(&out_buf[..n]);
            }
            let has = lowband_of(norm2, &mut scratch);
            y_cm = quant_band(&mut ctx, yb, n, b / 2, bb, if has { Some(&mut scratch[..n]) } else { None }, lm, if last { None } else { Some(&mut out_buf[..n]) }, 1.0, y_cm);
            if !last {
                norm2[out_at..out_at + n].copy_from_slice(&out_buf[..n]);
            }
        } else {
            let has = lowband_of(norm, &mut scratch);
            let low = if has { Some(&mut scratch[..n]) } else { None };
            let out = if last { None } else { Some(&mut out_buf[..n]) };
            if let Some(yv) = y.as_deref_mut() {
                let yb = &mut yv[band_start..band_start + n];
                x_cm = quant_band_stereo(&mut ctx, xb, yb, n, b, bb, low, lm, out, x_cm | y_cm);
            } else {
                x_cm = quant_band(&mut ctx, xb, n, b, bb, low, lm, out, 1.0, x_cm | y_cm);
            }
            if !last {
                norm[out_at..out_at + n].copy_from_slice(&out_buf[..n]);
            }
            y_cm = x_cm;
        }
        collapse_masks[i * c_count] = x_cm as u8;
        collapse_masks[i * c_count + c_count - 1] = y_cm as u8;
        balance += pulses[i] + tell;
        update_lowband = b > (n << BITRES) as i32;
        ctx.avoid_split_noise = false;
    }
    *seed = ctx.seed;
}
