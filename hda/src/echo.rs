//! The echo canceller wired in (K242, k242-voice-1): what the `audio`
//! driver plays, taken out of what it records, when a RECORD asks for
//! it (`ECHO`, its seventh byte).
//!
//! **The far end.** Every byte the driver writes into the output ring
//! is also given here (`played`), at its place in the ring's count:
//! decoded, its channels averaged, and kept for a second
//! (`HISTORY_MS`) by its frame's number since the stream started. What
//! the ring skips (an underrun's silence) is kept as silence.
//!
//! **Lined up by ring position.** Now and then (each TAKE) the driver
//! reads where both streams are, one register after the other: the
//! input's count of frames written and the output's of frames played
//! (`anchor`). The captured frame `c` is then lined up with the played
//! frame `p0 + (c - c0) * out_rate / in_rate`, and `MARGIN_MS` later:
//! the sound heard at that moment was played somewhat before (the
//! codec's buffer, the room), so the echo always lies behind it, inside
//! the filter's length (`ECHO_MS`). The two counts run on one
//! controller's clock and do not drift apart; a line-up found more than
//! `TOLERANCE_MS` from the last one's prediction (the output started
//! again, or a host whose two streams run apart) replaces it.
//!
//! **Resampled.** The played frame for a captured one falls between
//! two kept frames: it is their linear interpolation. (Its error is
//! linear too, and the adaptive filter learns it with the room.)
//!
//! Then each captured channel's sample goes through its own
//! `voice::EchoCanceller`, the far end the same for each. A sample the
//! canceller leaves exactly as it was keeps its bytes as they were: with
//! nothing played, the recording is byte for byte what it was without.

extern crate alloc;

use crate::bytes_per_second;
use crate::voice::EchoCanceller;
use alloc::vec;
use alloc::vec::Vec;

/// RECORD's seventh byte (`abi::audio::RECORD_ECHO`): the echo of what
/// is played taken out of what is recorded.
pub const ECHO: u8 = 1;
/// Every flag RECORD knows.
pub const FLAGS: u8 = ECHO;

/// The played sound kept, in milliseconds: more than the input ring (a
/// third of a second) and a TAKE's lateness, and the filter's length.
pub const HISTORY_MS: u32 = 1000;
/// The echo canceller's length: an echo up to this long (the codec's
/// buffer - QEMU's `hda-output` holds 46 ms - and a room's echo).
pub const ECHO_MS: u32 = 100;
/// The line-up is this much later than the two positions say: the
/// positions' own unevenness, so that the echo is never ahead of it.
pub const MARGIN_MS: u32 = 5;
/// A new line-up this far from the last one's prediction replaces it.
pub const TOLERANCE_MS: u32 = 20;

/// A RECORD's payload: the rate, the channels, the bits (16 unless a
/// sixth byte says) and the flags (none unless a seventh byte says).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordRequest {
    pub rate: u32,
    pub channels: u8,
    pub bits: u8,
    pub flags: u8,
}

/// A RECORD's payload read: five, six or seven bytes, and no flag it
/// does not know (None: a BAD_REQUEST).
pub fn record_request(payload: &[u8]) -> Option<RecordRequest> {
    if !(5..=7).contains(&payload.len()) {
        return None;
    }
    let flags = payload.get(6).copied().unwrap_or(0);
    if flags & !FLAGS != 0 {
        return None;
    }
    Some(RecordRequest {
        rate: u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]),
        channels: payload[4],
        bits: payload.get(5).copied().unwrap_or(16),
        flags,
    })
}

/// A stream's shape, from its format word: its rate, its channels and
/// each sample's bytes (2, or 4 for 24 and 32 bits).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    pub rate: u32,
    pub channels: usize,
    pub width: usize,
}

impl Shape {
    pub fn of(format: u16) -> Option<Shape> {
        let width = if (format >> 4) & 7 == 1 { 2 } else { 4 };
        let channels = usize::from(format & 0xF) + 1;
        let per_second = bytes_per_second(format)?;
        Some(Shape { rate: per_second / (channels * width) as u32, channels, width })
    }

    /// A frame's bytes.
    pub fn frame(&self) -> usize {
        self.channels * self.width
    }

    /// The `n`th sample of `frame`, -1 to 1.
    fn sample(&self, frame: &[u8], n: usize) -> f32 {
        let b = &frame[n * self.width..];
        if self.width == 2 {
            f32::from(i16::from_le_bytes([b[0], b[1]])) / 32_768.0
        } else {
            i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0
        }
    }

    /// `value` as the `n`th sample of `frame`, rounded and clamped.
    fn put(&self, frame: &mut [u8], n: usize, value: f32) {
        let b = &mut frame[n * self.width..];
        if self.width == 2 {
            let x = round(value * 32_768.0).clamp(-32_768.0, 32_767.0) as i16;
            b[..2].copy_from_slice(&x.to_le_bytes());
        } else {
            // f32 holds 24 bits: the top 24 of the 32, rounded there.
            let x = (round(value * 8_388_608.0).clamp(-8_388_608.0, 8_388_607.0) as i32) << 8;
            b[..4].copy_from_slice(&x.to_le_bytes());
        }
    }
}

fn round(x: f32) -> f32 {
    if x < 0.0 {
        -((-x + 0.5) as i64 as f32)
    } else {
        (x + 0.5) as i64 as f32
    }
}

/// `ms` milliseconds at `rate`, in frames.
fn frames(ms: u32, rate: u32) -> u64 {
    u64::from(rate) * u64::from(ms) / 1000
}

/// The played sound kept for the canceller, and the canceller of each
/// captured channel.
pub struct EchoLink {
    capture: Shape,
    play: Option<Shape>,
    /// Played frames, mono, by their number modulo the length.
    far: Vec<f32>,
    /// Frames kept so far (the next one's number).
    written: u64,
    /// The output's byte count that `played` is expected at next; with
    /// `carry`, the bytes of a frame not yet whole.
    next_byte: u64,
    carry: [u8; 8],
    carry_length: usize,
    /// (captured frame, played frame) at one moment.
    anchor: Option<(u64, u64)>,
    cancellers: Vec<EchoCanceller>,
    /// Line-ups replaced (for the driver's line).
    pub reanchored: u32,
}

impl EchoLink {
    /// For a recording in `capture` (a format word); `play` if a sound
    /// is playing already (`playing` otherwise, when one starts).
    pub fn new(capture: u16, play: Option<u16>) -> Option<EchoLink> {
        let shape = Shape::of(capture)?;
        let taps = (frames(ECHO_MS, shape.rate) as usize).clamp(64, 8192);
        let mut link = EchoLink {
            capture: shape,
            play: None,
            far: Vec::new(),
            written: 0,
            next_byte: 0,
            carry: [0; 8],
            carry_length: 0,
            anchor: None,
            cancellers: (0..shape.channels).map(|_| EchoCanceller::new(taps)).collect(),
            reanchored: 0,
        };
        if let Some(format) = play {
            link.playing(format);
        }
        Some(link)
    }

    /// A sound started in `format` (the output ring's count from 0
    /// again): what was kept is forgotten, and so is the line-up.
    pub fn playing(&mut self, format: u16) {
        self.play = Shape::of(format).filter(|s| s.frame() <= 8);
        let length = self.play.map_or(0, |s| frames(HISTORY_MS, s.rate).max(1) as usize);
        self.far = vec![0.0; length];
        self.written = 0;
        self.next_byte = 0;
        self.carry_length = 0;
        self.anchor = None;
    }

    /// The canceller's length, in captured frames.
    pub fn taps(&self) -> usize {
        frames(ECHO_MS, self.capture.rate).clamp(64, 8192) as usize
    }

    /// `bytes` were written into the output ring at `at` in its count.
    pub fn played(&mut self, at: u64, bytes: &[u8]) {
        let Some(play) = self.play else { return };
        let size = play.frame() as u64;
        let mut bytes = bytes;
        let mut at = at;
        if at != self.next_byte || !(self.next_byte - self.carry_length as u64).is_multiple_of(size) {
            // Not where the last ended: what was skipped is silence, and
            // a frame begun before it is forgotten. Bytes before the next
            // whole frame belong to one never seen whole.
            self.carry_length = 0;
            let skip = ((size - at % size) % size).min(bytes.len() as u64);
            at += skip;
            bytes = &bytes[skip as usize..];
            let first = at.div_ceil(size);
            if first < self.written {
                // Behind what is kept: the count went back. Start afresh.
                self.far.iter_mut().for_each(|x| *x = 0.0);
                self.written = first;
            }
            let length = self.far.len() as u64;
            if first > self.written + length {
                self.written = first - length;
            }
            while self.written < first {
                self.keep(0.0);
            }
            self.next_byte = at;
            if !at.is_multiple_of(size) {
                return;
            }
        }
        for &b in bytes {
            self.carry[self.carry_length] = b;
            self.carry_length += 1;
            if self.carry_length as u64 == size {
                let frame = self.carry;
                let sum: f32 = (0..play.channels).map(|n| play.sample(&frame, n)).sum();
                self.keep(sum / play.channels as f32);
                self.carry_length = 0;
            }
        }
        self.next_byte = at + bytes.len() as u64;
    }

    fn keep(&mut self, value: f32) {
        let length = self.far.len() as u64;
        self.far[(self.written % length) as usize] = value;
        self.written += 1;
    }

    /// The input had written `captured` bytes and the output played
    /// `played` bytes at one moment: the line-up, kept unless it is the
    /// first or the last one's prediction is off by more than
    /// `TOLERANCE_MS`.
    pub fn anchor(&mut self, captured: u64, played: u64) {
        let Some(play) = self.play else { return };
        let c = captured / self.capture.frame() as u64;
        let p = played / play.frame() as u64;
        if let Some(predicted) = self.predict(c) {
            let off = (p as f64 - predicted).abs();
            if off <= frames(TOLERANCE_MS, play.rate) as f64 {
                return;
            }
            self.reanchored += 1;
        }
        self.anchor = Some((c, p));
    }

    /// A line-up whose played count may be up to `behind_ms` behind
    /// the moment the captured one is of (audio-rest-1, a USB headset's:
    /// the speaker's count is known a batch at a time, as the bus
    /// answers each, while the microphone's comes with its packets). The
    /// played count is taken `behind_ms` ahead: the line-up is then never
    /// before the sound the microphone hears - a count read later than
    /// its moment only puts it further ahead, and the filter, which
    /// looks back `ECHO_MS`, finds the echo behind it.
    pub fn anchor_behind(&mut self, captured: u64, played: u64, behind_ms: u32) {
        let Some(play) = self.play else { return };
        self.anchor(captured, played + frames(behind_ms, play.rate) * play.frame() as u64);
    }

    /// The played frame (fractional) lined up with captured frame `c` by
    /// the line-up alone, without the margin.
    fn predict(&self, c: u64) -> Option<f64> {
        let ((c0, p0), play) = (self.anchor?, self.play?);
        Some(p0 as f64 + (c as f64 - c0 as f64) * f64::from(play.rate) / f64::from(self.capture.rate))
    }

    /// The far end for captured frame `c`: lined up, resampled; 0 with
    /// no line-up, or where nothing kept is.
    pub fn far_at(&self, c: u64) -> f32 {
        let (Some(p), Some(play)) = (self.predict(c), self.play) else { return 0.0 };
        let p = p + frames(MARGIN_MS, play.rate) as f64;
        if p < 0.0 {
            return 0.0;
        }
        let i = p as u64;
        let fraction = (p - i as f64) as f32;
        let (a, b) = (self.kept(i), self.kept(i + 1));
        a + fraction * (b - a)
    }

    /// Played frame `i`, if kept (else silence).
    fn kept(&self, i: u64) -> f32 {
        let length = self.far.len() as u64;
        if i >= self.written || i + length < self.written {
            return 0.0;
        }
        self.far[(i % length) as usize]
    }

    /// `bytes`, whole captured frames, the first at `at` in the input's
    /// count (what was taken before them): the echo taken out, in place.
    pub fn process(&mut self, at: u64, bytes: &mut [u8]) {
        let shape = self.capture;
        let first = at / shape.frame() as u64;
        for (i, frame) in bytes.chunks_exact_mut(shape.frame()).enumerate() {
            let far = self.far_at(first + i as u64);
            for (n, canceller) in self.cancellers.iter_mut().enumerate() {
                let mic = shape.sample(frame, n);
                let out = canceller.process(mic, far);
                if out != mic {
                    shape.put(frame, n, out);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format_bits;

    const TAU: f64 = 2.0 * core::f64::consts::PI;

    fn stereo32(values: &[f32]) -> Vec<u8> {
        let mut out = Vec::new();
        for v in values {
            let x = ((*v as f64) * 2_147_483_647.0) as i32;
            out.extend_from_slice(&x.to_le_bytes());
            out.extend_from_slice(&x.to_le_bytes());
        }
        out
    }

    fn mono16(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| ((v * 32_767.0) as i16).to_le_bytes()).collect()
    }

    fn samples16(bytes: &[u8]) -> Vec<f32> {
        bytes.as_chunks::<2>().0.iter().map(|b| f32::from(i16::from_le_bytes(*b)) / 32_768.0).collect()
    }

    fn power(x: &[f32]) -> f64 {
        x.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>() / x.len().max(1) as f64
    }

    fn play48() -> u16 {
        format_bits(48_000, 2, 32).unwrap()
    }

    #[test]
    fn records_requests_old_and_new() {
        let rate = 22_050u32.to_le_bytes();
        let five = [rate[0], rate[1], rate[2], rate[3], 1];
        assert_eq!(record_request(&five), Some(RecordRequest { rate: 22_050, channels: 1, bits: 16, flags: 0 }));
        let six = [rate[0], rate[1], rate[2], rate[3], 2, 24];
        assert_eq!(record_request(&six), Some(RecordRequest { rate: 22_050, channels: 2, bits: 24, flags: 0 }));
        let seven = [rate[0], rate[1], rate[2], rate[3], 1, 16, ECHO];
        assert_eq!(record_request(&seven), Some(RecordRequest { rate: 22_050, channels: 1, bits: 16, flags: ECHO }));
        let none = [rate[0], rate[1], rate[2], rate[3], 1, 16, 0];
        assert_eq!(record_request(&none).map(|r| r.flags), Some(0));
        // A flag it does not know, too short, too long: refused.
        assert_eq!(record_request(&[rate[0], rate[1], rate[2], rate[3], 1, 16, 2]), None);
        assert_eq!(record_request(&[rate[0], rate[1], rate[2], rate[3], 1, 16, 0x80]), None);
        assert_eq!(record_request(&five[..4]), None);
        assert_eq!(record_request(&[0; 8]), None);
    }

    #[test]
    fn shapes_from_format_words() {
        assert_eq!(Shape::of(play48()), Some(Shape { rate: 48_000, channels: 2, width: 4 }));
        let f = format_bits(22_050, 1, 16).unwrap();
        assert_eq!(Shape::of(f), Some(Shape { rate: 22_050, channels: 1, width: 2 }));
        assert_eq!(Shape::of(f).unwrap().frame(), 2);
        let f = format_bits(16_000, 2, 24).unwrap();
        assert_eq!(Shape::of(f), Some(Shape { rate: 16_000, channels: 2, width: 4 }));
    }

    #[test]
    fn samples_come_back_as_they_were() {
        let s = Shape { rate: 8000, channels: 2, width: 2 };
        let mut frame = [0u8; 4];
        for v in [-32_768i16, -1, 0, 1, 12_345, 32_767] {
            s.put(&mut frame, 1, f32::from(v) / 32_768.0);
            assert_eq!(i16::from_le_bytes([frame[2], frame[3]]), v);
            assert_eq!(s.sample(&frame, 1), f32::from(v) / 32_768.0);
        }
        s.put(&mut frame, 0, 3.0);
        assert_eq!(i16::from_le_bytes([frame[0], frame[1]]), 32_767);
        s.put(&mut frame, 0, -3.0);
        assert_eq!(i16::from_le_bytes([frame[0], frame[1]]), -32_768);
        let w = Shape { rate: 8000, channels: 1, width: 4 };
        let mut frame = [0u8; 4];
        for v in [-8_388_608i32, -5, 0, 7, 8_388_607] {
            w.put(&mut frame, 0, v as f32 / 8_388_608.0);
            assert_eq!(i32::from_le_bytes(frame), v << 8);
            assert_eq!(w.sample(&frame, 0), v as f32 / 8_388_608.0);
        }
        assert_eq!(round(2.5), 3.0);
        assert_eq!(round(-2.5), -3.0);
        assert_eq!(round(-0.4), 0.0);
    }

    #[test]
    fn what_is_played_is_kept_whatever_the_pieces() {
        // A ramp, fed in pieces that split frames (a lead ends inside
        // one): every frame kept, averaged over its two channels.
        let capture = format_bits(16_000, 1, 16).unwrap();
        let mut link = EchoLink::new(capture, Some(play48())).unwrap();
        let ramp: Vec<f32> = (0..1000).map(|i| i as f32 / 2000.0).collect();
        let bytes = stereo32(&ramp);
        let mut at = 0;
        for piece in [3usize, 5, 8, 13, 100, 1, 7, 4000, 3863] {
            link.played(at as u64, &bytes[at..at + piece]);
            at += piece;
        }
        assert_eq!(at, bytes.len());
        assert_eq!(link.written, 1000);
        for i in 0..1000 {
            assert!((link.kept(i) - ramp[i as usize]).abs() < 1e-6, "frame {i}");
        }
        assert_eq!(link.kept(1000), 0.0);
        // Channels averaged.
        let mut link = EchoLink::new(capture, Some(play48())).unwrap();
        let mut frame = Vec::new();
        frame.extend_from_slice(&(1i32 << 30).to_le_bytes());
        frame.extend_from_slice(&0i32.to_le_bytes());
        link.played(0, &frame);
        assert_eq!(link.kept(0), 0.25);
    }

    #[test]
    fn a_gap_in_the_ring_is_kept_as_silence() {
        let capture = format_bits(16_000, 1, 16).unwrap();
        let mut link = EchoLink::new(capture, Some(play48())).unwrap();
        let ones = stereo32(&[0.5; 10]);
        link.played(0, &ones[..76]); // nine frames and half of one
        // An underrun: the ring's count jumps to frame 20, mid-frame.
        link.played(20 * 8 - 3, &ones[5..]);
        assert_eq!(link.written, 20 + 9);
        for i in 0..9 {
            assert_eq!(link.kept(i), 0.5);
        }
        for i in 9..20 {
            assert_eq!(link.kept(i), 0.0, "frame {i}");
        }
        assert_eq!(link.kept(20), 0.5);
        // A piece wholly inside a frame after a jump: nothing kept, and
        // the next piece starts from the frame after.
        link.played(40 * 8 + 1, &ones[..3]);
        link.played(40 * 8 + 4, &ones[..12]);
        assert_eq!(link.written, 42);
        assert_eq!(link.kept(41), 0.5);
        assert_eq!(link.kept(40), 0.0);
        // Older than a second: forgotten.
        link.played(100_000 * 8, &ones[..8]);
        assert_eq!(link.written, 100_001);
        assert_eq!(link.kept(41), 0.0);
        assert_eq!(link.kept(100_000), 0.5);
        assert_eq!(link.kept(100_000 - 47_999), 0.0);
        // The count going back: started afresh.
        link.played(16, &ones[..8]);
        assert_eq!(link.written, 3);
        assert_eq!(link.kept(2), 0.5);
        assert_eq!(link.kept(1), 0.0);
    }

    #[test]
    fn lined_up_by_ring_position() {
        // Played frame k holds k / 48000: the far end found for each
        // captured frame says which played frame it was lined up with.
        let capture = format_bits(16_000, 1, 16).unwrap();
        let mut link = EchoLink::new(capture, Some(play48())).unwrap();
        let ramp: Vec<f32> = (0..48_000).map(|i| i as f32 / 48_000.0).collect();
        link.played(0, &stereo32(&ramp));
        assert_eq!(link.far_at(100), 0.0, "no line-up yet: silence");
        // At one moment the input had written 1000 frames (2000 bytes)
        // and the output played 9000 (72000 bytes).
        link.anchor(2000, 72_000);
        let margin = frames(MARGIN_MS, 48_000) as f32;
        for c in [1000u64, 1001, 1500, 2000, 5000] {
            let want = (9000.0 + (c as f32 - 1000.0) * 3.0 + margin) / 48_000.0;
            assert!((link.far_at(c) - want).abs() < 2e-6, "frame {c}: {} not {want}", link.far_at(c));
        }
        // Before the line-up too (what was recorded before it was read).
        let want = (9000.0 - 300.0 * 3.0 + margin) / 48_000.0;
        assert!((link.far_at(700) - want).abs() < 2e-6);
        // A later reading that agrees (within the tolerance) changes
        // nothing; one that does not replaces it.
        link.anchor(4000, 72_000 + 3000 * 8 + 100 * 8);
        assert_eq!(link.reanchored, 0);
        assert_eq!(link.anchor, Some((1000, 9000)));
        link.anchor(4000, 72_000 + 3000 * 8 + 2000 * 8);
        assert_eq!(link.reanchored, 1);
        assert_eq!(link.anchor, Some((2000, 14_000)));
        // A new sound: forgotten.
        link.playing(play48());
        assert_eq!(link.anchor, None);
        assert_eq!(link.written, 0);
        assert_eq!(link.far_at(2000), 0.0);
        // Lined up before the sound began: silence.
        link.played(0, &stereo32(&ramp[..100]));
        link.anchor(20_000, 0);
        assert_eq!(link.far_at(0), 0.0);
        assert_eq!(link.far_at(9920), 0.0);
        assert!(link.far_at(9921) > 0.0);
    }

    #[test]
    fn a_second_is_kept_and_no_more() {
        let capture = format_bits(16_000, 1, 16).unwrap();
        let mut link = EchoLink::new(capture, Some(play48())).unwrap();
        let ramp: Vec<f32> = (0..48_010).map(|i| (i + 1) as f32 / 100_000.0).collect();
        link.played(0, &stereo32(&ramp));
        assert!((link.kept(10) - 11.0 / 100_000.0).abs() < 1e-6);
        assert_eq!(link.kept(9), 0.0);
        assert!(link.kept(48_009) > 0.48);
        // Not yet played: silence, not the slot's older frame.
        assert_eq!(link.kept(48_010), 0.0);
        // A small gap once the history has gone round: only the gap is
        // silence, the rest kept.
        link.played(48_012 * 8, &stereo32(&[0.25]));
        assert_eq!(link.written, 48_013);
        assert!(link.kept(48_009) > 0.48 && link.kept(30_000) > 0.3);
        assert_eq!((link.kept(48_010), link.kept(48_011), link.kept(48_012)), (0.0, 0.0, 0.25));
        // A piece that starts inside the last frame kept (its bytes come
        // again): what is kept stays.
        link.played(48_013 * 8 - 3, &stereo32(&[0.25, 0.25])[5..]);
        assert_eq!(link.written, 48_014);
        assert!(link.kept(48_009) > 0.48 && link.kept(48_013) == 0.25);
    }

    #[test]
    fn the_tolerance_is_both_ways_and_at_its_edge() {
        let capture = format_bits(48_000, 1, 16).unwrap();
        let mut link = EchoLink::new(capture, Some(play48())).unwrap();
        link.anchor(0, 0);
        let edge = frames(TOLERANCE_MS, 48_000);
        link.anchor(2000, (1000 + edge) * 8);
        link.anchor(2000, (1000 - edge) * 8);
        assert_eq!(link.reanchored, 0);
        link.anchor(2000, (1000 - edge - 1) * 8);
        assert_eq!(link.reanchored, 1);
        assert_eq!(link.anchor, Some((1000, 1000 - edge - 1)));
    }

    #[test]
    fn resampled_between_frames() {
        // A 1 kHz tone played at 48 kHz, read at 22.05 kHz: each far
        // sample is the tone at its own moment (linear interpolation:
        // within 0.2% of full scale at 1 kHz).
        let capture = format_bits(22_050, 1, 16).unwrap();
        let mut link = EchoLink::new(capture, Some(play48())).unwrap();
        let tone: Vec<f32> = (0..48_000).map(|i| (0.5 * (TAU * 1000.0 * i as f64 / 48_000.0).sin()) as f32).collect();
        link.played(0, &stereo32(&tone));
        link.anchor(0, 0);
        let margin = f64::from(MARGIN_MS) / 1000.0;
        for c in (0..20_000u64).step_by(37) {
            let t = c as f64 / 22_050.0 + margin;
            let want = 0.5 * (TAU * 1000.0 * t).sin();
            assert!((f64::from(link.far_at(c)) - want).abs() < 2e-3, "frame {c}");
        }
    }

    #[test]
    fn with_nothing_played_the_recording_is_unchanged() {
        // The flag's off: no link at all, the driver's bytes as taken.
        // With the flag on and nothing playing, or only silence: byte
        // for byte the same.
        let capture = format_bits(22_050, 2, 16).unwrap();
        let mut link = EchoLink::new(capture, None).unwrap();
        let voice: Vec<f32> = (0..8000).map(|i| (0.3 * (TAU * 300.0 * i as f64 / 22_050.0).sin()) as f32).collect();
        let original = mono16(&voice);
        let mut taken = original.clone();
        link.process(0, &mut taken);
        assert_eq!(taken, original);
        link.playing(play48());
        link.played(0, &stereo32(&[0.0; 20_000]));
        link.anchor(0, 0);
        let mut taken = original.clone();
        link.process(0, &mut taken);
        assert_eq!(taken, original);
        // 24 bits in four too.
        let capture = format_bits(22_050, 1, 24).unwrap();
        let mut link = EchoLink::new(capture, Some(play48())).unwrap();
        let original: Vec<u8> = (0..4000i32).flat_map(|i| ((i * 2011 % 8_000_000) << 8).to_le_bytes()).collect();
        let mut taken = original.clone();
        link.process(0, &mut taken);
        assert_eq!(taken, original);
    }

    /// A tone played, its echo recorded (late and quieter, as through
    /// a codec's buffer and a room) with a voice: returns how much the
    /// echo is down in the last second, in dB, and the voice's level
    /// kept (dB).
    fn echo_run(capture_rate: u32, voice_level: f64) -> (f64, f64) {
        let capture = format_bits(capture_rate, 1, 16).unwrap();
        let mut link = EchoLink::new(capture, Some(play48())).unwrap();
        let seconds = 4.0;
        let n_play = (48_000.0 * seconds) as usize + 4800;
        let far = |t: f64| 0.4 * (TAU * 440.0 * t).sin() + 0.2 * (TAU * 1234.5 * t).sin() + 0.1 * (TAU * 2900.0 * t).sin();
        let played: Vec<f32> = (0..n_play).map(|i| far(i as f64 / 48_000.0) as f32).collect();
        let bytes = stereo32(&played);
        // Fed in pieces of 5 ms, as the driver does, a little ahead of
        // what is heard (below): a second is all that is kept.
        let mut pieces = bytes.chunks(1920).enumerate();
        // The input started 0.2 s after the output: the line-up says so
        // (and jitters by a few frames each time it is read).
        let start = 0.2;
        let n = (f64::from(capture_rate) * (seconds - start - 0.1)) as usize;
        let echo = |c: usize| {
            let t = start + c as f64 / f64::from(capture_rate);
            0.3 * far(t - 0.046) - 0.1 * far(t - 0.058)
        };
        let voice = |c: usize| voice_level * (TAU * 200.0 * c as f64 / f64::from(capture_rate)).sin();
        let mic: Vec<f32> = (0..n).map(|c| (echo(c) + voice(c)) as f32).collect();
        let mut recorded = mono16(&mic);
        let block = 2048;
        let mut taken = 0;
        while taken < recorded.len() {
            let c = (taken / 2) as u64;
            let jitter = (c / 1000 % 3) * 8;
            let now = (start * 48_000.0) as u64 + c * 48_000 / u64::from(capture_rate);
            for (k, piece) in pieces.by_ref() {
                link.played((k * 1920) as u64, piece);
                if (k as u64 + 1) * 240 > now + 4800 {
                    break;
                }
            }
            link.anchor(taken as u64, ((start * 48_000.0) as u64 + c * 48_000 / u64::from(capture_rate)) * 8 + jitter);
            let end = (taken + block).min(recorded.len());
            link.process(taken as u64, &mut recorded[taken..end]);
            taken = end;
        }
        assert_eq!(link.reanchored, 0);
        let out = samples16(&recorded);
        let last = n - capture_rate as usize..n;
        let echo_in: Vec<f32> = last.clone().map(|c| echo(c) as f32).collect();
        let voice_in: Vec<f32> = last.clone().map(|c| voice(c) as f32).collect();
        let residual: Vec<f32> = last.clone().zip(&voice_in).map(|(c, v)| out[c] - v).collect();
        let kept: Vec<f32> = last.map(|c| out[c]).collect();
        let down = 10.0 * (power(&echo_in) / power(&residual)).log10();
        let level = if voice_level > 0.0 { 10.0 * (power(&kept) / power(&voice_in)).log10() } else { 0.0 };
        (down, level)
    }

    #[test]
    fn the_echo_of_what_is_played_is_taken_out() {
        for rate in [16_000, 22_050] {
            let (down, _) = echo_run(rate, 0.0);
            assert!(down > 20.0, "{rate} Hz: the echo down {down} dB");
        }
    }

    #[test]
    fn a_voice_with_the_echo_comes_through() {
        // The near voice louder than the echo: double talk, so the
        // filter learns little, but the voice is kept.
        let (_, level) = echo_run(16_000, 0.5);
        assert!(level.abs() < 1.5, "the voice {level} dB");
    }

    /// A USB headset (audio-rest-1): the speaker's frames go out in
    /// batches of 5 ms, kept up to 20 ms ahead, its count known only as
    /// each batch is answered, `answer_ms` after the bus has sent it; the
    /// microphone's packets (1 ms at full speed, 125 us at high) told of
    /// eight at a time, each `Heard` 0 to 3 ms after its last packet,
    /// the line-up from the count before it. The echo `path_ms` behind
    /// what the bus sent. How much the echo is down in the last second
    /// (dB), and the line-ups replaced.
    fn usb_echo_run(capture_rate: u32, packet_us: u32, answer_ms: f64, path_ms: f64, behind_ms: u32) -> (f64, u32) {
        let capture = format_bits(capture_rate, 1, 16).unwrap();
        let mut link = EchoLink::new(capture, Some(play48())).unwrap();
        // Noise, not tones: a tone's future is its past, and a filter
        // that only looks back would take an echo ahead of the line-up
        // too - the test would prove nothing.
        // Noise, its top cut by two poles near 7 kHz (as a microphone
        // hears it: white noise between two captured frames is not
        // sound the filter can follow).
        let mut noise = vec![0.0f64; 48_000 * 5];
        let (mut a, mut b, mut seed) = (0.0, 0.0, 1u64);
        for x in noise.iter_mut() {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let white = (seed >> 40) as f64 / f64::from(1u32 << 24) - 0.5;
            a += 0.6 * (white - a);
            b += 0.6 * (a - b);
            *x = 1.2 * b;
        }
        let far = |i: i64| if i < 0 { 0.0 } else { noise[i as usize] };
        // The speaker plays from t = 0, the microphone from 0.1 s.
        let start = 0.1;
        let seconds = 4.0;
        let n = (f64::from(capture_rate) * seconds) as usize;
        let path = (path_ms * 48.0) as i64;
        let echo = |c: usize| {
            let i = ((start + c as f64 / f64::from(capture_rate)) * 48_000.0).round() as i64;
            0.3 * far(i - path) - 0.1 * far(i - path - 384)
        };
        let mut recorded = mono16(&(0..n).map(|c| echo(c) as f32).collect::<Vec<_>>());
        let batch = 240u64; // 5 ms of 48 kHz
        let mut fed = 0u64; // frames given to the link (batches made)
        let packet = f64::from(packet_us) / 1e6;
        let mut taken = 0usize; // captured bytes processed
        let mut heard = 0u64; // packets told of
        while taken < recorded.len() {
            // Eight packets more told of, at bus time `now` (s).
            heard += 8;
            let jitter = (heard / 8 * 7 % 4) as f64 / 1000.0;
            let now = start + heard as f64 * packet + jitter;
            let bus = (now * 48_000.0) as u64;
            // Batches made up to 20 ms ahead of the bus, each answered
            // `answer_ms` after the bus has sent all of it.
            while fed < bus + 960 {
                let piece: Vec<f32> = (fed..fed + batch).map(|i| far(i as i64) as f32).collect();
                link.played(fed * 8, &stereo32(&piece));
                fed += batch;
            }
            let answered = ((now - answer_ms / 1000.0).max(0.0) * 48_000.0) as u64 / batch * batch;
            link.anchor_behind(taken as u64, answered * 8, behind_ms);
            let end = (((heard as f64 * packet * f64::from(capture_rate)) as usize) * 2).min(recorded.len());
            link.process(taken as u64, &mut recorded[taken..end]);
            taken = end;
        }
        let out = samples16(&recorded);
        let last = n - capture_rate as usize..n;
        let echo_in: Vec<f32> = last.clone().map(|c| echo(c) as f32).collect();
        let residual: Vec<f32> = last.map(|c| out[c]).collect();
        (10.0 * (power(&echo_in) / power(&residual)).log10(), link.reanchored)
    }

    #[test]
    fn a_usb_headsets_counts_still_line_up() {
        for (rate, packet_us) in [(16_000, 1000), (48_000, 1000), (16_000, 125), (48_000, 125)] {
            for path_ms in [0.5, 4.0, 30.0] {
                let (down, reanchored) = usb_echo_run(rate, packet_us, 4.0, path_ms, 10);
                assert!(down > 20.0, "{rate} Hz, {packet_us} us, {path_ms} ms: the echo down {down} dB");
                assert_eq!(reanchored, 0, "{rate} Hz, {packet_us} us");
            }
        }
        // The speaker's count taken at its word, answered 12 ms late (a
        // busy bus driver): at high speed, with the echo close behind,
        // the line-up is after it and the filter, which only looks back,
        // cannot take it. Taken that much ahead, it can.
        let (down, _) = usb_echo_run(16_000, 125, 12.0, 0.5, 0);
        assert!(down < 10.0, "the echo down {down} dB without the batch's lag");
        let (down, _) = usb_echo_run(16_000, 125, 12.0, 0.5, 20);
        assert!(down > 20.0, "the echo down {down} dB with it");
    }

    #[test]
    fn a_line_up_behind_is_moved_ahead_in_whole_frames() {
        let capture = format_bits(16_000, 1, 16).unwrap();
        let mut link = EchoLink::new(capture, Some(play48())).unwrap();
        link.anchor_behind(32, 48 * 8 * 30, 10);
        assert_eq!(link.anchor, Some((16, 48 * 40)));
        let mut link = EchoLink::new(capture, Some(play48())).unwrap();
        link.anchor_behind(0, 0, 0);
        assert_eq!(link.anchor, Some((0, 0)));
        // No sound playing: nothing.
        let mut link = EchoLink::new(capture, None).unwrap();
        link.anchor_behind(32, 1 << 20, 10);
        assert_eq!(link.anchor, None);
    }

    #[test]
    fn without_a_line_up_nothing_is_taken() {
        // Played, but the positions never read: the far end is silence,
        // the recording as it was.
        let capture = format_bits(16_000, 1, 16).unwrap();
        let mut link = EchoLink::new(capture, Some(play48())).unwrap();
        link.played(0, &stereo32(&[0.4; 10_000]));
        let original = mono16(&[0.1; 3000]);
        let mut taken = original.clone();
        link.process(0, &mut taken);
        assert_eq!(taken, original);
        // And a recording with no sound playing has no line-up to take.
        let mut link = EchoLink::new(capture, None).unwrap();
        link.anchor(100, 100);
        assert_eq!(link.anchor, None);
        link.played(0, &[1, 2, 3, 4]);
        assert_eq!(link.written, 0);
        assert_eq!(link.taps(), 1600);
        assert_eq!(EchoLink::new(format_bits(8000, 1, 16).unwrap(), None).unwrap().taps(), 800);
    }
}
