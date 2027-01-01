//! The microphone's sound cleaned (K242, voice-1): its steady noise
//! taken down (`NoiseSuppressor`), and what the speakers put into it
//! taken out (`EchoCanceller`). Floating point (`f32`): TheTaaJ's
//! programs are hard float since hardfloat-1. No allocation once made,
//! but for `NoiseSuppressor::clean`'s one buffer.
//!
//! **Noise** - fans, hum, hiss: what stays the same while the voice
//! comes and goes. The sound is cut into frames of `n` samples (a power
//! of two, some 20 ms), each half over the last, windowed by the square
//! root of a Hann window and taken to its spectrum (`Fft`). In each
//! bin:
//!
//!   - the power is smoothed over frames, and the noise's power is
//!     followed as the smoothed power's minimum - falling with it at
//!     once, rising after it slowly (`RISE`, some 4 dB a second): a
//!     voice is seldom steady for long, so it is not taken for noise,
//!     and a noise that grows is followed within seconds;
//!   - the bin is kept by a gain of 1 less (twice) the noise over its
//!     power - a Wiener-like rule, with over-subtraction - never below
//!     `FLOOR` (-20 dB: taking it all would leave the "musical" tones of
//!     lone bins), smoothed from frame to frame.
//!
//! The frames are then taken back to sound, windowed again and added
//! half over half: with both windows the square root of Hann's, what is
//! not changed comes back exactly. The sound is late by half a frame
//! (`delay`); `NoiseSuppressor::clean` cleans a whole recording in
//! place, late by nothing.
//!
//! **Echo** - the far side's voice, played by the speakers, heard by
//! the microphone. An adaptive filter (normalized least mean squares)
//! learns the room's response from what was played (`far`) to what is
//! heard, and takes its estimate of the echo out of each sample. While
//! the near side speaks too (double talk, found by Geigel's rule: the
//! microphone louder than half the far side's loudest lately) it does
//! not learn, so the voice does not unteach it.

extern crate alloc;

use crate::mix::{sin, sqrt};
use alloc::vec;
use alloc::vec::Vec;

const PI: f64 = core::f64::consts::PI;

/// A complex fast Fourier transform of `n` points (a power of two),
/// radix 2, in place, its twiddles worked out once.
pub struct Fft {
    n: usize,
    cos: Vec<f32>,
    sin: Vec<f32>,
}

impl Fft {
    pub fn new(n: usize) -> Fft {
        assert!(n.is_power_of_two() && n >= 2);
        let angle = |k: usize| 2.0 * PI * k as f64 / n as f64;
        Fft { n, cos: (0..n / 2).map(|k| sin(angle(k) + PI / 2.0) as f32).collect(), sin: (0..n / 2).map(|k| sin(angle(k)) as f32).collect() }
    }

    /// The transform of `re` + i `im` (each `n` long), in place: forward
    /// (e^-i), or `inverse` (e^+i, divided by `n`).
    pub fn run(&self, re: &mut [f32], im: &mut [f32], inverse: bool) {
        let n = self.n;
        // Bit-reversed order.
        let mut j = 0;
        for i in 1..n {
            let mut bit = n >> 1;
            while j & bit != 0 {
                j ^= bit;
                bit >>= 1;
            }
            j |= bit;
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let sign = if inverse { 1.0 } else { -1.0 };
        let mut size = 2;
        while size <= n {
            let (half, step) = (size / 2, n / size);
            for start in (0..n).step_by(size) {
                for k in 0..half {
                    let (wr, wi) = (self.cos[k * step], sign * self.sin[k * step]);
                    let (a, b) = (start + k, start + k + half);
                    let (xr, xi) = (re[b] * wr - im[b] * wi, re[b] * wi + im[b] * wr);
                    re[b] = re[a] - xr;
                    im[b] = im[a] - xi;
                    re[a] += xr;
                    im[a] += xi;
                }
            }
            size *= 2;
        }
        if inverse {
            let scale = 1.0 / n as f32;
            re.iter_mut().chain(im.iter_mut()).for_each(|v| *v *= scale);
        }
    }
}

/// Power smoothed over frames: this much of the last frame's kept.
const SMOOTH: f32 = 0.7;
/// The noise's power rises after the smoothed power's by at most this
/// much a second: about 6 dB (a factor 1 + 1.4 t over t seconds, near
/// enough to 10^(0.6 t) for a frame's t).
const RISE_A_SECOND: f32 = 1.4;
/// And falls towards it this fast (of the difference, a frame).
const FALL: f32 = 1.0;
/// The noise is over-subtracted this many times: the minimum of a
/// smoothed power lies well below the noise's mean power, so this also
/// makes up that difference (chosen by measurement: 17-18 dB of white
/// noise down, a voice-like signal's bursts kept to 0.2 dB).
const OVER: f32 = 8.0;
/// The least gain: -20 dB.
pub const FLOOR: f32 = 0.1;
/// A bin's gain falls half way to its new value each frame.
const GAIN_SMOOTH: f32 = 0.5;

/// Steady noise taken down: one channel at one rate.
pub struct NoiseSuppressor {
    fft: Fft,
    n: usize,
    hop: usize,
    window: Vec<f32>,
    /// The last frame's newer half, then this frame's samples as they
    /// come (`filled` of them).
    frame: Vec<f32>,
    filled: usize,
    /// The last frame's synthesis, its second half, to add to the next.
    overlap: Vec<f32>,
    smoothed: Vec<f32>,
    noise: Vec<f32>,
    gain: Vec<f32>,
    /// The noise's rise a frame at most (`RISE_A_SECOND`).
    rise: f32,
    frames: u32,
    re: Vec<f32>,
    im: Vec<f32>,
}

impl NoiseSuppressor {
    /// For sound at `rate` Hz: frames of the power of two at or above
    /// 20 ms (256 at 8 kHz, 512 at 16 to 22.05 kHz, 1024 at 44.1 and 48).
    pub fn new(rate: u32) -> NoiseSuppressor {
        let n = ((rate / 50).max(64) as usize).next_power_of_two().min(4096);
        let hop = n / 2;
        // The periodic Hann window's square root: squared, its halves
        // add to exactly 1.
        let window = (0..n).map(|i| sqrt(0.5 - 0.5 * sin(2.0 * PI * i as f64 / n as f64 + PI / 2.0)) as f32).collect();
        let bins = n / 2 + 1;
        NoiseSuppressor {
            fft: Fft::new(n),
            n,
            hop,
            window,
            frame: vec![0.0; n],
            filled: 0,
            overlap: vec![0.0; hop],
            smoothed: vec![0.0; bins],
            noise: vec![0.0; bins],
            gain: vec![1.0; bins],
            rise: 1.0 + RISE_A_SECOND * hop as f32 / rate.max(1) as f32,
            frames: 0,
            re: vec![0.0; n],
            im: vec![0.0; n],
        }
    }

    /// How late the sound comes out of `push`: half a frame.
    pub fn delay(&self) -> usize {
        self.hop
    }

    /// The frame's length (for tests: its bins are `n / 2 + 1`).
    pub fn frame_length(&self) -> usize {
        self.n
    }

    /// The samples `input` cleaned, into `out` as each half frame is
    /// done (late by `delay`).
    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        for &x in input {
            self.frame[self.hop + self.filled] = x;
            self.filled += 1;
            if self.filled == self.hop {
                self.filled = 0;
                self.run(out);
            }
        }
    }

    /// A whole recording cleaned in place: its samples late by nothing,
    /// the last half frame worked out from silence after it.
    pub fn clean(&mut self, samples: &mut [f32]) {
        let mut out = Vec::with_capacity(samples.len() + 2 * self.hop);
        self.push(samples, &mut out);
        let tail = vec![0.0; 2 * self.hop];
        self.push(&tail, &mut out);
        let delay = self.delay();
        for (s, o) in samples.iter_mut().zip(out.iter().skip(delay)) {
            *s = *o;
        }
    }

    /// The noise's power in bin `k` as followed now (for tests).
    pub fn noise(&self, k: usize) -> f32 {
        self.noise[k]
    }

    fn run(&mut self, out: &mut Vec<f32>) {
        let n = self.n;
        for i in 0..n {
            self.re[i] = self.frame[i] * self.window[i];
            self.im[i] = 0.0;
        }
        self.fft.run(&mut self.re, &mut self.im, false);
        let first = self.frames == 0;
        for k in 0..=n / 2 {
            let power = self.re[k] * self.re[k] + self.im[k] * self.im[k];
            let (smooth, over, gain_smooth) = (SMOOTH, OVER, GAIN_SMOOTH);
            let s = if first { power } else { smooth * self.smoothed[k] + (1.0 - smooth) * power };
            self.smoothed[k] = s;
            let noise = &mut self.noise[k];
            *noise = if first {
                s
            } else if s < *noise {
                *noise + FALL * (s - *noise)
            } else {
                (*noise * self.rise).min(s)
            };
            // No noise heard in the bin: kept whole (after silence, a
            // voice's first frame is not taken down).
            let g = if *noise <= 0.0 {
                1.0
            } else if power > 0.0 {
                (1.0 - over * *noise / power).max(FLOOR)
            } else {
                FLOOR
            };
            // A gain falls smoothly (a lone bin's flicker heard less) but
            // rises at once (a voice's start not dulled).
            let g = if first { g } else { g.max(gain_smooth * self.gain[k] + (1.0 - gain_smooth) * g) };
            self.gain[k] = g;
            self.re[k] *= g;
            self.im[k] *= g;
            if k != 0 && k != n / 2 {
                self.re[n - k] *= g;
                self.im[n - k] *= g;
            }
        }
        self.frames = self.frames.saturating_add(1);
        self.fft.run(&mut self.re, &mut self.im, true);
        let hop = self.hop;
        for i in 0..hop {
            out.push(self.overlap[i] + self.re[i] * self.window[i]);
            self.overlap[i] = self.re[hop + i] * self.window[hop + i];
        }
        // This frame's newer half is the next frame's older.
        self.frame.copy_within(hop.., 0);
    }
}

/// The step size of the echo canceller's learning, of 1 (normalized).
const MU: f32 = 0.5;
/// Geigel's rule: double talk while the microphone is louder than this
/// share of the far side's loudest over the filter's length.
const GEIGEL: f32 = 0.5;
/// After double talk, learning waits this many samples more.
const HANGOVER: u32 = 240;
/// What the learning's normalization adds, a sample of the filter's
/// length: a far side at -40 dB (0.01 rms) learns at half its step,
/// silence not at all (audio-rest-1: it was 1 a sample - a far side at
/// full scale's power - so a sound at a usual level learned at a
/// twentieth of its step: noise's echo came down 11 dB in 4 s).
const POWER_FLOOR: f32 = 1e-4;

/// The far side's echo taken out of the microphone's sound: one
/// channel, the far side's sound at the microphone's rate.
pub struct EchoCanceller {
    taps: Vec<f32>,
    /// The far side's last `taps.len()` samples, twice over (so the
    /// newest `len` are always one slice from `at`), newest first.
    history: Vec<f32>,
    at: usize,
    /// The sum of their squares, and samples since it was summed afresh.
    power: f32,
    since: usize,
    hold: u32,
}

impl EchoCanceller {
    /// An echo of up to `length` samples (at 16 kHz, 2048 is 128 ms - a
    /// room's echo, and a speaker's delay, fit).
    pub fn new(length: usize) -> EchoCanceller {
        let length = length.max(1);
        EchoCanceller { taps: vec![0.0; length], history: vec![0.0; 2 * length], at: 0, power: 0.0, since: 0, hold: 0 }
    }

    /// Whether it is holding its learning now (double talk).
    pub fn double_talk(&self) -> bool {
        self.hold > 0
    }

    /// One sample: `mic` with the echo of `far` (played as it was
    /// heard) taken out.
    pub fn process(&mut self, mic: f32, far: f32) -> f32 {
        let length = self.taps.len();
        // The newest far sample first: at `at`, and again `length` on.
        self.at = if self.at == 0 { length - 1 } else { self.at - 1 };
        let old = self.history[self.at];
        self.history[self.at] = far;
        self.history[self.at + length] = far;
        self.power += far * far - old * old;
        let recent = &self.history[self.at..self.at + length];
        self.since += 1;
        if self.since >= length {
            // Rounding adds up: summed afresh once a length.
            self.power = recent.iter().map(|x| x * x).sum();
            self.since = 0;
        }
        let mut estimate = 0.0;
        let mut loudest = 0.0f32;
        for (t, x) in self.taps.iter().zip(recent) {
            estimate += t * x;
            loudest = loudest.max(x.abs());
        }
        let error = mic - estimate;
        if mic.abs() > GEIGEL * loudest {
            self.hold = HANGOVER;
        } else if self.hold > 0 {
            self.hold -= 1;
        }
        // Learning: normalized by the far side's power (and a little
        // more, so silence does not divide by nothing).
        if self.hold == 0 && self.power > 0.0 {
            let step = MU * error / (self.power + POWER_FLOOR * length as f32);
            for (t, x) in self.taps.iter_mut().zip(recent) {
                *t += step * x;
            }
        }
        error
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repeatable noise, -1..1.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 40) as f32 / (1u64 << 23) as f32) - 1.0
        }
    }

    fn power(x: &[f32]) -> f32 {
        x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32
    }

    fn db(ratio: f32) -> f32 {
        10.0 * ratio.log10()
    }

    /// A far side at a usual level (-30 dB, white) learns at nearly its
    /// full step (audio-rest-1: the normalization's floor was a full-scale
    /// sample's power each tap, and the echo came down 2 dB in a second).
    #[test]
    fn a_quiet_far_side_is_learnt_in_a_second() {
        let mut canceller = EchoCanceller::new(1600);
        let mut noise = Lcg(7);
        let mut far = vec![0.0f32; 16_000];
        for x in far.iter_mut() {
            *x = 0.03 * 1.7 * noise.next();
        }
        let (mut echo, mut left) = (Vec::new(), Vec::new());
        for i in 0..16_000 {
            let mic = if i >= 120 { 0.5 * far[i - 120] } else { 0.0 };
            let out = canceller.process(mic, far[i]);
            if i >= 12_000 {
                echo.push(mic);
                left.push(out);
            }
        }
        let down = db(power(&echo) / power(&left));
        assert!(down > 20.0, "the echo down {down} dB");
    }

    #[test]
    fn the_fft_matches_the_sums_and_comes_back() {
        let n = 64;
        let fft = Fft::new(n);
        let mut rng = Lcg(7);
        let (x, y): (Vec<f32>, Vec<f32>) = (0..n).map(|_| (rng.next(), rng.next())).unzip();
        let (mut re, mut im) = (x.clone(), y.clone());
        fft.run(&mut re, &mut im, false);
        for k in 0..n {
            let (mut sr, mut si) = (0.0f64, 0.0f64);
            for t in 0..n {
                let a = -2.0 * core::f64::consts::PI * (k * t) as f64 / n as f64;
                sr += f64::from(x[t]) * a.cos() - f64::from(y[t]) * a.sin();
                si += f64::from(x[t]) * a.sin() + f64::from(y[t]) * a.cos();
            }
            assert!((f64::from(re[k]) - sr).abs() < 1e-3 && (f64::from(im[k]) - si).abs() < 1e-3, "bin {k}");
        }
        fft.run(&mut re, &mut im, true);
        for t in 0..n {
            assert!((re[t] - x[t]).abs() < 1e-5 && (im[t] - y[t]).abs() < 1e-5);
        }
    }

    #[test]
    fn the_smallest_fft_and_one_of_a_wrong_size() {
        let fft = Fft::new(2);
        let (mut re, mut im) = (vec![1.0, 3.0], vec![0.0, 0.0]);
        fft.run(&mut re, &mut im, false);
        assert!((re[0] - 4.0).abs() < 1e-6 && (re[1] + 2.0).abs() < 1e-6 && im.iter().all(|v| v.abs() < 1e-6));
        assert!(std::panic::catch_unwind(|| Fft::new(12)).is_err(), "12 is not a power of two");
        assert!(std::panic::catch_unwind(|| Fft::new(1)).is_err(), "1 is too small");
    }

    #[test]
    fn the_window_is_hann_s_square_root() {
        // Zero at its start, whole at its middle, and squared its halves
        // add to exactly 1.
        let ns = NoiseSuppressor::new(16000);
        let (n, w) = (ns.n, &ns.window);
        assert_eq!(w.len(), n);
        assert!(w[0].abs() < 1e-3 && (w[n / 2] - 1.0).abs() < 1e-6);
        assert!((w[n / 4] - 0.5f32.sqrt()).abs() < 1e-4);
        for i in 0..n / 2 {
            assert!((w[i] * w[i] + w[i + n / 2] * w[i + n / 2] - 1.0).abs() < 1e-5, "{i}");
        }
    }

    #[test]
    fn a_recording_is_cleaned_to_its_last_sample() {
        // Steady noise only: down to its very end, the last half frame
        // too (worked out from the silence after it).
        let rate = 16000;
        let mut rng = Lcg(9);
        let noise: Vec<f32> = (0..3 * rate).map(|_| 0.05 * rng.next()).collect();
        let mut cleaned = noise.clone();
        let mut ns = NoiseSuppressor::new(rate as u32);
        let hop = ns.delay();
        ns.clean(&mut cleaned);
        let end = noise.len();
        let down = db(power(&noise[end - hop..]) / power(&cleaned[end - hop..]));
        assert!(down > 6.0, "the last half frame down {down} dB");
    }

    #[test]
    fn frames_are_about_20_ms() {
        assert_eq!(NoiseSuppressor::new(8000).frame_length(), 256);
        assert_eq!(NoiseSuppressor::new(16000).frame_length(), 512);
        assert_eq!(NoiseSuppressor::new(22050).frame_length(), 512);
        assert_eq!(NoiseSuppressor::new(48000).frame_length(), 1024);
        assert_eq!(NoiseSuppressor::new(48000).delay(), 512);
        assert_eq!(NoiseSuppressor::new(1).frame_length(), 64);
    }

    #[test]
    fn with_no_noise_the_sound_comes_back_as_it_was() {
        // Silence gives silence; a loud burst after silence comes back
        // (its bins far above the silent noise floor), late by `delay`.
        let rate = 16000;
        let mut ns = NoiseSuppressor::new(rate);
        let mut input = vec![0.0f32; 8000];
        for (i, x) in input.iter_mut().enumerate().skip(4000).take(1600) {
            *x = 0.5 * (2.0 * core::f32::consts::PI * 440.0 * i as f32 / rate as f32).sin();
        }
        let mut out = Vec::new();
        ns.push(&input, &mut out);
        let d = ns.delay();
        assert!(out[..3500].iter().all(|v| *v == 0.0));
        let (a, b) = (&input[4200..5400], &out[4200 + d..5400 + d]);
        let error: Vec<f32> = a.iter().zip(b).map(|(x, y)| x - y).collect();
        assert!(db(power(a) / power(&error)) > 30.0, "{} dB", db(power(a) / power(&error)));
    }

    /// Bursts of a voice-like tone (200 ms on, 300 ms off) in steady
    /// white noise: how much the noise is down in the gaps, and how much
    /// the bursts kept.
    fn bursts(rate: u32, seconds: usize, noise_level: f32) -> (f32, f32) {
        let mut rng = Lcg(42);
        let n = rate as usize * seconds;
        let on = |i: usize| (i % (rate as usize / 2)) < rate as usize / 5;
        let tone: Vec<f32> = (0..n).map(|i| if on(i) { 0.3 * (2.0 * core::f32::consts::PI * 300.0 * i as f32 / rate as f32).sin() + 0.15 * (2.0 * core::f32::consts::PI * 900.0 * i as f32 / rate as f32).sin() } else { 0.0 }).collect();
        let noise: Vec<f32> = (0..n).map(|_| noise_level * rng.next()).collect();
        let mut mixed: Vec<f32> = tone.iter().zip(&noise).map(|(a, b)| a + b).collect();
        NoiseSuppressor::new(rate).clean(&mut mixed);
        // The last seconds, settled: gaps (away from the edges) and bursts.
        let (mut gap_in, mut gap_out, mut burst_in, mut burst_out) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let half = rate as usize / 2;
        for i in n / 2..n {
            let at = i % half;
            if at > rate as usize / 5 + rate as usize / 20 && at < half - rate as usize / 20 {
                gap_in.push(noise[i]);
                gap_out.push(mixed[i]);
            } else if at > rate as usize / 40 && at < rate as usize / 5 - rate as usize / 40 {
                burst_in.push(tone[i]);
                burst_out.push(mixed[i]);
            }
        }
        (db(power(&gap_in) / power(&gap_out)), db(power(&burst_out) / power(&burst_in)))
    }

    #[test]
    fn steady_noise_is_taken_down_and_the_voice_kept() {
        for rate in [8000, 16000, 48000] {
            let (down, kept) = bursts(rate, 6, 0.05);
            assert!(down > 15.0, "{rate} Hz: the noise down {down} dB");
            assert!(kept.abs() < 0.5, "{rate} Hz: the bursts {kept} dB");
        }
    }

    #[test]
    fn a_noise_that_grows_is_followed() {
        // Quiet noise for 2 s, then 20 dB louder: within 4 s the louder
        // noise is taken down again.
        let rate = 16000;
        let mut rng = Lcg(3);
        let mut ns = NoiseSuppressor::new(rate);
        let mut out = Vec::new();
        let quiet: Vec<f32> = (0..2 * rate as usize).map(|_| 0.01 * rng.next()).collect();
        ns.push(&quiet, &mut out);
        let loud: Vec<f32> = (0..6 * rate as usize).map(|_| 0.1 * rng.next()).collect();
        let first = out.len();
        ns.push(&loud, &mut out);
        let tail = &out[first + 5 * rate as usize..];
        let input = &loud[5 * rate as usize - ns.delay()..];
        let down = db(power(&input[..tail.len()]) / power(tail));
        assert!(down > 12.0, "the grown noise down {down} dB");
    }

    /// The far side's sound through a room: a delay, an echo and its
    /// reflections - at most 0.45 of the sound back.
    fn room(far: &[f32]) -> Vec<f32> {
        let taps = [(30usize, 0.3f32), (55, -0.1), (120, 0.05), (200, 0.02)];
        (0..far.len()).map(|i| taps.iter().filter(|(d, _)| *d <= i).map(|(d, g)| g * far[i - d]).sum()).collect()
    }

    #[test]
    fn the_echo_is_learned_and_taken_out() {
        let rate = 8000;
        let mut rng = Lcg(11);
        let far: Vec<f32> = (0..4 * rate).map(|_| 0.5 * rng.next()).collect();
        let echo = room(&far);
        let mut ec = EchoCanceller::new(256);
        let out: Vec<f32> = far.iter().zip(&echo).map(|(f, m)| ec.process(*m + 0.0005 * rng.next(), *f)).collect();
        let last = 3 * rate..4 * rate;
        let erle = db(power(&echo[last.clone()]) / power(&out[last]));
        assert!(erle > 25.0, "echo down {erle} dB");
        // An echo longer than the filter is not all taken: its tail stays.
        let mut short = EchoCanceller::new(100);
        let out: Vec<f32> = far.iter().zip(&echo).map(|(f, m)| short.process(*m, *f)).collect();
        let erle_short = db(power(&echo[3 * rate..]) / power(&out[3 * rate..]));
        assert!(erle_short < erle - 5.0, "{erle_short} dB with a short filter");
    }

    #[test]
    fn double_talk_does_not_unteach_it() {
        let rate = 8000;
        let mut rng = Lcg(5);
        let far: Vec<f32> = (0..6 * rate).map(|_| 0.5 * rng.next()).collect();
        let echo = room(&far);
        let mut ec = EchoCanceller::new(256);
        let mut out = Vec::new();
        let mut held = 0;
        for i in 0..far.len() {
            // From 3 s to 4 s the near side talks, loud.
            let near = if (3 * rate..4 * rate).contains(&i) { 0.8 * (2.0 * core::f32::consts::PI * 200.0 * i as f32 / rate as f32).sin() } else { 0.0 };
            out.push(ec.process(echo[i] + near, far[i]));
            held += usize::from(ec.double_talk() && near != 0.0);
        }
        assert!(held > rate / 2, "double talk seen {held} samples");
        // The near voice comes through.
        let near_out: f32 = power(&out[3 * rate + 100..4 * rate]);
        assert!(near_out > 0.25, "{near_out}");
        // And after it the echo is still taken out.
        let after = 5 * rate..6 * rate;
        let erle = db(power(&echo[after.clone()]) / power(&out[after]));
        assert!(erle > 20.0, "after the double talk, the echo down {erle} dB");
        // And the hold let go again (the hangover counts down).
        assert!(!ec.double_talk(), "still holding at the end");
    }

    #[test]
    fn the_far_power_is_kept_as_it_slides() {
        // The running sum of squares is the last `length` far samples'
        // at every step, between its refreshes too.
        let mut rng = Lcg(21);
        let mut ec = EchoCanceller::new(100);
        let mut far = Vec::new();
        for i in 0..350 {
            let x = 0.5 * rng.next();
            far.push(x);
            ec.process(0.0, x);
            let sum: f32 = far.iter().rev().take(100).map(|v| v * v).sum();
            assert!((ec.power - sum).abs() < 1e-3 * sum.max(1.0), "step {i}: {} not {sum}", ec.power);
        }
    }

    #[test]
    fn the_noise_estimate_follows_the_noise_s_level() {
        // White noise of variance a^2/3: each bin's mean power, under a
        // window whose square sums to n/2, is n/2 times that. The
        // estimate (a smoothed minimum) lies below it but not far, and
        // stays there.
        let rate = 16000;
        let mut rng = Lcg(17);
        let mut ns = NoiseSuppressor::new(rate);
        let n = ns.frame_length();
        let mean = n as f32 / 2.0 * 0.1 * 0.1 / 3.0;
        let mut out = Vec::new();
        for seconds in [3, 3] {
            let noise: Vec<f32> = (0..seconds * rate as usize).map(|_| 0.1 * rng.next()).collect();
            ns.push(&noise, &mut out);
            let bins = n / 8..3 * n / 8;
            let average = bins.clone().map(|k| ns.noise(k)).sum::<f32>() / bins.len() as f32;
            let level = db(average / mean);
            assert!(level < 0.0 && level > -15.0, "the estimate {level} dB from the mean");
        }
    }

    #[test]
    fn the_noise_estimate_scales_with_the_noise() {
        // 20 dB less noise, 20 dB less estimate.
        let estimate = |level: f32| {
            let mut rng = Lcg(31);
            let mut ns = NoiseSuppressor::new(16000);
            let noise: Vec<f32> = (0..48_000).map(|_| level * rng.next()).collect();
            ns.push(&noise, &mut Vec::new());
            let n = ns.frame_length();
            (n / 8..3 * n / 8).map(|k| ns.noise(k)).sum::<f32>()
        };
        let ratio = db(estimate(0.1) / estimate(0.01));
        assert!((ratio - 20.0).abs() < 1.0, "{ratio} dB");
    }

    #[test]
    fn a_gain_rises_at_once_and_falls_by_halves() {
        // Noise, then a loud tone: the tone's bin is whole in its first
        // frame. Then noise again: its gain falls half way each frame.
        let rate = 16000;
        let mut rng = Lcg(23);
        let mut ns = NoiseSuppressor::new(rate);
        let (n, hop) = (ns.frame_length(), ns.delay());
        let mut out = Vec::new();
        let noise: Vec<f32> = (0..2 * rate as usize).map(|_| 0.01 * rng.next()).collect();
        ns.push(&noise, &mut out);
        let k = n / 8;
        let frequency = k as f32 * rate as f32 / n as f32;
        let tone: Vec<f32> = (0..n).map(|i| 0.01 * rng.next() + 0.5 * (2.0 * core::f32::consts::PI * frequency * i as f32 / rate as f32).sin()).collect();
        ns.push(&tone[..hop], &mut out);
        assert!(ns.gain[k] > 0.99, "the tone's first frame: gain {}", ns.gain[k]);
        ns.push(&tone[hop..], &mut out);
        let mut before = ns.gain[k];
        for _ in 0..3 {
            let quiet: Vec<f32> = (0..hop).map(|_| 0.01 * rng.next()).collect();
            ns.push(&quiet, &mut out);
            let g = ns.gain[k];
            assert!(g >= 0.5 * before + 0.5 * FLOOR - 1e-6 && g < before, "{before} then {g}");
            before = g;
        }
    }

    #[test]
    fn full_scale_and_clicks_stay_finite_and_bounded() {
        // A full-scale square, then clicks in silence: the output finite
        // and never far past full scale (the window's overlap can ring a
        // little past it; record clamps).
        let rate = 16000;
        let mut x: Vec<f32> = (0..rate).map(|i| if (i / 40) % 2 == 0 { 1.0 } else { -1.0 }).collect();
        x.extend((0..rate).map(|i| if i % 997 == 0 { 1.0 } else { 0.0 }));
        let mut y = x.clone();
        NoiseSuppressor::new(rate as u32).clean(&mut y);
        assert!(y.iter().all(|v| v.is_finite() && v.abs() < 2.0));
        let mut ec = EchoCanceller::new(128);
        for (m, f) in x.iter().zip(x.iter().rev()) {
            let e = ec.process(*m, *f);
            assert!(e.is_finite() && e.abs() < 4.0);
        }
    }

    #[test]
    fn silence_from_the_far_side_changes_nothing() {
        let mut ec = EchoCanceller::new(64);
        for i in 0..1000 {
            let mic = (i as f32 * 0.01).sin() * 0.1;
            assert_eq!(ec.process(mic, 0.0), mic);
        }
        // Silence both ways is not double talk.
        let mut ec = EchoCanceller::new(64);
        for _ in 0..10 {
            ec.process(0.0, 0.0);
        }
        assert!(!ec.double_talk());
    }
}

