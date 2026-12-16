//! The inverse MDCT (specification section 1.3.2 and 4.3.5): a block of
//! n samples from its n/2 coefficients,
//!
//!   y[i] = sum over k < n/2 of X[k] cos(2 pi / n (i + 1/2 + n/4)(k + 1/2)),
//!
//! unscaled, as libvorbis's `mdct_backward` computes it.
//!
//! It is computed through the DCT-IV of size N = n/2,
//!
//!   u[i] = sum over k < N of X[k] cos(pi / N (i + 1/2)(k + 1/2)),
//!
//! since y[i] = u(i + N/2) with u extended by its symmetries: u(-1-t) =
//! u(t), u(2N-1-t) = -u(t) and u(t+2N) = -u(t). So the first quarter of
//! the block is u[N/2..N], the middle half is u[0..N] reversed and
//! negated, and the last quarter is u[0..N/2] negated.
//!
//! The DCT-IV in turn is one complex FFT of N/2 points:
//! with z[m] = (X[2m] + i X[N-1-2m]) e^(-i pi m / N) and Z its FFT of
//! size N/2, Y[k] = Z[k] e^(-i pi (4k+1) / 4N) gives u[2k] = Re Y[k] and
//! u[N-1-2k] = -Im Y[k] (the phases add up to pi (4m+1)(4k+1) / 4N, the
//! DCT-IV's for the even inputs; the odd ones, read backwards, come out
//! the same by cos(pi b - x) = sin x for b = 2k + 1/2). Written from the
//! definitions here; the twiddle factors are computed in f64 and kept as
//! f32, like libvorbis's.

use alloc::vec;
use alloc::vec::Vec;

use crate::maths;

/// The inverse MDCT of one block size.
pub struct Imdct {
    n: usize,
    /// e^(-i pi m / N) for m < N/2.
    pre: Vec<(f32, f32)>,
    /// e^(-i pi (4k+1) / 4N) for k < N/2.
    post: Vec<(f32, f32)>,
    /// e^(-2 pi i j / M) for j < M/2, M = N/2 (the FFT's size).
    twiddle: Vec<(f32, f32)>,
    /// Bit reversal of indices below M.
    reverse: Vec<u32>,
}

impl Imdct {
    /// For blocks of `n` samples: a power of two, at least 64.
    pub fn new(n: usize) -> Imdct {
        let big_n = n / 2;
        let m = n / 4;
        let pi = maths::PI64;
        let unit = |angle: f64| {
            let (s, c) = maths::sin_cos(angle);
            (c as f32, -s as f32)
        };
        let pre = (0..m).map(|k| unit(pi * k as f64 / big_n as f64)).collect();
        let post = (0..m).map(|k| unit(pi * (4 * k + 1) as f64 / (4 * big_n) as f64)).collect();
        let twiddle = (0..m / 2).map(|j| unit(2.0 * pi * j as f64 / m as f64)).collect();
        let bits = m.trailing_zeros();
        let reverse = (0..m as u32).map(|i| if bits == 0 { 0 } else { i.reverse_bits() >> (32 - bits) }).collect();
        Imdct { n, pre, post, twiddle, reverse }
    }

    /// `out` (n samples) from `x` (n/2 coefficients). `work` is scratch.
    pub fn inverse(&self, x: &[f32], out: &mut [f32], work: &mut Vec<(f32, f32)>) {
        let big_n = self.n / 2;
        let m = self.n / 4;
        work.clear();
        work.resize(m, (0.0, 0.0));
        // Pre-twiddle into bit-reversed order.
        for k in 0..m {
            let (re, im) = (x[2 * k], x[big_n - 1 - 2 * k]);
            let (c, s) = self.pre[k];
            work[self.reverse[k] as usize] = (re * c - im * s, re * s + im * c);
        }
        // Radix-2 FFT, decimation in time.
        let mut size = 2;
        while size <= m {
            let half = size / 2;
            let step = m / size;
            for start in (0..m).step_by(size) {
                for j in 0..half {
                    let (c, s) = self.twiddle[j * step];
                    let (ar, ai) = work[start + j];
                    let (br, bi) = work[start + j + half];
                    let (tr, ti) = (br * c - bi * s, br * s + bi * c);
                    work[start + j] = (ar + tr, ai + ti);
                    work[start + j + half] = (ar - tr, ai - ti);
                }
            }
            size *= 2;
        }
        // Post-twiddle and unfold the DCT-IV u into the block.
        let quarter = big_n / 2;
        for k in 0..m {
            let (zr, zi) = work[k];
            let (c, s) = self.post[k];
            let (yr, yi) = (zr * c - zi * s, zr * s + zi * c);
            // u[2k] = yr, u[N-1-2k] = -yi.
            put(out, quarter, 2 * k, yr);
            put(out, quarter, big_n - 1 - 2 * k, -yi);
        }
    }
}

/// Writes u[t] (t < N) to the places of the block it stands for:
/// y[t - N/2] for t >= N/2, y[3N/2 - 1 - t] = -u[t], and y[t + 3N/2] =
/// -u[t] for t < N/2.
#[inline]
fn put(out: &mut [f32], quarter: usize, t: usize, u: f32) {
    if t >= quarter {
        out[t - quarter] = u;
    } else {
        out[t + 3 * quarter] = -u;
    }
    out[3 * quarter - 1 - t] = -u;
}

/// The slope of Vorbis's window (section 4.3.1): sin(pi/2 sin^2((i +
/// 1/2) / m pi/2)) for i < m, rising from 0 to 1 over m samples.
pub fn slope(m: usize) -> Vec<f32> {
    let mut w = vec![0f32; m];
    let half_pi = maths::PI64 / 2.0;
    for (i, v) in w.iter_mut().enumerate() {
        let s = maths::sin((i as f64 + 0.5) / m as f64 * half_pi);
        *v = maths::sin(half_pi * s * s) as f32;
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_the_definition() {
        for n in [64usize, 128, 256, 2048] {
            let x: Vec<f32> = (0..n / 2).map(|k| ((k * 7919 % 113) as f32 - 56.0) / 50.0).collect();
            let mut out = vec![0f32; n];
            Imdct::new(n).inverse(&x, &mut out, &mut Vec::new());
            let mut worst = 0f64;
            for (i, &o) in out.iter().enumerate() {
                let mut sum = 0f64;
                for (k, &xk) in x.iter().enumerate() {
                    let a = 2.0 * std::f64::consts::PI / n as f64 * (i as f64 + 0.5 + n as f64 / 4.0) * (k as f64 + 0.5);
                    sum += f64::from(xk) * a.cos();
                }
                worst = worst.max((sum - f64::from(o)).abs());
            }
            assert!(worst < 1e-3, "n {n}: worst {worst}");
        }
    }
}
