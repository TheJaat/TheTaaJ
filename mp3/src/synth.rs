//! The polyphase synthesis filter bank (ISO/IEC 11172-3 2.4.3.2.2 and
//! figure A.2): 32 subband samples in, 32 PCM samples out, per step.
//!
//! The standard's matrixing V[i] = sum over k of cos((16 + i)(2k + 1)
//! pi / 64) S[k], i = 0..64, is done as one 32-point DCT-II c(m) =
//! sum over k of cos(m (2k + 1) pi / 64) S[k] and the cosine's
//! symmetries: c(64 - m) = c(64 + m) = -c(m) and c(32) = 0, so
//! V[i] = c(16 + i) for i <= 16, -c(48 - i) up to 47, -c(i - 48) after.
//! The 1024-sample V buffer is a ring; the window D (table B.3) comes
//! from `tables::WINDOW_BASE`.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use crate::maths;
use crate::tables::WINDOW_BASE;

pub struct Synth {
    v: Box<[f32; 1024]>,
    off: usize,
    dct: Vec<f32>,
    window: Vec<f32>,
}

impl Synth {
    pub fn new() -> Synth {
        let mut dct = vec![0f32; 32 * 32];
        for m in 0..32 {
            for k in 0..32 {
                dct[m * 32 + k] = maths::cos((m * (2 * k + 1)) as f64 * maths::PI / 64.0) as f32;
            }
        }
        // D[n] = h(n) * (-1)^(n / 64), h the smooth prototype, symmetric
        // about 256.
        let mut window = vec![0f32; 512];
        for (n, d) in window.iter_mut().enumerate() {
            let h = f64::from(WINDOW_BASE[n.min(512 - n)]) / 65536.0;
            *d = if (n / 64) & 1 == 1 { -h } else { h } as f32;
        }
        Synth { v: Box::new([0.0; 1024]), off: 0, dct, window }
    }

    pub fn reset(&mut self) {
        *self.v = [0.0; 1024];
        self.off = 0;
    }

    pub fn run(&mut self, s: &[f32; 32], out: &mut [f32; 32]) {
        let mut c = [0f32; 33];
        if s.iter().any(|&x| x != 0.0) {
            for m in 0..32 {
                let row = &self.dct[m * 32..m * 32 + 32];
                let mut acc = 0f32;
                for k in 0..32 {
                    acc += row[k] * s[k];
                }
                c[m] = acc;
            }
        }
        self.off = (self.off + 1024 - 64) & 1023;
        let v = &mut self.v;
        for i in 0..64 {
            let val = if i <= 16 {
                c[16 + i]
            } else if i < 48 {
                -c[48 - i]
            } else {
                -c[i - 48]
            };
            v[(self.off + i) & 1023] = val;
        }
        let d = &self.window;
        for (j, o) in out.iter_mut().enumerate() {
            let mut acc = 0f32;
            for i in 0..8 {
                acc += v[(self.off + 128 * i + j) & 1023] * d[64 * i + j];
                acc += v[(self.off + 128 * i + 96 + j) & 1023] * d[64 * i + 32 + j];
            }
            *o = acc;
        }
    }
}
