//! Mixing (K47's audio service): several programs' sound made one
//! stream for the card - what `user/src/bin/mixer.rs` does with it.
//!
//! The mixer's stream is `RATE` Hz (48 kHz since K242: the rate every
//! card and USB speaker takes, and films', games' and DVDs' own),
//! stereo, its samples 24-bit (in an `i32`: full volume is `FULL`).
//! Each program's sound comes at its own rate, channels (1 to 8) and
//! sample size (16, 24 or 32 bits), and is made the mixer's as it
//! arrives (`Resampler`):
//!
//!   - **its samples** read at their size, kept to 24 bits (a 16-bit
//!     sample is the top 16 of them; a 32-bit one loses its lowest 8,
//!     below any DAC's noise);
//!   - **its channels** made two (`down_mix`): one is copied to both;
//!     5.1 and 7.1 (and 3, 4, 5 and 6.1 channels, in the WAVE and FLAC
//!     orders) are folded as ITU-R BS.775 does - the centre and the
//!     surrounds at -3 dB into their side, the LFE dropped - and scaled
//!     so that every channel at full volume is full volume, not clipped;
//!   - **its rate** made the mixer's by a windowed-sinc filter (`TAPS`
//!     input frames for each output frame, `PHASES` positions between
//!     two input frames, a Kaiser window; integers only when it runs):
//!     flat to within 0.05 dB to 20
//!     kHz, and what would fold back (aliases, images) at least 70 dB
//!     down - host-tested for its frequency response. Before K242 the
//!     rate was changed by straight lines between neighbours, which
//!     dulls the top octave and lets images through at -20 to -40 dB.
//!     A stream at the output's own rate is passed through untouched.
//!
//! The streams are then added sample by sample, and what passes full
//! volume is clipped (`mix`), into the card's format: 16-bit, or 32-bit
//! (`CARD_BITS`) for a card that takes more than 16 - 24 bits reach it.
//! Cut to 16 bits, the sum is dithered first (`Dither`: triangular
//! noise of one step), so the cut bits become a steady hiss at -96 dB
//! and not an error that follows the sound; and that hiss is shaped
//! (`Dither::narrow_shaped`, noise-shape-1) - moved up to where hearing
//! is dull.
//!
//! Volume (K237): each stream has a gain, and the sum one more - the
//! overall volume - applied before the clipping. A level of 0 to 100
//! is made a gain by its square (`gain`): loudness is heard roughly
//! as the logarithm of power, and a straight line from 0 to 100 would
//! put nearly all of the audible change in its bottom fifth. The
//! square is what simple mixers use (ALSA's own is a cube); it keeps
//! 50 clearly quieter than 100 and 10 still audible.

extern crate alloc;

use alloc::collections::VecDeque;
use alloc::vec::Vec;

/// The mixer's rate (K242: was 44.1 kHz).
pub const RATE: u32 = 48_000;
/// A tick's frames at `RATE`.
pub const TICK_FRAMES: usize = (RATE / 100) as usize;
/// A frame of the mixer's stream: left, right - 24-bit samples.
pub type Frame = (i32, i32);
/// Full volume: a 24-bit sample's top.
pub const FULL: i32 = 1 << 23;
/// The most channels a program's sound may have (7.1).
pub const CHANNELS_MAX: u8 = 8;
/// The card formats the mix is written in, the better first: 32-bit
/// (24 bits used) or 16-bit - both little-endian, left then right.
pub const CARD_BITS: [u8; 2] = [32, 16];

/// A program's sound, as it says in START.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub rate: u32,
    pub channels: u8,
    /// 16, 24 (three bytes) or 32 (four).
    pub bits: u8,
}

impl Format {
    /// None for a rate outside 1 Hz to 192 kHz, no channels or more
    /// than eight, or a sample size other than 16, 24 or 32.
    pub fn new(rate: u32, channels: u8, bits: u8) -> Option<Format> {
        let ok = (1..=192_000).contains(&rate) && (1..=CHANNELS_MAX).contains(&channels) && matches!(bits, 16 | 24 | 32);
        ok.then_some(Format { rate, channels, bits })
    }

    pub const fn sample_bytes(&self) -> usize {
        self.bits as usize / 8
    }

    pub const fn frame_bytes(&self) -> usize {
        self.sample_bytes() * self.channels as usize
    }

    /// From START's payload: the rate (4 bytes), the channels, and - if
    /// there - the bits (K242; 16 without).
    pub fn from_start(payload: &[u8]) -> Option<Format> {
        match *payload {
            [a, b, c, d, channels] => Format::new(u32::from_le_bytes([a, b, c, d]), channels, 16),
            [a, b, c, d, channels, bits] => Format::new(u32::from_le_bytes([a, b, c, d]), channels, bits),
            _ => None,
        }
    }
}

/// A sample of 2, 3 or 4 bytes, little-endian, as 24 bits.
pub fn read_sample(b: &[u8]) -> i32 {
    match b.len() {
        2 => i32::from(i16::from_le_bytes([b[0], b[1]])) << 8,
        3 => i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8,
        _ => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) >> 8,
    }
}

/// -3 dB (1/sqrt 2) and 1, in 14-bit fixed point.
const MINUS_3DB: i64 = 11_585;
const ONE_Q14: i64 = 1 << 14;

/// Each channel's weight in the left side and in the right, Q14, for 3
/// to 8 channels in the WAVE/FLAC orders:
///
/// ```text
///   3: FL FR FC        4: FL FR BL BR      5: FL FR FC BL BR
///   6: FL FR FC LFE BL BR (5.1)            7: FL FR FC LFE BC SL SR
///   8: FL FR FC LFE BL BR SL SR (7.1)
/// ```
fn weights(channels: u8) -> ([i64; 8], [i64; 8]) {
    let (c, s, o) = (MINUS_3DB, MINUS_3DB, ONE_Q14);
    // 6.1's back centre is behind the listener: half into each side.
    let bc = ONE_Q14 / 2;
    match channels {
        3 => ([o, 0, c, 0, 0, 0, 0, 0], [0, o, c, 0, 0, 0, 0, 0]),
        4 => ([o, 0, s, 0, 0, 0, 0, 0], [0, o, 0, s, 0, 0, 0, 0]),
        5 => ([o, 0, c, s, 0, 0, 0, 0], [0, o, c, 0, s, 0, 0, 0]),
        6 => ([o, 0, c, 0, s, 0, 0, 0], [0, o, c, 0, 0, s, 0, 0]),
        7 => ([o, 0, c, 0, bc, s, 0, 0], [0, o, c, 0, bc, 0, s, 0]),
        _ => ([o, 0, c, 0, s, 0, s, 0], [0, o, c, 0, 0, s, 0, s]),
    }
}

/// One frame of 1 to 8 samples (24-bit) folded to stereo.
pub fn down_mix(samples: &[i32]) -> Frame {
    match samples.len() {
        0 => (0, 0),
        1 => (samples[0], samples[0]),
        2 => (samples[0], samples[1]),
        n => {
            let (l, r) = weights(n.min(8) as u8);
            // Scaled by the sum of a side's weights: every channel at
            // full volume is full volume.
            let norm: i64 = l.iter().sum();
            let side = |w: &[i64; 8]| (samples.iter().zip(w).map(|(&x, &w)| i64::from(x) * w).sum::<i64>() / norm) as i32;
            (side(&l), side(&r))
        }
    }
}

/// Input frames the filter weighs for each output frame.
pub const TAPS: usize = 64;
const HALF: usize = TAPS / 2;
/// Positions of the filter between two input frames; between two of
/// them the weights are interpolated on a straight line.
pub const PHASES: usize = 128;
/// The filter's weights: PHASES + 1 rows of TAPS, in 30-bit fixed point.
const WEIGHTS: usize = (PHASES + 1) * TAPS;
const Q30: f64 = (1u64 << 30) as f64;
/// The Kaiser window's beta: its side lobes about 80 dB down.
const BETA: f64 = 8.0;
const PI: f64 = core::f64::consts::PI;

// The filter is worked out in floating point - but TheTaaJ's programs
// are built without the FPU (soft float: the kernel does not save its
// registers yet), where a sine is thousands of instructions. So the
// filter every stream of 48 kHz or less needs (cutoff 0.5: going up, or
// staying) is worked out when the program is compiled (`UP`, const
// evaluation), and only a rate above the output's - 88.2, 96, 192 kHz -
// has its own worked out at its START, once (some tens of ms). Running
// it is integers only: 30-bit weights, 64-bit sums.

const fn fabs(x: f64) -> f64 {
    if x < 0.0 {
        -x
    } else {
        x
    }
}

const fn floor(x: f64) -> f64 {
    let t = x as i64 as f64;
    if t > x {
        t - 1.0
    } else {
        t
    }
}

/// sin(x) for any x (`core` has none): reduced to [-pi/2, pi/2], then
/// its Taylor series to x^19 - under 1e-15 off there.
pub const fn sin(x: f64) -> f64 {
    let two_pi = 2.0 * PI;
    let mut x = x - two_pi * floor(x / two_pi + 0.5);
    if x > PI / 2.0 {
        x = PI - x;
    } else if x < -PI / 2.0 {
        x = -PI - x;
    }
    let x2 = x * x;
    let (mut term, mut sum) = (x, x);
    let mut n = 1;
    while n < 10 {
        term *= -x2 / ((2 * n) as f64 * (2 * n + 1) as f64);
        sum += term;
        n += 1;
    }
    sum
}

/// The square root: a first guess from the exponent's bits, then
/// Newton's method (`core` has none).
pub const fn sqrt(x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut r = f64::from_bits((x.to_bits() >> 1) + (1023u64 << 51));
    let mut n = 0;
    while n < 6 {
        r = 0.5 * (r + x / r);
        n += 1;
    }
    r
}

/// The modified Bessel function I0 (the Kaiser window's), by its series.
const fn i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    let mut k = 1;
    while k < 60 {
        term *= x / 2.0 / k as f64;
        sum += term * term;
        if term * term < sum * 1e-17 {
            break;
        }
        k += 1;
    }
    sum
}

/// The filter for a cutoff of `cutoff` cycles per input frame, into
/// `out` (WEIGHTS long): row p for an output frame p/PHASES of the way
/// past the input frame before the middle tap. Each row sums to 1 (in
/// Q30): a constant passes unchanged, at every position.
const fn fill(cutoff: f64, out: &mut [i32]) {
    let i0_beta = i0(BETA);
    let mut p = 0;
    while p <= PHASES {
        let f = p as f64 / PHASES as f64;
        let mut row = [0.0f64; TAPS];
        let mut sum = 0.0;
        let mut j = 0;
        while j < TAPS {
            // From the output frame to tap j's input frame, in frames.
            let u = f - (j as f64 - (HALF as f64 - 1.0));
            let x = 2.0 * cutoff * u;
            let sinc = if fabs(x) < 1e-12 { 1.0 } else { sin(PI * x) / (PI * x) };
            let r = u / HALF as f64;
            let window = if fabs(r) >= 1.0 { 0.0 } else { i0(BETA * sqrt(1.0 - r * r)) / i0_beta };
            row[j] = 2.0 * cutoff * sinc * window;
            sum += row[j];
            j += 1;
        }
        let mut j = 0;
        while j < TAPS {
            let w = row[j] / sum * Q30;
            out[p * TAPS + j] = if w >= 0.0 { (w + 0.5) as i32 } else { (w - 0.5) as i32 };
            j += 1;
        }
        p += 1;
    }
}

/// The filter going up (or staying): cutoff at the input's Nyquist
/// frequency. Worked out when compiled.
#[allow(long_running_const_eval)]
static UP: [i32; WEIGHTS] = {
    let mut table = [0i32; WEIGHTS];
    fill(0.5, &mut table);
    table
};

/// The rate changed: the windowed-sinc filter run over the frames as
/// they come (see the module comment).
#[derive(Debug, Clone)]
struct Sinc {
    from: u64,
    to: u64,
    /// The next output frame is `at` frames and `rem / to` of one past
    /// `history[HALF - 1]` - kept exactly, so that N frames in are
    /// exactly ceil(N * to / from) out, however they come.
    at: usize,
    rem: u64,
    /// Input frames the filter still needs; HALF - 1 of silence before
    /// the first.
    history: VecDeque<Frame>,
    /// Going down: this rate's own filter (`UP` otherwise).
    table: Option<Vec<i32>>,
}

impl Sinc {
    fn new(from: u32, to: u32) -> Sinc {
        // Below the lower of the two Nyquist frequencies: nothing the
        // output cannot carry is let through, nothing folds back.
        let table = (to < from).then(|| {
            let mut table = alloc::vec![0i32; WEIGHTS];
            fill(0.5 * f64::from(to) / f64::from(from), &mut table);
            table
        });
        let mut sinc = Sinc { from: u64::from(from), to: u64::from(to), at: 0, rem: 0, history: VecDeque::new(), table };
        sinc.reset();
        sinc
    }

    fn reset(&mut self) {
        self.history.clear();
        self.history.extend(core::iter::repeat_n((0, 0), HALF - 1));
        self.at = 0;
        self.rem = 0;
    }

    fn one(&self) -> Frame {
        let table: &[i32] = self.table.as_deref().unwrap_or(&UP);
        // Where between two rows, in 16-bit fixed point.
        let position = self.rem * (PHASES as u64) * 65_536 / self.to;
        let p = ((position >> 16) as usize).min(PHASES - 1);
        let w = (position - ((p as u64) << 16)).min(65_536) as i64;
        let (a, b) = (&table[p * TAPS..(p + 1) * TAPS], &table[(p + 1) * TAPS..(p + 2) * TAPS]);
        let (mut l, mut r) = (0i64, 0i64);
        for j in 0..TAPS {
            let (a, b) = (i64::from(a[j]), i64::from(b[j]));
            let weight = a + (((b - a) * w) >> 16);
            let (x, y) = self.history[self.at + j];
            l += weight * i64::from(x);
            r += weight * i64::from(y);
        }
        let back = |v: i64| ((v + (1 << 29)) >> 30).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        (back(l), back(r))
    }

    fn advance(&mut self) {
        self.rem += self.from;
        self.at += (self.rem / self.to) as usize;
        self.rem %= self.to;
    }

    fn push(&mut self, frame: Frame, out: &mut VecDeque<Frame>) {
        self.history.push_back(frame);
        while self.at + TAPS <= self.history.len() {
            out.push_back(self.one());
            self.advance();
            if self.at > 0 {
                let drop = self.at.min(self.history.len());
                self.history.drain(..drop);
                self.at -= drop;
            }
        }
    }

    /// The output frames that fall before the input's end, the filter
    /// run on silence past it.
    fn finish(&mut self, out: &mut VecDeque<Frame>) {
        let end = self.history.len() - (HALF - 1);
        self.history.extend(core::iter::repeat_n((0, 0), TAPS));
        while self.at < end {
            out.push_back(self.one());
            self.advance();
        }
        self.reset();
    }
}

/// One program's sound, made the mixer's rate, stereo and 24-bit as it
/// comes.
#[derive(Debug, Clone)]
pub struct Resampler {
    format: Format,
    /// None at the output's own rate: passed through.
    sinc: Option<Sinc>,
    /// A frame's bytes split between two pushes.
    partial: [u8; 32],
    partial_length: usize,
}

impl Resampler {
    /// 16-bit samples at `rate`, `channels` (1 to 8), to the mixer's
    /// rate. None for a format `Format::new` refuses.
    pub fn new(rate: u32, channels: u8) -> Option<Resampler> {
        Resampler::of(Format::new(rate, channels, 16)?, RATE)
    }

    /// As `new`, to the rate `to` (a USB speaker's driver makes the
    /// mixer's stream its speaker's rate with it: K240).
    pub fn between(rate: u32, channels: u8, to: u32) -> Option<Resampler> {
        Resampler::of(Format::new(rate, channels, 16)?, to)
    }

    /// Sound in `format`, to the rate `to` (1 Hz to 192 kHz).
    pub fn of(format: Format, to: u32) -> Option<Resampler> {
        if !(1..=192_000).contains(&to) {
            return None;
        }
        let sinc = (format.rate != to).then(|| Sinc::new(format.rate, to));
        Some(Resampler { format, sinc, partial: [0; 32], partial_length: 0 })
    }

    pub fn format(&self) -> Format {
        self.format
    }

    /// `bytes` (interleaved, little-endian; split anywhere, even inside
    /// a frame) made frames of the mixer's, into `out`.
    pub fn push(&mut self, mut bytes: &[u8], out: &mut VecDeque<Frame>) {
        let size = self.format.frame_bytes();
        // A frame begun in the last push.
        if self.partial_length > 0 {
            let n = (size - self.partial_length).min(bytes.len());
            self.partial[self.partial_length..self.partial_length + n].copy_from_slice(&bytes[..n]);
            self.partial_length += n;
            bytes = &bytes[n..];
            if self.partial_length < size {
                return;
            }
            let whole = self.partial;
            self.partial_length = 0;
            self.frame(&whole[..size], out);
        }
        let mut frames = bytes.chunks_exact(size);
        for frame in &mut frames {
            self.frame(frame, out);
        }
        let rest = frames.remainder();
        self.partial[..rest.len()].copy_from_slice(rest);
        self.partial_length = rest.len();
    }

    fn frame(&mut self, bytes: &[u8], out: &mut VecDeque<Frame>) {
        let mut samples = [0i32; CHANNELS_MAX as usize];
        let width = self.format.sample_bytes();
        let channels = usize::from(self.format.channels);
        for (n, sample) in samples.iter_mut().take(channels).enumerate() {
            *sample = read_sample(&bytes[n * width..(n + 1) * width]);
        }
        let frame = down_mix(&samples[..channels]);
        match self.sinc.as_mut() {
            Some(sinc) => sinc.push(frame, out),
            None => out.push_back(frame),
        }
    }

    /// No more is coming: the output frames up to the sound's end (so
    /// that its length is kept: N frames at half the rate are 2N).
    pub fn finish(&mut self, out: &mut VecDeque<Frame>) {
        if let Some(sinc) = self.sinc.as_mut() {
            sinc.finish(out);
        }
        self.partial_length = 0;
    }
}

/// Full volume as a gain: a sample is multiplied by the gain and
/// divided by this.
pub const UNITY: u32 = 1 << 16;
/// The top of a volume level.
pub const LEVEL_MAX: u8 = 100;

/// A volume level (0 to LEVEL_MAX; more is LEVEL_MAX) as a gain: its
/// square, so that UNITY at LEVEL_MAX, a quarter of it at half. Muted
/// is 0.
pub fn gain(level: u8, muted: bool) -> u32 {
    if muted {
        return 0;
    }
    let level = u32::from(level.min(LEVEL_MAX));
    level * level * UNITY / (u32::from(LEVEL_MAX) * u32::from(LEVEL_MAX))
}

/// `value` times `gain` (UNITY is unchanged), in 64 bits.
fn scaled(value: i64, gain: u32) -> i64 {
    if gain == UNITY {
        return value;
    }
    (value * i64::from(gain)) >> 16
}

/// A sum of frames: in 64 bits, so that sixteen full streams do not
/// overflow before the volume.
pub type Sum = (i64, i64);

/// Adds `frame` into `sum`, at `gain`.
pub fn add(sum: &mut Sum, frame: Frame, gain: u32) {
    sum.0 += scaled(i64::from(frame.0), gain);
    sum.1 += scaled(i64::from(frame.1), gain);
}

/// The bytes a frame takes in a card format (`CARD_BITS`).
pub const fn card_frame_bytes(bits: u8) -> usize {
    if bits > 16 {
        8
    } else {
        4
    }
}

/// The noise that dithers the 24 bits cut to 16 (sound-6): xorshift32,
/// one number a sample. Its quality need only be "not a tone": it is
/// heard as a hiss at -96 dB, where a pattern repeating every 2^32
/// samples (a day at 48 kHz stereo) is nothing.
pub struct Dither {
    /// The noise's state.
    noise: u32,
    /// The shaper's memory (noise-shape-1): each channel's last
    /// `SHAPE.len()` errors, newest first, in 24-bit units.
    errors: [[i32; SHAPE_TAPS]; 2],
}

/// How many past errors the noise shaper weighs (`SHAPE`).
const SHAPE_TAPS: usize = 5;

/// The noise shaper's weights (noise-shape-1), in 1/4096ths: Lipshitz,
/// Pocock and Vanderkooy's five-tap "minimally audible" filter, weighted
/// by the ear's sensitivity (their E-weighting) - "Minimally Audible
/// Noise Shaping", J. Audio Eng. Soc. 39(11), 1991: h = 2.033, -2.165,
/// 1.959, -1.590, 0.6149. Each past error times its weight is taken off
/// the next sample before it is rounded, so the error that reaches the
/// speaker is the noise filtered by 1 - h1 z^-1 - ... - h5 z^-5: about
/// 17 dB less near 0 Hz and less up to some 7 kHz, where hearing is
/// keenest, and more above 10 kHz, where it is dull. The whole hiss is
/// louder (some 12 dB, still about -85 dB of full volume) but heard as
/// quieter. Made for 44.1 kHz; at the mixer's 48 kHz its curve sits
/// about 9 % higher, which keeps its dip where hearing is keenest.
const SHAPE: [i32; SHAPE_TAPS] = [8327, -8868, 8024, -6513, 2519];

/// The most an error may be remembered as (noise-shape-1), in 24-bit
/// units: two 16-bit steps. A sample clipped at full volume has an
/// error of anything up to the whole range; fed back through weights
/// summing past 8, that would ring and could clip the next samples in
/// turn - so a larger error is remembered as this, which keeps the loop
/// bounded whatever comes (a rounding's own error, with the dither, is
/// under one and a half steps and never touched).
const ERROR_MAX: i32 = 2 * 256;

impl Dither {
    pub const fn new() -> Dither {
        Dither { noise: 0x9E37_79B9, errors: [[0; SHAPE_TAPS]; 2] }
    }

    /// The shaper's memory forgotten (noise-shape-1): when a new sound
    /// starts after silence, the errors of the last one mean nothing.
    pub fn reset(&mut self) {
        self.errors = [[0; SHAPE_TAPS]; 2];
    }

    /// Triangular noise of one 16-bit step each way, in 24-bit units
    /// (-255 to 255): the difference of two even numbers 0 to 255 -
    /// TPDF, the dither that leaves no trace of the signal in the
    /// error's level.
    fn tpdf(&mut self) -> i32 {
        let mut x = self.noise;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.noise = x;
        (x & 0xFF) as i32 - ((x >> 8) & 0xFF) as i32
    }

    /// A 24-bit sample made 16 bits. Rounding alone turns the cut bits
    /// into an error that follows the signal: a fade's last bits become
    /// a buzz, and a sound under half a 16-bit step is gone. TPDF
    /// dither added before the rounding makes that error a steady hiss
    /// and keeps the quiet sound in it, on average (the test hears a
    /// 0.4-step sine). Only a sample with bits to cut is dithered: one
    /// that is 16 bits already (every 16-bit file at its own volume)
    /// passes exactly, and digital silence stays silent.
    pub fn narrow(&mut self, x: i32) -> i16 {
        if x & 0xFF == 0 {
            return (x >> 8) as i16;
        }
        ((x + 128 + self.tpdf()) >> 8).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
    }

    /// A 24-bit sample of `channel` (0 left, 1 right; more is right)
    /// made 16 bits as `narrow` does, but with its noise shaped
    /// (noise-shape-1, `SHAPE`): the hiss moved from where hearing is
    /// keen to where it is dull. As in `narrow`, a sample with no bits
    /// to cut passes exactly - and the channel's memory is then
    /// forgotten, so digital silence after a sound is silent at once,
    /// not a shaped hiss dying away, and a 16-bit file at its own
    /// volume reaches the card bit for bit.
    pub fn narrow_shaped(&mut self, channel: usize, x: i32) -> i16 {
        let channel = channel.min(1);
        if x & 0xFF == 0 {
            self.errors[channel] = [0; SHAPE_TAPS];
            return (x >> 8) as i16;
        }
        // The weighted past errors, in 1/4096ths, rounded: at most
        // ERROR_MAX times the weights' sum of magnitudes (about 8.4) -
        // 4300 units, 17 steps - so no overflow in i32 from any sample.
        let fed: i32 = self.errors[channel].iter().zip(SHAPE).map(|(&e, h)| e * h).sum();
        let wanted = x - ((fed + 2048) >> 12);
        let noise = self.tpdf();
        let out = ((wanted + 128 + noise) >> 8).clamp(i32::from(i16::MIN), i32::from(i16::MAX));
        // What the speaker gets less what was wanted, dither included:
        // shaped too, as it should be (it is noise like the rounding's).
        let error = ((out << 8) - wanted).clamp(-ERROR_MAX, ERROR_MAX);
        let errors = &mut self.errors[channel];
        errors.copy_within(0..SHAPE_TAPS - 1, 1);
        errors[0] = error;
        out as i16
    }
}

impl Default for Dither {
    fn default() -> Dither {
        Dither::new()
    }
}

/// A sum of frames as the card's bytes, clipped to full volume: 16-bit
/// (the top 16 of the 24, dithered and its noise shaped:
/// `Dither::narrow_shaped`) or 32-bit (the 24
/// at its top), little-endian, left then right. Returns the bytes
/// written.
pub fn clip(sum: Sum, bits: u8, dither: &mut Dither, out: &mut [u8]) -> usize {
    let one = |x: i64| x.clamp(-i64::from(FULL), i64::from(FULL) - 1) as i32;
    let (l, r) = (one(sum.0), one(sum.1));
    if bits > 16 {
        out[..4].copy_from_slice(&(l << 8).to_le_bytes());
        out[4..8].copy_from_slice(&(r << 8).to_le_bytes());
        8
    } else {
        out[..2].copy_from_slice(&dither.narrow_shaped(0, l).to_le_bytes());
        out[2..4].copy_from_slice(&dither.narrow_shaped(1, r).to_le_bytes());
        4
    }
}

/// `frames` frames of several streams, each at its gain, added, made
/// `master`'s volume and clipped into `out` in the card format `bits`
/// (`card_frame_bytes` a frame): each stream's next frame, or silence
/// where one has run dry. Takes them off the streams - a muted
/// stream's too, so that it keeps its time. `dither` is the mixer's
/// one noise source, kept from block to block.
pub fn mix<'a>(streams: impl Iterator<Item = (&'a mut VecDeque<Frame>, u32)>, frames: usize, master: u32, bits: u8, dither: &mut Dither, out: &mut [u8]) {
    let size = card_frame_bytes(bits);
    assert!(out.len() >= size * frames);
    let mut sums = alloc::vec![(0i64, 0i64); frames];
    for (stream, gain) in streams {
        for (sum, frame) in sums.iter_mut().zip(stream.drain(..frames.min(stream.len()))) {
            add(sum, frame, gain);
        }
    }
    for (n, sum) in sums.into_iter().enumerate() {
        clip((scaled(sum.0, master), scaled(sum.1, master)), bits, dither, &mut out[size * n..size * (n + 1)]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    fn bytes(samples: &[i16]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    fn all(r: &mut Resampler, input: &[u8], piece: usize) -> Vec<Frame> {
        let mut out = VecDeque::new();
        for chunk in input.chunks(piece) {
            r.push(chunk, &mut out);
        }
        r.finish(&mut out);
        out.into_iter().collect()
    }

    /// A 16-bit sample as the mixer's 24.
    fn w(x: i32) -> i32 {
        x << 8
    }

    #[test]
    fn the_mixers_own_rate_passes_unchanged_however_it_is_split() {
        let samples: Vec<i16> = (0..2000).map(|n| (n * 37 % 30000 - 15000) as i16).collect();
        for piece in [1, 3, 4, 1000, 4000] {
            let mut r = Resampler::new(RATE, 2).unwrap();
            let out = all(&mut r, &bytes(&samples), piece);
            let flat: Vec<i32> = out.iter().flat_map(|&(l, r)| [l, r]).collect();
            let want: Vec<i32> = samples.iter().map(|&s| w(i32::from(s))).collect();
            assert_eq!(flat, want, "split every {piece} bytes");
        }
    }

    #[test]
    fn one_channel_goes_to_both() {
        let mut r = Resampler::new(RATE, 1).unwrap();
        assert_eq!(all(&mut r, &bytes(&[5, -7, 9]), 5), [(w(5), w(5)), (w(-7), w(-7)), (w(9), w(9))]);
    }

    #[test]
    fn samples_of_every_size_are_read_to_24_bits() {
        assert_eq!(read_sample(&0x1234i16.to_le_bytes()), 0x12_3400);
        assert_eq!(read_sample(&(-2i16).to_le_bytes()), -0x200);
        assert_eq!(read_sample(&[0x56, 0x34, 0x12]), 0x12_3456);
        assert_eq!(read_sample(&[0xFF, 0xFF, 0xFF]), -1);
        assert_eq!(read_sample(&[0x00, 0x00, 0x80]), -FULL);
        assert_eq!(read_sample(&0x1234_5678i32.to_le_bytes()), 0x12_3456);
        assert_eq!(read_sample(&i32::MIN.to_le_bytes()), -FULL);
        // 24 and 32 bits through a resampler at the mixer's rate: kept.
        let mut r = Resampler::of(Format::new(RATE, 2, 24).unwrap(), RATE).unwrap();
        assert_eq!(all(&mut r, &[1, 2, 3, 4, 5, 0x86], 2), [(0x03_0201, -0x79_FAFC)]);
        let mut r = Resampler::of(Format::new(RATE, 1, 32).unwrap(), RATE).unwrap();
        assert_eq!(all(&mut r, &0x7FFF_FFFFi32.to_le_bytes(), 3), [(FULL - 1, FULL - 1)]);
    }

    #[test]
    fn start_says_its_format() {
        assert_eq!(Format::from_start(&[0x80, 0xBB, 0, 0, 2]), Format::new(48_000, 2, 16));
        assert_eq!(Format::from_start(&[0x80, 0xBB, 0, 0, 6, 24]), Format::new(48_000, 6, 24));
        assert_eq!(Format::from_start(&[0x80, 0xBB, 0, 0, 2, 20]), None, "20 bits: not a size samples come in here");
        assert_eq!(Format::from_start(&[0x80, 0xBB, 0, 0, 9]), None);
        assert_eq!(Format::from_start(&[0, 0, 0, 0, 2]), None);
        assert_eq!(Format::from_start(&[0x80, 0xBB, 0]), None);
        assert_eq!(Format::new(44_100, 8, 32).unwrap().frame_bytes(), 32);
    }

    #[test]
    fn surround_is_folded_into_two_channels() {
        let full = FULL - 1;
        // 5.1: FL FR FC LFE BL BR. The left alone is in the left only,
        // quieter by the fold's scale (1 + 2 x 0.707).
        let left = down_mix(&[full, 0, 0, 0, 0, 0]);
        assert_eq!(left.1, 0);
        assert!((left.0 - (f64::from(full) / 2.414) as i32).abs() < 300, "{left:?}");
        // The centre is in both, equally; the LFE in neither.
        let centre = down_mix(&[0, 0, full, 0, 0, 0]);
        assert_eq!(centre.0, centre.1);
        assert!(centre.0 > 0);
        assert_eq!(down_mix(&[0, 0, 0, full, 0, 0]), (0, 0));
        // Every channel at full volume: full volume, not more.
        for channels in 3..=8 {
            let (l, r) = down_mix(&std::vec![full; channels]);
            assert!(l <= full && r <= full && l > full - full / 50 && r > full - full / 50, "{channels}: {l} {r}");
        }
        // 7.1's side surrounds: each into its own side only.
        let side = down_mix(&[0, 0, 0, 0, 0, 0, 0, full]);
        assert_eq!(side.0, 0);
        assert!(side.1 > 0);
        // Through a resampler: 6 channels of 16 bits a frame.
        let mut r = Resampler::new(RATE, 6).unwrap();
        let out = all(&mut r, &bytes(&[1000, 1000, 1000, 1000, 1000, 1000]), 5);
        assert_eq!(out.len(), 1);
        assert!(out[0].0.abs_diff(w(1000)) < 8 && out[0].0 == out[0].1, "{:?}", out[0]);
    }

    /// A sine of `hz` at `rate`, 24-bit stereo bytes.
    fn tone(rate: u32, hz: f64, frames: usize, amplitude: f64) -> Vec<u8> {
        (0..frames)
            .flat_map(|n| {
                let v = (amplitude * sin(2.0 * PI * hz * n as f64 / f64::from(rate))) as i32;
                let b = v.to_le_bytes();
                [b[0], b[1], b[2], b[0], b[1], b[2]]
            })
            .collect()
    }

    /// The amplitude of `hz` in the left channel (a one-bin DFT), the
    /// filter's start and end left out.
    fn amplitude(frames: &[Frame], rate: u32, hz: f64) -> f64 {
        let frames = &frames[2000..frames.len() - 2000];
        let (mut re, mut im) = (0.0, 0.0);
        for (n, f) in frames.iter().enumerate() {
            let a = 2.0 * PI * hz * n as f64 / f64::from(rate);
            re += f64::from(f.0) * sin(a + PI / 2.0);
            im += f64::from(f.0) * sin(a);
        }
        2.0 * sqrt(re * re + im * im) / frames.len() as f64
    }

    fn db(x: f64) -> f64 {
        20.0 * x.max(1e-12).log10()
    }

    fn through(from: u32, to: u32, input: &[u8]) -> Vec<Frame> {
        let mut r = Resampler::of(Format::new(from, 2, 24).unwrap(), to).unwrap();
        all(&mut r, input, 6 * 441 + 5)
    }

    /// K242: the frequency response. Tones from 100 Hz to 20 kHz (or
    /// 0.45 of the lower rate) through the conversions the mixer and a
    /// USB speaker make: within 0.05 dB; and what would fold back - a
    /// tone above the output's band, an image above the input's - at
    /// least 70 dB down.
    #[test]
    fn the_frequency_response_is_flat_and_what_folds_back_is_gone() {
        let amp = f64::from(FULL) * 0.9;
        for (from, to) in [(44_100u32, 48_000u32), (48_000, 44_100), (22_050, 48_000), (96_000, 48_000), (8_000, 48_000), (48_000, 16_000)] {
            for hz in [100.0, 1000.0, 5000.0, 10_000.0, 15_000.0, 18_000.0, 20_000.0] {
                if hz > 0.45 * f64::from(from.min(to)) {
                    continue;
                }
                let out = through(from, to, &tone(from, hz, from as usize, amp));
                let gain = db(amplitude(&out, to, hz) / amp);
                assert!(gain.abs() < 0.05, "{from} -> {to}: {hz} Hz at {gain:.3} dB");
            }
        }
        // 48 kHz to 44.1: 25 kHz would fold to 19.1 kHz.
        let out = through(48_000, 44_100, &tone(48_000, 25_000.0, 48_000, amp));
        let alias = db(amplitude(&out, 44_100, 19_100.0) / amp);
        assert!(alias < -70.0, "the alias at {alias:.1} dB");
        // 44.1 kHz to 48: 20 kHz's image at 24.1 kHz.
        let out = through(44_100, 48_000, &tone(44_100, 20_000.0, 44_100, amp));
        let image = db(amplitude(&out, 48_000, 24_100.0) / amp);
        assert!(image < -70.0, "the image at {image:.1} dB");
        // 8 kHz to 48: 3 kHz's image at 5 kHz.
        let out = through(8_000, 48_000, &tone(8_000, 3_000.0, 8_000, amp));
        let image = db(amplitude(&out, 48_000, 5_000.0) / amp);
        assert!(image < -70.0, "the 8 kHz image at {image:.1} dB");
    }

    #[test]
    fn every_rate_keeps_its_length_to_the_frame() {
        // N frames at `rate` are exactly ceil(N x 48000 / rate) here,
        // however they are split.
        for rate in [8_000u32, 11_025, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 88_200, 96_000, 192_000] {
            for frames in [1usize, 2, 100, 5512, rate as usize] {
                let mut r = Resampler::new(rate, 2).unwrap();
                let out = all(&mut r, &std::vec![0u8; 4 * frames], 4096 + 2);
                let want = (frames as u64 * u64::from(RATE)).div_ceil(u64::from(rate));
                assert_eq!(out.len() as u64, want, "{frames} frames at {rate} Hz");
            }
        }
        // 22050 Hz for 250 ms (5512 frames) is 11999 frames here.
        let mut r = Resampler::new(22_050, 1).unwrap();
        assert_eq!(all(&mut r, &std::vec![0u8; 2 * 5512], 1000).len(), 11_999);
        assert!(Resampler::new(0, 1).is_none() && Resampler::new(48_000, 9).is_none());
        assert!(Resampler::between(RATE, 2, 0).is_none() && Resampler::between(RATE, 2, 200_000).is_none());
    }

    #[test]
    fn a_tone_keeps_its_pitch() {
        // 1 kHz, square, at 44.1 kHz made 48: its sign changes 2000 times
        // a second still.
        let samples: Vec<i16> = (0..44_100).map(|n| if (n * 2000 / 44_100) % 2 == 0 { 8000 } else { -8000 }).collect();
        let mut r = Resampler::new(44_100, 1).unwrap();
        let out = all(&mut r, &bytes(&samples), 3000);
        let changes = out.windows(2).filter(|w| (w[0].0 < 0) != (w[1].0 < 0)).count();
        assert!((1995..=2001).contains(&changes), "{changes} changes");
    }

    #[test]
    fn sin_and_sqrt_are_right() {
        for i in -2000..2000 {
            let x = f64::from(i) * 0.0137;
            assert!((sin(x) - x.sin()).abs() < 1e-12, "{x}");
        }
        assert!((sqrt(2.0) - 2f64.sqrt()).abs() < 1e-15);
    }

    fn samples_of(out: &[u8]) -> Vec<i16> {
        out.chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect()
    }

    #[test]
    fn streams_are_added_clipped_and_padded_with_silence() {
        let mut a: VecDeque<Frame> = [(w(1000), w(-1000)), (w(30000), w(-30000)), (w(5), w(5))].into_iter().collect();
        let mut b: VecDeque<Frame> = [(w(1), w(2)), (w(10000), w(-10000))].into_iter().collect();
        let mut out = [0u8; 16];
        mix([(&mut a, UNITY), (&mut b, UNITY)].into_iter(), 4, UNITY, 16, &mut Dither::new(), &mut out);
        assert_eq!(samples_of(&out), [1001, -998, 32767, -32768, 5, 5, 0, 0]);
        assert!(a.is_empty() && b.is_empty(), "taken off the streams");
    }

    #[test]
    fn the_card_is_given_24_bits_in_32() {
        let mut a: VecDeque<Frame> = [(0x12_3456, -0x12_3456), (FULL, -FULL - 5)].into_iter().collect();
        let mut out = [0u8; 16];
        mix([(&mut a, UNITY)].into_iter(), 2, UNITY, 32, &mut Dither::new(), &mut out);
        let got: Vec<i32> = out.chunks(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        assert_eq!(got, [0x1234_5600, -0x1234_5600, i32::MAX - 0xFF, i32::MIN]);
        assert_eq!((card_frame_bytes(32), card_frame_bytes(16)), (8, 4));
        // 16 bits: dithered, then rounded - 0x12_3480 (0x1234.5) is
        // 0x1234 or 0x1235, half and half on average; 0x12_3400 is
        // 0x1234 exactly, every time.
        let mut a: VecDeque<Frame> = (0..4000).map(|_| (0x12_3480, 0x12_3400)).collect();
        let mut out = std::vec![0u8; 4 * 4000];
        mix([(&mut a, UNITY)].into_iter(), 4000, UNITY, 16, &mut Dither::new(), &mut out);
        let got = samples_of(&out);
        // Shaped (noise-shape-1), the hiss spreads a few steps either
        // way - but its average is the sample's, 0x1234.5, closer than
        // plain dither's (the shaper takes most out near 0 Hz).
        assert!(got.iter().step_by(2).all(|&x| (0x1234 - 16..=0x1235 + 16).contains(&x)));
        let mean = got.iter().step_by(2).map(|&x| f64::from(x)).sum::<f64>() / 4000.0;
        assert!((mean - 4660.5).abs() < 0.05, "an average of {mean}, not 0x1234.5");
        assert!(got.iter().skip(1).step_by(2).all(|&x| x == 0x1234));
    }

    #[test]
    fn dither_keeps_a_sound_under_one_step_and_adds_no_tone() {
        // A 1 kHz sine at 0.4 of a 16-bit step (102 in 24-bit units):
        // rounding alone makes it silence; dithered, it is still there,
        // at its own level, in a hiss of about half a step.
        let (frames, rate) = (48_000usize, 48_000.0);
        let sine: Vec<f64> = (0..frames).map(|n| 0.4 * 256.0 * (2.0 * core::f64::consts::PI * 1000.0 * n as f64 / rate).sin()).collect();
        let mut dither = Dither::new();
        let mut got = Vec::new();
        let mut plain = Vec::new();
        for &x in &sine {
            let x = x.round() as i32;
            got.push(f64::from(dither.narrow(x)));
            plain.push(((x + 128) >> 8) as f64);
        }
        assert!(plain.iter().all(|&x| x == 0.0), "rounded alone, the sound is gone");
        let level = |v: &[f64]| {
            let (mut s, mut c) = (0.0, 0.0);
            for (n, x) in v.iter().enumerate() {
                let t = 2.0 * core::f64::consts::PI * 1000.0 * n as f64 / rate;
                s += x * t.sin();
                c += x * t.cos();
            }
            2.0 * (s * s + c * c).sqrt() / v.len() as f64
        };
        let heard = level(&got);
        assert!((0.36..=0.44).contains(&heard), "the sine heard at {heard} steps, not 0.4");
        // The error: no DC, about half a step RMS (rounding's 1/12 plus
        // TPDF's 1/6 of a step squared: 1/4), and no tone at 3 kHz (a
        // harmonic of the signal, where rounding's error would be).
        let error: Vec<f64> = got.iter().zip(&sine).map(|(g, x)| g - x / 256.0).collect();
        let mean = error.iter().sum::<f64>() / frames as f64;
        let rms = (error.iter().map(|e| e * e).sum::<f64>() / frames as f64).sqrt();
        assert!(mean.abs() < 0.02, "a DC of {mean}");
        assert!((0.45..=0.55).contains(&rms), "an error of {rms} steps RMS");
        let at = |v: &[f64], hz: f64| {
            let (mut s, mut c) = (0.0, 0.0);
            for (n, x) in v.iter().enumerate() {
                let t = 2.0 * core::f64::consts::PI * hz * n as f64 / rate;
                s += x * t.sin();
                c += x * t.cos();
            }
            2.0 * (s * s + c * c).sqrt() / v.len() as f64
        };
        assert!(at(&error, 3000.0) < 0.02, "a harmonic in the error: {}", at(&error, 3000.0));
        // Digital silence stays silent, and the ends are clipped, not
        // wrapped.
        assert_eq!((0..1000).map(|_| dither.narrow(0)).filter(|&x| x != 0).count(), 0);
        assert!((0..1000).all(|_| dither.narrow(-FULL + 1) >= i16::MIN && dither.narrow(FULL - 1) == i16::MAX));
    }

    /// `v`'s level at `hz` (a sine of amplitude A reads A), at `rate`.
    fn level_at(v: &[f64], hz: f64, rate: f64) -> f64 {
        let (mut s, mut c) = (0.0, 0.0);
        for (n, x) in v.iter().enumerate() {
            let t = 2.0 * core::f64::consts::PI * hz * n as f64 / rate;
            s += x * t.sin();
            c += x * t.cos();
        }
        2.0 * (s * s + c * c).sqrt() / v.len() as f64
    }

    /// The noise's power summed over 50 Hz steps from `low` to `high`
    /// (the signal's own 1 kHz and its 3 kHz left out).
    fn band(error: &[f64], low: u32, high: u32, rate: f64) -> f64 {
        (low..=high).step_by(50).filter(|&hz| hz != 1000 && hz != 3000).map(|hz| level_at(error, f64::from(hz), rate).powi(2)).sum()
    }

    #[test]
    fn shaped_noise_is_less_where_hearing_is_keen_and_more_where_it_is_dull() {
        // A 1 kHz sine at 0.4 of a 16-bit step, as dither's test: made
        // 16 bits plainly and shaped, each from the same noise.
        let (frames, rate) = (48_000usize, 48_000.0);
        let sine: Vec<i32> = (0..frames).map(|n| (0.4 * 256.0 * (2.0 * core::f64::consts::PI * 1000.0 * n as f64 / rate).sin()).round() as i32).collect();
        let (mut plain, mut shaped) = (Dither::new(), Dither::new());
        let plain_error: Vec<f64> = sine.iter().map(|&x| f64::from(plain.narrow(x)) - f64::from(x) / 256.0).collect();
        let shaped_error: Vec<f64> = sine.iter().map(|&x| f64::from(shaped.narrow_shaped(0, x)) - f64::from(x) / 256.0).collect();
        // Below 4 kHz: at least 6 dB less noise shaped (measured: 7.1).
        // Above 12 kHz: at least 3 dB more (measured: 10.6) - where it
        // went. The noise is the same xorshift from the same seed every
        // run, so these are the same numbers each time, not a chance.
        let (low_plain, low_shaped) = (band(&plain_error, 50, 4000, rate), band(&shaped_error, 50, 4000, rate));
        assert!(low_shaped < low_plain / 4.0, "below 4 kHz: {low_shaped} shaped, {low_plain} plain");
        let (high_plain, high_shaped) = (band(&plain_error, 12_000, 20_000, rate), band(&shaped_error, 12_000, 20_000, rate));
        assert!(high_shaped > high_plain * 2.0, "above 12 kHz: {high_shaped} shaped, {high_plain} plain");
        // The quiet sine is still there at its level, with no tone
        // made at its harmonic, and no DC.
        let heard: Vec<f64> = shaped_error.iter().zip(&sine).map(|(e, &x)| e + f64::from(x) / 256.0).collect();
        let level = level_at(&heard, 1000.0, rate);
        assert!((0.36..=0.44).contains(&level), "the sine heard at {level} steps, not 0.4");
        assert!(level_at(&shaped_error, 3000.0, rate) < 0.02);
        let mean = shaped_error.iter().sum::<f64>() / frames as f64;
        assert!(mean.abs() < 0.01, "a DC of {mean}");
    }

    #[test]
    fn shaping_stays_small_on_near_silence_and_bounded_at_full_volume() {
        // Near silence (one 24-bit unit: bits to cut): the shaped hiss
        // stays within its bound, every sample - each remembered error
        // is under 1.5 steps (rounding's half and the dither's one), the
        // weights' magnitudes sum to 8.36, so 12.5 steps fed back and
        // one more of its own: 14 at the very most. Its RMS: plain
        // dither's half a step times the shaper's gain (its weights' squares
        // and one summed, 16.6: 12 dB), about 2.
        let mut d = Dither::new();
        let quiet: Vec<i16> = (0..48_000).map(|_| d.narrow_shaped(0, 1)).collect();
        assert!(quiet.iter().all(|&x| (-14..=14).contains(&x)), "a sample of {:?}", quiet.iter().max_by_key(|x| x.abs()));
        let rms = (quiet.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / 48_000.0).sqrt();
        assert!((1.5..=2.5).contains(&rms), "a hiss of {rms} steps RMS");
        // Digital silence is silent at once, and forgets the hiss.
        assert!((0..100).all(|_| d.narrow_shaped(0, 0) == 0));
        assert_eq!(d.errors[0], [0; SHAPE_TAPS]);
        // A full-volume 1 kHz sine, clipped on every peak: no sample
        // wraps to the other side, each stays within a few steps of
        // what was asked (the remembered error is bounded, so the loop
        // cannot ring), and the two channels keep their own memory.
        let mut d = Dither::new();
        for n in 0..48_000 {
            let x = (1.2 * f64::from(FULL) * (2.0 * core::f64::consts::PI * 1000.0 * f64::from(n) / 48_000.0).sin()) as i32;
            let x = x.clamp(-FULL, FULL - 1) | 1;
            let want = f64::from(x) / 256.0;
            let got = f64::from(d.narrow_shaped(1, x));
            assert!((got - want).abs() <= 20.0, "sample {n}: {got} for {want}");
            // A wrap shows as the wrong sign far from zero (near a zero
            // crossing the hiss rightly makes either).
            assert!(want.abs() < 100.0 || got.signum() == want.signum(), "sample {n} wrapped: {got} for {want}");
        }
        assert_eq!(d.errors[0], [0; SHAPE_TAPS], "the left channel's memory untouched by the right's");
        // reset forgets.
        d.reset();
        assert_eq!(d.errors, [[0; SHAPE_TAPS]; 2]);
    }

    #[test]
    fn a_level_is_a_gain_by_its_square() {
        assert_eq!(gain(100, false), UNITY);
        assert_eq!(gain(50, false), UNITY / 4);
        assert_eq!(gain(10, false), UNITY / 100);
        assert_eq!(gain(0, false), 0);
        assert_eq!(gain(100, true), 0, "muted");
        assert_eq!(gain(250, false), UNITY, "past the top is the top");
        // Every step up is louder, or as loud: never quieter.
        assert!((0..100u8).all(|l| gain(l, false) <= gain(l + 1, false)));
    }

    #[test]
    fn each_stream_has_its_own_volume_and_the_sum_one_more() {
        let mut a: VecDeque<Frame> = [(w(8000), w(-8000)), (w(8000), w(8000))].into_iter().collect();
        let mut b: VecDeque<Frame> = [(w(1000), w(1000)), (w(1000), w(1000))].into_iter().collect();
        let mut out = [0u8; 8];
        // a at half (a quarter of its power), b muted, the sum whole.
        mix([(&mut a, gain(50, false)), (&mut b, gain(50, true))].into_iter(), 2, UNITY, 16, &mut Dither::new(), &mut out);
        assert_eq!(samples_of(&out), [2000, -2000, 2000, 2000]);
        assert!(b.is_empty(), "a muted stream's frames are taken too: it keeps its place in time");
        // The overall volume, after the streams are added.
        let mut a: VecDeque<Frame> = [(w(8000), w(-8000))].into_iter().collect();
        let mut b: VecDeque<Frame> = [(w(8000), w(-8000))].into_iter().collect();
        let mut out = [0u8; 4];
        mix([(&mut a, UNITY), (&mut b, UNITY)].into_iter(), 1, gain(50, false), 16, &mut Dither::new(), &mut out);
        assert_eq!(samples_of(&out), [4000, -4000]);
        let mut a: VecDeque<Frame> = [(w(8000), w(-8000))].into_iter().collect();
        mix([(&mut a, UNITY)].into_iter(), 1, gain(70, true), 16, &mut Dither::new(), &mut out);
        assert_eq!(samples_of(&out), [0, 0], "all muted");
    }

    #[test]
    fn the_overall_volume_is_applied_before_clipping() {
        // Sixteen full streams add up to 16 times full volume; at a
        // sixteenth of the gain they are full volume once - not clipped
        // first and then made quiet, which would be a sixteenth.
        let top = (FULL - 1, -FULL);
        let mut streams: Vec<VecDeque<Frame>> = (0..16).map(|_| [top].into_iter().collect()).collect();
        let mut out = [0u8; 4];
        mix(streams.iter_mut().map(|s| (s, UNITY)), 1, gain(25, false), 16, &mut Dither::new(), &mut out);
        assert_eq!(samples_of(&out), [i16::MAX, i16::MIN]);
        // And at full volume, clipped, without overflowing on the way.
        let mut streams: Vec<VecDeque<Frame>> = (0..16).map(|_| [top].into_iter().collect()).collect();
        mix(streams.iter_mut().map(|s| (s, UNITY)), 1, UNITY, 16, &mut Dither::new(), &mut out);
        assert_eq!(samples_of(&out), [i16::MAX, i16::MIN]);
    }
}
