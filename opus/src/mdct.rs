//! CELT's inverse MDCT (RFC 6716 section 4.3.7): a pre-rotation, a
//! complex FFT of a quarter of the MDCT's size (mixed radix 2, 3, 4 and
//! 5 - CELT's sizes are 60, 120, 240 and 480), a post-rotation, and the
//! windowed overlap-add of the time-domain aliasing cancellation.
//! Translated from libopus's celt/mdct.c (clt_mdct_backward) and
//! celt/kiss_fft.c (float build); the twiddles and bit-reversal tables
//! are libopus's own (`celt_tables`).

use crate::celt_tables::*;

#[derive(Clone, Copy, Default)]
struct Cpx {
    r: f32,
    i: f32,
}

#[inline]
fn cmul(a: Cpx, b: Cpx) -> Cpx {
    Cpx { r: a.r * b.r - a.i * b.i, i: a.r * b.i + a.i * b.r }
}
#[inline]
fn add(a: Cpx, b: Cpx) -> Cpx {
    Cpx { r: a.r + b.r, i: a.i + b.i }
}
#[inline]
fn sub(a: Cpx, b: Cpx) -> Cpx {
    Cpx { r: a.r - b.r, i: a.i - b.i }
}

#[inline]
fn tw(k: usize) -> Cpx {
    Cpx { r: FFT_TWIDDLES[2 * k], i: FFT_TWIDDLES[2 * k + 1] }
}

/// The FFT of size 480 >> shift: radix and remaining length per stage.
fn factors(shift: usize) -> &'static [(usize, usize)] {
    match shift {
        0 => &[(5, 96), (3, 32), (4, 8), (2, 4), (4, 1)],
        1 => &[(5, 48), (3, 16), (4, 4), (4, 1)],
        2 => &[(5, 24), (3, 8), (2, 4), (4, 1)],
        _ => &[(5, 12), (3, 4), (4, 1)],
    }
}

fn bitrev(shift: usize) -> &'static [i16] {
    match shift {
        0 => &FFT_BITREV480,
        1 => &FFT_BITREV240,
        2 => &FFT_BITREV120,
        _ => &FFT_BITREV60,
    }
}

fn bfly2(f: &mut [Cpx], m: usize, n: usize) {
    // A radix 2 always follows a radix 4 here: m == 4.
    debug_assert_eq!(m, 4);
    let tw = 0.7071067812f32;
    for i in 0..n {
        let base = 8 * i;
        let (a, b) = f[base..base + 8].split_at_mut(4);
        let t = b[0];
        b[0] = sub(a[0], t);
        a[0] = add(a[0], t);
        let t = Cpx { r: (b[1].r + b[1].i) * tw, i: (b[1].i - b[1].r) * tw };
        b[1] = sub(a[1], t);
        a[1] = add(a[1], t);
        let t = Cpx { r: b[2].i, i: -b[2].r };
        b[2] = sub(a[2], t);
        a[2] = add(a[2], t);
        let t = Cpx { r: (b[3].i - b[3].r) * tw, i: -(b[3].i + b[3].r) * tw };
        b[3] = sub(a[3], t);
        a[3] = add(a[3], t);
    }
}

fn bfly4(f: &mut [Cpx], fstride: usize, m: usize, n: usize, mm: usize) {
    if m == 1 {
        for i in 0..n {
            let o = 4 * i;
            let s0 = sub(f[o], f[o + 2]);
            f[o] = add(f[o], f[o + 2]);
            let s1 = add(f[o + 1], f[o + 3]);
            f[o + 2] = sub(f[o], s1);
            f[o] = add(f[o], s1);
            let s1 = sub(f[o + 1], f[o + 3]);
            f[o + 1] = Cpx { r: s0.r + s1.i, i: s0.i - s1.r };
            f[o + 3] = Cpx { r: s0.r - s1.i, i: s0.i + s1.r };
        }
        return;
    }
    for i in 0..n {
        let base = i * mm;
        for j in 0..m {
            let o = base + j;
            let s0 = cmul(f[o + m], tw(j * fstride));
            let s1 = cmul(f[o + 2 * m], tw(2 * j * fstride));
            let s2 = cmul(f[o + 3 * m], tw(3 * j * fstride));
            let s5 = sub(f[o], s1);
            f[o] = add(f[o], s1);
            let s3 = add(s0, s2);
            let s4 = sub(s0, s2);
            f[o + 2 * m] = sub(f[o], s3);
            f[o] = add(f[o], s3);
            f[o + m] = Cpx { r: s5.r + s4.i, i: s5.i - s4.r };
            f[o + 3 * m] = Cpx { r: s5.r - s4.i, i: s5.i + s4.r };
        }
    }
}

fn bfly3(f: &mut [Cpx], fstride: usize, m: usize, n: usize, mm: usize) {
    let epi3 = tw(fstride * m);
    for i in 0..n {
        let base = i * mm;
        for k in 0..m {
            let o = base + k;
            let s1 = cmul(f[o + m], tw(k * fstride));
            let s2 = cmul(f[o + 2 * m], tw(2 * k * fstride));
            let s3 = add(s1, s2);
            let mut s0 = sub(s1, s2);
            let mut fm = Cpx { r: f[o].r - 0.5 * s3.r, i: f[o].i - 0.5 * s3.i };
            s0.r *= epi3.i;
            s0.i *= epi3.i;
            f[o] = add(f[o], s3);
            f[o + 2 * m] = Cpx { r: fm.r + s0.i, i: fm.i - s0.r };
            fm = Cpx { r: fm.r - s0.i, i: fm.i + s0.r };
            f[o + m] = fm;
        }
    }
}

fn bfly5(f: &mut [Cpx], fstride: usize, m: usize, n: usize, mm: usize) {
    let ya = tw(fstride * m);
    let yb = tw(fstride * 2 * m);
    for i in 0..n {
        let base = i * mm;
        for u in 0..m {
            let o0 = base + u;
            let (o1, o2, o3, o4) = (o0 + m, o0 + 2 * m, o0 + 3 * m, o0 + 4 * m);
            let s0 = f[o0];
            let s1 = cmul(f[o1], tw(u * fstride));
            let s2 = cmul(f[o2], tw(2 * u * fstride));
            let s3 = cmul(f[o3], tw(3 * u * fstride));
            let s4 = cmul(f[o4], tw(4 * u * fstride));
            let s7 = add(s1, s4);
            let s10 = sub(s1, s4);
            let s8 = add(s2, s3);
            let s9 = sub(s2, s3);
            f[o0] = Cpx { r: f[o0].r + (s7.r + s8.r), i: f[o0].i + (s7.i + s8.i) };
            let s5 = Cpx { r: s0.r + (s7.r * ya.r + s8.r * yb.r), i: s0.i + (s7.i * ya.r + s8.i * yb.r) };
            let s6 = Cpx { r: s10.i * ya.i + s9.i * yb.i, i: -(s10.r * ya.i + s9.r * yb.i) };
            f[o1] = sub(s5, s6);
            f[o4] = add(s5, s6);
            let s11 = Cpx { r: s0.r + (s7.r * yb.r + s8.r * ya.r), i: s0.i + (s7.i * yb.r + s8.i * ya.r) };
            let s12 = Cpx { r: s9.i * ya.i - s10.i * yb.i, i: s10.r * yb.i - s9.r * ya.i };
            f[o2] = add(s11, s12);
            f[o3] = sub(s11, s12);
        }
    }
}

/// The FFT of `f` (already in bit-reversed order), 480 >> `shift` points.
fn fft(f: &mut [Cpx], shift: usize) {
    let fac = factors(shift);
    let mut fstride = [1usize; 6];
    for (l, &(p, _)) in fac.iter().enumerate() {
        fstride[l + 1] = fstride[l] * p;
    }
    let stages = fac.len();
    let mut m = fac[stages - 1].1;
    for i in (0..stages).rev() {
        let m2 = if i != 0 { fac[i - 1].1 } else { 1 };
        match fac[i].0 {
            2 => bfly2(f, m, fstride[i]),
            4 => bfly4(f, fstride[i] << shift, m, fstride[i], m2),
            3 => bfly3(f, fstride[i] << shift, m, fstride[i], m2),
            _ => bfly5(f, fstride[i] << shift, m, fstride[i], m2),
        }
        m = m2;
    }
}

/// The inverse MDCT of the coefficients `input[0]`, `input[stride]`, ...
/// (N/2 of them, N = 1920 >> shift), into `out`: N/2 + overlap samples,
/// the first `overlap` of which already hold the previous block's tail,
/// which the windowed overlap-add completes.
pub fn backward(input: &[f32], out: &mut [f32], overlap: usize, shift: usize, stride: usize) {
    let mut n = 1920usize;
    let mut trig: &[f32] = &MDCT_TWIDDLES;
    for _ in 0..shift {
        n >>= 1;
        trig = &trig[n..];
    }
    let n2 = n >> 1;
    let n4 = n >> 2;
    let mut buf = [Cpx::default(); 480];
    let buf = &mut buf[..n4];
    let rev = bitrev(shift);
    // Pre-rotation, stored straight into bit-reversed order (real and
    // imaginary swapped: this is an FFT used as an inverse FFT).
    for i in 0..n4 {
        let x1 = input[2 * i * stride];
        let x2 = input[stride * (n2 - 1 - 2 * i)];
        let yr = x2 * trig[i] + x1 * trig[n4 + i];
        let yi = x1 * trig[i] - x2 * trig[n4 + i];
        buf[rev[i] as usize] = Cpx { r: yi, i: yr };
    }
    fft(buf, shift);
    // Post-rotation, de-shuffling into the output.
    let y = &mut out[overlap >> 1..];
    for (k, c) in buf.iter().enumerate() {
        let (re, im) = (c.i, c.r);
        let t0 = trig[k];
        let t1 = trig[n4 + k];
        y[2 * k] = re * t0 + im * t1;
        y[n2 - 1 - 2 * k] = re * t1 - im * t0;
    }
    // Mirror on both sides for the time-domain aliasing cancellation.
    let window = &WINDOW[..overlap];
    for i in 0..overlap / 2 {
        let x1 = out[overlap - 1 - i];
        let x2 = out[i];
        let w1 = window[i];
        let w2 = window[overlap - 1 - i];
        out[i] = w2 * x2 - w1 * x1;
        out[overlap - 1 - i] = w1 * x2 + w2 * x1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The FFT against a plain DFT, for each size.
    #[test]
    fn fft_matches_a_dft() {
        for shift in 0..4 {
            let n = 480 >> shift;
            let x: Vec<Cpx> = (0..n).map(|k| Cpx { r: ((k * 7 % 13) as f32) - 6.0, i: ((k * 5 % 11) as f32) - 5.0 }).collect();
            let rev = bitrev(shift);
            let mut f = vec![Cpx::default(); n];
            for k in 0..n {
                f[rev[k] as usize] = x[k];
            }
            fft(&mut f, shift);
            for (k, got) in f.iter().enumerate() {
                let (mut r, mut i) = (0f64, 0f64);
                for (j, v) in x.iter().enumerate() {
                    let a = -2.0 * std::f64::consts::PI * (j * k % n) as f64 / n as f64;
                    r += v.r as f64 * a.cos() - v.i as f64 * a.sin();
                    i += v.r as f64 * a.sin() + v.i as f64 * a.cos();
                }
                assert!((got.r as f64 - r).abs() < 1e-2 && (got.i as f64 - i).abs() < 1e-2, "n {n} k {k}: {} {} vs {r} {i}", got.r, got.i);
            }
        }
    }
}
