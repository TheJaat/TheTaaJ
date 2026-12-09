//! Mixing (K47's audio service): several programs' sound made one
//! stream for the card - what `user/src/bin/mixer.rs` does with it.
//!
//! The mixer's stream is always `RATE` Hz, stereo, 16 bits. Each
//! program's sound comes at its own rate and channels, and is made that
//! here, as it arrives (`Resampler`): one channel is copied to both;
//! another rate is resampled by straight lines between neighbouring
//! frames (linear interpolation) - not a studio's resampler, but no
//! aliasing to speak of on the rates `hda::format` takes, and cheap.
//! The streams are then added sample by sample, and what passes full
//! volume is clipped (`mix`).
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

/// The mixer's rate: 44.1 kHz, which every rate `hda::format` takes
/// divides or nearly does, and the card's own (QEMU's default).
pub const RATE: u32 = 44_100;
/// A tick's frames at `RATE`.
pub const TICK_FRAMES: usize = (RATE / 100) as usize;
/// A frame of the mixer's stream: left, right.
pub type Frame = (i16, i16);

/// One program's sound, made the mixer's rate and stereo as it comes.
#[derive(Debug, Clone)]
pub struct Resampler {
    channels: u8,
    /// Input frames per output frame, 32.32 fixed point.
    step: u64,
    /// Where the next output frame falls after `previous`, 32.32: 0 is
    /// on it, 1 << 32 is on the frame after it.
    at: u64,
    previous: Option<Frame>,
    /// A frame's bytes split between two pushes.
    partial: [u8; 4],
    partial_length: usize,
}

const ONE: u64 = 1 << 32;

impl Resampler {
    /// None for no channels, more than two, or a rate outside 1 Hz to
    /// 192 kHz.
    pub fn new(rate: u32, channels: u8) -> Option<Resampler> {
        Resampler::between(rate, channels, RATE)
    }

    /// As `new`, but to the rate `to` (1 Hz to 192 kHz) instead of the
    /// mixer's: a USB speaker's driver makes the mixer's 44.1 kHz its
    /// speaker's 48 kHz with it (K240; K242's better resampler and the
    /// mixer at the device's own rate replace this).
    pub fn between(rate: u32, channels: u8, to: u32) -> Option<Resampler> {
        if !(1..=2).contains(&channels) || !(1..=192_000).contains(&rate) || !(1..=192_000).contains(&to) {
            return None;
        }
        Some(Resampler {
            channels,
            step: (u64::from(rate) << 32) / u64::from(to),
            at: 0,
            previous: None,
            partial: [0; 4],
            partial_length: 0,
        })
    }

    fn frame_bytes(&self) -> usize {
        2 * usize::from(self.channels)
    }

    /// `bytes` (16-bit little-endian, interleaved; split anywhere,
    /// even inside a frame) made frames of the mixer's, into `out`.
    pub fn push(&mut self, mut bytes: &[u8], out: &mut VecDeque<Frame>) {
        let size = self.frame_bytes();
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
        let left = i16::from_le_bytes([bytes[0], bytes[1]]);
        let right = if self.channels == 2 { i16::from_le_bytes([bytes[2], bytes[3]]) } else { left };
        let next = (left, right);
        let Some(previous) = self.previous else {
            self.previous = Some(next);
            return;
        };
        // Every output frame between `previous` and `next`.
        while self.at < ONE {
            out.push_back(between(previous, next, self.at));
            self.at += self.step;
        }
        self.at -= ONE;
        self.previous = Some(next);
    }

    /// No more is coming: the output frames that fall on or after the
    /// last frame, it held (so that a sound's length is kept: N frames
    /// at half the rate are 2N, not 2N - 2).
    pub fn finish(&mut self, out: &mut VecDeque<Frame>) {
        if let Some(last) = self.previous.take() {
            while self.at < ONE {
                out.push_back(last);
                self.at += self.step;
            }
        }
        self.at = 0;
        self.partial_length = 0;
    }
}

/// The frame `at` (32.32, 0 to 1) of the way from `a` to `b`.
fn between(a: Frame, b: Frame, at: u64) -> Frame {
    let line = |x: i16, y: i16| -> i16 {
        let (x, y) = (i64::from(x), i64::from(y));
        (x + (((y - x) * at as i64) >> 32)) as i16
    };
    (line(a.0, b.0), line(a.1, b.1))
}

/// Full volume as a gain: a sample is multiplied by the gain and
/// divided by this.
pub const UNITY: u32 = 1 << 16;
/// The highest volume level.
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

/// `value` times `gain` (UNITY is unchanged). In 64 bits: a sum of
/// sixteen full streams times UNITY passes 32.
fn scaled(value: i32, gain: u32) -> i32 {
    if gain == UNITY {
        return value;
    }
    ((i64::from(value) * i64::from(gain)) >> 16) as i32
}

/// Adds `frame` into `sum`, at `gain`.
pub fn add(sum: &mut (i32, i32), frame: Frame, gain: u32) {
    sum.0 += scaled(i32::from(frame.0), gain);
    sum.1 += scaled(i32::from(frame.1), gain);
}

/// A sum of frames as the card's bytes: clipped to full volume, little
/// endian, left then right.
pub fn clip(sum: (i32, i32)) -> [u8; 4] {
    let one = |x: i32| (x.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16).to_le_bytes();
    let (l, r) = (one(sum.0), one(sum.1));
    [l[0], l[1], r[0], r[1]]
}

/// `frames` frames of several streams, each at its gain, added, made
/// `master`'s volume and clipped into `out` (4 bytes a frame): each
/// stream's next frame, or silence where one has run dry. Takes them
/// off the streams - a muted stream's too, so that it keeps its time.
pub fn mix<'a>(streams: impl Iterator<Item = (&'a mut VecDeque<Frame>, u32)>, frames: usize, master: u32, out: &mut [u8]) {
    assert!(out.len() >= 4 * frames);
    let mut sums = alloc::vec![(0i32, 0i32); frames];
    for (stream, gain) in streams {
        for (sum, frame) in sums.iter_mut().zip(stream.drain(..frames.min(stream.len()))) {
            add(sum, frame, gain);
        }
    }
    for (n, sum) in sums.into_iter().enumerate() {
        out[4 * n..4 * n + 4].copy_from_slice(&clip((scaled(sum.0, master), scaled(sum.1, master))));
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

    #[test]
    fn the_mixer_s_own_rate_passes_unchanged_however_it_is_split() {
        let samples: Vec<i16> = (0..2000).map(|n| (n * 37 % 30000 - 15000) as i16).collect();
        for piece in [1, 3, 4, 1000, 4000] {
            let mut r = Resampler::new(RATE, 2).unwrap();
            let out = all(&mut r, &bytes(&samples), piece);
            let flat: Vec<i16> = out.iter().flat_map(|&(l, r)| [l, r]).collect();
            assert_eq!(flat, samples, "split every {piece} bytes");
        }
    }

    #[test]
    fn the_mixers_rate_made_a_speakers_48_khz() {
        // A second of the mixer's 44.1 kHz is a second at 48 kHz: 48000
        // frames, give or take the one held at the end (K240).
        let samples: Vec<i16> = (0..2 * RATE as usize).map(|n| (n % 200) as i16).collect();
        let mut r = Resampler::between(RATE, 2, 48_000).unwrap();
        let out = all(&mut r, &bytes(&samples), 880);
        assert!((47_999..=48_001).contains(&out.len()), "{} frames", out.len());
        assert!(Resampler::between(RATE, 2, 0).is_none());
        assert!(Resampler::between(RATE, 2, 200_000).is_none());
    }

    #[test]
    fn one_channel_goes_to_both() {
        let mut r = Resampler::new(RATE, 1).unwrap();
        assert_eq!(all(&mut r, &bytes(&[5, -7, 9]), 5), [(5, 5), (-7, -7), (9, 9)]);
    }

    #[test]
    fn half_the_rate_is_twice_the_frames_on_straight_lines() {
        let mut r = Resampler::new(RATE / 2, 1).unwrap();
        let out = all(&mut r, &bytes(&[0, 100, 300]), 2);
        assert_eq!(out, [(0, 0), (50, 50), (100, 100), (200, 200), (300, 300), (300, 300)]);
        // 22050 Hz for 250 ms (5512 frames) is 11024 frames here: its
        // length kept.
        let mut r = Resampler::new(22_050, 1).unwrap();
        assert_eq!(all(&mut r, &vec![0u8; 2 * 5512], 1000).len(), 11024);
    }

    #[test]
    fn other_rates_keep_their_length() {
        // A second at each rate hda::format takes is a second here, to
        // a frame.
        for rate in [8_000, 16_000, 22_050, 24_000, 44_100, 48_000, 96_000] {
            let mut r = Resampler::new(rate, 2).unwrap();
            let out = all(&mut r, &vec![0u8; 4 * rate as usize], 4096);
            assert!(out.len().abs_diff(RATE as usize) <= 1, "{rate} Hz: {} frames", out.len());
        }
        assert!(Resampler::new(0, 1).is_none() && Resampler::new(48_000, 3).is_none());
    }

    #[test]
    fn a_tone_keeps_its_pitch() {
        // 1 kHz, square, at 48 kHz: 24 samples a half period. Here,
        // sign changes per second should still be 2000.
        let samples: Vec<i16> = (0..48_000).map(|n| if (n / 24) % 2 == 0 { 8000 } else { -8000 }).collect();
        let mut r = Resampler::new(48_000, 1).unwrap();
        let out = all(&mut r, &bytes(&samples), 3000);
        let changes = out.windows(2).filter(|w| (w[0].0 < 0) != (w[1].0 < 0)).count();
        assert!((1995..=2001).contains(&changes), "{changes} changes");
    }

    #[test]
    fn streams_are_added_clipped_and_padded_with_silence() {
        let mut a: VecDeque<Frame> = [(1000, -1000), (30000, -30000), (5, 5)].into_iter().collect();
        let mut b: VecDeque<Frame> = [(1, 2), (10000, -10000)].into_iter().collect();
        let mut out = [0u8; 16];
        mix([(&mut a, UNITY), (&mut b, UNITY)].into_iter(), 4, UNITY, &mut out);
        let got: Vec<i16> = out.chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(got, [1001, -998, 32767, -32768, 5, 5, 0, 0]);
        assert!(a.is_empty() && b.is_empty(), "taken off the streams");
    }

    fn samples_of(out: &[u8]) -> Vec<i16> {
        out.chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect()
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
        let mut a: VecDeque<Frame> = [(8000, -8000), (8000, 8000)].into_iter().collect();
        let mut b: VecDeque<Frame> = [(1000, 1000), (1000, 1000)].into_iter().collect();
        let mut out = [0u8; 8];
        // a at half (a quarter of its power), b muted, the sum whole.
        mix([(&mut a, gain(50, false)), (&mut b, gain(50, true))].into_iter(), 2, UNITY, &mut out);
        assert_eq!(samples_of(&out), [2000, -2000, 2000, 2000]);
        assert!(b.is_empty(), "a muted stream's frames are taken too: it keeps its place in time");
        // The overall volume, after the streams are added.
        let mut a: VecDeque<Frame> = [(8000, -8000)].into_iter().collect();
        let mut b: VecDeque<Frame> = [(8000, -8000)].into_iter().collect();
        let mut out = [0u8; 4];
        mix([(&mut a, UNITY), (&mut b, UNITY)].into_iter(), 1, gain(50, false), &mut out);
        assert_eq!(samples_of(&out), [4000, -4000]);
        let mut a: VecDeque<Frame> = [(8000, -8000)].into_iter().collect();
        mix([(&mut a, UNITY)].into_iter(), 1, gain(70, true), &mut out);
        assert_eq!(samples_of(&out), [0, 0], "all muted");
    }

    #[test]
    fn the_overall_volume_is_applied_before_clipping() {
        // Sixteen full streams add up to 16 times full volume; at a
        // sixteenth of the gain they are full volume once - not clipped
        // first and then made quiet, which would be a sixteenth.
        let mut streams: Vec<VecDeque<Frame>> = (0..16).map(|_| [(i16::MAX, i16::MIN)].into_iter().collect()).collect();
        let mut out = [0u8; 4];
        mix(streams.iter_mut().map(|s| (s, UNITY)), 1, gain(25, false), &mut out);
        assert_eq!(samples_of(&out), [i16::MAX, i16::MIN]);
        // And at full volume, clipped, without overflowing on the way.
        let mut streams: Vec<VecDeque<Frame>> = (0..16).map(|_| [(i16::MAX, i16::MIN)].into_iter().collect()).collect();
        mix(streams.iter_mut().map(|s| (s, UNITY)), 1, UNITY, &mut out);
        assert_eq!(samples_of(&out), [i16::MAX, i16::MIN]);
    }
}
