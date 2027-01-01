//! WAV files (K48's rest): the header read, and the samples made ones
//! the mixer takes, for `play`. Moved here from `play` so the host can
//! test it; before this, `play` took only PCM of 16, 24 or 32 bits.
//!
//! A WAV file is a RIFF file: "RIFF", a length, "WAVE", then chunks -
//! "fmt " (the encoding, rate, channels and sample size), "data" (the
//! samples), and others (`LIST` tags, `fact`, ...) skipped. The
//! encodings read:
//!
//! - PCM (format tag 1) of 16, 24 or 32 bits: sent as they are;
//! - PCM of 8 bits: unsigned (128 is silence, as WAV defines it), sent
//!   as 16 bits;
//! - IEEE float (tag 3) of 32 or 64 bits: sent as 32-bit PCM, values
//!   past full scale (a float file may hold them) clipped - read in
//!   integers (`float_to_i32`: the targets have no FPU to use);
//! - A-law (tag 6) and mu-law (tag 7), 8 bits each: ITU-T G.711's
//!   telephone encodings, sent as 16 bits;
//! - WAVE_FORMAT_EXTENSIBLE (tag 0xFFFE: how files of more than two
//!   channels or 16 bits are written) with any of those as its
//!   sub-format (the GUID's first two bytes are the tag).
//!
//! Why convert here and not in the mixer: the mixer's streams take
//! 16, 24 or 32-bit PCM (K242), which is what every driver and the
//! protocol carry; the other encodings are a file's business. Float
//! goes to 32 bits, not 24, so a float file loses nothing the mixer
//! keeps. The bytes are not trusted: a header this cannot read is an
//! `Err`, never a panic.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::vec::Vec;

/// How the file's samples are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    /// Signed little-endian PCM of 16, 24 or 32 bits: sent as it is.
    Pcm,
    /// 8-bit PCM, unsigned (128 is silence).
    Unsigned8,
    /// IEEE float of 32 or 64 bits, full scale at -1.0 and 1.0.
    Float,
    /// G.711 A-law, 8 bits.
    ALaw,
    /// G.711 mu-law, 8 bits.
    MuLaw,
}

/// What the header said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub encoding: Encoding,
    pub rate: u32,
    pub channels: u8,
    /// Bits per sample as stored in the file.
    pub bits: u8,
    /// The data chunk's length in bytes.
    pub length: u64,
    /// The channels' speakers (audio-k239-k242-1, K242's surround): an
    /// extensible chunk's `dwChannelMask`, if it is one for the count -
    /// only the eleven positions the mixer knows (`0x7FF`), one bit a
    /// channel; else 0, the WAVE order's default for the count (which a
    /// file of a wrong mask is played as, as before).
    pub mask: u32,
}

impl Format {
    /// Bytes per frame (one sample of each channel) in the file.
    pub fn frame(&self) -> usize {
        usize::from(self.bits / 8) * usize::from(self.channels)
    }

    /// Bits per sample of what is sent to the mixer.
    pub fn sent_bits(&self) -> u8 {
        match self.encoding {
            Encoding::Pcm => self.bits,
            Encoding::Unsigned8 | Encoding::ALaw | Encoding::MuLaw => 16,
            Encoding::Float => 32,
        }
    }

    /// The frames in the data chunk.
    pub fn frames(&self) -> u64 {
        self.length / self.frame() as u64
    }

    /// The encoding as `play` names it after the rate and channels:
    /// nothing for 16-bit PCM (what `play` has always printed for it).
    pub fn describe(&self) -> Option<alloc::string::String> {
        Some(match self.encoding {
            Encoding::Pcm if self.bits == 16 => return None,
            Encoding::Pcm | Encoding::Unsigned8 => alloc::format!("{}-bit", self.bits),
            Encoding::Float => alloc::format!("{}-bit float", self.bits),
            Encoding::ALaw => "A-law".into(),
            Encoding::MuLaw => "mu-law".into(),
        })
    }
}

/// How far a header has been read: Some((format, where the samples
/// begin)) once the data chunk is found; None while more is needed;
/// Err for a file that is not one this can play.
pub fn header(bytes: &[u8]) -> Result<Option<(Format, usize)>, &'static str> {
    if bytes.len() < 12 {
        return Ok(None);
    }
    if &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a WAV file");
    }
    let word = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    let long = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let mut format: Option<(Encoding, u32, u8, u8, u32)> = None;
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let (id, size) = (&bytes[at..at + 4], long(at + 4) as usize);
        let body = at + 8;
        if id == b"data" {
            let (encoding, rate, channels, bits, mask) = format.ok_or("no \"fmt \" chunk before the samples")?;
            return Ok(Some((Format { encoding, rate, channels, bits, length: size as u64, mask }, body)));
        }
        if body.saturating_add(size) > bytes.len() {
            return Ok(None); // the chunk is not all here yet
        }
        if id == b"fmt " {
            if size < 16 {
                return Err("a \"fmt \" chunk too short");
            }
            // 0xFFFE (extensible) says its real tag in the first two
            // bytes of its sub-format GUID (KSDATAFORMAT_SUBTYPE_*).
            let tag = match word(body) {
                0xFFFE if size >= 40 => word(body + 24),
                0xFFFE => return Err("an extensible \"fmt \" chunk too short"),
                tag => tag,
            };
            let bits = word(body + 14);
            let encoding = match (tag, bits) {
                (1, 8) => Encoding::Unsigned8,
                (1, 16 | 24 | 32) => Encoding::Pcm,
                (3, 32 | 64) => Encoding::Float,
                (6, 8) => Encoding::ALaw,
                (7, 8) => Encoding::MuLaw,
                (1, _) => return Err("only PCM of 8, 16, 24 or 32 bits can be played"),
                (3, _) => return Err("only floats of 32 or 64 bits can be played"),
                (6 | 7, _) => return Err("A-law and mu-law are 8 bits"),
                _ => return Err("only PCM, float, A-law and mu-law can be played"),
            };
            let channels = word(body + 2);
            if !(1..=8).contains(&channels) {
                return Err("only one to eight channels can be played");
            }
            let rate = long(body + 4);
            if rate == 0 {
                return Err("a rate of 0 Hz");
            }
            // The speakers, from an extensible chunk: kept only if they
            // are as many as the channels and all known (a file whose
            // mask is wrong plays in the default order, as before).
            let mask = if word(body) == 0xFFFE { long(body + 20) } else { 0 };
            let mask = if mask & !0x7FF == 0 && mask.count_ones() == u32::from(channels) { mask } else { 0 };
            format = Some((encoding, rate, channels as u8, bits as u8, mask));
        }
        // Chunks are padded to an even length.
        at = body + size + (size & 1);
    }
    Ok(None)
}

/// The file's samples (whole frames of `format`) appended to `out` as
/// `format.sent_bits()` little-endian PCM.
pub fn convert(format: &Format, stored: &[u8], out: &mut Vec<u8>) {
    match (format.encoding, format.bits) {
        (Encoding::Pcm, _) => out.extend_from_slice(stored),
        (Encoding::Unsigned8, _) => {
            for &b in stored {
                out.extend_from_slice(&(((i16::from(b)) - 128) << 8).to_le_bytes());
            }
        }
        (Encoding::ALaw, _) => {
            for &b in stored {
                out.extend_from_slice(&alaw(b).to_le_bytes());
            }
        }
        (Encoding::MuLaw, _) => {
            for &b in stored {
                out.extend_from_slice(&mulaw(b).to_le_bytes());
            }
        }
        (Encoding::Float, 32) => {
            for s in stored.chunks_exact(4) {
                let bits = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
                out.extend_from_slice(&float_to_i32(u64::from(bits >> 31), i32::from((bits >> 23) as u8), u64::from(bits & 0x7F_FFFF), 23, 127).to_le_bytes());
            }
        }
        (Encoding::Float, _) => {
            for s in stored.chunks_exact(8) {
                let bits = u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]);
                out.extend_from_slice(&float_to_i32(bits >> 63, ((bits >> 52) & 0x7FF) as i32, bits & 0xF_FFFF_FFFF_FFFF, 52, 1023).to_le_bytes());
            }
        }
    }
}

/// An IEEE float sample (its sign, biased exponent and fraction, for a
/// fraction of `fraction_bits` and an exponent `bias`) as 32-bit PCM,
/// full scale 2^31 - in integers. Why not `x * 2^31 as i32`: TheTaaJ's
/// programs are built without the FPU (the kernel does not save its
/// state), so each float operation is a library call (sound-4's bug 1,
/// for the resampler); this is a few shifts. It gives what `as` would:
/// truncated toward zero, 1.0 and past it (and infinity) clipped to
/// i32::MAX, -1.0 and past it to i32::MIN, NaN 0; the test compares
/// the two over many values.
pub fn float_to_i32(sign: u64, exponent: i32, fraction: u64, fraction_bits: i32, bias: i32) -> i32 {
    let all_ones = (bias << 1) + 1;
    if exponent == all_ones && fraction != 0 {
        return 0; // NaN
    }
    let negative = sign != 0;
    // |x| >= 1.0 (or infinity): full scale.
    if exponent >= bias {
        return if negative { i32::MIN } else { i32::MAX };
    }
    if exponent == 0 {
        return 0; // zero, or subnormal: far below one step of 32 bits
    }
    // |x| = (2^f + fraction) * 2^(exponent - bias - f); times 2^31.
    let mantissa = (1u64 << fraction_bits) | fraction;
    let shift = exponent - bias - fraction_bits + 31;
    let magnitude = if shift >= 0 {
        mantissa << shift // only for f32: shift <= 7, under 2^31
    } else if shift > -64 {
        mantissa >> -shift
    } else {
        0
    } as i64;
    (if negative { -magnitude } else { magnitude }) as i32
}

/// G.711 A-law to 16-bit PCM: the even bits inverted (0x55), then a
/// sign, a 3-bit segment and a 4-bit step in it; each segment doubles
/// the step. The value is the middle of the step (+8, or +0x108 above
/// segment 0), as G.711's decoder table gives, in 13 bits moved up 3.
pub fn alaw(byte: u8) -> i16 {
    let a = byte ^ 0x55;
    let segment = (a & 0x70) >> 4;
    let step = i32::from(a & 0x0F) << 4;
    let magnitude = match segment {
        0 => step + 8,
        s => (step + 0x108) << (s - 1),
    };
    // The sign bit set is positive in A-law.
    (if a & 0x80 != 0 { magnitude } else { -magnitude }) as i16
}

/// G.711 mu-law to 16-bit PCM: all bits inverted, then a sign, a
/// 3-bit segment and a 4-bit step; the bias of 0x84 (132) that the
/// encoder added taken off again, so 0xFF (and 0x7F) are silence.
pub fn mulaw(byte: u8) -> i16 {
    let u = !byte;
    let magnitude = ((i32::from(u & 0x0F) << 3) + 0x84) << ((u & 0x70) >> 4);
    (if u & 0x80 != 0 { 0x84 - magnitude } else { magnitude - 0x84 }) as i16
}

#[cfg(test)]
mod tests;
