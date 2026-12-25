//! SBR's QMF banks (ISO/IEC 14496-3, 4.6.18.4): the core's 1024 samples
//! a frame split into 32 complex subbands of 32 time slots (analysis),
//! and 64 subbands of 32 slots back to 2048 samples at twice the rate
//! (synthesis), both with the standard's 640-tap window c (`tables`).
//!
//! Analysis, for each slot l: the 320-sample buffer x shifted by 32, the
//! slot's 32 new samples put in it newest first (x[0] the newest), then
//!
//!   u[n] = sum_{j<5} x[n + 64j] c[2(n + 64j)],               n < 64
//!   W[k][l] = sum_{n<64} u[n] 2 exp(i pi (k + 1/2)(2n - 1/2) / 64), k < 32.
//!
//! Synthesis, for each slot l: the 1280-sample buffer v shifted by 128,
//!
//!   v[n] = 1/64 sum_{k<64} Re(X[k][l] exp(i pi (k + 1/2)(2n - 255) / 128)),
//!
//! n < 128; then g[128i + j] = v[256i + j], g[128i + 64 + j] =
//! v[256i + 192 + j] (i < 5, j < 64), and the slot's 64 samples are
//! out[j] = sum_{i<10} g[64i + j] c[64i + j].
//!
//! Both are computed as written, with two symmetries halving the work:
//! in synthesis the angle at 127 - n is -2 pi (k + 1/2) - theta(n), so
//! v[127 - n] = -A - B where v[n] = A - B (A the cosine sum of the real
//! parts, B the sine sum of the imaginary ones). The host tests hold
//! both to the formulas above in f64, and the pair to reconstructing a
//! signal at twice the rate.

use super::tables::QMF_C;
use super::Cx;
use crate::maths;
use alloc::vec;
use alloc::vec::Vec;

/// The banks' cosine and sine tables, made once for every channel.
pub struct Kernels {
    /// 2 cos and 2 sin of pi (k + 1/2)(2n - 1/2)/64, [k * 64 + n].
    a_cos: Vec<f32>,
    a_sin: Vec<f32>,
    /// cos and sin of pi (k + 1/2)(2n - 255)/128 over 64, n < 64,
    /// [n * 64 + k].
    s_cos: Vec<f32>,
    s_sin: Vec<f32>,
}

impl Kernels {
    pub fn new() -> Kernels {
        let mut a_cos = Vec::with_capacity(32 * 64);
        let mut a_sin = Vec::with_capacity(32 * 64);
        for k in 0..32 {
            for n in 0..64 {
                let (s, c) = maths::sincos(maths::PI * (k as f64 + 0.5) * (2.0 * n as f64 - 0.5) / 64.0);
                a_cos.push((2.0 * c) as f32);
                a_sin.push((2.0 * s) as f32);
            }
        }
        let mut s_cos = Vec::with_capacity(64 * 64);
        let mut s_sin = Vec::with_capacity(64 * 64);
        for n in 0..64 {
            for k in 0..64 {
                let (s, c) = maths::sincos(maths::PI * (k as f64 + 0.5) * (2.0 * n as f64 - 255.0) / 128.0);
                s_cos.push((c / 64.0) as f32);
                s_sin.push((s / 64.0) as f32);
            }
        }
        Kernels { a_cos, a_sin, s_cos, s_sin }
    }
}

impl Default for Kernels {
    fn default() -> Kernels {
        Kernels::new()
    }
}

/// One channel's analysis bank: its 320 samples of history.
pub struct Analysis {
    x: Vec<f32>,
}

impl Analysis {
    pub fn new() -> Analysis {
        Analysis { x: vec![0.0; 320] }
    }

    /// 1024 samples to 32 slots of 32 subbands.
    pub fn run(&mut self, k: &Kernels, input: &[f32], out: &mut [[Cx; 32]; 32]) {
        let mut u = [0.0f32; 64];
        for (l, slot) in out.iter_mut().enumerate() {
            self.x.copy_within(0..288, 32);
            for n in 0..32 {
                self.x[31 - n] = input[32 * l + n];
            }
            for (n, un) in u.iter_mut().enumerate() {
                let mut s = 0.0;
                for j in 0..5 {
                    s += self.x[n + 64 * j] * QMF_C[2 * (n + 64 * j)];
                }
                *un = s;
            }
            for (band, w) in slot.iter_mut().enumerate() {
                let (c, s) = (&k.a_cos[band * 64..band * 64 + 64], &k.a_sin[band * 64..band * 64 + 64]);
                let (mut re, mut im) = (0.0f32, 0.0f32);
                for n in 0..64 {
                    re += u[n] * c[n];
                    im += u[n] * s[n];
                }
                *w = [re, im];
            }
        }
    }
}

impl Default for Analysis {
    fn default() -> Analysis {
        Analysis::new()
    }
}

/// One channel's synthesis bank: its 1280 values of v.
pub struct Synthesis {
    v: Vec<f32>,
}

impl Synthesis {
    pub fn new() -> Synthesis {
        Synthesis { v: vec![0.0; 1280] }
    }

    /// 32 slots of 64 subbands (the first 32 of `x`) to 2048 samples.
    pub fn run(&mut self, k: &Kernels, x: &[[Cx; 64]], out: &mut [f32]) {
        for (l, slot) in x.iter().take(32).enumerate() {
            self.v.copy_within(0..1152, 128);
            for n in 0..64 {
                let (c, s) = (&k.s_cos[n * 64..n * 64 + 64], &k.s_sin[n * 64..n * 64 + 64]);
                let (mut a, mut b) = (0.0f32, 0.0f32);
                for band in 0..64 {
                    a += slot[band][0] * c[band];
                    b += slot[band][1] * s[band];
                }
                self.v[n] = a - b;
                self.v[127 - n] = -a - b;
            }
            let o = &mut out[64 * l..64 * l + 64];
            for (j, oj) in o.iter_mut().enumerate() {
                let mut s = 0.0;
                for i in 0..5 {
                    s += self.v[256 * i + j] * QMF_C[128 * i + j];
                    s += self.v[256 * i + 192 + j] * QMF_C[128 * i + 64 + j];
                }
                *oj = s;
            }
        }
    }
}

impl Default for Synthesis {
    fn default() -> Synthesis {
        Synthesis::new()
    }
}
