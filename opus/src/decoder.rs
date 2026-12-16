//! The Opus decoder (RFC 6716 sections 3 and 4.5): a packet's frames
//! each to SILK, CELT or both (hybrid), the switches between the modes -
//! the redundant CELT frames an encoder sends across them (4.5.1), and
//! the cross-fades when it sent none (4.5.2) - the output gain, and the
//! soft clipping libopus applies before 16-bit output. Then the
//! multistream decoder (RFC 7845 section 5.1.1, RFC 6716 appendix B)
//! for more than two channels.
//!
//! Translated from libopus 1.5.2's src/opus_decoder.c, src/opus.c
//! (opus_pcm_soft_clip) and src/opus_multistream_decoder.c.
//!
//! Where libopus would conceal a lost frame (packet loss concealment)
//! this decoder gives silence: for a lost packet, and for the 2.5 ms
//! libopus extrapolates when a stream switches between CELT and SILK
//! without a redundant frame (it is faded into the new frame as there).

use alloc::vec::Vec;

use crate::celt::{CeltDecoder, OVERLAP};
use crate::celt_tables::WINDOW;
use crate::maths;
use crate::packet::{self, Bandwidth, Mode};
use crate::range::RangeDecoder;
use crate::silk::{Control2, SilkDecoder};
use crate::Error;

/// The most samples a channel one packet can give: 120 ms at 48 kHz.
pub const MAX_PACKET_SAMPLES: usize = 5760;

const F20: usize = 960;
const F10: usize = 480;
const F5: usize = 240;
const F2_5: usize = 120;

/// One Opus stream (one or two channels) decoded at 48 kHz.
pub struct Decoder {
    channels: usize,
    celt: CeltDecoder,
    silk: SilkDecoder,
    /// The packet being decoded: its mode, bandwidth, frame size and
    /// coded channels.
    mode: Option<Mode>,
    bandwidth: Bandwidth,
    frame_size: usize,
    stream_channels: usize,
    /// The last frame's mode (None before the first), and whether it
    /// ended with a redundant CELT frame.
    prev_mode: Option<Mode>,
    prev_redundancy: bool,
    /// SILK's internal rate as the last SILK frame set it (0 before one).
    silk_rate: i32,
    range_final: u32,
    /// The output gain in 1/256 dB (OpusHead's, or the caller's).
    gain_q8: i32,
    softclip_mem: [f32; 2],
    last_packet_duration: usize,
    /// Scratch, kept to allocate once.
    scratch: Vec<f32>,
}

impl Decoder {
    /// A decoder for `channels` (1 or 2, else 1) output channels.
    pub fn new(channels: usize) -> Decoder {
        let channels = if channels == 2 { 2 } else { 1 };
        Decoder {
            channels,
            celt: CeltDecoder::new(channels),
            silk: SilkDecoder::new(),
            mode: None,
            bandwidth: Bandwidth::Full,
            frame_size: F20,
            stream_channels: channels,
            prev_mode: None,
            prev_redundancy: false,
            silk_rate: 0,
            range_final: 0,
            gain_q8: 0,
            softclip_mem: [0.0; 2],
            last_packet_duration: F20,
            scratch: Vec::new(),
        }
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    /// The output gain in 1/256 dB (RFC 7845's output gain), -32768 to
    /// 32767.
    pub fn set_gain(&mut self, gain_q8: i16) {
        self.gain_q8 = i32::from(gain_q8);
    }

    /// The range coder's final state after the last packet: what the
    /// encoder had, for a packet decoded right (the test vectors give it).
    pub fn final_range(&self) -> u32 {
        self.range_final
    }

    /// Forgets everything decoded, as if new (keeps the gain).
    pub fn reset(&mut self) {
        let gain = self.gain_q8;
        *self = Decoder::new(self.channels);
        self.gain_q8 = gain;
    }

    /// Decodes `packet` (empty: lost, giving as much silence as the last
    /// packet had), appending its samples interleaved to `out` as floats
    /// in [-1, 1] (not clipped). Returns the samples a channel.
    pub fn decode_float(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<usize, Error> {
        self.decode_native(packet, None, false, false, out).map(|(n, _)| n)
    }

    /// As `decode_float`, but 16-bit samples, soft-clipped first as
    /// libopus's opus_decode does (so the test vectors compare).
    pub fn decode_i16(&mut self, packet: &[u8], out: &mut Vec<i16>) -> Result<usize, Error> {
        let mut buf = core::mem::take(&mut self.scratch);
        buf.clear();
        let r = self.decode_native(packet, None, false, true, &mut buf);
        if let Ok((n, _)) = r {
            out.reserve(n * self.channels);
            out.extend(buf.iter().map(|&x| float_to_i16(x)));
        }
        self.scratch = buf;
        r.map(|(n, _)| n)
    }

    /// `samples` a channel of silence for a lost packet (rounded down to
    /// 2.5 ms, at most 120 ms), as floats.
    pub fn decode_lost(&mut self, samples: usize, out: &mut Vec<f32>) -> usize {
        let n = samples.min(MAX_PACKET_SAMPLES) / F2_5 * F2_5;
        self.decode_native(&[], Some(n), false, false, out).map(|(n, _)| n).unwrap_or(0)
    }

    /// The decoder proper (opus_decode_native): `lost_samples` for a lost
    /// packet of that length, `self_delimited` for a multistream packet's
    /// streams but the last. Returns the samples a channel and the bytes
    /// of `data` the packet took.
    pub(crate) fn decode_native(&mut self, data: &[u8], lost_samples: Option<usize>, self_delimited: bool, soft_clip: bool, out: &mut Vec<f32>) -> Result<(usize, usize), Error> {
        let c = self.channels;
        if data.is_empty() {
            let frame_size = lost_samples.unwrap_or(self.last_packet_duration).min(MAX_PACKET_SAMPLES) / F2_5 * F2_5;
            let base = out.len();
            out.resize(base + frame_size * c, 0.0);
            let mut count = 0;
            while count < frame_size {
                let n = self.decode_frame(None, &mut out[base + count * c..], frame_size - count)?;
                if n == 0 {
                    break;
                }
                count += n;
            }
            self.last_packet_duration = count;
            return Ok((count, 0));
        }
        let packet = packet::parse(data, self_delimited)?;
        let toc = packet.toc;
        let samples = packet.samples();
        if samples > MAX_PACKET_SAMPLES {
            return Err(Error::Corrupt("a packet of more than 120 ms"));
        }
        self.mode = Some(toc.mode);
        self.bandwidth = toc.bandwidth;
        self.frame_size = toc.frame_samples;
        self.stream_channels = if toc.stereo { 2 } else { 1 };
        let base = out.len();
        out.resize(base + samples * c, 0.0);
        let mut nb = 0;
        for frame in packet.frames() {
            let n = match self.decode_frame(Some(frame), &mut out[base + nb * c..], toc.frame_samples) {
                Ok(n) => n,
                Err(e) => {
                    out.truncate(base);
                    return Err(e);
                }
            };
            nb += n;
        }
        out.truncate(base + nb * c);
        self.last_packet_duration = nb;
        if soft_clip {
            soft_clip_pcm(&mut out[base..], nb, c, &mut self.softclip_mem);
        } else {
            self.softclip_mem = [0.0; 2];
        }
        Ok((nb, packet.length))
    }

    /// One frame (opus_decode_frame): `data` None for a lost one. `pcm`
    /// has room for `frame_size` samples a channel.
    fn decode_frame(&mut self, data: Option<&[u8]>, pcm: &mut [f32], frame_size: usize) -> Result<usize, Error> {
        let c = self.channels;
        if frame_size < F2_5 {
            return Ok(0);
        }
        let mut frame_size = frame_size.min(MAX_PACKET_SAMPLES);
        let data = match data {
            Some(d) if d.len() > 1 => Some(d),
            _ => {
                frame_size = frame_size.min(self.frame_size);
                None
            }
        };
        let mut len = data.map_or(0, |d| d.len());
        let (audiosize, mode, bandwidth) = match data {
            Some(_) => (self.frame_size, self.mode.unwrap_or(Mode::Celt), Some(self.bandwidth)),
            None => {
                let mode = if self.prev_redundancy { Some(Mode::Celt) } else { self.prev_mode };
                let Some(mode) = mode else {
                    pcm[..frame_size * c].fill(0.0);
                    return Ok(frame_size);
                };
                let mut audiosize = frame_size;
                if audiosize > F20 {
                    let mut done = 0;
                    while done < frame_size {
                        let n = self.decode_frame(None, &mut pcm[done * c..], (frame_size - done).min(F20))?;
                        if n == 0 {
                            break;
                        }
                        done += n;
                    }
                    return Ok(frame_size);
                } else if audiosize < F20 {
                    if audiosize > F10 {
                        audiosize = F10;
                    } else if mode != Mode::Silk && audiosize > F5 && audiosize < F10 {
                        audiosize = F5;
                    }
                }
                (audiosize, mode, None)
            }
        };
        let mut ec = RangeDecoder::new(data.unwrap_or(&[]));
        let mut transition = false;
        if data.is_some() {
            if let Some(prev) = self.prev_mode {
                if (mode == Mode::Celt && prev != Mode::Celt && !self.prev_redundancy) || (mode != Mode::Celt && prev == Mode::Celt) {
                    transition = true;
                }
            }
        }
        let mut pcm_transition = [0f32; F5 * 2];
        if transition && mode == Mode::Celt {
            self.decode_frame(None, &mut pcm_transition, F5.min(audiosize))?;
        }
        if audiosize > frame_size {
            return Err(Error::Corrupt("a frame longer than its packet says"));
        }
        frame_size = audiosize;
        let out = &mut pcm[..frame_size * c];
        // SILK.
        let mut pcm_silk = [0i16; MAX_PACKET_SAMPLES * 2];
        if mode != Mode::Celt {
            if self.prev_mode == Some(Mode::Celt) {
                self.silk.reset();
            }
            let payload_ms = (1000 * audiosize / 48000).max(10);
            if data.is_some() {
                self.silk_rate = match (mode, bandwidth) {
                    (Mode::Silk, Some(Bandwidth::Narrow)) => 8000,
                    (Mode::Silk, Some(Bandwidth::Medium)) => 12000,
                    _ => 16000,
                };
            }
            let ctl = Control2 { channels_api: c, channels_internal: self.stream_channels, internal_rate: self.silk_rate, payload_ms };
            let lost = data.is_none();
            let mut decoded = 0;
            while decoded < frame_size {
                let n = if self.silk_rate == 0 {
                    0
                } else {
                    self.silk.decode(&ctl, lost, decoded == 0, &mut ec, &mut pcm_silk[decoded * c..])
                };
                if n == 0 {
                    // Nothing to decode with (or from): silence.
                    pcm_silk[decoded * c..frame_size * c].fill(0);
                    break;
                }
                decoded += n;
            }
        }
        let mut start_band = 0;
        let mut redundancy = false;
        let mut celt_to_silk = false;
        let mut redundancy_bytes = 0usize;
        if data.is_some() && mode != Mode::Celt && ec.tell() + 17 + 20 * i32::from(mode == Mode::Hybrid) <= 8 * len as i32 {
            redundancy = if mode == Mode::Hybrid { ec.bit_logp(12) } else { true };
            if redundancy {
                celt_to_silk = ec.bit_logp(1);
                let rb = if mode == Mode::Hybrid { ec.uint(256) as i64 + 2 } else { len as i64 - ((ec.tell() as i64 + 7) >> 3) };
                let new_len = len as i64 - rb;
                if new_len * 8 < i64::from(ec.tell()) || rb < 0 {
                    len = 0;
                    redundancy_bytes = 0;
                    redundancy = false;
                } else {
                    len = new_len as usize;
                    redundancy_bytes = rb as usize;
                }
                ec.storage = ec.storage.saturating_sub(redundancy_bytes);
            }
        }
        if mode != Mode::Celt {
            start_band = 17;
        }
        if redundancy {
            transition = false;
        }
        if transition && mode != Mode::Celt {
            self.decode_frame(None, &mut pcm_transition, F5.min(audiosize))?;
        }
        if let Some(bw) = bandwidth {
            self.celt.end = match bw {
                Bandwidth::Narrow => 13,
                Bandwidth::Medium | Bandwidth::Wide => 17,
                Bandwidth::SuperWide => 19,
                Bandwidth::Full => 21,
            };
        }
        let stream_channels = self.stream_channels;
        let redundant_data: &[u8] = match data {
            Some(d) if redundancy => &d[len..len + redundancy_bytes],
            _ => &[],
        };
        let mut redundant_audio = [0f32; F5 * 2];
        let mut redundant_rng = 0u32;
        if redundancy && celt_to_silk {
            self.celt.start = 0;
            self.celt_decode_alone(redundant_data, &mut redundant_audio, F5, stream_channels);
            redundant_rng = self.celt.final_range();
        }
        self.celt.start = start_band;
        let mut celt_err = None;
        if mode != Mode::Silk {
            let celt_frame_size = F20.min(frame_size);
            if Some(mode) != self.prev_mode && self.prev_mode.is_some() && !self.prev_redundancy {
                self.celt.reset();
            }
            if data.is_some() {
                if let Err(e) = self.celt.decode(&mut ec, len, celt_frame_size, stream_channels, out) {
                    celt_err = Some(e);
                }
            } else {
                self.celt.decode_lost(celt_frame_size, out);
            }
        } else {
            out.fill(0.0);
            if self.prev_mode == Some(Mode::Hybrid) && !(redundancy && celt_to_silk && self.prev_redundancy) {
                // A hybrid to SILK switch: CELT fades out by decoding
                // a silent frame.
                self.celt.start = 0;
                self.celt_decode_alone(&[0xff, 0xff], out, F2_5, stream_channels);
            }
        }
        if mode != Mode::Celt {
            for (o, &s) in out.iter_mut().zip(pcm_silk.iter()) {
                *o += (1.0 / 32768.0) * f32::from(s);
            }
        }
        if redundancy && !celt_to_silk {
            self.celt.reset();
            self.celt.start = 0;
            self.celt_decode_alone(redundant_data, &mut redundant_audio, F5, stream_channels);
            redundant_rng = self.celt.final_range();
            if frame_size >= F2_5 {
                let at = c * (frame_size - F2_5);
                let mut faded = [0f32; F2_5 * 2];
                smooth_fade(&out[at..], &redundant_audio[c * F2_5..], &mut faded, F2_5, c);
                out[at..at + F2_5 * c].copy_from_slice(&faded[..F2_5 * c]);
            }
        }
        if redundancy && celt_to_silk && (self.prev_mode != Some(Mode::Silk) || self.prev_redundancy) && frame_size >= F5 {
            out[..F2_5 * c].copy_from_slice(&redundant_audio[..F2_5 * c]);
            let mut faded = [0f32; F2_5 * 2];
            smooth_fade(&redundant_audio[c * F2_5..], &out[c * F2_5..], &mut faded, F2_5, c);
            out[c * F2_5..c * F5].copy_from_slice(&faded[..F2_5 * c]);
        }
        if transition {
            let mut faded = [0f32; F2_5 * 2];
            if audiosize >= F5 {
                out[..F2_5 * c].copy_from_slice(&pcm_transition[..F2_5 * c]);
                smooth_fade(&pcm_transition[c * F2_5..], &out[c * F2_5..], &mut faded, F2_5, c);
                out[c * F2_5..c * F5].copy_from_slice(&faded[..F2_5 * c]);
            } else {
                smooth_fade(&pcm_transition, out, &mut faded, F2_5, c);
                out[..F2_5 * c].copy_from_slice(&faded[..F2_5 * c]);
            }
        }
        if self.gain_q8 != 0 {
            let gain = maths::exp2(6.48814081e-4 * self.gain_q8 as f32);
            for v in out.iter_mut() {
                *v *= gain;
            }
        }
        self.range_final = if len <= 1 { 0 } else { ec.rng ^ redundant_rng };
        self.prev_mode = Some(mode);
        self.prev_redundancy = redundancy && !celt_to_silk;
        match celt_err {
            Some(e) => Err(e),
            None => Ok(audiosize),
        }
    }

    /// A CELT frame with its own range decoder: the redundant frames and
    /// the silent fade-out frame.
    fn celt_decode_alone(&mut self, data: &[u8], out: &mut [f32], frame_size: usize, stream_channels: usize) {
        let mut ec = RangeDecoder::new(data);
        // Its errors are not the packet's: libopus ignores them too.
        let _ = self.celt.decode(&mut ec, data.len(), frame_size, stream_channels, out);
    }
}

/// The cross-fade over 2.5 ms with the square of CELT's window.
fn smooth_fade(in1: &[f32], in2: &[f32], out: &mut [f32], overlap: usize, channels: usize) {
    for c in 0..channels {
        for i in 0..overlap.min(OVERLAP) {
            let w = WINDOW[i] * WINDOW[i];
            let k = i * channels + c;
            out[k] = w * in2[k] + (1.0 - w) * in1[k];
        }
    }
}

/// A float sample to 16 bits as libopus's FLOAT2INT16: scaled, clamped,
/// rounded to the nearest (ties to even).
pub fn float_to_i16(x: f32) -> i16 {
    let x = (x * 32768.0).clamp(-32768.0, 32767.0);
    maths::round_even(x) as i16
}

/// libopus's opus_pcm_soft_clip: samples past +-1 bent back smoothly
/// (between zero crossings) instead of being cut.
fn soft_clip_pcm(x: &mut [f32], n: usize, channels: usize, declip_mem: &mut [f32; 2]) {
    if n == 0 || channels == 0 {
        return;
    }
    let x = &mut x[..n * channels];
    for v in x.iter_mut() {
        *v = v.clamp(-2.0, 2.0);
    }
    for c in 0..channels {
        let at = |i: usize| i * channels + c;
        let mut a = declip_mem[c];
        for i in 0..n {
            let v = x[at(i)];
            if v * a >= 0.0 {
                break;
            }
            x[at(i)] = v + a * v * v;
        }
        let mut curr = 0;
        let x0 = x[at(0)];
        loop {
            let mut i = curr;
            while i < n {
                if x[at(i)] > 1.0 || x[at(i)] < -1.0 {
                    break;
                }
                i += 1;
            }
            if i == n {
                a = 0.0;
                break;
            }
            let mut peak_pos = i;
            let mut start = i;
            let mut end = i;
            let mut maxval = x[at(i)].abs();
            while start > 0 && x[at(i)] * x[at(start - 1)] >= 0.0 {
                start -= 1;
            }
            while end < n && x[at(i)] * x[at(end)] >= 0.0 {
                if x[at(end)].abs() > maxval {
                    maxval = x[at(end)].abs();
                    peak_pos = end;
                }
                end += 1;
            }
            let special = start == 0 && x[at(i)] * x[at(0)] >= 0.0;
            a = (maxval - 1.0) / (maxval * maxval);
            a += a * 2.4e-7;
            if x[at(i)] > 0.0 {
                a = -a;
            }
            for j in start..end {
                let v = x[at(j)];
                x[at(j)] = v + a * v * v;
            }
            if special && peak_pos >= 2 {
                let mut offset = x0 - x[at(0)];
                let delta = offset / peak_pos as f32;
                for j in curr..peak_pos {
                    offset -= delta;
                    let v = x[at(j)] + offset;
                    x[at(j)] = v.clamp(-1.0, 1.0);
                }
            }
            curr = end;
            if curr == n {
                break;
            }
        }
        declip_mem[c] = a;
    }
}

/// How a multistream packet's streams make the output channels (RFC 7845
/// section 5.1.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub channels: usize,
    pub streams: usize,
    /// The first `coupled` streams are stereo, the rest mono.
    pub coupled: usize,
    /// For each output channel, which decoded channel (stream channels
    /// numbered in order: two for each coupled stream, then one each),
    /// 255 for silence.
    pub mapping: [u8; 255],
}

/// Several Opus streams in one packet, mapped to up to 255 channels.
pub struct MultiDecoder {
    layout: Layout,
    decoders: Vec<Decoder>,
    buf: Vec<f32>,
    out_f: Vec<f32>,
}

impl MultiDecoder {
    pub fn new(layout: Layout) -> Result<MultiDecoder, Error> {
        if layout.channels == 0 || layout.streams == 0 || layout.coupled > layout.streams || layout.streams + layout.coupled > 255 {
            return Err(Error::Corrupt("an impossible channel mapping"));
        }
        for &m in &layout.mapping[..layout.channels] {
            if m != 255 && usize::from(m) >= layout.streams + layout.coupled {
                return Err(Error::Corrupt("a channel mapped to no stream"));
            }
        }
        let decoders = (0..layout.streams).map(|s| Decoder::new(if s < layout.coupled { 2 } else { 1 })).collect();
        Ok(MultiDecoder { layout, decoders, buf: Vec::new(), out_f: Vec::new() })
    }

    pub fn channels(&self) -> usize {
        self.layout.channels
    }

    pub fn set_gain(&mut self, gain_q8: i16) {
        for d in self.decoders.iter_mut() {
            d.set_gain(gain_q8);
        }
    }

    /// The streams' final ranges XORed (as opus_multistream's).
    pub fn final_range(&self) -> u32 {
        self.decoders.iter().fold(0, |a, d| a ^ d.final_range())
    }

    /// Decodes a packet (empty: lost) to floats appended to `out`.
    pub fn decode_float(&mut self, data: &[u8], out: &mut Vec<f32>) -> Result<usize, Error> {
        self.decode_native(data, false, out)
    }

    /// Decodes a packet (empty: lost) to 16-bit samples appended to `out`.
    pub fn decode_i16(&mut self, data: &[u8], out: &mut Vec<i16>) -> Result<usize, Error> {
        let mut f = core::mem::take(&mut self.out_f);
        f.clear();
        let r = self.decode_native(data, true, &mut f);
        if r.is_ok() {
            out.extend(f.iter().map(|&x| float_to_i16(x)));
        }
        self.out_f = f;
        r
    }

    pub(crate) fn decode_native(&mut self, mut data: &[u8], soft_clip: bool, out: &mut Vec<f32>) -> Result<usize, Error> {
        let lay = &self.layout;
        let nch = lay.channels;
        let lost = data.is_empty();
        if !lost {
            if data.len() < 2 * lay.streams - 1 {
                return Err(Error::Truncated);
            }
            // All streams' packets must parse and agree on their length.
            let mut d = data;
            let mut samples = None;
            for s in 0..lay.streams {
                if d.is_empty() {
                    return Err(Error::Truncated);
                }
                let p = packet::parse(d, s != lay.streams - 1)?;
                if samples.is_some_and(|n| n != p.samples()) {
                    return Err(Error::Corrupt("streams of different lengths"));
                }
                samples = Some(p.samples());
                d = &d[p.length.min(d.len())..];
            }
        }
        let base = out.len();
        let mut frame = None::<usize>;
        let mut buf = core::mem::take(&mut self.buf);
        for s in 0..lay.streams {
            buf.clear();
            let lost_samples = if lost { frame.or(Some(self.decoders[s].last_packet_duration)) } else { None };
            let r = self.decoders[s].decode_native(data, lost_samples, s != lay.streams - 1, soft_clip, &mut buf);
            let (n, used) = match r {
                Ok(v) => v,
                Err(e) => {
                    out.truncate(base);
                    self.buf = buf;
                    return Err(e);
                }
            };
            data = &data[used.min(data.len())..];
            let n = frame.map_or(n, |f| f.min(n));
            if frame.is_none() {
                frame = Some(n);
                out.resize(base + n * nch, 0.0);
            }
            let sc = if s < lay.coupled { 2 } else { 1 };
            let first = if s < lay.coupled { 2 * s } else { lay.coupled + s };
            for (ch, &m) in lay.mapping[..nch].iter().enumerate() {
                let m = usize::from(m);
                if m >= first && m < first + sc {
                    let k = m - first;
                    for i in 0..n {
                        out[base + i * nch + ch] = buf.get(i * sc + k).copied().unwrap_or(0.0);
                    }
                }
            }
        }
        self.buf = buf;
        Ok(frame.unwrap_or(0))
    }
}
