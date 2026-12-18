//! The filterbank (ISO/IEC 14496-3, 4.6.11): each channel's 1024
//! spectral coefficients back to 1024 samples - the inverse MDCT of one
//! long window (2048 outputs) or eight short ones (256 each), windowed
//! by the sine or the Kaiser-Bessel-derived window, and overlap-added
//! with the previous frame's second half.
//!
//! The inverse MDCT is the standard's
//!
//!   x[n] = 2/N sum_{k<N/2} X[k] cos(2 pi / N (n + n0)(k + 1/2)),
//!   n0 = (N/2 + 1) / 2,
//!
//! computed through an N/4-point complex FFT: a pre-rotation of the
//! coefficients folded into complex pairs, the FFT, a post-rotation, and
//! the outputs unfolded by the transform's symmetries (the usual
//! algorithm; the host tests hold it to the formula above, term by term,
//! at both sizes). Floating point, as `mp3`'s and `vorbis`'s
//! filterbanks.

use crate::ics::{Info, EIGHT_SHORT, LONG_START, LONG_STOP};
use crate::maths;
use alloc::vec;
use alloc::vec::Vec;

/// One size of inverse MDCT: N outputs from N/2 coefficients.
pub struct Imdct {
    n: usize,
    /// The pre- and post-rotation: -cos and -sin of 2 pi (k + 1/8) / N.
    tc: Vec<f32>,
    ts: Vec<f32>,
    /// The FFT's bit-reversal of 0..N/4 and its twiddles e^(+2 pi i k / (N/4)).
    rev: Vec<u16>,
    tw: Vec<(f32, f32)>,
    z: Vec<(f32, f32)>,
}

impl Imdct {
    /// `n` a power of two of at least 16 (2048 or 256 here).
    pub fn new(n: usize) -> Imdct {
        let n4 = n / 4;
        let bits = n4.trailing_zeros();
        let mut tc = Vec::with_capacity(n4);
        let mut ts = Vec::with_capacity(n4);
        for k in 0..n4 {
            let (s, c) = maths::sincos(2.0 * maths::PI * (k as f64 + 0.125) / n as f64);
            tc.push(-c as f32);
            ts.push(-s as f32);
        }
        let rev = (0..n4).map(|k| ((k as u32).reverse_bits() >> (32 - bits)) as u16).collect();
        let tw = (0..n4 / 2)
            .map(|k| {
                let (s, c) = maths::sincos(2.0 * maths::PI * k as f64 / n4 as f64);
                (c as f32, s as f32)
            })
            .collect();
        Imdct { n, tc, ts, rev, tw, z: vec![(0.0, 0.0); n4] }
    }

    /// `x`: N/2 coefficients; `out`: N samples.
    pub fn run(&mut self, x: &[f32], out: &mut [f32]) {
        let (n, n2, n4, n8) = (self.n, self.n / 2, self.n / 4, self.n / 8);
        debug_assert!(x.len() >= n2 && out.len() >= n);
        let (tc, ts) = (&self.tc, &self.ts);
        // Pre-rotation, into bit-reversed places for the FFT.
        for k in 0..n4 {
            let (re, im) = (x[n2 - 1 - 2 * k], x[2 * k]);
            self.z[usize::from(self.rev[k])] = (re * tc[k] - im * ts[k], re * ts[k] + im * tc[k]);
        }
        // The inverse FFT (no 1/N), radix 2, in place.
        let z = &mut self.z;
        let mut size = 2;
        while size <= n4 {
            let half = size / 2;
            let step = n4 / size;
            for start in (0..n4).step_by(size) {
                for j in 0..half {
                    let (wr, wi) = self.tw[j * step];
                    let (br, bi) = z[start + j + half];
                    let (tr, ti) = (br * wr - bi * wi, br * wi + bi * wr);
                    let (ar, ai) = z[start + j];
                    z[start + j] = (ar + tr, ai + ti);
                    z[start + j + half] = (ar - tr, ai - ti);
                }
            }
            size *= 2;
        }
        // Post-rotation and the standard's scale, -2/N for this folding;
        // the middle half of the outputs, interleaved re/im.
        let scale = -2.0 / n as f32;
        let middle = &mut out[n4..n4 + n2];
        for k in 0..n8 {
            let (i, j) = (n8 - k - 1, n8 + k);
            let (re_i, im_i) = (z[i].1, z[i].0);
            let (re_j, im_j) = (z[j].1, z[j].0);
            let r0 = re_i * ts[i] - im_i * tc[i];
            let i1 = re_i * tc[i] + im_i * ts[i];
            let r1 = re_j * ts[j] - im_j * tc[j];
            let i0 = re_j * tc[j] + im_j * ts[j];
            middle[2 * i] = r0 * scale;
            middle[2 * i + 1] = i0 * scale;
            middle[2 * j] = r1 * scale;
            middle[2 * j + 1] = i1 * scale;
        }
        // The outer quarters from the middle: odd about n4, even about 3n4.
        for k in 0..n4 {
            out[k] = -out[n2 - k - 1];
            out[n - k - 1] = out[n2 + k];
        }
    }
}

/// window_shape 0: the sine window; 1: Kaiser-Bessel-derived.
pub const SINE: u8 = 0;
pub const KBD: u8 = 1;

/// The rising half of a window of length `n` (its falling half is the
/// same backwards).
pub fn rising(shape: u8, n: usize) -> Vec<f32> {
    let half = n / 2;
    if shape == SINE {
        return (0..half).map(|i| maths::sin(maths::PI / n as f64 * (i as f64 + 0.5)) as f32).collect();
    }
    // KBD (4.6.11.3.2): alpha 4 for the long window, 6 for the short.
    let alpha = if n == 2048 { 4.0 } else { 6.0 };
    let quarter = (n / 4) as f64;
    let kaiser: Vec<f64> = (0..=half)
        .map(|j| {
            let t = (j as f64 - quarter) / quarter;
            maths::bessel_i0(maths::PI * alpha * maths::sqrt(1.0 - t * t))
        })
        .collect();
    let total: f64 = kaiser.iter().sum();
    let mut running = 0.0;
    (0..half)
        .map(|i| {
            running += kaiser[i];
            maths::sqrt(running / total) as f32
        })
        .collect()
}

/// The windows' rising halves, by shape: long (1024) and short (128).
pub struct Windows {
    pub long: [Vec<f32>; 2],
    pub short: [Vec<f32>; 2],
}

impl Windows {
    pub fn new() -> Windows {
        Windows { long: [rising(SINE, 2048), rising(KBD, 2048)], short: [rising(SINE, 256), rising(KBD, 256)] }
    }
}

impl Default for Windows {
    fn default() -> Windows {
        Windows::new()
    }
}

/// The filterbank's fixed parts (both transforms, the four windows) and
/// its scratch, made once per stream.
pub struct Filterbank {
    long: Imdct,
    short: Imdct,
    windows: Windows,
    time: Vec<f32>,
    buf: Vec<f32>,
}

impl Default for Filterbank {
    fn default() -> Filterbank {
        Filterbank::new()
    }
}

impl Filterbank {
    pub fn new() -> Filterbank {
        Filterbank { long: Imdct::new(2048), short: Imdct::new(256), windows: Windows::new(), time: vec![0.0; 2048], buf: vec![0.0; 256] }
    }

    /// One channel's frame (4.6.11.3.3): `spec`'s 1024 coefficients to
    /// 1024 samples in `out`, the frame's second half kept in `overlap`
    /// for the next. `previous` is the previous frame's window_shape:
    /// a window's rising half takes the shape the falling half before it
    /// had, so that the two still add up to one (time-domain aliasing
    /// cancellation).
    pub fn frame(&mut self, info: &Info, previous: u8, spec: &[f32; 1024], overlap: &mut [f32; 1024], out: &mut [f32; 1024]) {
        let shape = usize::from(info.window_shape & 1);
        let previous = usize::from(previous & 1);
        let t = &mut self.time;
        if info.window_sequence == EIGHT_SHORT {
            t.fill(0.0);
            for w in 0..8 {
                self.short.run(&spec[w * 128..w * 128 + 128], &mut self.buf);
                let left = &self.windows.short[if w == 0 { previous } else { shape }];
                let right = &self.windows.short[shape];
                let at = 448 + 128 * w;
                for i in 0..128 {
                    t[at + i] += self.buf[i] * left[i];
                    t[at + 128 + i] += self.buf[128 + i] * right[127 - i];
                }
            }
        } else {
            self.long.run(&spec[..], t);
            let left_long = &self.windows.long[previous];
            if info.window_sequence == LONG_STOP {
                // Zero, a short window's rising half, then one.
                let left_short = &self.windows.short[previous];
                t[..448].fill(0.0);
                for i in 0..128 {
                    t[448 + i] *= left_short[i];
                }
            } else {
                for i in 0..1024 {
                    t[i] *= left_long[i];
                }
            }
            if info.window_sequence == LONG_START {
                // One, a short window's falling half, then zero.
                let right_short = &self.windows.short[shape];
                for i in 0..128 {
                    t[1472 + i] *= right_short[127 - i];
                }
                t[1600..].fill(0.0);
            } else {
                let right_long = &self.windows.long[shape];
                for i in 0..1024 {
                    t[1024 + i] *= right_long[1023 - i];
                }
            }
        }
        for i in 0..1024 {
            out[i] = t[i] + overlap[i];
            overlap[i] = t[1024 + i];
        }
    }
}
